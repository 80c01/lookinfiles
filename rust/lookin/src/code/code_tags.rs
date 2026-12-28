//! ctags backend of code navigation (code/code_tags.rs)
//!
//! The tables whose iteration order shows (files, names, the files to
//! re-tag) keep GLib's order (StrHashOrder), so that searches with a limit, lookups and the cache file
//! keep their order.
#![forbid(unsafe_code)]

use crate::code::code_symbol::SymbolKind;
use crate::formats::json_view::JsonValue;
use crate::glib::{self, StrHashOrder};
use gtk4::gio;
use std::ffi::OsStr;
use std::sync::{Arc, Mutex, OnceLock};

const CACHE_HEADER: &[u8] = b"LOOKIN-TAGS 1";

pub use super::code_symbol::CodeSymbol;

/// A symbol found by the index, with its file
#[derive(Clone, Debug)]
pub struct CodeTagsHit {
    pub path: Vec<u8>,
    pub symbol: CodeSymbol,
}

// --- Program ---

/// The output of program arg, None when it fails
fn run_capture(program: &[u8], arg: &str) -> Option<Vec<u8>> {
    let out = std::process::Command::new(glib::path_from_bytes(program))
        .arg(arg)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// Path of a Universal Ctags with JSON output in PATH, checked once
pub fn code_tags_program() -> Option<&'static [u8]> {
    static PROGRAM: OnceLock<Option<Vec<u8>>> = OnceLock::new();
    let found = PROGRAM.get_or_init(|| {
        for name in ["ctags", "universal-ctags", "ctags-universal"] {
            let Some(path) = gtk4::glib::find_program_in_path(name) else {
                continue;
            };
            let path = glib::path_bytes(&path).into_owned();
            let has = |out: &[u8], what: &[u8]| out.windows(what.len()).any(|w| w == what);
            let universal =
                run_capture(&path, "--version").is_some_and(|v| has(glib::until_nul(&v), b"Universal Ctags"));
            if universal && run_capture(&path, "--list-features").is_some_and(|f| has(glib::until_nul(&f), b"json")) {
                return Some(path);
            }
        }
        None
    });
    found.as_deref()
}

// --- Parsing ---

/// Kind of a ctags kind name and whether it is a declaration; None for
/// kinds that are not symbols
fn map_kind(kind: Option<&[u8]>) -> Option<(SymbolKind, bool)> {
    const SKIP: [&[u8]; 22] = [
        b"header",
        b"label",
        b"parameter",
        b"local",
        b"file",
        b"filename",
        b"import",
        b"include",
        b"using",
        b"chapter",
        b"section",
        b"subsection",
        b"subsubsection",
        b"heading1",
        b"heading2",
        b"heading3",
        b"anchor",
        b"unknown",
        b"argument",
        b"macroparam",
        b"condition",
        b"key",
    ];
    const MAP: [(&[u8], SymbolKind, bool); 41] = [
        (b"function", SymbolKind::Function, false),
        (b"func", SymbolKind::Function, false),
        (b"subroutine", SymbolKind::Function, false),
        (b"procedure", SymbolKind::Function, false),
        (b"prototype", SymbolKind::Function, true),
        (b"subroutineDeclaration", SymbolKind::Function, true),
        (b"method", SymbolKind::Method, false),
        (b"singletonMethod", SymbolKind::Method, false),
        (b"accessor", SymbolKind::Method, false),
        (b"methodSpec", SymbolKind::Method, true),
        (b"macro", SymbolKind::Macro, false),
        (b"define", SymbolKind::Macro, false),
        (b"typedef", SymbolKind::Type, false),
        (b"struct", SymbolKind::Type, false),
        (b"union", SymbolKind::Type, false),
        (b"enum", SymbolKind::Type, false),
        (b"type", SymbolKind::Type, false),
        (b"alias", SymbolKind::Type, false),
        (b"typealias", SymbolKind::Type, false),
        (b"trait", SymbolKind::Type, false),
        (b"talias", SymbolKind::Type, false),
        (b"class", SymbolKind::Class, false),
        (b"interface", SymbolKind::Class, false),
        (b"object", SymbolKind::Class, false),
        (b"protocol", SymbolKind::Class, false),
        (b"record", SymbolKind::Class, false),
        (b"enumerator", SymbolKind::Constant, false),
        (b"enumConstant", SymbolKind::Constant, false),
        (b"constant", SymbolKind::Constant, false),
        (b"const", SymbolKind::Constant, false),
        (b"member", SymbolKind::Field, false),
        (b"field", SymbolKind::Field, false),
        (b"property", SymbolKind::Field, false),
        (b"attribute", SymbolKind::Field, false),
        (b"variable", SymbolKind::Variable, false),
        (b"var", SymbolKind::Variable, false),
        (b"externvar", SymbolKind::Variable, true),
        (b"namespace", SymbolKind::Module, false),
        (b"module", SymbolKind::Module, false),
        (b"package", SymbolKind::Module, false),
        (b"target", SymbolKind::Target, false),
    ];
    let kind = kind?;
    if SKIP.contains(&kind) {
        return None;
    }
    Some(MAP.iter().find(|m| m.0 == kind).map_or((SymbolKind::Variable, false), |m| (m.1, m.2)))
}

/// The source line from a ctags pattern "/^line$/"
fn pattern_text(pattern: Option<&[u8]>) -> Vec<u8> {
    let Some(mut s) = pattern else {
        return Vec::new();
    };
    if s.len() >= 2 && s[0] == b'/' && s[s.len() - 1] == b'/' {
        s = &s[1..s.len() - 1];
    }
    if s.first() == Some(&b'^') {
        s = &s[1..];
    }
    if s.last() == Some(&b'$') {
        s = &s[..s.len() - 1];
    }
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'\\' && i + 1 < s.len() && matches!(s[i + 1], b'/' | b'\\' | b'$' | b'^') {
            i += 1;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

/// The text of a member (up to a NUL), None when
/// it is missing
fn member_string(obj: &JsonValue, key: &[u8]) -> Option<Vec<u8>> {
    obj.get(key).and_then(JsonValue::string).map(|s| glib::until_nul(&s).to_vec())
}

fn is_word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}

/// Byte index of name as a whole word in text, 0 when not found
fn name_column(text: &[u8], name: &[u8]) -> i32 {
    let n = name.len();
    let mut p = 0;
    while p + n <= text.len() {
        if &text[p..p + n] == name {
            let before = p == 0 || !(is_word(text[p - 1]) || text[p - 1] == b'$');
            let after = p + n == text.len() || !is_word(text[p + n]);
            if before && after {
                return p as i32;
            }
        }
        p += 1;
    }
    0
}

/// The signature of a tag: "type name(args)", "name(args)" or "type name"
fn tag_signature(name: &[u8], signature: Option<Vec<u8>>, typeref: Option<Vec<u8>>) -> Option<Vec<u8>> {
    // typeref: "typename:int *", or "struct:Name" ("struct:__anon12" when unnamed)
    let type_name = typeref.map(|t| {
        let colon = t.iter().position(|&c| c == b':');
        if let Some(rest) = t.strip_prefix(b"typename:") {
            rest.to_vec()
        } else if let Some(c) = colon.filter(|&c| t[c + 1..].starts_with(b"__anon")) {
            t[..c].to_vec()
        } else if let Some(c) = colon {
            [&t[..c], b" ", &t[c + 1..]].concat()
        } else {
            t
        }
    });
    match (signature, type_name) {
        (Some(sig), Some(ty)) => Some([&ty[..], b" ", name, &sig].concat()),
        (Some(sig), None) => Some([name, &sig].concat()),
        (None, Some(ty)) => Some([&ty[..], b" ", name].concat()),
        (None, None) => None,
    }
}

/// The file and the symbol of a line of ctags JSON output (None for lines
/// that are no symbol)
pub fn code_tags_parse_line(line: &[u8]) -> Option<(Vec<u8>, CodeSymbol)> {
    if line.first() != Some(&b'{') {
        return None;
    }
    let obj = JsonValue::parse(line).ok()?;
    let kind = member_string(&obj, b"kind");
    let name = member_string(&obj, b"name").filter(|n| !n.is_empty())?;
    let file = member_string(&obj, b"path")?;
    let line_v = obj.get(b"line");
    if member_string(&obj, b"_type").as_deref() != Some(b"tag") {
        return None;
    }
    let line_v = line_v?;
    let (k, decl) = map_kind(kind.as_deref())?;
    if name.starts_with(b"__anon") {
        return None;
    }
    let text = pattern_text(member_string(&obj, b"pattern").as_deref());
    // The number as an i32, minus 1 (which may wrap)
    let lineno = glib::c_int_of(line_v.number()).wrapping_sub(1);
    let mut s = CodeSymbol::new(&name, k, decl, lineno.max(0), name_column(&text, &name), &text);
    if let Some(sig) = tag_signature(&name, member_string(&obj, b"signature"), member_string(&obj, b"typeref")) {
        s.signature = Some(glib::lossy(&sig));
    }
    Some((file, s))
}

// --- Index ---

/// Values under string keys, iterated in GLib's order of the keys
struct Ordered<T> {
    order: StrHashOrder,
    slots: Vec<Option<T>>,
    free: Vec<usize>,
}

impl<T> Ordered<T> {
    fn new() -> Self {
        Ordered { order: StrHashOrder::new(), slots: Vec::new(), free: Vec::new() }
    }

    fn get(&self, key: &[u8]) -> Option<&T> {
        self.order.get(key).and_then(|i| self.slots[i].as_ref())
    }

    fn get_mut(&mut self, key: &[u8]) -> Option<&mut T> {
        self.order.get(key).and_then(|i| self.slots[i].as_mut())
    }

    fn contains(&self, key: &[u8]) -> bool {
        self.order.get(key).is_some()
    }

    /// g_hash_table_replace()
    fn insert(&mut self, key: &[u8], value: T) {
        if let Some(i) = self.order.get(key) {
            self.slots[i] = Some(value);
            self.order.insert(key, i); // the key replaced too
            return;
        }
        let i = match self.free.pop() {
            Some(i) => {
                self.slots[i] = Some(value);
                i
            }
            None => {
                self.slots.push(Some(value));
                self.slots.len() - 1
            }
        };
        self.order.insert(key, i);
    }

    fn len(&self) -> usize {
        self.order.len()
    }

    /// The keys and values in the table's order
    fn entries(&self) -> Vec<(Vec<u8>, &T)> {
        self.order.entries().into_iter().filter_map(|(k, i)| Some((k, self.slots[i].as_ref()?))).collect()
    }

    /// Removes the keys keep refuses (as g_hash_table_iter_remove())
    fn retain(&mut self, mut keep: impl FnMut(&[u8]) -> bool) -> bool {
        let removed = self.order.retain(|k, _| keep(k));
        for &i in &removed {
            self.slots[i] = None;
            self.free.push(i);
        }
        !removed.is_empty()
    }

    /// g_hash_table_remove_all()
    fn clear(&mut self) {
        self.order.clear();
        self.slots.clear();
        self.free.clear();
    }

    /// The keys and values taken out, in the table's order
    fn drain(mut self) -> Vec<(Vec<u8>, T)> {
        let entries = self.order.entries();
        entries.into_iter().filter_map(|(k, i)| Some((k, self.slots[i].take()?))).collect()
    }
}

/// The tags of a file, with its size and time when tagged
struct TagFile {
    path: Arc<[u8]>,
    mtime: i64,
    size: i64,
    symbols: Vec<Arc<CodeSymbol>>,
}

impl TagFile {
    fn new(path: &[u8], mtime: i64, size: i64) -> TagFile {
        TagFile { path: Arc::from(path), mtime, size, symbols: Vec::new() }
    }
}

/// A symbol under its name, with its file
struct TagRef {
    path: Arc<[u8]>,
    symbol: Arc<CodeSymbol>,
}

struct Inner {
    /// path -> TagFile
    files: Ordered<TagFile>,
    /// name (of a symbol) -> its symbols, rebuilt when dirty
    names: Ordered<Vec<TagRef>>,
    names_dirty: bool,
}

/// The ctags index of a project, with its cache file
pub struct CodeTagsIndex {
    program: Option<Vec<u8>>,
    cache_path: Option<Vec<u8>>,
    inner: Mutex<Inner>,
}

/// Fields of the cache file are tab-separated: no tab or newline inside
fn cache_field(s: &[u8]) -> Vec<u8> {
    s.iter().map(|&c| if matches!(c, b'\t' | b'\n' | b'\r') { b' ' } else { c }).collect()
}

/// atoi()
fn atoi(s: &[u8]) -> i32 {
    glib::strtol(s).0 as i32
}

impl CodeTagsIndex {
    fn load_cache(&self, inner: &mut Inner) {
        let Some(cache) = &self.cache_path else {
            return;
        };
        let Ok(data) = std::fs::read(glib::path_from_bytes(cache)) else {
            return;
        };
        // g_strsplit() of a C string: the text stops at a NUL, "" has no line
        let text = glib::until_nul(&data);
        if text.is_empty() {
            return;
        }
        let mut lines = text.split(|&c| c == b'\n');
        if lines.next() != Some(CACHE_HEADER) {
            return;
        }
        let mut current: Option<Vec<u8>> = None;
        for line in lines {
            let f: Vec<&[u8]> = if line.is_empty() { Vec::new() } else { line.splitn(8, |&c| c == b'\t').collect() };
            if f.len() == 4 && f[0] == b"F" {
                let (mtime, size) = (glib::ascii_strtoll(f[1]).0, glib::ascii_strtoll(f[2]).0);
                inner.files.insert(f[3], TagFile::new(f[3], mtime, size));
                current = Some(f[3].to_vec());
            } else if f.len() == 8 && f[0] == b"S" {
                let Some(file) = current.as_deref().and_then(|c| inner.files.get_mut(c)) else {
                    continue;
                };
                let Some(kind) = SymbolKind::from_index(atoi(f[1])) else { continue };
                let mut sym = CodeSymbol::new(f[5], kind, atoi(f[2]) != 0, atoi(f[3]), atoi(f[4]), f[6]);
                if !f[7].is_empty() {
                    sym.signature = Some(glib::lossy(f[7]));
                }
                file.symbols.push(Arc::new(sym));
            }
        }
        inner.names_dirty = true;
    }
}

/// g_mkdir_with_parents(path, mode)
fn mkdirs(path: &std::path::Path, mode: u32) {
    let mut b = std::fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, mode);
    #[cfg(not(unix))]
    let _ = mode;
    let _ = b.create(path);
}

impl CodeTagsIndex {
    fn save_cache(&self, inner: &Inner) {
        let Some(cache) = &self.cache_path else {
            return;
        };
        let mut out = CACHE_HEADER.to_vec();
        out.push(b'\n');
        for (key, f) in inner.files.entries() {
            out.extend_from_slice(format!("F\t{}\t{}\t", f.mtime, f.size).as_bytes());
            out.extend_from_slice(&cache_field(&key));
            out.push(b'\n');
            for s in &f.symbols {
                out.extend_from_slice(
                    format!("S\t{}\t{}\t{}\t{}\t", s.kind as i32, s.declaration as u8, s.line, s.column).as_bytes(),
                );
                // %s: a field stops at a NUL
                for (k, field) in [Some(&s.name), Some(&s.text), s.signature.as_ref()].into_iter().enumerate() {
                    if k > 0 {
                        out.push(b'\t');
                    }
                    out.extend_from_slice(&cache_field(field.map_or(&b""[..], |c| c.as_bytes())));
                }
                out.push(b'\n');
            }
        }
        let cache = glib::path_from_bytes(cache);
        if let Some(dir) = cache.parent() {
            mkdirs(dir, 0o700);
        }
        let _ = gtk4::glib::file_set_contents(&cache, &out);
    }

    /// An index tagging with program (None: it cannot update), its tags
    /// kept in cache_path (read here)
    pub fn new(program: Option<&[u8]>, cache_path: Option<&[u8]>) -> CodeTagsIndex {
        let index = CodeTagsIndex {
            program: program.map(<[u8]>::to_vec),
            cache_path: cache_path.map(<[u8]>::to_vec),
            inner: Mutex::new(Inner { files: Ordered::new(), names: Ordered::new(), names_dirty: false }),
        };
        {
            let mut inner = index.inner.lock().unwrap_or_else(|e| e.into_inner());
            index.load_cache(&mut inner);
        }
        index
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Brings the index to files (paths): new and changed files tagged
    /// again, gone ones dropped; false when ctags cannot run
    pub fn update(&self, files: &[&[u8]], cancellable: Option<&gio::Cancellable>) -> bool {
        let Some(program) = &self.program else {
            return false;
        };
        // Stat outside the lock
        let mut wanted: Ordered<(i64, i64)> = Ordered::new();
        for &p in files {
            let Ok(meta) = std::fs::metadata(glib::path_from_bytes(glib::until_nul(p))) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            wanted.insert(p, (mtime_seconds(&meta), meta.len() as i64));
        }
        let mut inner = self.lock();
        // Files gone from the project
        let mut changed = inner.files.retain(|key| wanted.contains(key));
        let mut stale = Vec::new();
        for (key, st) in wanted.entries() {
            let fresh = inner.files.get(&key).is_some_and(|f| (f.mtime, f.size) == *st);
            if !fresh {
                stale.push(key);
            }
        }
        let mut ok = true;
        if !stale.is_empty() {
            match run_ctags(program, &stale, &wanted, cancellable) {
                None => ok = false,
                Some(fresh) => {
                    for (key, value) in fresh.drain() {
                        inner.files.insert(&key, value);
                    }
                    changed = true;
                }
            }
        }
        if changed {
            inner.names_dirty = true;
            self.save_cache(&inner);
        }
        ok
    }

    /// The symbols named name
    pub fn lookup(&self, name: &[u8]) -> Vec<CodeTagsHit> {
        let mut inner = self.lock();
        inner.rebuild_names();
        inner.names.get(name).map_or_else(Vec::new, |refs| refs.iter().map(TagRef::hit).collect())
    }

    /// Up to limit symbols of the kinds (bits) whose name starts with
    /// prefix (ASCII case ignored)
    pub fn search(&self, prefix: &[u8], kinds: u32, limit: u32) -> Vec<CodeTagsHit> {
        let mut out = Vec::new();
        let mut inner = self.lock();
        inner.rebuild_names();
        'names: for (key, refs) in inner.names.entries() {
            if out.len() as u32 >= limit {
                break;
            }
            if !has_prefix_nocase(&key, prefix) {
                continue;
            }
            for r in refs {
                if out.len() as u32 >= limit {
                    break 'names;
                }
                if r.symbol.kind.is_in(kinds) {
                    out.push(r.hit());
                }
            }
        }
        out
    }

    /// The number of symbols whose name starts with prefix (ASCII case
    /// ignored), those of the files skip accepts left out; counts
    /// (by SymbolKind) gets the numbers by kind added
    pub fn count(&self, prefix: &[u8], skip: &dyn Fn(&[u8]) -> bool, counts: &mut [u32]) -> u32 {
        let mut total = 0;
        let mut inner = self.lock();
        inner.rebuild_names();
        for (key, refs) in inner.names.entries() {
            if !has_prefix_nocase(&key, prefix) {
                continue;
            }
            for r in refs {
                if skip(&r.path) {
                    continue;
                }
                if let Some(c) = counts.get_mut(r.symbol.kind as usize) {
                    *c += 1;
                }
                total += 1;
            }
        }
        total
    }

    /// The numbers of files and of symbols indexed
    pub fn stats(&self) -> (u32, u32) {
        let inner = self.lock();
        let symbols = inner.files.entries().iter().map(|(_, f)| f.symbols.len() as u32).sum();
        (inner.files.len() as u32, symbols)
    }
}

/// Run ctags on paths; the tags by file (path -> TagFile), None on failure
fn run_ctags(
    program: &[u8],
    paths: &[Vec<u8>],
    stats: &Ordered<(i64, i64)>,
    cancellable: Option<&gio::Cancellable>,
) -> Option<Ordered<TagFile>> {
    let launcher = gio::SubprocessLauncher::new(
        gio::SubprocessFlags::STDIN_PIPE | gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE,
    );
    // Not in the folder the program was started from: ctags runs the options
    // that a project leaves there (.ctags.d)
    launcher.set_cwd(gtk4::glib::home_dir());
    let program = glib::path_from_bytes(program);
    let args = [
        "--output-format=json",
        "--fields=+nKSset",
        "--pattern-length-limit=0",
        "--kinds-C=+px",
        "--kinds-C++=+px",
        "--sort=no",
        "-f",
        "-",
        "-L",
        "-",
    ];
    let mut argv: Vec<&OsStr> = vec![program.as_os_str()];
    argv.extend(args.iter().map(OsStr::new));
    let proc = launcher.spawn(&argv).ok()?;
    let mut list = Vec::new();
    // (one path a line)
    for p in paths.iter().filter(|p| !p.contains(&b'\n')) {
        list.extend_from_slice(glib::until_nul(p));
        list.push(b'\n');
    }
    let input = gtk4::glib::Bytes::from_owned(list);
    let (output, _) = proc.communicate(Some(&input), cancellable).ok()?;
    if !(proc.has_exited() && proc.exit_status() == 0) {
        return None;
    }
    let output = output?;
    let mut result = Ordered::new();
    for p in paths {
        let (mtime, size) = stats.get(p).copied().unwrap_or((0, 0));
        result.insert(p, TagFile::new(p, mtime, size));
    }
    for line in output.split(|&c| c == b'\n').filter(|l| !l.is_empty()) {
        if let Some((path, sym)) = code_tags_parse_line(line) {
            if let Some(f) = result.get_mut(glib::until_nul(&path)) {
                f.symbols.push(Arc::new(sym));
            }
        }
    }
    Some(result)
}

/// st_mtime of g_stat(): whole seconds since the epoch
#[cfg(unix)]
fn mtime_seconds(meta: &std::fs::Metadata) -> i64 {
    std::os::unix::fs::MetadataExt::mtime(meta)
}

/// st_mtime of g_stat(): whole seconds since the epoch
#[cfg(not(unix))]
fn mtime_seconds(meta: &std::fs::Metadata) -> i64 {
    match meta.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_secs() as i64,
        Ok(Err(e)) => -(e.duration().as_secs_f64().ceil() as i64),
        Err(_) => 0,
    }
}

impl Inner {
    fn rebuild_names(&mut self) {
        if !self.names_dirty {
            return;
        }
        let Inner { files, names, .. } = self;
        names.clear();
        for (_, file) in files.entries() {
            for s in &file.symbols {
                let r = TagRef { path: file.path.clone(), symbol: s.clone() };
                let name = s.name.as_bytes();
                match names.get_mut(name) {
                    Some(refs) => refs.push(r),
                    None => names.insert(name, vec![r]),
                }
            }
        }
        self.names_dirty = false;
    }
}

impl TagRef {
    fn hit(&self) -> CodeTagsHit {
        CodeTagsHit { path: self.path.as_ref().to_owned(), symbol: (*self.symbol).clone() }
    }
}

/// g_ascii_strncasecmp(key, low, strlen(low)) == 0
fn has_prefix_nocase(key: &[u8], low: &[u8]) -> bool {
    key.len() >= low.len() && key[..low.len()].eq_ignore_ascii_case(low)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        assert_eq!(pattern_text(Some(b"/^int f(void) \\/\\/ x$/")), b"int f(void) // x");
        assert_eq!(pattern_text(None), b"");
        assert_eq!(pattern_text(Some(b"/")), b"/");
    }

    #[test]
    fn columns() {
        assert_eq!(name_column(b"int foo, foobar; foo", b"foo"), 4);
        assert_eq!(name_column(b"$foo foo", b"foo"), 5);
        assert_eq!(name_column(b"x", b"y"), 0);
    }

    #[test]
    fn signatures() {
        assert_eq!(
            tag_signature(b"f", Some(b"(int a)".to_vec()), Some(b"typename:int *".to_vec())).unwrap(),
            b"int * f(int a)"
        );
        assert_eq!(tag_signature(b"v", None, Some(b"struct:__anon3".to_vec())).unwrap(), b"struct v");
        assert_eq!(tag_signature(b"v", None, Some(b"struct:S".to_vec())).unwrap(), b"struct S v");
    }
}

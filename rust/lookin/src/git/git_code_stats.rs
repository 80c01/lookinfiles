//! What a repository holds: its files at HEAD counted by language
//! (git/git_code_stats.rs)

use crate::git::git_lib::git_lib_open;
use crate::glib::{self, cstr};
use gtk4::gio;
use gtk4::prelude::CancellableExt;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

/// Files larger than this are left out
const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Files looked at between two checks of the cancellable
const CANCEL_STEP: c_uint = 64;
/// Bytes looked at for a NUL (as git does)
const BINARY_PROBE: usize = 8000;

/// The files of a language
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitLangStats {
    /// None: the files of no known language
    pub name: Option<&'static CStr>,
    pub files: c_uint,
    pub lines: u64,
    pub nonblank: u64,
    pub bytes: u64,
}

/// The files of a tree counted by language
#[derive(Clone, Debug, Default)]
pub struct GitCodeStats {
    pub files: c_uint,
    pub lines: u64,
    pub nonblank: u64,
    pub bytes: u64,
    /// Files left out
    pub binary: c_uint,
    pub generated: c_uint,
    pub large: c_uint,
    /// Most lines first after git_code_stats_finish(), no language last
    pub languages: Vec<GitLangStats>,
    /// Index in languages by name ("" for no language)
    by_name: HashMap<&'static CStr, usize>,
    /// The SHA of the tree counted, None without commits
    pub tree: Option<CString>,
}

type Table = &'static [(&'static str, &'static CStr)];

/// Whole file names (compared in lower case)
const NAMES: Table = &[
    ("makefile", c"Makefile"), ("gnumakefile", c"Makefile"), ("dockerfile", c"Dockerfile"),
    ("containerfile", c"Dockerfile"), ("cmakelists.txt", c"CMake"), ("meson.build", c"Meson"),
    ("meson_options.txt", c"Meson"), ("meson.options", c"Meson"), ("rakefile", c"Ruby"),
    ("gemfile", c"Ruby"), ("vagrantfile", c"Ruby"), ("podfile", c"Ruby"),
    ("jenkinsfile", c"Groovy"), ("pkgbuild", c"Shell"), (".bashrc", c"Shell"),
    (".bash_profile", c"Shell"), (".zshrc", c"Shell"), (".profile", c"Shell"),
    ("configure.ac", c"M4"), ("build.bazel", c"Starlark"), ("workspace.bazel", c"Starlark"),
    ("kconfig", c"Kconfig"),
];

/// Extensions (without the dot, compared in lower case)
const EXTENSIONS: Table = &[
    ("c", c"C"), ("h", c"C"),
    ("cc", c"C++"), ("cpp", c"C++"), ("cxx", c"C++"), ("c++", c"C++"), ("hpp", c"C++"), ("hh", c"C++"),
    ("hxx", c"C++"), ("h++", c"C++"), ("ipp", c"C++"), ("tpp", c"C++"), ("inl", c"C++"), ("ino", c"C++"),
    ("m", c"Objective-C"), ("mm", c"Objective-C++"),
    ("cs", c"C#"), ("java", c"Java"), ("kt", c"Kotlin"), ("kts", c"Kotlin"), ("scala", c"Scala"),
    ("groovy", c"Groovy"), ("gradle", c"Groovy"), ("go", c"Go"), ("rs", c"Rust"), ("swift", c"Swift"),
    ("zig", c"Zig"), ("d", c"D"), ("nim", c"Nim"), ("vala", c"Vala"), ("vapi", c"Vala"),
    ("py", c"Python"), ("pyw", c"Python"), ("pyi", c"Python"), ("pyx", c"Cython"), ("pxd", c"Cython"),
    ("rb", c"Ruby"), ("rake", c"Ruby"), ("gemspec", c"Ruby"), ("pl", c"Perl"), ("pm", c"Perl"),
    ("php", c"PHP"), ("lua", c"Lua"), ("r", c"R"), ("jl", c"Julia"),
    ("js", c"JavaScript"), ("mjs", c"JavaScript"), ("cjs", c"JavaScript"), ("jsx", c"JavaScript"),
    ("ts", c"TypeScript"), ("mts", c"TypeScript"), ("cts", c"TypeScript"), ("tsx", c"TSX"),
    ("vue", c"Vue"), ("svelte", c"Svelte"), ("dart", c"Dart"),
    ("ex", c"Elixir"), ("exs", c"Elixir"), ("erl", c"Erlang"), ("hrl", c"Erlang"),
    ("hs", c"Haskell"), ("lhs", c"Haskell"), ("ml", c"OCaml"), ("mli", c"OCaml"),
    ("fs", c"F#"), ("fsi", c"F#"), ("fsx", c"F#"), ("elm", c"Elm"), ("cr", c"Crystal"), ("hx", c"Haxe"),
    ("clj", c"Clojure"), ("cljs", c"Clojure"), ("cljc", c"Clojure"), ("edn", c"Clojure"),
    ("el", c"Emacs Lisp"), ("lisp", c"Common Lisp"), ("cl", c"Common Lisp"), ("scm", c"Scheme"),
    ("ss", c"Scheme"), ("rkt", c"Racket"),
    ("sh", c"Shell"), ("bash", c"Shell"), ("zsh", c"Shell"), ("ksh", c"Shell"), ("dash", c"Shell"),
    ("fish", c"Fish"), ("ps1", c"PowerShell"), ("psm1", c"PowerShell"), ("psd1", c"PowerShell"),
    ("bat", c"Batchfile"), ("cmd", c"Batchfile"), ("vim", c"Vim Script"), ("tcl", c"Tcl"),
    ("awk", c"Awk"), ("sql", c"SQL"), ("asm", c"Assembly"), ("s", c"Assembly"), ("nasm", c"Assembly"),
    ("f", c"Fortran"), ("for", c"Fortran"), ("f90", c"Fortran"), ("f95", c"Fortran"), ("f03", c"Fortran"),
    ("f08", c"Fortran"), ("pas", c"Pascal"), ("ada", c"Ada"), ("adb", c"Ada"), ("ads", c"Ada"),
    ("cob", c"COBOL"), ("cbl", c"COBOL"), ("vhd", c"VHDL"), ("vhdl", c"VHDL"), ("v", c"Verilog"),
    ("sv", c"SystemVerilog"), ("svh", c"SystemVerilog"), ("cu", c"CUDA"), ("cuh", c"CUDA"),
    ("glsl", c"GLSL"), ("vert", c"GLSL"), ("frag", c"GLSL"), ("geom", c"GLSL"), ("comp", c"GLSL"),
    ("hlsl", c"HLSL"), ("wgsl", c"WGSL"), ("metal", c"Metal"),
    ("proto", c"Protocol Buffers"), ("thrift", c"Thrift"), ("graphql", c"GraphQL"), ("gql", c"GraphQL"),
    ("sol", c"Solidity"), ("tf", c"HCL"), ("hcl", c"HCL"), ("nix", c"Nix"), ("gd", c"GDScript"),
    ("qml", c"QML"), ("blp", c"Blueprint"), ("typ", c"Typst"), ("lean", c"Lean"), ("m4", c"M4"),
    ("cmake", c"CMake"), ("mk", c"Makefile"), ("mak", c"Makefile"), ("am", c"Makefile"),
    ("html", c"HTML"), ("htm", c"HTML"), ("xhtml", c"HTML"), ("css", c"CSS"), ("scss", c"SCSS"),
    ("sass", c"Sass"), ("less", c"Less"),
    ("xml", c"XML"), ("xsd", c"XML"), ("xsl", c"XSLT"), ("xslt", c"XSLT"), ("ui", c"XML"),
    ("glade", c"XML"), ("plist", c"XML"), ("svg", c"SVG"),
    ("json", c"JSON"), ("jsonc", c"JSON"), ("json5", c"JSON"), ("jsonl", c"JSON"),
    ("ipynb", c"Jupyter Notebook"), ("yaml", c"YAML"), ("yml", c"YAML"), ("toml", c"TOML"),
    ("ini", c"INI"), ("cfg", c"INI"), ("conf", c"INI"), ("desktop", c"INI"),
    ("md", c"Markdown"), ("markdown", c"Markdown"), ("mdx", c"MDX"), ("rst", c"reStructuredText"),
    ("org", c"Org"), ("adoc", c"AsciiDoc"), ("asciidoc", c"AsciiDoc"), ("tex", c"TeX"),
    ("sty", c"TeX"), ("cls", c"TeX"), ("ltx", c"TeX"), ("dtx", c"TeX"), ("bib", c"BibTeX"),
    ("txt", c"Text"), ("po", c"Gettext Catalog"), ("pot", c"Gettext Catalog"),
    ("csv", c"CSV"), ("tsv", c"CSV"), ("diff", c"Diff"), ("patch", c"Diff"),
];

/// Interpreters of a #! line (version digits dropped: python3 is python)
const INTERPRETERS: Table = &[
    ("sh", c"Shell"), ("bash", c"Shell"), ("zsh", c"Shell"), ("dash", c"Shell"),
    ("ksh", c"Shell"), ("ash", c"Shell"), ("fish", c"Fish"), ("python", c"Python"),
    ("perl", c"Perl"), ("ruby", c"Ruby"), ("node", c"JavaScript"), ("deno", c"TypeScript"),
    ("lua", c"Lua"), ("php", c"PHP"), ("tclsh", c"Tcl"), ("wish", c"Tcl"),
    ("awk", c"Awk"), ("gawk", c"Awk"), ("Rscript", c"R"), ("julia", c"Julia"),
    ("pwsh", c"PowerShell"), ("make", c"Makefile"),
];

/// Folders of vendored or generated files, anywhere in the path
const VENDORED_DIRS: &[&str] = &["node_modules", "vendor", "third_party", "third-party", "thirdparty", "bower_components", "dist", "Pods", "Carthage", "__pycache__"];

/// Generated files (whole names)
const GENERATED_NAMES: &[&str] = &[
    "package-lock.json", "npm-shrinkwrap.json", "yarn.lock", "pnpm-lock.yaml", "bun.lockb",
    "Cargo.lock", "poetry.lock", "Pipfile.lock", "uv.lock", "Gemfile.lock", "composer.lock",
    "go.sum", "flake.lock", "Package.resolved", "pubspec.lock", "mix.lock", "packages.lock.json",
];

/// Generated files (ends of names)
const GENERATED_SUFFIXES: &[&str] = &[".min.js", ".min.css", ".min.mjs", ".js.map", ".css.map", ".pb.go", ".pb.cc", ".pb.h", "_pb2.py", ".designer.cs", ".g.dart", ".freezed.dart"];

fn lookup(table: Table, key: &[u8]) -> Option<&'static CStr> {
    table.iter().find(|(k, _)| k.as_bytes() == key).map(|(_, l)| *l)
}

/// g_path_get_basename() of a word that is not empty
fn path_basename(w: &[u8]) -> &[u8] {
    let end = w.iter().rposition(|&c| c != b'/').map_or(0, |i| i + 1);
    if end == 0 {
        return b"/";
    }
    let start = w[..end].iter().rposition(|&c| c == b'/').map_or(0, |i| i + 1);
    &w[start..end]
}

/// The language of a #! line
fn shebang_language(head: &[u8]) -> Option<&'static CStr> {
    if head.len() < 3 || head[0] != b'#' || head[1] != b'!' {
        return None;
    }
    let probe = &head[..head.len().min(256)];
    let end = probe.iter().position(|&c| c == b'\n').unwrap_or(probe.len());
    let line = glib::strip(glib::until_nul(&head[2..end]));
    let mut env = false;
    for (i, word) in line.split(|&c| c == b' ' || c == b'\t').enumerate() {
        if word.is_empty() {
            continue;
        }
        let base = path_basename(word);
        if i == 0 && base == b"env" {
            env = true;
        } else if env && base[0] == b'-' {
            // an option of env (-S)
        } else if env && base.contains(&b'=') {
            // a variable set by env
        } else {
            let n = base.iter().rposition(|&c| !c.is_ascii_digit() && c != b'.').map_or(0, |i| i + 1);
            return lookup(INTERPRETERS, &base[..n]);
        }
    }
    None
}

fn language(path: &[u8], head: &[u8]) -> Option<&'static CStr> {
    let name = path.rsplit(|&c| c == b'/').next().unwrap_or_default();
    let lower = name.to_ascii_lowercase();
    let mut language = lookup(NAMES, &lower);
    let dot = lower.iter().rposition(|&c| c == b'.');
    // Not the dot of a dot-file
    let extension = dot.is_some_and(|d| d != 0);
    if language.is_none() && extension {
        let ext = &lower[dot.unwrap_or_default() + 1..];
        if !ext.is_empty() {
            language = lookup(EXTENSIONS, ext);
        }
    }
    if language.is_none() && !extension {
        language = shebang_language(head);
    }
    language
}

/// The language of the file at path starting with head, None if unknown
pub fn git_code_language(path: &[u8], head: &[u8]) -> Option<&'static CStr> {
    language(glib::until_nul(path), head)
}

fn path_generated(path: &[u8]) -> bool {
    let parts: Vec<&[u8]> = path.split(|&c| c == b'/').collect();
    let (name, dirs) = parts.split_last().map_or((&b""[..], &[][..]), |(n, d)| (*n, d));
    dirs.iter().any(|d| VENDORED_DIRS.iter().any(|v| v.as_bytes() == *d))
        || GENERATED_NAMES.iter().any(|g| g.as_bytes() == name)
        || GENERATED_SUFFIXES.iter().any(|s| name.ends_with(s.as_bytes()))
}

/// Whether path is of a generated or vendored file (by its name)
pub fn git_code_path_generated(path: &[u8]) -> bool {
    path_generated(glib::until_nul(path))
}

fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(BINARY_PROBE)].contains(&0)
}

/// Whether data is binary (a NUL in its first bytes, as git sees it)
pub fn git_code_is_binary(data: &[u8]) -> bool {
    is_binary(data)
}

fn count_lines(data: &[u8]) -> (u64, u64) {
    let (mut all, mut full) = (0u64, 0u64);
    let (mut filled, mut open) = (false, false);
    for &c in data {
        if c == b'\n' {
            all += 1;
            full += filled as u64;
            filled = false;
            open = false;
            continue;
        }
        open = true;
        if !matches!(c, b' ' | b'\t' | b'\r' | 0x0c | 0x0b) {
            filled = true;
        }
    }
    if open {
        all += 1;
        full += filled as u64;
    }
    (all, full)
}

/// The lines of data and those of them not blank
pub fn git_code_count_lines(data: &[u8]) -> (u64, u64) {
    count_lines(data)
}

/// New empty statistics
pub fn git_code_stats_new() -> GitCodeStats {
    GitCodeStats::default()
}

fn add(s: &mut GitCodeStats, path: &[u8], data: &[u8]) {
    if path_generated(path) {
        s.generated += 1;
        return;
    }
    if data.len() > MAX_BYTES {
        s.large += 1;
        return;
    }
    if is_binary(data) {
        s.binary += 1;
        return;
    }
    let lang = language(path, data);
    // Keys: the static names of the tables ("" for no language)
    let key = lang.unwrap_or(c"");
    let i = match s.by_name.get(key) {
        Some(&i) => i,
        None => {
            s.languages.push(GitLangStats { name: lang, ..GitLangStats::default() });
            s.by_name.insert(key, s.languages.len() - 1);
            s.languages.len() - 1
        }
    };
    let l = &mut s.languages[i];
    let (lines, nonblank) = count_lines(data);
    l.files += 1;
    l.lines += lines;
    l.nonblank += nonblank;
    l.bytes += data.len() as u64;
    s.files += 1;
    s.lines += lines;
    s.nonblank += nonblank;
    s.bytes += data.len() as u64;
}

/// Count the file at path holding data
pub fn git_code_stats_add(s: &mut GitCodeStats, path: &[u8], data: &[u8]) {
    add(s, glib::until_nul(path), data);
}

fn by_lines(a: &GitLangStats, b: &GitLangStats) -> Ordering {
    let (an, bn) = (a.name.map(CStr::to_bytes), b.name.map(CStr::to_bytes));
    match (an, bn) {
        (None, Some(_)) => return Ordering::Greater,
        (Some(_), None) => return Ordering::Less,
        _ => {}
    }
    b.lines.cmp(&a.lines).then(b.bytes.cmp(&a.bytes)).then(an.cmp(&bn))
}

/// The languages sorted: most lines first, no language last
pub fn git_code_stats_finish(s: &mut GitCodeStats) {
    s.languages.sort_by(by_lines);
    s.by_name = s.languages.iter().enumerate().map(|(i, l)| (l.name.unwrap_or(c""), i)).collect();
}

// libgit2 (git2.h)
type Repo = c_void;
type Entry = c_void;
const FILEMODE_BLOB: c_int = 0o100644;
const FILEMODE_BLOB_EXECUTABLE: c_int = 0o100755;
const TREEWALK_PRE: c_int = 0;
const ATTR_CHECK_FILE_THEN_INDEX: u32 = 0;
const ATTR_CHECK_INCLUDE_HEAD: u32 = 1 << 3;
const ATTR_VALUE_TRUE: c_int = 1;

type TreeWalkCb = unsafe extern "C" fn(root: *const c_char, entry: *const Entry, payload: *mut c_void) -> c_int;

extern "C" {
    fn git_repository_path(repo: *mut Repo) -> *const c_char;
    fn git_repository_odb(out: *mut *mut c_void, repo: *mut Repo) -> c_int;
    fn git_odb_free(odb: *mut c_void);
    fn git_odb_read_header(size: *mut usize, kind: *mut c_int, odb: *mut c_void, id: *const c_void) -> c_int;
    fn git_revparse_single(out: *mut *mut c_void, repo: *mut Repo, spec: *const c_char) -> c_int;
    fn git_object_free(object: *mut c_void);
    fn git_tree_id(tree: *const c_void) -> *const c_void;
    fn git_oid_tostr_s(id: *const c_void) -> *mut c_char;
    fn git_tree_walk(tree: *const c_void, mode: c_int, callback: TreeWalkCb, payload: *mut c_void) -> c_int;
    fn git_tree_entry_filemode(entry: *const Entry) -> c_int;
    fn git_tree_entry_name(entry: *const Entry) -> *const c_char;
    fn git_tree_entry_id(entry: *const Entry) -> *const c_void;
    fn git_blob_lookup(out: *mut *mut c_void, repo: *mut Repo, id: *const c_void) -> c_int;
    fn git_blob_rawcontent(blob: *const c_void) -> *const c_void;
    fn git_blob_rawsize(blob: *const c_void) -> u64;
    fn git_blob_free(blob: *mut c_void);
    fn git_attr_get(out: *mut *const c_char, repo: *mut Repo, flags: u32, path: *const c_char, name: *const c_char) -> c_int;
    fn git_attr_value(attr: *const c_char) -> c_int;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

struct Walk<'a> {
    repo: *mut Repo,
    odb: *mut c_void,
    stats: &'a mut GitCodeStats,
    cancellable: Option<&'a gio::Cancellable>,
    seen: c_uint,
    cancelled: bool,
    /// Some attributes name linguist-: asked for each file
    linguist: bool,
}

/// g_strstr_len(data, len, "linguist-"): the search stops at a NUL
fn mentions_linguist(data: &[u8]) -> bool {
    glib::until_nul(data).windows(9).any(|w| w == b"linguist-")
}

/// The content of a blob, with fun called on it
unsafe fn with_blob<R>(repo: *mut Repo, id: *const c_void, fun: impl FnOnce(&[u8]) -> R) -> Option<R> {
    let mut blob = null_mut();
    if git_blob_lookup(&mut blob, repo, id) != 0 {
        return None;
    }
    let (data, len) = (git_blob_rawcontent(blob).cast::<u8>(), git_blob_rawsize(blob) as usize);
    let r = fun(if data.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(data, len) });
    git_blob_free(blob);
    Some(r)
}

/// A .gitattributes of the tree mentions linguist-
unsafe extern "C" fn find_linguist(_dir: *const c_char, entry: *const Entry, payload: *mut c_void) -> c_int {
    let w = &mut *(payload as *mut Walk);
    if git_tree_entry_filemode(entry) != FILEMODE_BLOB || cstr(git_tree_entry_name(entry)) != Some(b".gitattributes") {
        return 0;
    }
    if let Some(found) = with_blob(w.repo, git_tree_entry_id(entry), mentions_linguist) {
        w.linguist = found;
    }
    if w.linguist {
        -1
    } else {
        0
    }
}

/// The attributes of the repository (its .gitattributes files at HEAD, or
/// .git/info/attributes) mention linguist-
unsafe fn uses_linguist(w: &mut Walk, tree: *const c_void) {
    let info = g_build_filename(git_repository_path(w.repo), c"info".as_ptr(), c"attributes".as_ptr(), std::ptr::null::<c_char>());
    let info = glib::take(info).unwrap_or_default();
    if let Ok(data) = std::fs::read(glib::path_from_bytes(&info)) {
        w.linguist = mentions_linguist(&data);
    }
    if !w.linguist {
        git_tree_walk(tree, TREEWALK_PRE, find_linguist, (w as *mut Walk).cast());
    }
}

/// The linguist-generated or linguist-vendored attribute of path is set
unsafe fn attr_generated(repo: *mut Repo, path: &CStr) -> bool {
    let flags = ATTR_CHECK_FILE_THEN_INDEX | ATTR_CHECK_INCLUDE_HEAD;
    [c"linguist-generated", c"linguist-vendored"].iter().any(|attr| {
        let mut value = std::ptr::null();
        git_attr_get(&mut value, repo, flags, path.as_ptr(), attr.as_ptr()) == 0 && git_attr_value(value) == ATTR_VALUE_TRUE
    })
}

unsafe extern "C" fn walk_entry(dir: *const c_char, entry: *const Entry, payload: *mut c_void) -> c_int {
    let w = &mut *(payload as *mut Walk);
    let mode = git_tree_entry_filemode(entry);
    if mode != FILEMODE_BLOB && mode != FILEMODE_BLOB_EXECUTABLE {
        // Folders, links, submodules
        return 0;
    }
    w.seen += 1;
    if w.seen % CANCEL_STEP == 0 && w.cancellable.is_some_and(|c| c.is_cancelled()) {
        w.cancelled = true;
        return -1;
    }
    let path = [cstr(dir).unwrap_or_default(), cstr(git_tree_entry_name(entry)).unwrap_or_default()].concat();
    let cpath = glib::cstring(&path);
    let oid = git_tree_entry_id(entry);
    let stats = &mut *w.stats;
    let (mut size, mut kind) = (0usize, 0);
    if path_generated(&path) || (w.linguist && attr_generated(w.repo, &cpath)) {
        stats.generated += 1;
    } else if git_odb_read_header(&mut size, &mut kind, w.odb, oid) == 0 && size > MAX_BYTES {
        stats.large += 1;
    } else {
        with_blob(w.repo, oid, |data| add(stats, &path, data));
    }
    0
}

/// What git_code_stats_read() found
pub enum GitCodeRead<T = GitCodeStats> {
    /// The files counted
    Counted(T),
    /// HEAD's tree is still unless_tree
    Unchanged,
    /// No work tree, or cancelled
    Failed,
}

/// The files of HEAD's tree in the work tree at root counted, unless that
/// tree is unless_tree
pub fn git_code_stats_read(root: &[u8], unless_tree: Option<&[u8]>, cancellable: Option<&gio::Cancellable>) -> GitCodeRead {
    let Some(repo) = git_lib_open(root) else { return GitCodeRead::Failed };
    let mut s = git_code_stats_new();
    // SAFETY: the repository opened, kept until the end
    let read = unsafe { read_tree(repo.as_raw(), unless_tree, &mut s, cancellable) };
    drop(repo);
    match read {
        GitCodeRead::Counted(()) if cancellable.is_some_and(|c| c.is_cancelled()) => GitCodeRead::Failed,
        GitCodeRead::Counted(()) => {
            git_code_stats_finish(&mut s);
            GitCodeRead::Counted(s)
        }
        GitCodeRead::Unchanged => GitCodeRead::Unchanged,
        GitCodeRead::Failed => GitCodeRead::Failed,
    }
}

/// Count the files of HEAD's tree of repo in s
unsafe fn read_tree(repo: *mut Repo, unless_tree: Option<&[u8]>, s: &mut GitCodeStats,
                    cancellable: Option<&gio::Cancellable>)
                    -> GitCodeRead<()> {
    let mut tree = null_mut();
    // Fails without commits
    if git_revparse_single(&mut tree, repo, c"HEAD^{tree}".as_ptr()) != 0 {
        return GitCodeRead::Counted(());
    }
    let id = cstr(git_oid_tostr_s(git_tree_id(tree))).unwrap_or_default();
    let read = if unless_tree.map(glib::until_nul) == Some(id) {
        GitCodeRead::Unchanged
    } else {
        s.tree = Some(glib::cstring(id));
        let mut w = Walk { repo, odb: null_mut(), stats: s, cancellable, seen: 0, cancelled: false, linguist: false };
        uses_linguist(&mut w, tree);
        if git_repository_odb(&mut w.odb, repo) == 0 {
            git_tree_walk(tree, TREEWALK_PRE, walk_entry, (&mut w as *mut Walk).cast());
            git_odb_free(w.odb);
        }
        if w.cancelled {
            GitCodeRead::Failed
        } else {
            GitCodeRead::Counted(())
        }
    };
    git_object_free(tree);
    read
}

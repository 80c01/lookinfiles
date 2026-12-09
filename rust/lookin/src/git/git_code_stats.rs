//! What a repository holds: its files at HEAD counted by language
//! (src/git/git_code_stats.h)

use crate::glib::{self, cstr, strdup, Gboolean, GHashTable, GPtrArray};
use std::cmp::Ordering;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

/// Files larger than this are left out
const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Files looked at between two checks of the cancellable
const CANCEL_STEP: c_uint = 64;
/// Bytes looked at for a NUL (as git does)
const BINARY_PROBE: usize = 8000;

/// GitLangStats
#[repr(C)]
pub struct GitLangStats {
    pub name: *mut c_char,
    pub files: c_uint,
    pub lines: u64,
    pub nonblank: u64,
    pub bytes: u64,
}

/// GitCodeStats
#[repr(C)]
pub struct GitCodeStats {
    pub files: c_uint,
    pub lines: u64,
    pub nonblank: u64,
    pub bytes: u64,
    pub binary: c_uint,
    pub generated: c_uint,
    pub large: c_uint,
    pub languages: *mut GPtrArray,
    pub by_name: *mut GHashTable,
    pub tree: *mut c_char,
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

unsafe fn bytes<'a>(data: *const c_char, len: usize) -> &'a [u8] {
    if data.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(data.cast(), len)
    }
}

/// # Safety
/// `path` is a C string; `head` NULL or len bytes.
#[no_mangle]
pub unsafe extern "C" fn git_code_language(path: *const c_char, head: *const c_char, len: usize) -> *const c_char {
    language(cstr(path).unwrap_or_default(), bytes(head, len)).map_or(std::ptr::null(), CStr::as_ptr)
}

fn path_generated(path: &[u8]) -> bool {
    let parts: Vec<&[u8]> = path.split(|&c| c == b'/').collect();
    let (name, dirs) = parts.split_last().map_or((&b""[..], &[][..]), |(n, d)| (*n, d));
    dirs.iter().any(|d| VENDORED_DIRS.iter().any(|v| v.as_bytes() == *d))
        || GENERATED_NAMES.iter().any(|g| g.as_bytes() == name)
        || GENERATED_SUFFIXES.iter().any(|s| name.ends_with(s.as_bytes()))
}

/// # Safety
/// `path` is a C string.
#[no_mangle]
pub unsafe extern "C" fn git_code_path_generated(path: *const c_char) -> Gboolean {
    path_generated(cstr(path).unwrap_or_default()) as Gboolean
}

fn is_binary(data: &[u8]) -> bool {
    data[..data.len().min(BINARY_PROBE)].contains(&0)
}

/// # Safety
/// `data` is NULL or len bytes.
#[no_mangle]
pub unsafe extern "C" fn git_code_is_binary(data: *const c_char, len: usize) -> Gboolean {
    is_binary(bytes(data, len)) as Gboolean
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

/// # Safety
/// `data` is NULL or len bytes; `lines` and `nonblank` are locations.
#[no_mangle]
pub unsafe extern "C" fn git_code_count_lines(data: *const c_char, len: usize, lines: *mut u64, nonblank: *mut u64) {
    (*lines, *nonblank) = count_lines(bytes(data, len));
}

unsafe extern "C" fn lang_free(data: *mut c_void) {
    let l = data as *mut GitLangStats;
    glib::g_free((*l).name.cast());
    glib::g_free(data);
}

#[no_mangle]
pub extern "C" fn git_code_stats_new() -> *mut GitCodeStats {
    // SAFETY: a zeroed GitCodeStats of g_malloc0, its lists set
    unsafe {
        let s = glib::g_malloc0(std::mem::size_of::<GitCodeStats>()) as *mut GitCodeStats;
        (*s).languages = glib::g_ptr_array_new_with_free_func(Some(lang_free));
        (*s).by_name = glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, None, None);
        s
    }
}

/// # Safety
/// `s` is NULL or a GitCodeStats of git_code_stats_new().
#[no_mangle]
pub unsafe extern "C" fn git_code_stats_free(s: *mut GitCodeStats) {
    let Some(st) = s.as_ref() else { return };
    glib::g_hash_table_destroy(st.by_name);
    glib::g_ptr_array_unref(st.languages);
    glib::g_free(st.tree.cast());
    glib::g_free(s.cast());
}

unsafe fn add(s: &mut GitCodeStats, path: &[u8], data: &[u8]) {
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
    let key = lang.unwrap_or(c"").as_ptr();
    let mut l = glib::g_hash_table_lookup(s.by_name, key.cast()) as *mut GitLangStats;
    if l.is_null() {
        l = glib::g_malloc0(std::mem::size_of::<GitLangStats>()) as *mut GitLangStats;
        (*l).name = lang.map_or(null_mut(), |n| strdup(n.to_bytes()));
        glib::g_ptr_array_add(s.languages, l.cast());
        glib::g_hash_table_insert(s.by_name, key as *mut c_void, l.cast());
    }
    let l = &mut *l;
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

/// # Safety
/// `s` is a GitCodeStats; `path` a C string; `data` NULL or len bytes.
#[no_mangle]
pub unsafe extern "C" fn git_code_stats_add(s: *mut GitCodeStats, path: *const c_char, data: *const c_char, len: usize) {
    add(&mut *s, cstr(path).unwrap_or_default(), bytes(data, len));
}

fn by_lines(a: &GitLangStats, b: &GitLangStats) -> Ordering {
    // SAFETY: names are NULL or C strings
    let (an, bn) = unsafe { (cstr(a.name), cstr(b.name)) };
    match (an, bn) {
        (None, Some(_)) => return Ordering::Greater,
        (Some(_), None) => return Ordering::Less,
        _ => {}
    }
    b.lines.cmp(&a.lines).then(b.bytes.cmp(&a.bytes)).then(an.cmp(&bn))
}

/// # Safety
/// `s` is a GitCodeStats.
#[no_mangle]
pub unsafe extern "C" fn git_code_stats_finish(s: *mut GitCodeStats) {
    let a = &mut *(*s).languages;
    if a.len < 2 {
        return;
    }
    let items = std::slice::from_raw_parts_mut(a.pdata as *mut *mut GitLangStats, a.len as usize);
    items.sort_by(|x, y| by_lines(&**x, &**y));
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
    fn git_lib_open(root: *const c_char) -> *mut Repo;
    fn git_repository_free(repo: *mut Repo);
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
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

struct Walk {
    repo: *mut Repo,
    odb: *mut c_void,
    stats: *mut GitCodeStats,
    cancellable: *mut c_void,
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
    let r = fun(bytes(git_blob_rawcontent(blob).cast(), git_blob_rawsize(blob) as usize));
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
    if w.seen % CANCEL_STEP == 0 && g_cancellable_is_cancelled(w.cancellable) != 0 {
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

/// # Safety
/// `root` is a C string; `unless_tree` NULL or a C string; `unchanged`
/// NULL or a location; `cancellable` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn git_code_stats_read(root: *const c_char, unless_tree: *const c_char, unchanged: *mut Gboolean, cancellable: *mut c_void) -> *mut GitCodeStats {
    if !unchanged.is_null() {
        *unchanged = 0;
    }
    let repo = git_lib_open(root);
    if repo.is_null() {
        return null_mut();
    }
    let mut s = git_code_stats_new();
    let mut tree = null_mut();
    // Fails without commits
    if git_revparse_single(&mut tree, repo, c"HEAD^{tree}".as_ptr()) == 0 {
        let id = cstr(git_oid_tostr_s(git_tree_id(tree))).unwrap_or_default();
        if !unless_tree.is_null() && cstr(unless_tree) == Some(id) {
            if !unchanged.is_null() {
                *unchanged = 1;
            }
            git_code_stats_free(s);
            s = null_mut();
        } else {
            (*s).tree = strdup(id);
            let mut w = Walk { repo, odb: null_mut(), stats: s, cancellable, seen: 0, cancelled: false, linguist: false };
            uses_linguist(&mut w, tree);
            if git_repository_odb(&mut w.odb, repo) == 0 {
                git_tree_walk(tree, TREEWALK_PRE, walk_entry, (&mut w as *mut Walk).cast());
                git_odb_free(w.odb);
            }
            if w.cancelled {
                git_code_stats_free(s);
                s = null_mut();
            }
        }
        git_object_free(tree);
    }
    git_repository_free(repo);
    if !s.is_null() && g_cancellable_is_cancelled(cancellable) != 0 {
        git_code_stats_free(s);
        s = null_mut();
    }
    if !s.is_null() {
        git_code_stats_finish(s);
    }
    s
}

//! What a repository holds: its files at HEAD counted by language
//! (git/git_code_stats.rs)

#![forbid(unsafe_code)]

use crate::git::git_lib::git_lib_repo;
use crate::glib;
use gtk4::gio;
use gtk4::prelude::CancellableExt;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::{c_uint, CStr, CString};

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
    ("makefile", c"Makefile"),
    ("gnumakefile", c"Makefile"),
    ("dockerfile", c"Dockerfile"),
    ("containerfile", c"Dockerfile"),
    ("cmakelists.txt", c"CMake"),
    ("meson.build", c"Meson"),
    ("meson_options.txt", c"Meson"),
    ("meson.options", c"Meson"),
    ("rakefile", c"Ruby"),
    ("gemfile", c"Ruby"),
    ("vagrantfile", c"Ruby"),
    ("podfile", c"Ruby"),
    ("jenkinsfile", c"Groovy"),
    ("pkgbuild", c"Shell"),
    (".bashrc", c"Shell"),
    (".bash_profile", c"Shell"),
    (".zshrc", c"Shell"),
    (".profile", c"Shell"),
    ("configure.ac", c"M4"),
    ("build.bazel", c"Starlark"),
    ("workspace.bazel", c"Starlark"),
    ("kconfig", c"Kconfig"),
];

/// Extensions (without the dot, compared in lower case)
const EXTENSIONS: Table = &[
    ("c", c"C"),
    ("h", c"C"),
    ("cc", c"C++"),
    ("cpp", c"C++"),
    ("cxx", c"C++"),
    ("c++", c"C++"),
    ("hpp", c"C++"),
    ("hh", c"C++"),
    ("hxx", c"C++"),
    ("h++", c"C++"),
    ("ipp", c"C++"),
    ("tpp", c"C++"),
    ("inl", c"C++"),
    ("ino", c"C++"),
    ("m", c"Objective-C"),
    ("mm", c"Objective-C++"),
    ("cs", c"C#"),
    ("java", c"Java"),
    ("kt", c"Kotlin"),
    ("kts", c"Kotlin"),
    ("scala", c"Scala"),
    ("groovy", c"Groovy"),
    ("gradle", c"Groovy"),
    ("go", c"Go"),
    ("rs", c"Rust"),
    ("swift", c"Swift"),
    ("zig", c"Zig"),
    ("d", c"D"),
    ("nim", c"Nim"),
    ("vala", c"Vala"),
    ("vapi", c"Vala"),
    ("py", c"Python"),
    ("pyw", c"Python"),
    ("pyi", c"Python"),
    ("pyx", c"Cython"),
    ("pxd", c"Cython"),
    ("rb", c"Ruby"),
    ("rake", c"Ruby"),
    ("gemspec", c"Ruby"),
    ("pl", c"Perl"),
    ("pm", c"Perl"),
    ("php", c"PHP"),
    ("lua", c"Lua"),
    ("r", c"R"),
    ("jl", c"Julia"),
    ("js", c"JavaScript"),
    ("mjs", c"JavaScript"),
    ("cjs", c"JavaScript"),
    ("jsx", c"JavaScript"),
    ("ts", c"TypeScript"),
    ("mts", c"TypeScript"),
    ("cts", c"TypeScript"),
    ("tsx", c"TSX"),
    ("vue", c"Vue"),
    ("svelte", c"Svelte"),
    ("dart", c"Dart"),
    ("ex", c"Elixir"),
    ("exs", c"Elixir"),
    ("erl", c"Erlang"),
    ("hrl", c"Erlang"),
    ("hs", c"Haskell"),
    ("lhs", c"Haskell"),
    ("ml", c"OCaml"),
    ("mli", c"OCaml"),
    ("fs", c"F#"),
    ("fsi", c"F#"),
    ("fsx", c"F#"),
    ("elm", c"Elm"),
    ("cr", c"Crystal"),
    ("hx", c"Haxe"),
    ("clj", c"Clojure"),
    ("cljs", c"Clojure"),
    ("cljc", c"Clojure"),
    ("edn", c"Clojure"),
    ("el", c"Emacs Lisp"),
    ("lisp", c"Common Lisp"),
    ("cl", c"Common Lisp"),
    ("scm", c"Scheme"),
    ("ss", c"Scheme"),
    ("rkt", c"Racket"),
    ("sh", c"Shell"),
    ("bash", c"Shell"),
    ("zsh", c"Shell"),
    ("ksh", c"Shell"),
    ("dash", c"Shell"),
    ("fish", c"Fish"),
    ("ps1", c"PowerShell"),
    ("psm1", c"PowerShell"),
    ("psd1", c"PowerShell"),
    ("bat", c"Batchfile"),
    ("cmd", c"Batchfile"),
    ("vim", c"Vim Script"),
    ("tcl", c"Tcl"),
    ("awk", c"Awk"),
    ("sql", c"SQL"),
    ("asm", c"Assembly"),
    ("s", c"Assembly"),
    ("nasm", c"Assembly"),
    ("f", c"Fortran"),
    ("for", c"Fortran"),
    ("f90", c"Fortran"),
    ("f95", c"Fortran"),
    ("f03", c"Fortran"),
    ("f08", c"Fortran"),
    ("pas", c"Pascal"),
    ("ada", c"Ada"),
    ("adb", c"Ada"),
    ("ads", c"Ada"),
    ("cob", c"COBOL"),
    ("cbl", c"COBOL"),
    ("vhd", c"VHDL"),
    ("vhdl", c"VHDL"),
    ("v", c"Verilog"),
    ("sv", c"SystemVerilog"),
    ("svh", c"SystemVerilog"),
    ("cu", c"CUDA"),
    ("cuh", c"CUDA"),
    ("glsl", c"GLSL"),
    ("vert", c"GLSL"),
    ("frag", c"GLSL"),
    ("geom", c"GLSL"),
    ("comp", c"GLSL"),
    ("hlsl", c"HLSL"),
    ("wgsl", c"WGSL"),
    ("metal", c"Metal"),
    ("proto", c"Protocol Buffers"),
    ("thrift", c"Thrift"),
    ("graphql", c"GraphQL"),
    ("gql", c"GraphQL"),
    ("sol", c"Solidity"),
    ("tf", c"HCL"),
    ("hcl", c"HCL"),
    ("nix", c"Nix"),
    ("gd", c"GDScript"),
    ("qml", c"QML"),
    ("blp", c"Blueprint"),
    ("typ", c"Typst"),
    ("lean", c"Lean"),
    ("m4", c"M4"),
    ("cmake", c"CMake"),
    ("mk", c"Makefile"),
    ("mak", c"Makefile"),
    ("am", c"Makefile"),
    ("html", c"HTML"),
    ("htm", c"HTML"),
    ("xhtml", c"HTML"),
    ("css", c"CSS"),
    ("scss", c"SCSS"),
    ("sass", c"Sass"),
    ("less", c"Less"),
    ("xml", c"XML"),
    ("xsd", c"XML"),
    ("xsl", c"XSLT"),
    ("xslt", c"XSLT"),
    ("ui", c"XML"),
    ("glade", c"XML"),
    ("plist", c"XML"),
    ("svg", c"SVG"),
    ("json", c"JSON"),
    ("jsonc", c"JSON"),
    ("json5", c"JSON"),
    ("jsonl", c"JSON"),
    ("ipynb", c"Jupyter Notebook"),
    ("yaml", c"YAML"),
    ("yml", c"YAML"),
    ("toml", c"TOML"),
    ("ini", c"INI"),
    ("cfg", c"INI"),
    ("conf", c"INI"),
    ("desktop", c"INI"),
    ("md", c"Markdown"),
    ("markdown", c"Markdown"),
    ("mdx", c"MDX"),
    ("rst", c"reStructuredText"),
    ("org", c"Org"),
    ("adoc", c"AsciiDoc"),
    ("asciidoc", c"AsciiDoc"),
    ("tex", c"TeX"),
    ("sty", c"TeX"),
    ("cls", c"TeX"),
    ("ltx", c"TeX"),
    ("dtx", c"TeX"),
    ("bib", c"BibTeX"),
    ("txt", c"Text"),
    ("po", c"Gettext Catalog"),
    ("pot", c"Gettext Catalog"),
    ("csv", c"CSV"),
    ("tsv", c"CSV"),
    ("diff", c"Diff"),
    ("patch", c"Diff"),
];

/// Interpreters of a #! line (version digits dropped: python3 is python)
const INTERPRETERS: Table = &[
    ("sh", c"Shell"),
    ("bash", c"Shell"),
    ("zsh", c"Shell"),
    ("dash", c"Shell"),
    ("ksh", c"Shell"),
    ("ash", c"Shell"),
    ("fish", c"Fish"),
    ("python", c"Python"),
    ("perl", c"Perl"),
    ("ruby", c"Ruby"),
    ("node", c"JavaScript"),
    ("deno", c"TypeScript"),
    ("lua", c"Lua"),
    ("php", c"PHP"),
    ("tclsh", c"Tcl"),
    ("wish", c"Tcl"),
    ("awk", c"Awk"),
    ("gawk", c"Awk"),
    ("Rscript", c"R"),
    ("julia", c"Julia"),
    ("pwsh", c"PowerShell"),
    ("make", c"Makefile"),
];

/// Folders of vendored or generated files, anywhere in the path
const VENDORED_DIRS: &[&str] = &[
    "node_modules",
    "vendor",
    "third_party",
    "third-party",
    "thirdparty",
    "bower_components",
    "dist",
    "Pods",
    "Carthage",
    "__pycache__",
];

/// Generated files (whole names)
const GENERATED_NAMES: &[&str] = &[
    "package-lock.json",
    "npm-shrinkwrap.json",
    "yarn.lock",
    "pnpm-lock.yaml",
    "bun.lockb",
    "Cargo.lock",
    "poetry.lock",
    "Pipfile.lock",
    "uv.lock",
    "Gemfile.lock",
    "composer.lock",
    "go.sum",
    "flake.lock",
    "Package.resolved",
    "pubspec.lock",
    "mix.lock",
    "packages.lock.json",
];

/// Generated files (ends of names)
const GENERATED_SUFFIXES: &[&str] = &[
    ".min.js",
    ".min.css",
    ".min.mjs",
    ".js.map",
    ".css.map",
    ".pb.go",
    ".pb.cc",
    ".pb.h",
    "_pb2.py",
    ".designer.cs",
    ".g.dart",
    ".freezed.dart",
];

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

// libgit2 file modes (git2.h)
const FILEMODE_BLOB: i32 = 0o100644;
const FILEMODE_BLOB_EXECUTABLE: i32 = 0o100755;
const FILEMODE_TREE: i32 = 0o040000;
/// GIT_ATTR_CHECK_INCLUDE_HEAD, not named by git2
const ATTR_CHECK_INCLUDE_HEAD: u32 = 1 << 3;

/// What a callback of tree_walk() says
enum Step {
    Go,
    Stop,
}

/// git_tree_walk() in pre-order, the paths as bytes: fun gets the folder
/// of each entry ("" or ending in '/') and the entry; Stop ends the walk
fn tree_walk(
    repo: &git2::Repository,
    tree: &git2::Tree,
    dir: &mut Vec<u8>,
    fun: &mut dyn FnMut(&[u8], &git2::TreeEntry) -> Step,
) -> Result<(), ()> {
    for entry in tree.iter() {
        if let Step::Stop = fun(dir, &entry) {
            return Err(());
        }
        if entry.filemode() & 0o170000 == FILEMODE_TREE {
            let sub = repo.find_tree(entry.id()).map_err(|_| ())?;
            let len = dir.len();
            dir.extend_from_slice(entry.name_bytes());
            dir.push(b'/');
            let r = tree_walk(repo, &sub, dir, fun);
            dir.truncate(len);
            r?;
        }
    }
    Ok(())
}

struct Walk<'a> {
    repo: &'a git2::Repository,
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
fn with_blob<R>(repo: &git2::Repository, id: git2::Oid, fun: impl FnOnce(&[u8]) -> R) -> Option<R> {
    let blob = repo.find_blob(id).ok()?;
    Some(fun(blob.content()))
}

/// The attributes of the repository (its .gitattributes files at HEAD, or
/// .git/info/attributes) mention linguist-
fn uses_linguist(w: &mut Walk, tree: &git2::Tree) {
    let info = w.repo.path().join("info").join("attributes");
    if let Ok(data) = std::fs::read(info) {
        w.linguist = mentions_linguist(&data);
    }
    if w.linguist {
        return;
    }
    let repo = w.repo;
    let mut linguist = false;
    let _ = tree_walk(repo, tree, &mut Vec::new(), &mut |_dir, entry| {
        if entry.filemode() != FILEMODE_BLOB || entry.name_bytes() != b".gitattributes" {
            return Step::Go;
        }
        if let Some(found) = with_blob(repo, entry.id(), mentions_linguist) {
            linguist = found;
        }
        if linguist {
            Step::Stop
        } else {
            Step::Go
        }
    });
    w.linguist = linguist;
}

/// The linguist-generated or linguist-vendored attribute of path is set
fn attr_generated(repo: &git2::Repository, path: &[u8]) -> bool {
    let flags = git2::AttrCheckFlags::FILE_THEN_INDEX | git2::AttrCheckFlags::from_bits_retain(ATTR_CHECK_INCLUDE_HEAD);
    let path = glib::path_from_bytes(path);
    ["linguist-generated", "linguist-vendored"].iter().any(|attr| {
        repo.get_attr_bytes(&path, attr, flags).is_ok_and(|v| git2::AttrValue::from_bytes(v) == git2::AttrValue::True)
    })
}

fn walk_entry(w: &mut Walk, odb: &git2::Odb, dir: &[u8], entry: &git2::TreeEntry) -> Step {
    let mode = entry.filemode();
    if mode != FILEMODE_BLOB && mode != FILEMODE_BLOB_EXECUTABLE {
        // Folders, links, submodules
        return Step::Go;
    }
    w.seen += 1;
    if w.seen % CANCEL_STEP == 0 && w.cancellable.is_some_and(|c| c.is_cancelled()) {
        w.cancelled = true;
        return Step::Stop;
    }
    let path = [dir, entry.name_bytes()].concat();
    let oid = entry.id();
    let stats = &mut *w.stats;
    if path_generated(&path) || (w.linguist && attr_generated(w.repo, &path)) {
        stats.generated += 1;
    } else if odb.read_header(oid).is_ok_and(|(size, _)| size > MAX_BYTES) {
        stats.large += 1;
    } else {
        with_blob(w.repo, oid, |data| add(stats, &path, data));
    }
    Step::Go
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
pub fn git_code_stats_read(
    root: &[u8],
    unless_tree: Option<&[u8]>,
    cancellable: Option<&gio::Cancellable>,
) -> GitCodeRead {
    let Some(repo) = git_lib_repo(root) else { return GitCodeRead::Failed };
    let mut s = git_code_stats_new();
    let read = read_tree(&repo, unless_tree, &mut s, cancellable);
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
fn read_tree(
    repo: &git2::Repository,
    unless_tree: Option<&[u8]>,
    s: &mut GitCodeStats,
    cancellable: Option<&gio::Cancellable>,
) -> GitCodeRead<()> {
    // Fails without commits
    let Ok(obj) = repo.revparse_single("HEAD^{tree}") else { return GitCodeRead::Counted(()) };
    let Some(tree) = obj.as_tree() else { return GitCodeRead::Counted(()) };
    let id = tree.id().to_string();
    if unless_tree.map(glib::until_nul) == Some(id.as_bytes()) {
        return GitCodeRead::Unchanged;
    }
    s.tree = Some(glib::cstring(id.as_bytes()));
    let mut w = Walk { repo, stats: s, cancellable, seen: 0, cancelled: false, linguist: false };
    uses_linguist(&mut w, tree);
    if let Ok(odb) = repo.odb() {
        let _ = tree_walk(repo, tree, &mut Vec::new(), &mut |dir, entry| walk_entry(&mut w, &odb, dir, entry));
    }
    if w.cancelled {
        GitCodeRead::Failed
    } else {
        GitCodeRead::Counted(())
    }
}

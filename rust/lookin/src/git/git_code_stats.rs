//! What a repository holds: its files at HEAD counted by language
//! (git/git_code_stats.rs)

#![forbid(unsafe_code)]

use crate::git::git_lib::git_lib_repo;
use crate::glib;
use gtk4::gio;
use gtk4::prelude::CancellableExt;
use std::cmp::Ordering;
use std::collections::HashMap;

/// Files larger than this are left out
const MAX_BYTES: usize = 8 * 1024 * 1024;
/// Files looked at between two checks of the cancellable
const CANCEL_STEP: u32 = 64;
/// Bytes looked at for a NUL (as git does)
const BINARY_PROBE: usize = 8000;

/// The files of a language
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitLangStats {
    /// None: the files of no known language
    pub name: Option<&'static str>,
    pub files: u32,
    pub lines: u64,
    pub nonblank: u64,
    pub bytes: u64,
}

/// The files of a tree counted by language
#[derive(Clone, Debug, Default)]
pub struct GitCodeStats {
    pub files: u32,
    pub lines: u64,
    pub nonblank: u64,
    pub bytes: u64,
    /// Files left out
    pub binary: u32,
    pub generated: u32,
    pub large: u32,
    /// Most lines first after GitCodeStats::finish(), no language last
    pub languages: Vec<GitLangStats>,
    /// Index in languages by name ("" for no language)
    by_name: HashMap<&'static str, usize>,
    /// The SHA of the tree counted, None without commits
    pub tree: Option<Vec<u8>>,
}

type Table = &'static [(&'static str, &'static str)];

/// Whole file names (compared in lower case)
const NAMES: Table = &[
    ("makefile", "Makefile"),
    ("gnumakefile", "Makefile"),
    ("dockerfile", "Dockerfile"),
    ("containerfile", "Dockerfile"),
    ("cmakelists.txt", "CMake"),
    ("meson.build", "Meson"),
    ("meson_options.txt", "Meson"),
    ("meson.options", "Meson"),
    ("rakefile", "Ruby"),
    ("gemfile", "Ruby"),
    ("vagrantfile", "Ruby"),
    ("podfile", "Ruby"),
    ("jenkinsfile", "Groovy"),
    ("pkgbuild", "Shell"),
    (".bashrc", "Shell"),
    (".bash_profile", "Shell"),
    (".zshrc", "Shell"),
    (".profile", "Shell"),
    ("configure.ac", "M4"),
    ("build.bazel", "Starlark"),
    ("workspace.bazel", "Starlark"),
    ("kconfig", "Kconfig"),
];

/// Extensions (without the dot, compared in lower case)
const EXTENSIONS: Table = &[
    ("c", "C"),
    ("h", "C"),
    ("cc", "C++"),
    ("cpp", "C++"),
    ("cxx", "C++"),
    ("c++", "C++"),
    ("hpp", "C++"),
    ("hh", "C++"),
    ("hxx", "C++"),
    ("h++", "C++"),
    ("ipp", "C++"),
    ("tpp", "C++"),
    ("inl", "C++"),
    ("ino", "C++"),
    ("m", "Objective-C"),
    ("mm", "Objective-C++"),
    ("cs", "C#"),
    ("java", "Java"),
    ("kt", "Kotlin"),
    ("kts", "Kotlin"),
    ("scala", "Scala"),
    ("groovy", "Groovy"),
    ("gradle", "Groovy"),
    ("go", "Go"),
    ("rs", "Rust"),
    ("swift", "Swift"),
    ("zig", "Zig"),
    ("d", "D"),
    ("nim", "Nim"),
    ("vala", "Vala"),
    ("vapi", "Vala"),
    ("py", "Python"),
    ("pyw", "Python"),
    ("pyi", "Python"),
    ("pyx", "Cython"),
    ("pxd", "Cython"),
    ("rb", "Ruby"),
    ("rake", "Ruby"),
    ("gemspec", "Ruby"),
    ("pl", "Perl"),
    ("pm", "Perl"),
    ("php", "PHP"),
    ("lua", "Lua"),
    ("r", "R"),
    ("jl", "Julia"),
    ("js", "JavaScript"),
    ("mjs", "JavaScript"),
    ("cjs", "JavaScript"),
    ("jsx", "JavaScript"),
    ("ts", "TypeScript"),
    ("mts", "TypeScript"),
    ("cts", "TypeScript"),
    ("tsx", "TSX"),
    ("vue", "Vue"),
    ("svelte", "Svelte"),
    ("dart", "Dart"),
    ("ex", "Elixir"),
    ("exs", "Elixir"),
    ("erl", "Erlang"),
    ("hrl", "Erlang"),
    ("hs", "Haskell"),
    ("lhs", "Haskell"),
    ("ml", "OCaml"),
    ("mli", "OCaml"),
    ("fs", "F#"),
    ("fsi", "F#"),
    ("fsx", "F#"),
    ("elm", "Elm"),
    ("cr", "Crystal"),
    ("hx", "Haxe"),
    ("clj", "Clojure"),
    ("cljs", "Clojure"),
    ("cljc", "Clojure"),
    ("edn", "Clojure"),
    ("el", "Emacs Lisp"),
    ("lisp", "Common Lisp"),
    ("cl", "Common Lisp"),
    ("scm", "Scheme"),
    ("ss", "Scheme"),
    ("rkt", "Racket"),
    ("sh", "Shell"),
    ("bash", "Shell"),
    ("zsh", "Shell"),
    ("ksh", "Shell"),
    ("dash", "Shell"),
    ("fish", "Fish"),
    ("ps1", "PowerShell"),
    ("psm1", "PowerShell"),
    ("psd1", "PowerShell"),
    ("bat", "Batchfile"),
    ("cmd", "Batchfile"),
    ("vim", "Vim Script"),
    ("tcl", "Tcl"),
    ("awk", "Awk"),
    ("sql", "SQL"),
    ("asm", "Assembly"),
    ("s", "Assembly"),
    ("nasm", "Assembly"),
    ("f", "Fortran"),
    ("for", "Fortran"),
    ("f90", "Fortran"),
    ("f95", "Fortran"),
    ("f03", "Fortran"),
    ("f08", "Fortran"),
    ("pas", "Pascal"),
    ("ada", "Ada"),
    ("adb", "Ada"),
    ("ads", "Ada"),
    ("cob", "COBOL"),
    ("cbl", "COBOL"),
    ("vhd", "VHDL"),
    ("vhdl", "VHDL"),
    ("v", "Verilog"),
    ("sv", "SystemVerilog"),
    ("svh", "SystemVerilog"),
    ("cu", "CUDA"),
    ("cuh", "CUDA"),
    ("glsl", "GLSL"),
    ("vert", "GLSL"),
    ("frag", "GLSL"),
    ("geom", "GLSL"),
    ("comp", "GLSL"),
    ("hlsl", "HLSL"),
    ("wgsl", "WGSL"),
    ("metal", "Metal"),
    ("proto", "Protocol Buffers"),
    ("thrift", "Thrift"),
    ("graphql", "GraphQL"),
    ("gql", "GraphQL"),
    ("sol", "Solidity"),
    ("tf", "HCL"),
    ("hcl", "HCL"),
    ("nix", "Nix"),
    ("gd", "GDScript"),
    ("qml", "QML"),
    ("blp", "Blueprint"),
    ("typ", "Typst"),
    ("lean", "Lean"),
    ("m4", "M4"),
    ("cmake", "CMake"),
    ("mk", "Makefile"),
    ("mak", "Makefile"),
    ("am", "Makefile"),
    ("html", "HTML"),
    ("htm", "HTML"),
    ("xhtml", "HTML"),
    ("css", "CSS"),
    ("scss", "SCSS"),
    ("sass", "Sass"),
    ("less", "Less"),
    ("xml", "XML"),
    ("xsd", "XML"),
    ("xsl", "XSLT"),
    ("xslt", "XSLT"),
    ("ui", "XML"),
    ("glade", "XML"),
    ("plist", "XML"),
    ("svg", "SVG"),
    ("json", "JSON"),
    ("jsonc", "JSON"),
    ("json5", "JSON"),
    ("jsonl", "JSON"),
    ("ipynb", "Jupyter Notebook"),
    ("yaml", "YAML"),
    ("yml", "YAML"),
    ("toml", "TOML"),
    ("ini", "INI"),
    ("cfg", "INI"),
    ("conf", "INI"),
    ("desktop", "INI"),
    ("md", "Markdown"),
    ("markdown", "Markdown"),
    ("mdx", "MDX"),
    ("rst", "reStructuredText"),
    ("org", "Org"),
    ("adoc", "AsciiDoc"),
    ("asciidoc", "AsciiDoc"),
    ("tex", "TeX"),
    ("sty", "TeX"),
    ("cls", "TeX"),
    ("ltx", "TeX"),
    ("dtx", "TeX"),
    ("bib", "BibTeX"),
    ("txt", "Text"),
    ("po", "Gettext Catalog"),
    ("pot", "Gettext Catalog"),
    ("csv", "CSV"),
    ("tsv", "CSV"),
    ("diff", "Diff"),
    ("patch", "Diff"),
];

/// Interpreters of a #! line (version digits dropped: python3 is python)
const INTERPRETERS: Table = &[
    ("sh", "Shell"),
    ("bash", "Shell"),
    ("zsh", "Shell"),
    ("dash", "Shell"),
    ("ksh", "Shell"),
    ("ash", "Shell"),
    ("fish", "Fish"),
    ("python", "Python"),
    ("perl", "Perl"),
    ("ruby", "Ruby"),
    ("node", "JavaScript"),
    ("deno", "TypeScript"),
    ("lua", "Lua"),
    ("php", "PHP"),
    ("tclsh", "Tcl"),
    ("wish", "Tcl"),
    ("awk", "Awk"),
    ("gawk", "Awk"),
    ("Rscript", "R"),
    ("julia", "Julia"),
    ("pwsh", "PowerShell"),
    ("make", "Makefile"),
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

fn lookup(table: Table, key: &[u8]) -> Option<&'static str> {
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
fn shebang_language(head: &[u8]) -> Option<&'static str> {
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

fn language(path: &[u8], head: &[u8]) -> Option<&'static str> {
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
pub fn git_code_language(path: &[u8], head: &[u8]) -> Option<&'static str> {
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

impl GitCodeStats {
    fn add(&mut self, path: &[u8], data: &[u8]) {
        if path_generated(path) {
            self.generated += 1;
            return;
        }
        if data.len() > MAX_BYTES {
            self.large += 1;
            return;
        }
        if is_binary(data) {
            self.binary += 1;
            return;
        }
        let lang = language(path, data);
        // Keys: the static names of the tables ("" for no language)
        let key = lang.unwrap_or("");
        let i = match self.by_name.get(key) {
            Some(&i) => i,
            None => {
                self.languages.push(GitLangStats { name: lang, ..GitLangStats::default() });
                self.by_name.insert(key, self.languages.len() - 1);
                self.languages.len() - 1
            }
        };
        let l = &mut self.languages[i];
        let (lines, nonblank) = count_lines(data);
        l.files += 1;
        l.lines += lines;
        l.nonblank += nonblank;
        l.bytes += data.len() as u64;
        self.files += 1;
        self.lines += lines;
        self.nonblank += nonblank;
        self.bytes += data.len() as u64;
    }

    /// Count the file at path holding data
    pub fn add_file(&mut self, path: &[u8], data: &[u8]) {
        self.add(glib::until_nul(path), data);
    }
}

impl GitLangStats {
    fn by_lines(&self, b: &GitLangStats) -> Ordering {
        let (an, bn) = (self.name.map(str::as_bytes), b.name.map(str::as_bytes));
        match (an, bn) {
            (None, Some(_)) => return Ordering::Greater,
            (Some(_), None) => return Ordering::Less,
            _ => {}
        }
        b.lines.cmp(&self.lines).then(b.bytes.cmp(&self.bytes)).then(an.cmp(&bn))
    }
}

impl GitCodeStats {
    /// The languages sorted: most lines first, no language last
    pub fn finish(&mut self) {
        self.languages.sort_by(GitLangStats::by_lines);
        self.by_name = self.languages.iter().enumerate().map(|(i, l)| (l.name.unwrap_or(""), i)).collect();
    }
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
    seen: u32,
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

impl Walk<'_> {
    /// The attributes of the repository (its .gitattributes files at HEAD, or
    /// .git/info/attributes) mention linguist-
    fn uses_linguist(&mut self, tree: &git2::Tree) {
        let info = self.repo.path().join("info").join("attributes");
        if let Ok(data) = std::fs::read(info) {
            self.linguist = mentions_linguist(&data);
        }
        if self.linguist {
            return;
        }
        let repo = self.repo;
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
        self.linguist = linguist;
    }
}

/// The linguist-generated or linguist-vendored attribute of path is set
fn attr_generated(repo: &git2::Repository, path: &[u8]) -> bool {
    let flags = git2::AttrCheckFlags::FILE_THEN_INDEX | git2::AttrCheckFlags::from_bits_retain(ATTR_CHECK_INCLUDE_HEAD);
    let path = glib::path_from_bytes(path);
    ["linguist-generated", "linguist-vendored"].iter().any(|attr| {
        repo.get_attr_bytes(&path, attr, flags).is_ok_and(|v| git2::AttrValue::from_bytes(v) == git2::AttrValue::True)
    })
}

impl Walk<'_> {
    fn walk_entry(&mut self, odb: &git2::Odb, dir: &[u8], entry: &git2::TreeEntry) -> Step {
        let mode = entry.filemode();
        if mode != FILEMODE_BLOB && mode != FILEMODE_BLOB_EXECUTABLE {
            // Folders, links, submodules
            return Step::Go;
        }
        self.seen += 1;
        if self.seen % CANCEL_STEP == 0 && self.cancellable.is_some_and(|c| c.is_cancelled()) {
            self.cancelled = true;
            return Step::Stop;
        }
        let path = [dir, entry.name_bytes()].concat();
        let oid = entry.id();
        let stats = &mut *self.stats;
        if path_generated(&path) || (self.linguist && attr_generated(self.repo, &path)) {
            stats.generated += 1;
        } else if odb.read_header(oid).is_ok_and(|(size, _)| size > MAX_BYTES) {
            stats.large += 1;
        } else {
            with_blob(self.repo, oid, |data| stats.add(&path, data));
        }
        Step::Go
    }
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
            s.finish();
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
    s.tree = Some(id.as_bytes().to_vec());
    let mut w = Walk { repo, stats: s, cancellable, seen: 0, cancelled: false, linguist: false };
    w.uses_linguist(tree);
    if let Ok(odb) = repo.odb() {
        let _ = tree_walk(repo, tree, &mut Vec::new(), &mut |dir, entry| w.walk_entry(&odb, dir, entry));
    }
    if w.cancelled {
        GitCodeRead::Failed
    } else {
        GitCodeRead::Counted(())
    }
}

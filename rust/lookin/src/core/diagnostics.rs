//! Checks of the libraries and programs LookinFiles uses
//! (core/diagnostics.rs): what this build has (the `have_*` cfgs), the
//! programs in PATH and their versions, the same on a remote machine through
//! one shell command, and the command installing what is missing.

use crate::gettext::{tr, N_};
use crate::glib::{self, cstring};
use std::ffi::{c_int, CString};
use std::ptr::{null, null_mut};

/// A section of the diagnostics
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DiagSection {
    #[default]
    Connection,
    BuiltIn,
    Programs,
    Compilers,
    LangServers,
}

impl DiagSection {
    pub const ALL: [DiagSection; 5] = [
        DiagSection::Connection,
        DiagSection::BuiltIn,
        DiagSection::Programs,
        DiagSection::Compilers,
        DiagSection::LangServers,
    ];
}

/// The package manager of a system
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PackageFamily {
    #[default]
    Unknown,
    Apt,
    Dnf,
    Pacman,
    Zypper,
    Apk,
    Brew,
}

/// Packages of a library or a program, per package manager (none known:
/// None), and a command that installs it on any system (pipx, npm, go...)
struct Packages {
    key: &'static str, // an item id or a program name
    apt: Option<&'static str>,
    dnf: Option<&'static str>,
    pacman: Option<&'static str>,
    zypper: Option<&'static str>,
    apk: Option<&'static str>,
    brew: Option<&'static str>,
    any: Option<&'static str>,
}

#[allow(clippy::too_many_arguments)]
const fn pk(
    key: &'static str,
    apt: Option<&'static str>,
    dnf: Option<&'static str>,
    pacman: Option<&'static str>,
    zypper: Option<&'static str>,
    apk: Option<&'static str>,
    brew: Option<&'static str>,
    any: Option<&'static str>,
) -> Packages {
    Packages { key, apt, dnf, pacman, zypper, apk, brew, any }
}

const N: Option<&str> = None;

const fn s(v: &'static str) -> Option<&'static str> {
    Some(v)
}

static PACKAGES: &[Packages] = &[
    // Built-in libraries: the development packages the build looks for
    pk("vte", s("libvte-2.91-gtk4-dev"), s("vte291-gtk4-devel"), s("vte4"), N, N, N, N),
    pk(
        "gtksourceview",
        s("libgtksourceview-5-dev"),
        s("gtksourceview5-devel"),
        s("gtksourceview5"),
        s("gtksourceview5-devel"),
        s("gtksourceview5-dev"),
        s("gtksourceview5"),
        N,
    ),
    pk(
        "poppler",
        s("libpoppler-glib-dev"),
        s("poppler-glib-devel"),
        s("poppler-glib"),
        N,
        s("poppler-dev"),
        s("poppler"),
        N,
    ),
    pk(
        "sqlite",
        s("libsqlite3-dev"),
        s("sqlite-devel"),
        s("sqlite"),
        s("sqlite3-devel"),
        s("sqlite-dev"),
        s("sqlite"),
        N,
    ),
    pk(
        "libarchive",
        s("libarchive-dev"),
        s("libarchive-devel"),
        s("libarchive"),
        s("libarchive-devel"),
        s("libarchive-dev"),
        s("libarchive"),
        N,
    ),
    pk("zstd", s("libzstd-dev"), s("libzstd-devel"), s("zstd"), s("libzstd-devel"), s("zstd-dev"), s("zstd"), N),
    pk(
        "libjpeg",
        s("libjpeg-dev"),
        s("libjpeg-turbo-devel"),
        s("libjpeg-turbo"),
        s("libjpeg8-devel"),
        s("libjpeg-turbo-dev"),
        s("jpeg-turbo"),
        N,
    ),
    pk("webp", s("libwebp-dev"), s("libwebp-devel"), s("libwebp"), s("libwebp-devel"), s("libwebp-dev"), s("webp"), N),
    pk("webkit", s("libwebkitgtk-6.0-dev"), s("webkitgtk6.0-devel"), s("webkitgtk-6.0"), N, N, N, N),
    pk(
        "gstreamer",
        s("libgstreamer-plugins-base1.0-dev"),
        s("gstreamer1-plugins-base-devel"),
        s("gst-plugins-base-libs"),
        s("gstreamer-plugins-base-devel"),
        s("gst-plugins-base-dev"),
        s("gst-plugins-base"),
        N,
    ),
    pk("libssh", s("libssh-dev"), s("libssh-devel"), s("libssh"), s("libssh-devel"), s("libssh-dev"), s("libssh"), N),
    // Programs
    pk("ctags", s("universal-ctags"), s("ctags"), s("ctags"), s("ctags"), s("ctags"), s("universal-ctags"), N),
    pk(
        "latex",
        s("latexmk texlive-latex-recommended"),
        s("latexmk"),
        s("texlive-binextra texlive-latex"),
        s("texlive-latexmk"),
        s("texlive"),
        s("tectonic"),
        N,
    ),
    pk(
        "gs",
        s("ghostscript"),
        s("ghostscript"),
        s("ghostscript"),
        s("ghostscript"),
        s("ghostscript"),
        s("ghostscript"),
        N,
    ),
    pk("dvips", s("texlive-binaries"), s("texlive-dvips"), s("texlive-basic"), s("texlive-dvips"), s("texlive"), N, N),
    pk("dot", s("graphviz"), s("graphviz"), s("graphviz"), s("graphviz"), s("graphviz"), s("graphviz"), N),
    pk("ddjvu", s("djvulibre-bin"), s("djvulibre"), s("djvulibre"), s("djvulibre"), s("djvulibre"), s("djvulibre"), N),
    pk("ssh", s("openssh-client"), s("openssh-clients"), s("openssh"), s("openssh-clients"), s("openssh-client"), N, N),
    pk("python", s("python3"), s("python3"), s("python"), s("python3"), s("python3"), s("python"), N),
    pk(
        "jupyter",
        s("python3-ipykernel python3-jupyter-client"),
        s("python3-ipykernel"),
        s("python-ipykernel"),
        N,
        N,
        N,
        s("pip install jupyter_client ipykernel"),
    ),
    pk("git", s("git"), s("git"), s("git"), s("git"), s("git"), s("git"), N),
    pk("find", s("findutils"), s("findutils"), s("findutils"), s("findutils"), s("findutils"), N, N),
    pk("grep", s("grep"), s("grep"), s("grep"), s("grep"), s("grep"), N, N),
    // Compilers and build tools
    pk("c", s("build-essential"), s("gcc gcc-c++"), s("base-devel"), s("gcc gcc-c++"), s("build-base"), N, N),
    pk("make", s("make"), s("make"), s("make"), s("make"), s("make"), s("make"), N),
    pk("cmake", s("cmake"), s("cmake"), s("cmake"), s("cmake"), s("cmake"), s("cmake"), N),
    pk(
        "meson",
        s("meson ninja-build"),
        s("meson ninja-build"),
        s("meson ninja"),
        s("meson ninja"),
        s("meson"),
        s("meson"),
        N,
    ),
    pk("rust", s("cargo"), s("cargo"), s("rust"), s("cargo"), s("cargo"), s("rust"), N),
    pk("go", s("golang-go"), s("golang"), s("go"), s("go"), s("go"), s("go"), N),
    pk("java", s("default-jdk"), s("java-latest-openjdk-devel"), s("jdk-openjdk"), N, N, s("openjdk"), N),
    pk("dotnet", s("dotnet-sdk-8.0"), s("dotnet-sdk-8.0"), s("dotnet-sdk"), N, N, N, N),
    pk("node", s("nodejs npm"), s("nodejs npm"), s("nodejs npm"), s("nodejs npm"), s("nodejs npm"), s("node"), N),
    // Language servers, by program
    pk("clangd", s("clangd"), s("clang-tools-extra"), s("clang"), N, s("clang-extra-tools"), s("llvm"), N),
    pk(
        "pylsp",
        s("python3-pylsp"),
        s("python3-lsp-server"),
        s("python-lsp-server"),
        N,
        N,
        N,
        s("pipx install python-lsp-server"),
    ),
    pk("pyright-langserver", N, N, s("pyright"), N, N, s("pyright"), s("npm install -g pyright")),
    pk("jedi-language-server", N, N, N, N, N, N, s("pipx install jedi-language-server")),
    pk(
        "typescript-language-server",
        N,
        N,
        s("typescript-language-server"),
        N,
        N,
        s("typescript-language-server"),
        s("npm install -g typescript-language-server typescript"),
    ),
    pk(
        "bash-language-server",
        N,
        N,
        s("bash-language-server"),
        N,
        N,
        s("bash-language-server"),
        s("npm install -g bash-language-server"),
    ),
    pk(
        "gopls",
        s("gopls"),
        s("golang-x-tools-gopls"),
        s("gopls"),
        N,
        N,
        s("gopls"),
        s("go install golang.org/x/tools/gopls@latest"),
    ),
    pk("rust-analyzer", N, N, s("rust-analyzer"), N, N, s("rust-analyzer"), s("rustup component add rust-analyzer")),
    pk("lua-language-server", N, N, s("lua-language-server"), N, N, s("lua-language-server"), N),
    pk("solargraph", N, N, N, N, N, N, s("gem install solargraph")),
    pk("ruby-lsp", N, N, N, N, N, N, s("gem install ruby-lsp")),
    pk("intelephense", N, N, N, N, N, N, s("npm install -g intelephense")),
    pk("jdtls", N, N, N, N, N, s("jdtls"), N),
    pk("csharp-ls", N, N, N, N, N, N, s("dotnet tool install --global csharp-ls")),
    pk("kotlin-language-server", N, N, N, N, N, s("kotlin-language-server"), N),
    pk("haskell-language-server-wrapper", N, N, N, N, N, N, s("ghcup install hls")),
    pk("elixir-ls", N, N, N, N, N, s("elixir-ls"), N),
    pk("erlang_ls", N, N, N, N, N, s("erlang_ls"), N),
    pk("metals", N, N, N, N, N, N, s("cs install metals")),
    pk("pls", N, N, N, N, N, N, s("cpanm PLS")),
    pk("texlab", N, N, s("texlab"), N, N, s("texlab"), s("cargo install --locked texlab")),
];

bitflags::bitflags! {
    /// The machines a check is for
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    struct Places: u8 {
        const LOCAL = 1 << 0;
        const REMOTE = 1 << 1;
        const BOTH = Self::LOCAL.bits() | Self::REMOTE.bits();
    }
}

struct Check {
    id: &'static str,
    section: DiagSection,
    feature: &'static str,
    programs: &'static [&'static str], // none: built in, or a check of its own (jupyter, find)
    place: Places,
    version_arg: Option<&'static str>, // compilers: what prints their version
}

const fn ck(
    id: &'static str,
    section: DiagSection,
    feature: &'static str,
    programs: &'static [&'static str],
    place: Places,
    version_arg: Option<&'static str>,
) -> Check {
    Check { id, section, feature, programs, place, version_arg }
}

static CHECKS: &[Check] = &[
    ck("vte", DiagSection::BuiltIn, N_("Embedded terminal"), &[], Places::LOCAL, None),
    ck("gtksourceview", DiagSection::BuiltIn, N_("Syntax highlighting in the editor"), &[], Places::LOCAL, None),
    ck("poppler", DiagSection::BuiltIn, N_("PDF preview"), &[], Places::LOCAL, None),
    ck("sqlite", DiagSection::BuiltIn, N_("Database preview"), &[], Places::LOCAL, None),
    ck("libarchive", DiagSection::BuiltIn, N_("7z, RAR, xz, zstd and ISO archives"), &[], Places::LOCAL, None),
    ck("zstd", DiagSection::BuiltIn, N_("Zstandard pages of Parquet files"), &[], Places::LOCAL, None),
    ck("libjpeg", DiagSection::BuiltIn, N_("Fast JPEG photo preview"), &[], Places::LOCAL, None),
    ck("webp", DiagSection::BuiltIn, N_("Animated WebP pictures"), &[], Places::LOCAL, None),
    ck("webkit", DiagSection::BuiltIn, N_("Browser tabs"), &[], Places::LOCAL, None),
    ck("gstreamer", DiagSection::BuiltIn, N_("Audio and subtitle tracks of videos"), &[], Places::LOCAL, None),
    ck("libssh", DiagSection::BuiltIn, N_("Shared SSH connections (libssh)"), &[], Places::LOCAL, None),
    ck(
        "ctags",
        DiagSection::Programs,
        N_("Code outline and Go to Definition without a language server"),
        &["ctags", "universal-ctags", "ctags-universal"],
        Places::LOCAL,
        None,
    ),
    ck("latex", DiagSection::Programs, N_("LaTeX builds"), &["latexmk", "tectonic", "pdflatex"], Places::LOCAL, None),
    ck("gs", DiagSection::Programs, N_("PostScript and EPS preview"), &["gs"], Places::LOCAL, None),
    ck("dvips", DiagSection::Programs, N_("DVI preview"), &["dvips"], Places::LOCAL, None),
    ck("dot", DiagSection::Programs, N_("Graphviz diagrams"), &["dot"], Places::LOCAL, None),
    ck("ddjvu", DiagSection::Programs, N_("DjVu preview"), &["ddjvu"], Places::LOCAL, None),
    ck("ssh", DiagSection::Programs, N_("Remote machines"), &["ssh"], Places::LOCAL, None),
    ck("python", DiagSection::Programs, N_("Python for Jupyter notebooks"), &["python3", "python"], Places::BOTH, None),
    ck(
        "jupyter",
        DiagSection::Programs,
        N_("Running notebook cells (jupyter_client, ipykernel)"),
        &[],
        Places::BOTH,
        None,
    ),
    ck("git", DiagSection::Programs, N_("Git tab and Git badges"), &["git"], Places::REMOTE, None),
    ck("grep", DiagSection::Programs, N_("Search in files"), &["grep"], Places::REMOTE, None),
    ck(
        "find",
        DiagSection::Programs,
        N_("Deep Search, Disk Usage and the Git tab (GNU find)"),
        &[],
        Places::REMOTE,
        None,
    ),
    ck("c", DiagSection::Compilers, N_("C and C++"), &["gcc", "clang"], Places::BOTH, Some("--version")),
    ck("make", DiagSection::Compilers, N_("Make"), &["make"], Places::BOTH, Some("--version")),
    ck("cmake", DiagSection::Compilers, N_("CMake"), &["cmake"], Places::BOTH, Some("--version")),
    ck("meson", DiagSection::Compilers, N_("Meson and Ninja"), &["meson", "ninja"], Places::BOTH, Some("--version")),
    ck("rust", DiagSection::Compilers, N_("Rust (Cargo)"), &["cargo", "rustc"], Places::BOTH, Some("--version")),
    ck("go", DiagSection::Compilers, N_("Go"), &["go"], Places::BOTH, Some("version")),
    ck("java", DiagSection::Compilers, N_("Java (JDK)"), &["javac"], Places::BOTH, Some("-version")),
    ck("dotnet", DiagSection::Compilers, N_(".NET (C#)"), &["dotnet"], Places::BOTH, Some("--version")),
    ck("node", DiagSection::Compilers, N_("Node.js (npm)"), &["node", "npm"], Places::BOTH, Some("--version")),
];

extern "C" {
    fn g_spawn_check_wait_status(status: c_int, error: *mut *mut std::ffi::c_void) -> bool;
}

/// G_SPAWN_STDOUT_TO_DEV_NULL, G_SPAWN_STDERR_TO_DEV_NULL
const SPAWN_STDOUT_TO_DEV_NULL: c_int = gtk4::glib::ffi::G_SPAWN_STDOUT_TO_DEV_NULL as c_int;
const SPAWN_STDERR_TO_DEV_NULL: c_int = gtk4::glib::ffi::G_SPAWN_STDERR_TO_DEV_NULL as c_int;

/// What g_spawn_sync() gave: the output and the error when captured, and
/// whether the wait status is a success
struct Spawned {
    out: Option<Vec<u8>>,
    err: Option<Vec<u8>>,
    success: bool,
}

/// g_spawn_sync() of argv in the current folder; quiet: the output and the
/// error go to /dev/null, else they are captured. None when it cannot run.
fn spawn_sync(argv: &[&[u8]], quiet: bool) -> Option<Spawned> {
    let args: Vec<CString> = argv.iter().map(|a| cstring(a)).collect();
    let mut ptrs: Vec<_> = args.iter().map(|a| a.as_ptr().cast_mut()).collect();
    ptrs.push(null_mut());
    let (mut out, mut err, mut status) = (null_mut(), null_mut(), 0);
    let flags = if quiet { SPAWN_STDOUT_TO_DEV_NULL | SPAWN_STDERR_TO_DEV_NULL } else { 0 };
    let (out_at, err_at) =
        if quiet { (null_mut(), null_mut()) } else { (std::ptr::addr_of_mut!(out), std::ptr::addr_of_mut!(err)) };
    // SAFETY: a NULL-terminated argv of live C strings; the output and the
    // error, when asked for, are new strings handed over to take()
    unsafe {
        let ok = gtk4::glib::ffi::g_spawn_sync(
            null(),
            ptrs.as_mut_ptr(),
            null_mut(),
            flags as _,
            None,
            null_mut(),
            out_at,
            err_at,
            &mut status,
            null_mut(),
        );
        let (out, err) = (glib::take(out.cast()), glib::take(err.cast()));
        (ok != 0).then(|| Spawned { out, err, success: g_spawn_check_wait_status(status, null_mut()) })
    }
}

/// DiagItem (diagnostics.rs): a check, what it found once checked
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DiagItem {
    pub id: String,
    pub section: DiagSection,
    pub feature: String, // untranslated (N_()), the language of a language server
    pub programs: Vec<String>,
    pub version_arg: Option<String>,
    pub found: Option<String>,
    pub checked: bool,
}

fn item_new(id: &[u8], section: DiagSection, feature: &str) -> DiagItem {
    DiagItem { id: crate::glib::lossy(id), section, feature: feature.to_owned(), ..Default::default() }
}

/// The checks of this computer, or of a remote machine
pub fn diagnostics_items(remote: bool) -> Vec<DiagItem> {
    let place = if remote { Places::REMOTE } else { Places::LOCAL };
    let mut items = Vec::new();
    for c in CHECKS.iter().filter(|c| c.place.contains(place)) {
        let mut item = item_new(c.id.as_bytes(), c.section, c.feature);
        item.programs = c.programs.iter().map(|p| p.to_string()).collect();
        item.version_arg = c.version_arg.map(|v| v.to_string());
        items.push(item);
    }
    items
}

/// A checked item that only shows detail
pub fn diagnostics_add_info(items: &mut Vec<DiagItem>, section: DiagSection, id: &[u8], feature: &str, detail: &[u8]) {
    let mut item = item_new(id, section, feature);
    item.found = Some(crate::glib::lossy(detail));
    item.checked = true;
    items.push(item);
}

/// The first word of a command line, as the shell splits it
fn first_word(line: &[u8]) -> Option<Vec<u8>> {
    let argv = gtk4::glib::shell_parse_argv(glib::path_from_bytes(line)).ok()?;
    argv.first().map(|a| glib::path_bytes(std::path::Path::new(a)).into_owned())
}

/// The item "lsp-<key>" of the language servers of a language: the
/// programs of its command lines, none (no item) when no line parses
pub fn diagnostics_add_lang_server<L: AsRef<[u8]>>(items: &mut Vec<DiagItem>, key: &[u8], language: &str, lines: &[L]) {
    let mut programs: Vec<Vec<u8>> = Vec::new();
    for line in lines {
        let Some(first) = first_word(c_text(line.as_ref())) else { continue };
        if !programs.contains(&first) {
            programs.push(first);
        }
    }
    if programs.is_empty() {
        return;
    }
    let id = [&b"lsp-"[..], key].concat();
    let mut item = item_new(&id, DiagSection::LangServers, language);
    item.programs = programs.iter().map(|p| crate::glib::lossy(p)).collect();
    items.push(item);
}

/// The item of an id
pub fn diagnostics_find<'a>(items: &'a [DiagItem], id: &[u8]) -> Option<&'a DiagItem> {
    items.iter().find(|item| item.id.as_bytes() == id)
}

/// The item of an id, to change
pub fn diagnostics_find_mut<'a>(items: &'a mut [DiagItem], id: &[u8]) -> Option<&'a mut DiagItem> {
    items.iter_mut().find(|item| item.id.as_bytes() == id)
}

/// Whether this build has the library of a built-in item
#[allow(clippy::match_like_matches_macro)] // the values depend on the build
fn built_in(id: &[u8]) -> bool {
    match id {
        b"vte" => cfg!(have_vte),
        b"gtksourceview" => cfg!(have_gsv),
        b"poppler" => cfg!(have_poppler),
        b"sqlite" => cfg!(have_sqlite),
        b"libarchive" => cfg!(have_libarchive),
        b"zstd" => cfg!(have_zstd),
        b"libjpeg" => cfg!(have_libjpeg),
        b"webp" => cfg!(have_webp),
        b"webkit" => cfg!(any(have_webkit, have_webview2)),
        b"gstreamer" => cfg!(have_gstreamer),
        b"libssh" => cfg!(have_libssh),
        _ => false,
    }
}

/// g_find_program_in_path(): the full path of a program
fn program_path(program: &[u8]) -> Option<Vec<u8>> {
    gtk4::glib::find_program_in_path(glib::path_from_bytes(program)).map(|p| glib::path_bytes(&p).into_owned())
}

/// The first of programs in PATH
fn first_in_path<P: AsRef<[u8]>>(programs: &[P]) -> Option<Vec<u8>> {
    programs.iter().find_map(|p| program_path(p.as_ref()))
}

const KERNEL_IMPORT: &str = "import jupyter_client, ipykernel";

/// The Python of this computer that has the kernel modules
fn local_kernel_python() -> Option<Vec<u8>> {
    let python = first_in_path(&[&b"python3"[..], b"python"])?;
    let ran = spawn_sync(&[&python, b"-c", KERNEL_IMPORT.as_bytes()], true)?;
    ran.success.then_some(python)
}

/// The version of a "--version" line: the first word with a digit first
/// and a dot, outside parentheses ("go1.22", "v20.1" without their prefix)
fn parse_version(line: &[u8]) -> Option<Vec<u8>> {
    let line = &line[..line.iter().position(|&c| c == 0).unwrap_or(line.len())];
    let mut depth = 0i32; // inside parentheses: "(Ubuntu 13.2.0-4ubuntu3)" is not the version
    for w in line.split(|c| b" \t\r\n".contains(c)) {
        let opened = depth;
        for &c in w {
            if c == b'(' {
                depth += 1;
            } else if c == b')' && depth > 0 {
                depth -= 1;
            }
        }
        if opened > 0 || w.first() == Some(&b'(') {
            continue;
        }
        let digit = |i: usize| w.get(i).is_some_and(u8::is_ascii_digit);
        let w = if w.starts_with(b"go") && digit(2) {
            &w[2..]
        } else if w.first() == Some(&b'v') && digit(1) {
            &w[1..]
        } else {
            w
        };
        if !w.first().is_some_and(u8::is_ascii_digit) || !w.contains(&b'.') {
            continue;
        }
        let mut len = w.len();
        while len > 0 && b",;:)".contains(&w[len - 1]) {
            len -= 1;
        }
        return Some(w[..len].to_vec());
    }
    None
}

/// The version of a "--version" line (cut at a NUL)
pub fn diagnostics_parse_version(line: &[u8]) -> Option<Vec<u8>> {
    parse_version(line)
}

/// The build tool of a file name ("*.ext" patterns or whole names)
fn build_tool_of(name: &[u8]) -> Option<&'static str> {
    const TOOLS: &[(&[u8], &str)] = &[
        (b"*.c", "c"),
        (b"*.h", "c"),
        (b"*.cc", "c"),
        (b"*.cpp", "c"),
        (b"*.cxx", "c"),
        (b"*.hpp", "c"),
        (b"*.hh", "c"),
        (b"*.m", "c"),
        (b"Makefile", "make"),
        (b"makefile", "make"),
        (b"GNUmakefile", "make"),
        (b"*.mk", "make"),
        (b"CMakeLists.txt", "cmake"),
        (b"*.cmake", "cmake"),
        (b"meson.build", "meson"),
        (b"*.rs", "rust"),
        (b"Cargo.toml", "rust"),
        (b"*.go", "go"),
        (b"go.mod", "go"),
        (b"*.java", "java"),
        (b"pom.xml", "java"),
        (b"build.gradle", "java"),
        (b"*.cs", "dotnet"),
        (b"*.csproj", "dotnet"),
        (b"*.sln", "dotnet"),
        (b"*.fs", "dotnet"),
        (b"package.json", "node"),
        (b"*.js", "node"),
        (b"*.mjs", "node"),
        (b"*.cjs", "node"),
        (b"*.ts", "node"),
        (b"*.jsx", "node"),
        (b"*.tsx", "node"),
    ];
    let dot = name.iter().rposition(|&c| c == b'.');
    TOOLS
        .iter()
        .find(|(p, _)| if p[0] == b'*' { dot.is_some_and(|d| d != 0 && name[d..] == p[1..]) } else { name == *p })
        .map(|(_, id)| *id)
}

/// The id of the build tool of a file name ("", "make"...)
pub fn diagnostics_build_tool_of(name: &[u8]) -> Option<&'static str> {
    build_tool_of(name)
}

/// "gcc 13.2.0 (/usr/bin/gcc)", or "gcc (/usr/bin/gcc)" without a version
fn append_tool(s: &mut Vec<u8>, program: &[u8], path: &[u8], version_line: Option<&[u8]>) {
    if !s.is_empty() {
        s.extend_from_slice(" · ".as_bytes());
    }
    s.extend_from_slice(program);
    if let Some(v) = version_line.and_then(parse_version) {
        s.push(b' ');
        s.extend_from_slice(&v);
    }
    s.extend_from_slice(b" (");
    s.extend_from_slice(path);
    s.push(b')');
}

/// g_strstrip(): no leading or trailing g_ascii_isspace() (no \v)
fn strip(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|&c| !glib::is_space(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|&c| !glib::is_space(c)).map_or(start, |i| i + 1);
    &s[start..end.max(start)]
}

/// The bytes of a C string's text before its NUL
fn c_text(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]
}

/// First non-blank line of text
fn first_line(text: &[u8]) -> Option<Vec<u8>> {
    c_text(text).split(|&c| c == b'\n').map(strip).find(|l| !l.is_empty()).map(<[u8]>::to_vec)
}

impl DiagItem {
    /// Every program of a compiler item found in PATH, with its version
    fn local_tools(&self, version_arg: &str) -> Option<Vec<u8>> {
        let mut s = Vec::new();
        for program in &self.programs {
            let Some(path) = program_path(program.as_bytes()) else { continue };
            let mut line = None;
            if let Some(ran) = spawn_sync(&[&path, version_arg.as_bytes()], false) {
                line = first_line(&ran.out.unwrap_or_default());
                if line.is_none() {
                    line = first_line(&ran.err.unwrap_or_default()); // javac -version before Java 9
                }
            }
            append_tool(&mut s, program.as_bytes(), &path, line.as_deref());
        }
        (!s.is_empty()).then_some(s)
    }
}

/// Checks every item on this computer (but the connection's)
pub fn diagnostics_check_local(items: &mut [DiagItem]) {
    for item in items.iter_mut() {
        if item.section == DiagSection::Connection {
            continue;
        }
        item.found = None;
        let found = if item.section == DiagSection::BuiltIn {
            built_in(item.id.as_bytes()).then(|| tr("built in").into_bytes())
        } else if item.id.as_bytes() == b"jupyter" {
            local_kernel_python()
        } else if let Some(version_arg) = &item.version_arg {
            item.local_tools(version_arg)
        } else {
            first_in_path(&item.programs.iter().map(|p| p.as_bytes()).collect::<Vec<_>>())
        };
        item.found = found.map(|f| crate::glib::lossy(&f));
        item.checked = true;
    }
}

/// g_shell_quote() of bytes
fn shell_quote(s: &[u8]) -> Vec<u8> {
    glib::path_bytes(std::path::Path::new(&gtk4::glib::shell_quote(glib::path_from_bytes(s)))).into_owned()
}

/// The shell command checking the items on a remote machine, its output
/// for diagnostics_remote_apply()
pub fn diagnostics_remote_command(items: &[DiagItem]) -> Vec<u8> {
    let mut s: Vec<u8> = b"exec 2>/dev/null; LC_ALL=C; export LC_ALL; echo @@os; cat /etc/os-release || cat /usr/lib/os-release; echo @@find; find --version | head -n 1; echo @@jupyter; for p in python3 python; do if command -v $p >/dev/null; then ".to_vec();
    s.extend_from_slice(format!("$p -c '{KERNEL_IMPORT}' && command -v $p; break; fi; done; ").as_bytes());
    s.extend_from_slice(b"echo @@versions; ");
    for item in items {
        let Some(version_arg) = &item.version_arg else { continue };
        let arg = shell_quote(version_arg.as_bytes());
        for program in &item.programs {
            let q = shell_quote(program.as_bytes());
            for piece in [
                &b"if command -v "[..],
                &q,
                b" >/dev/null; then v=$(",
                &q,
                b" ",
                &arg,
                b" 2>&1 | head -n 1); printf '%s\\t%s\\t%s\\n' ",
                &q,
                b" \"$(command -v ",
                &q,
                b")\" \"$v\"; fi; ",
            ] {
                s.extend_from_slice(piece);
            }
        }
    }
    s.extend_from_slice(b"echo @@path; for p in");
    let mut seen: Vec<&[u8]> = Vec::new();
    for item in items {
        for program in &item.programs {
            let program = program.as_bytes();
            if seen.contains(&program) {
                continue;
            }
            seen.push(program);
            s.push(b' ');
            s.extend_from_slice(&shell_quote(program));
        }
    }
    s.extend_from_slice(b"; do printf '%s\\t%s\\n' \"$p\" \"$(command -v \"$p\")\"; done; echo @@end");
    s
}

/// The sections of the output ("@@<name>" lines): (name, text), a later
/// section of the same name replacing an earlier one
fn sections(text: &[u8]) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
    let mut current: Option<(Vec<u8>, Vec<u8>)> = None;
    let close = |out: &mut Vec<(Vec<u8>, Vec<u8>)>, sec: Option<(Vec<u8>, Vec<u8>)>| {
        if let Some((name, body)) = sec {
            out.retain(|(n, _)| *n != name);
            out.push((name, body));
        }
    };
    for line in c_text(text).split(|&c| c == b'\n') {
        if let Some(name) = line.strip_prefix(b"@@") {
            let done = current.take();
            close(&mut out, done);
            current = Some((strip(name).to_vec(), Vec::new()));
        } else if let Some((_, body)) = current.as_mut() {
            body.extend_from_slice(line);
            body.push(b'\n');
        }
    }
    close(&mut out, current);
    out
}

fn lookup<'a>(sec: &'a [(Vec<u8>, Vec<u8>)], name: &[u8]) -> Option<&'a [u8]> {
    sec.iter().find(|(n, _)| n == name).map(|(_, t)| t.as_slice())
}

/// Text of a section, trimmed; none when missing or blank
fn section_text(sec: &[(Vec<u8>, Vec<u8>)], name: &[u8]) -> Option<Vec<u8>> {
    lookup(sec, name).map(strip).filter(|t| !t.is_empty()).map(<[u8]>::to_vec)
}

impl DiagItem {
    /// The programs of a compiler item in the "@@versions" lines (program, path,
    /// version line, tab-separated)
    fn remote_tools(&self, versions: Option<&[u8]>) -> Option<Vec<u8>> {
        let mut s = Vec::new();
        let lines: Vec<&[u8]> = versions.unwrap_or_default().split(|&c| c == b'\n').collect();
        for program in self.programs.iter().map(|p| p.as_bytes()) {
            for line in &lines {
                let mut f = line.splitn(3, |&c| c == b'\t');
                let (Some(name), Some(path)) = (f.next(), f.next()) else { continue };
                if !path.is_empty() && name == program {
                    append_tool(&mut s, name, path, f.next());
                    break;
                }
            }
        }
        (!s.is_empty()).then_some(s)
    }
}

/// Sets the items from the output of diagnostics_remote_command(); the
/// os-release text of the machine
pub fn diagnostics_remote_apply(items: &mut [DiagItem], output: &[u8]) -> Option<Vec<u8>> {
    let sec = sections(output);
    // program -> path (absent or "" when missing); a later line replaces
    let mut paths: Vec<(&[u8], Vec<u8>)> = Vec::new();
    for line in lookup(&sec, b"path").unwrap_or_default().split(|&c| c == b'\n') {
        let Some(tab) = line.iter().position(|&c| c == b'\t') else { continue };
        let program = &line[..tab];
        let path = strip(&line[tab + 1..]).to_vec();
        paths.retain(|(p, _)| *p != program);
        paths.push((program, path));
    }
    let find = section_text(&sec, b"find");
    let jupyter = section_text(&sec, b"jupyter");
    let versions = lookup(&sec, b"versions");
    for item in items.iter_mut() {
        if item.section == DiagSection::Connection {
            continue;
        }
        item.found = None;
        let id = item.id.as_bytes();
        let found = if item.version_arg.is_some() {
            item.remote_tools(versions)
        } else if id == b"find" {
            find.as_deref().filter(|f| f.windows(3).any(|w| w == b"GNU")).map(<[u8]>::to_vec)
        } else if id == b"jupyter" {
            jupyter.clone()
        } else {
            let found = item.programs.iter().find_map(|p| {
                paths
                    .iter()
                    .find(|(q, _)| *q == p.as_bytes())
                    .map(|(_, path)| path.as_slice())
                    .filter(|path| !path.is_empty())
            });
            found.map(<[u8]>::to_vec)
        };
        item.found = found.map(|f| crate::glib::lossy(&f));
        item.checked = true;
    }
    section_text(&sec, b"os")
}

/// Value of key in os_release, unquoted
fn os_value(os_release: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    for line in c_text(os_release).split(|&c| c == b'\n') {
        let start = line.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(line.len());
        let line = &line[start..];
        if !line.starts_with(key) || line.get(key.len()) != Some(&b'=') {
            continue;
        }
        let v = strip(&line[key.len() + 1..]);
        let len = v.len();
        if len >= 2 && (v[0] == b'"' || v[0] == b'\'') && v[len - 1] == v[0] {
            return Some(v[1..len - 1].to_vec());
        }
        return Some(v.to_vec());
    }
    None
}

/// Package manager of one os-release id ("ubuntu", "rhel"...)
fn family_of_id(id: &[u8]) -> PackageFamily {
    const IDS: &[(&[u8], PackageFamily)] = &[
        (b"debian", PackageFamily::Apt),
        (b"ubuntu", PackageFamily::Apt),
        (b"linuxmint", PackageFamily::Apt),
        (b"pop", PackageFamily::Apt),
        (b"raspbian", PackageFamily::Apt),
        (b"fedora", PackageFamily::Dnf),
        (b"rhel", PackageFamily::Dnf),
        (b"centos", PackageFamily::Dnf),
        (b"rocky", PackageFamily::Dnf),
        (b"almalinux", PackageFamily::Dnf),
        (b"arch", PackageFamily::Pacman),
        (b"manjaro", PackageFamily::Pacman),
        (b"endeavouros", PackageFamily::Pacman),
        (b"suse", PackageFamily::Zypper),
        (b"opensuse", PackageFamily::Zypper),
        (b"alpine", PackageFamily::Apk),
    ];
    let id = c_text(id);
    if let Some((_, f)) = IDS.iter().find(|(i, _)| i.eq_ignore_ascii_case(id)) {
        return *f;
    }
    if id.len() >= 8 && id[..8].eq_ignore_ascii_case(b"opensuse") {
        return PackageFamily::Zypper;
    }
    PackageFamily::Unknown
}

fn family(os_release: &[u8]) -> PackageFamily {
    if let Some(f) = os_value(os_release, b"ID").map(|id| family_of_id(&id)).filter(|&f| f != PackageFamily::Unknown) {
        return f;
    }
    let like = os_value(os_release, b"ID_LIKE").unwrap_or_default();
    like.split(|&c| c == b' ')
        .filter(|i| !i.is_empty())
        .map(family_of_id)
        .find(|&f| f != PackageFamily::Unknown)
        .unwrap_or(PackageFamily::Unknown)
}

/// The package manager of an os-release text (DiagFamily)
pub fn diagnostics_family(os_release: &[u8]) -> PackageFamily {
    family(os_release)
}

/// The package manager of this computer (DiagFamily)
pub fn diagnostics_local_family() -> PackageFamily {
    #[cfg(target_os = "macos")]
    {
        PackageFamily::Brew
    }
    #[cfg(not(target_os = "macos"))]
    {
        let text = std::fs::read("/etc/os-release").or_else(|_| std::fs::read("/usr/lib/os-release")).ok();
        text.map_or(PackageFamily::Unknown, |t| family(&t))
    }
}

/// The name of the system of an os-release text
pub fn diagnostics_os_name(os_release: &[u8]) -> Option<Vec<u8>> {
    os_value(os_release, b"PRETTY_NAME").filter(|n| !n.is_empty()).or_else(|| os_value(os_release, b"NAME"))
}

fn packages_of(key: &[u8]) -> Option<&'static Packages> {
    PACKAGES.iter().find(|p| p.key.as_bytes() == key)
}

/// Command installing p on family (its package, else the command for any
/// system)
fn packages_command(p: Option<&Packages>, family: PackageFamily) -> Option<String> {
    let p = p?;
    let (package, command) = match family {
        PackageFamily::Apt => (p.apt, "sudo apt install"),
        PackageFamily::Dnf => (p.dnf, "sudo dnf install"),
        PackageFamily::Pacman => (p.pacman, "sudo pacman -S"),
        PackageFamily::Zypper => (p.zypper, "sudo zypper install"),
        PackageFamily::Apk => (p.apk, "sudo apk add"),
        PackageFamily::Brew => (p.brew, "brew install"),
        _ => (None, ""),
    };
    match package {
        Some(package) => Some(format!("{command} {package}")),
        None => p.any.map(str::to_string),
    }
}

impl DiagItem {
    /// The command installing a missing item on a system of family
    pub fn install_command(&self, family: PackageFamily) -> Option<String> {
        if self.found.is_some() {
            return None;
        }
        let command = if self.section != DiagSection::LangServers {
            packages_command(packages_of(self.id.as_bytes()), family)
        } else {
            // The first server that has an install command
            self.programs.iter().find_map(|p| packages_command(packages_of(p.as_bytes()), family))
        };
        command.map(|c| c.to_string())
    }
}

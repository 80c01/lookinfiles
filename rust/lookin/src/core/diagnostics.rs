//! Checks of the libraries and programs LookinFiles uses
//! (src/core/diagnostics.h): what this build has (the `have_*` cfgs), the
//! programs in PATH and their versions, the same on a remote machine through
//! one shell command, and the command installing what is missing.

use crate::gettext::{tr, N_};
use crate::glib::{self, cstr, cstring, g_ptr_array_new_with_free_func, g_strfreev_notify, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

/// DiagSection (diagnostics.h)
const SECTION_CONNECTION: c_int = 0;
const SECTION_BUILT_IN: c_int = 1;
const SECTION_PROGRAMS: c_int = 2;
const SECTION_COMPILERS: c_int = 3;
const SECTION_LANG_SERVERS: c_int = 4;

/// DiagFamily (diagnostics.h)
const FAMILY_UNKNOWN: c_int = 0;
const FAMILY_APT: c_int = 1;
const FAMILY_DNF: c_int = 2;
const FAMILY_PACMAN: c_int = 3;
const FAMILY_ZYPPER: c_int = 4;
const FAMILY_APK: c_int = 5;
const FAMILY_BREW: c_int = 6;

/// DiagItem (diagnostics.h)
#[repr(C)]
pub struct DiagItem {
    pub id: *mut c_char,
    pub section: c_int,
    pub feature: *mut c_char,
    pub programs: *mut *mut c_char,
    pub version_arg: *mut c_char,
    pub found: *mut c_char,
    pub checked: Gboolean,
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
const fn pk(key: &'static str, apt: Option<&'static str>, dnf: Option<&'static str>, pacman: Option<&'static str>, zypper: Option<&'static str>, apk: Option<&'static str>, brew: Option<&'static str>, any: Option<&'static str>) -> Packages {
    Packages { key, apt, dnf, pacman, zypper, apk, brew, any }
}

const N: Option<&str> = None;

const fn s(v: &'static str) -> Option<&'static str> {
    Some(v)
}

static PACKAGES: &[Packages] = &[
    // Built-in libraries: the development packages the build looks for
    pk("vte", s("libvte-2.91-gtk4-dev"), s("vte291-gtk4-devel"), s("vte4"), N, N, N, N),
    pk("gtksourceview", s("libgtksourceview-5-dev"), s("gtksourceview5-devel"), s("gtksourceview5"), s("gtksourceview5-devel"), s("gtksourceview5-dev"), s("gtksourceview5"), N),
    pk("poppler", s("libpoppler-glib-dev"), s("poppler-glib-devel"), s("poppler-glib"), N, s("poppler-dev"), s("poppler"), N),
    pk("sqlite", s("libsqlite3-dev"), s("sqlite-devel"), s("sqlite"), s("sqlite3-devel"), s("sqlite-dev"), s("sqlite"), N),
    pk("libarchive", s("libarchive-dev"), s("libarchive-devel"), s("libarchive"), s("libarchive-devel"), s("libarchive-dev"), s("libarchive"), N),
    pk("zstd", s("libzstd-dev"), s("libzstd-devel"), s("zstd"), s("libzstd-devel"), s("zstd-dev"), s("zstd"), N),
    pk("libjpeg", s("libjpeg-dev"), s("libjpeg-turbo-devel"), s("libjpeg-turbo"), s("libjpeg8-devel"), s("libjpeg-turbo-dev"), s("jpeg-turbo"), N),
    pk("webp", s("libwebp-dev"), s("libwebp-devel"), s("libwebp"), s("libwebp-devel"), s("libwebp-dev"), s("webp"), N),
    pk("webkit", s("libwebkitgtk-6.0-dev"), s("webkitgtk6.0-devel"), s("webkitgtk-6.0"), N, N, N, N),
    pk("gstreamer", s("libgstreamer-plugins-base1.0-dev"), s("gstreamer1-plugins-base-devel"), s("gst-plugins-base-libs"), s("gstreamer-plugins-base-devel"), s("gst-plugins-base-dev"), s("gst-plugins-base"), N),
    pk("libssh", s("libssh-dev"), s("libssh-devel"), s("libssh"), s("libssh-devel"), s("libssh-dev"), s("libssh"), N),
    // Programs
    pk("ctags", s("universal-ctags"), s("ctags"), s("ctags"), s("ctags"), s("ctags"), s("universal-ctags"), N),
    pk("latex", s("latexmk texlive-latex-recommended"), s("latexmk"), s("texlive-binextra texlive-latex"), s("texlive-latexmk"), s("texlive"), s("tectonic"), N),
    pk("gs", s("ghostscript"), s("ghostscript"), s("ghostscript"), s("ghostscript"), s("ghostscript"), s("ghostscript"), N),
    pk("dvips", s("texlive-binaries"), s("texlive-dvips"), s("texlive-basic"), s("texlive-dvips"), s("texlive"), N, N),
    pk("ssh", s("openssh-client"), s("openssh-clients"), s("openssh"), s("openssh-clients"), s("openssh-client"), N, N),
    pk("python", s("python3"), s("python3"), s("python"), s("python3"), s("python3"), s("python"), N),
    pk("jupyter", s("python3-ipykernel python3-jupyter-client"), s("python3-ipykernel"), s("python-ipykernel"), N, N, N, s("pip install jupyter_client ipykernel")),
    pk("git", s("git"), s("git"), s("git"), s("git"), s("git"), s("git"), N),
    pk("find", s("findutils"), s("findutils"), s("findutils"), s("findutils"), s("findutils"), N, N),
    pk("grep", s("grep"), s("grep"), s("grep"), s("grep"), s("grep"), N, N),
    // Compilers and build tools
    pk("c", s("build-essential"), s("gcc gcc-c++"), s("base-devel"), s("gcc gcc-c++"), s("build-base"), N, N),
    pk("make", s("make"), s("make"), s("make"), s("make"), s("make"), s("make"), N),
    pk("cmake", s("cmake"), s("cmake"), s("cmake"), s("cmake"), s("cmake"), s("cmake"), N),
    pk("meson", s("meson ninja-build"), s("meson ninja-build"), s("meson ninja"), s("meson ninja"), s("meson"), s("meson"), N),
    pk("rust", s("cargo"), s("cargo"), s("rust"), s("cargo"), s("cargo"), s("rust"), N),
    pk("go", s("golang-go"), s("golang"), s("go"), s("go"), s("go"), s("go"), N),
    pk("java", s("default-jdk"), s("java-latest-openjdk-devel"), s("jdk-openjdk"), N, N, s("openjdk"), N),
    pk("dotnet", s("dotnet-sdk-8.0"), s("dotnet-sdk-8.0"), s("dotnet-sdk"), N, N, N, N),
    pk("node", s("nodejs npm"), s("nodejs npm"), s("nodejs npm"), s("nodejs npm"), s("nodejs npm"), s("node"), N),
    // Language servers, by program
    pk("clangd", s("clangd"), s("clang-tools-extra"), s("clang"), N, s("clang-extra-tools"), s("llvm"), N),
    pk("pylsp", s("python3-pylsp"), s("python3-lsp-server"), s("python-lsp-server"), N, N, N, s("pipx install python-lsp-server")),
    pk("pyright-langserver", N, N, s("pyright"), N, N, s("pyright"), s("npm install -g pyright")),
    pk("jedi-language-server", N, N, N, N, N, N, s("pipx install jedi-language-server")),
    pk("typescript-language-server", N, N, s("typescript-language-server"), N, N, s("typescript-language-server"), s("npm install -g typescript-language-server typescript")),
    pk("bash-language-server", N, N, s("bash-language-server"), N, N, s("bash-language-server"), s("npm install -g bash-language-server")),
    pk("gopls", s("gopls"), s("golang-x-tools-gopls"), s("gopls"), N, N, s("gopls"), s("go install golang.org/x/tools/gopls@latest")),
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

/// What is checked where
const WHERE_LOCAL: u8 = 1;
const WHERE_REMOTE: u8 = 2;
const WHERE_BOTH: u8 = 3;

struct Check {
    id: &'static str,
    section: c_int,
    feature: &'static CStr,
    programs: &'static [&'static str], // none: built in, or a check of its own (jupyter, find)
    place: u8,
    version_arg: Option<&'static str>, // compilers: what prints their version
}

const fn ck(id: &'static str, section: c_int, feature: &'static CStr, programs: &'static [&'static str], place: u8, version_arg: Option<&'static str>) -> Check {
    Check { id, section, feature, programs, place, version_arg }
}

static CHECKS: &[Check] = &[
    ck("vte", SECTION_BUILT_IN, N_(c"Embedded terminal"), &[], WHERE_LOCAL, None),
    ck("gtksourceview", SECTION_BUILT_IN, N_(c"Syntax highlighting in the editor"), &[], WHERE_LOCAL, None),
    ck("poppler", SECTION_BUILT_IN, N_(c"PDF preview"), &[], WHERE_LOCAL, None),
    ck("sqlite", SECTION_BUILT_IN, N_(c"Database preview"), &[], WHERE_LOCAL, None),
    ck("libarchive", SECTION_BUILT_IN, N_(c"7z, RAR, xz, zstd and ISO archives"), &[], WHERE_LOCAL, None),
    ck("zstd", SECTION_BUILT_IN, N_(c"Zstandard pages of Parquet files"), &[], WHERE_LOCAL, None),
    ck("libjpeg", SECTION_BUILT_IN, N_(c"Fast JPEG photo preview"), &[], WHERE_LOCAL, None),
    ck("webp", SECTION_BUILT_IN, N_(c"Animated WebP pictures"), &[], WHERE_LOCAL, None),
    ck("webkit", SECTION_BUILT_IN, N_(c"Browser tabs"), &[], WHERE_LOCAL, None),
    ck("gstreamer", SECTION_BUILT_IN, N_(c"Audio and subtitle tracks of videos"), &[], WHERE_LOCAL, None),
    ck("libssh", SECTION_BUILT_IN, N_(c"Shared SSH connections (libssh)"), &[], WHERE_LOCAL, None),
    ck("ctags", SECTION_PROGRAMS, N_(c"Code outline and Go to Definition without a language server"), &["ctags", "universal-ctags", "ctags-universal"], WHERE_LOCAL, None),
    ck("latex", SECTION_PROGRAMS, N_(c"LaTeX builds"), &["latexmk", "tectonic", "pdflatex"], WHERE_LOCAL, None),
    ck("gs", SECTION_PROGRAMS, N_(c"PostScript and EPS preview"), &["gs"], WHERE_LOCAL, None),
    ck("dvips", SECTION_PROGRAMS, N_(c"DVI preview"), &["dvips"], WHERE_LOCAL, None),
    ck("ssh", SECTION_PROGRAMS, N_(c"Remote machines"), &["ssh"], WHERE_LOCAL, None),
    ck("python", SECTION_PROGRAMS, N_(c"Python for Jupyter notebooks"), &["python3", "python"], WHERE_BOTH, None),
    ck("jupyter", SECTION_PROGRAMS, N_(c"Running notebook cells (jupyter_client, ipykernel)"), &[], WHERE_BOTH, None),
    ck("git", SECTION_PROGRAMS, N_(c"Git tab and Git badges"), &["git"], WHERE_REMOTE, None),
    ck("grep", SECTION_PROGRAMS, N_(c"Search in files"), &["grep"], WHERE_REMOTE, None),
    ck("find", SECTION_PROGRAMS, N_(c"Deep Search, Disk Usage and the Git tab (GNU find)"), &[], WHERE_REMOTE, None),
    ck("c", SECTION_COMPILERS, N_(c"C and C++"), &["gcc", "clang"], WHERE_BOTH, Some("--version")),
    ck("make", SECTION_COMPILERS, N_(c"Make"), &["make"], WHERE_BOTH, Some("--version")),
    ck("cmake", SECTION_COMPILERS, N_(c"CMake"), &["cmake"], WHERE_BOTH, Some("--version")),
    ck("meson", SECTION_COMPILERS, N_(c"Meson and Ninja"), &["meson", "ninja"], WHERE_BOTH, Some("--version")),
    ck("rust", SECTION_COMPILERS, N_(c"Rust (Cargo)"), &["cargo", "rustc"], WHERE_BOTH, Some("--version")),
    ck("go", SECTION_COMPILERS, N_(c"Go"), &["go"], WHERE_BOTH, Some("version")),
    ck("java", SECTION_COMPILERS, N_(c"Java (JDK)"), &["javac"], WHERE_BOTH, Some("-version")),
    ck("dotnet", SECTION_COMPILERS, N_(c".NET (C#)"), &["dotnet"], WHERE_BOTH, Some("--version")),
    ck("node", SECTION_COMPILERS, N_(c"Node.js (npm)"), &["node", "npm"], WHERE_BOTH, Some("--version")),
];

extern "C" {
    fn g_ptr_array_add(array: *mut GPtrArray, data: *mut c_void);
    fn g_malloc0(n: usize) -> *mut c_void;
    fn g_shell_parse_argv(command: *const c_char, argc: *mut c_int, argv: *mut *mut *mut c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_shell_quote(s: *const c_char) -> *mut c_char;
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
    fn g_spawn_sync(dir: *const c_char, argv: *mut *mut c_char, envp: *mut *mut c_char, flags: c_int, setup: *mut c_void, data: *mut c_void, out: *mut *mut c_char, err: *mut *mut c_char, status: *mut c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_spawn_check_wait_status(status: c_int, error: *mut *mut c_void) -> Gboolean;
}

/// G_SPAWN_STDOUT_TO_DEV_NULL, G_SPAWN_STDERR_TO_DEV_NULL
const SPAWN_STDOUT_TO_DEV_NULL: c_int = 1 << 3;
const SPAWN_STDERR_TO_DEV_NULL: c_int = 1 << 4;

/// A NULL-terminated vector of strings for C (g_strfreev)
fn strv(items: &[&[u8]]) -> *mut *mut c_char {
    // SAFETY: room for the pointers and the NULL
    unsafe {
        let v = g_malloc0((items.len() + 1) * std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;
        for (i, s) in items.iter().enumerate() {
            *v.add(i) = strdup(s);
        }
        v
    }
}

/// The strings of a NULL-terminated vector
unsafe fn strv_items<'a>(v: *const *mut c_char) -> Vec<&'a [u8]> {
    let mut out = Vec::new();
    if v.is_null() {
        return out;
    }
    let mut i = 0;
    while !(*v.add(i)).is_null() {
        out.push(cstr(*v.add(i)).unwrap_or_default());
        i += 1;
    }
    out
}

unsafe extern "C" fn item_free(data: *mut c_void) {
    let item = data as *mut DiagItem;
    glib::g_free((*item).id.cast());
    glib::g_free((*item).feature.cast());
    g_strfreev_notify((*item).programs as *mut c_void);
    glib::g_free((*item).version_arg.cast());
    glib::g_free((*item).found.cast());
    glib::g_free(item.cast());
}

unsafe fn item_new(id: &[u8], section: c_int, feature: *const c_char) -> *mut DiagItem {
    let item = g_malloc0(std::mem::size_of::<DiagItem>()) as *mut DiagItem;
    (*item).id = strdup(id);
    (*item).section = section;
    (*item).feature = glib::g_strdup(feature);
    item
}

fn opt_strdup(s: Option<&[u8]>) -> *mut c_char {
    s.map_or(null_mut(), strdup)
}

/// # Safety
/// No requirement.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_items(remote: Gboolean) -> *mut GPtrArray {
    let items = diagnostics_items_empty();
    let place = if remote != 0 { WHERE_REMOTE } else { WHERE_LOCAL };
    for c in CHECKS.iter().filter(|c| c.place & place != 0) {
        let item = item_new(c.id.as_bytes(), c.section, c.feature.as_ptr());
        if !c.programs.is_empty() {
            let programs: Vec<&[u8]> = c.programs.iter().map(|p| p.as_bytes()).collect();
            (*item).programs = strv(&programs);
        }
        (*item).version_arg = opt_strdup(c.version_arg.map(str::as_bytes));
        g_ptr_array_add(items, item.cast());
    }
    items
}

#[no_mangle]
pub extern "C" fn diagnostics_items_empty() -> *mut GPtrArray {
    // SAFETY: a new array freeing DiagItems
    unsafe { g_ptr_array_new_with_free_func(Some(item_free)) }
}

/// # Safety
/// `items` is NULL or an array of diagnostics_items(); the strings are NULL
/// or C strings.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_add_info(items: *mut GPtrArray, section: c_int, id: *const c_char, feature: *const c_char, detail: *const c_char) {
    if items.is_null() || id.is_null() || feature.is_null() {
        return;
    }
    let item = item_new(cstr(id).unwrap_or_default(), section, feature);
    (*item).found = strdup(cstr(detail).unwrap_or_default());
    (*item).checked = 1;
    g_ptr_array_add(items, item.cast());
}

/// # Safety
/// `items` is an array of diagnostics_items(); `key` and `language` C
/// strings; `lines` NULL or a NULL-terminated vector.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_add_lang_server(items: *mut GPtrArray, key: *const c_char, language: *const c_char, lines: *mut *mut c_char) {
    let lines = strv_items(lines);
    if lines.is_empty() {
        return;
    }
    let mut programs: Vec<Vec<u8>> = Vec::new();
    for line in lines {
        let mut argv: *mut *mut c_char = null_mut();
        let line = cstring(line);
        if g_shell_parse_argv(line.as_ptr(), null_mut(), &mut argv, null_mut()) == 0 {
            continue;
        }
        let first = cstr(*argv).unwrap_or_default().to_vec();
        if !programs.contains(&first) {
            programs.push(first);
        }
        g_strfreev_notify(argv as *mut c_void);
    }
    if programs.is_empty() {
        return;
    }
    let id = [&b"lsp-"[..], cstr(key).unwrap_or_default()].concat();
    let item = item_new(&id, SECTION_LANG_SERVERS, language);
    let programs: Vec<&[u8]> = programs.iter().map(Vec::as_slice).collect();
    (*item).programs = strv(&programs);
    g_ptr_array_add(items, item.cast());
}

unsafe fn items_of<'a>(items: *mut GPtrArray) -> &'a [*mut DiagItem] {
    if items.is_null() {
        &[]
    } else {
        glib::ptr_array_items::<DiagItem>(items)
    }
}

/// # Safety
/// `items` is NULL or an array of diagnostics_items(); `id` NULL or a C
/// string.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_find(items: *mut GPtrArray, id: *const c_char) -> *mut DiagItem {
    let Some(id) = cstr(id) else { return null_mut() };
    items_of(items).iter().copied().find(|&item| cstr((*item).id) == Some(id)).unwrap_or(null_mut())
}

/// Whether this build has the library of a built-in item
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

/// The first of programs in PATH, or NULL
unsafe fn first_in_path(programs: &[&[u8]]) -> *mut c_char {
    for p in programs {
        let path = g_find_program_in_path(cstring(p).as_ptr());
        if !path.is_null() {
            return path;
        }
    }
    null_mut()
}

const KERNEL_IMPORT: &str = "import jupyter_client, ipykernel";

/// The Python of this computer that has the kernel modules, or NULL
unsafe fn local_kernel_python() -> *mut c_char {
    let python = first_in_path(&[b"python3", b"python"]);
    if python.is_null() {
        return null_mut();
    }
    let c = cstring(b"-c");
    let import = cstring(KERNEL_IMPORT.as_bytes());
    let mut argv = [python, c.as_ptr().cast_mut(), import.as_ptr().cast_mut(), null_mut()];
    let mut status = 0;
    if g_spawn_sync(null(), argv.as_mut_ptr(), null_mut(), SPAWN_STDOUT_TO_DEV_NULL | SPAWN_STDERR_TO_DEV_NULL, null_mut(), null_mut(), null_mut(), null_mut(), &mut status, null_mut()) == 0
        || g_spawn_check_wait_status(status, null_mut()) == 0
    {
        glib::g_free(python.cast());
        return null_mut();
    }
    python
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

/// # Safety
/// `line` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_parse_version(line: *const c_char) -> *mut c_char {
    opt_strdup(cstr(line).and_then(parse_version).as_deref())
}

/// The build tool of a file name ("*.ext" patterns or whole names)
fn build_tool_of(name: &[u8]) -> Option<&'static CStr> {
    const TOOLS: &[(&[u8], &CStr)] = &[
        (b"*.c", c"c"), (b"*.h", c"c"), (b"*.cc", c"c"), (b"*.cpp", c"c"), (b"*.cxx", c"c"), (b"*.hpp", c"c"), (b"*.hh", c"c"), (b"*.m", c"c"),
        (b"Makefile", c"make"), (b"makefile", c"make"), (b"GNUmakefile", c"make"), (b"*.mk", c"make"),
        (b"CMakeLists.txt", c"cmake"), (b"*.cmake", c"cmake"), (b"meson.build", c"meson"),
        (b"*.rs", c"rust"), (b"Cargo.toml", c"rust"), (b"*.go", c"go"), (b"go.mod", c"go"),
        (b"*.java", c"java"), (b"pom.xml", c"java"), (b"build.gradle", c"java"), (b"*.cs", c"dotnet"),
        (b"*.csproj", c"dotnet"), (b"*.sln", c"dotnet"), (b"*.fs", c"dotnet"), (b"package.json", c"node"),
        (b"*.js", c"node"), (b"*.mjs", c"node"), (b"*.cjs", c"node"), (b"*.ts", c"node"),
        (b"*.jsx", c"node"), (b"*.tsx", c"node"),
    ];
    let dot = name.iter().rposition(|&c| c == b'.');
    TOOLS.iter().find(|(p, _)| if p[0] == b'*' { dot.is_some_and(|d| d != 0 && name[d..] == p[1..]) } else { name == *p }).map(|(_, id)| *id)
}

/// # Safety
/// `name` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_build_tool_of(name: *const c_char) -> *const c_char {
    cstr(name).and_then(build_tool_of).map_or(null(), CStr::as_ptr)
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

/// Every program of a compiler item found in PATH, with its version, or NULL
unsafe fn local_tools(item: &DiagItem) -> *mut c_char {
    let mut s = Vec::new();
    for program in strv_items(item.programs) {
        let path = g_find_program_in_path(cstring(program).as_ptr());
        if path.is_null() {
            continue;
        }
        let mut argv = [path, item.version_arg, null_mut()];
        let (mut out, mut err) = (null_mut(), null_mut());
        let mut line = None;
        if g_spawn_sync(null(), argv.as_mut_ptr(), null_mut(), 0, null_mut(), null_mut(), &mut out, &mut err, null_mut(), null_mut()) != 0 {
            line = first_line(cstr(out).unwrap_or_default());
            if line.is_none() {
                line = first_line(cstr(err).unwrap_or_default()); // javac -version before Java 9
            }
        }
        append_tool(&mut s, program, cstr(path).unwrap_or_default(), line.as_deref());
        glib::g_free(out.cast());
        glib::g_free(err.cast());
        glib::g_free(path.cast());
    }
    if s.is_empty() {
        null_mut()
    } else {
        strdup(&s)
    }
}

/// # Safety
/// `items` is NULL or an array of diagnostics_items().
#[no_mangle]
pub unsafe extern "C" fn diagnostics_check_local(items: *mut GPtrArray) {
    for &item in items_of(items) {
        let item = &mut *item;
        if item.section == SECTION_CONNECTION {
            continue;
        }
        glib::g_free(item.found.cast());
        item.found = null_mut();
        let id = cstr(item.id).unwrap_or_default();
        item.found = if item.section == SECTION_BUILT_IN {
            if built_in(id) {
                strdup(tr("built in").to_bytes())
            } else {
                null_mut()
            }
        } else if id == b"jupyter" {
            local_kernel_python()
        } else if !item.version_arg.is_null() {
            local_tools(item)
        } else {
            first_in_path(&strv_items(item.programs))
        };
        item.checked = 1;
    }
}

/// g_shell_quote() of bytes
unsafe fn shell_quote(s: &[u8]) -> Vec<u8> {
    glib::take(g_shell_quote(cstring(s).as_ptr())).unwrap_or_default()
}

/// # Safety
/// `items` is NULL or an array of diagnostics_items().
#[no_mangle]
pub unsafe extern "C" fn diagnostics_remote_command(items: *mut GPtrArray) -> *mut c_char {
    let mut s: Vec<u8> = b"exec 2>/dev/null; LC_ALL=C; export LC_ALL; echo @@os; cat /etc/os-release || cat /usr/lib/os-release; echo @@find; find --version | head -n 1; echo @@jupyter; for p in python3 python; do if command -v $p >/dev/null; then ".to_vec();
    s.extend_from_slice(format!("$p -c '{KERNEL_IMPORT}' && command -v $p; break; fi; done; ").as_bytes());
    s.extend_from_slice(b"echo @@versions; ");
    for &item in items_of(items) {
        let item = &*item;
        let Some(version_arg) = cstr(item.version_arg) else { continue };
        let arg = shell_quote(version_arg);
        for program in strv_items(item.programs) {
            let q = shell_quote(program);
            for piece in [&b"if command -v "[..], &q, b" >/dev/null; then v=$(", &q, b" ", &arg, b" 2>&1 | head -n 1); printf '%s\\t%s\\t%s\\n' ", &q, b" \"$(command -v ", &q, b")\" \"$v\"; fi; "] {
                s.extend_from_slice(piece);
            }
        }
    }
    s.extend_from_slice(b"echo @@path; for p in");
    let mut seen: Vec<&[u8]> = Vec::new();
    for &item in items_of(items) {
        for program in strv_items((*item).programs) {
            if seen.contains(&program) {
                continue;
            }
            seen.push(program);
            s.push(b' ');
            s.extend_from_slice(&shell_quote(program));
        }
    }
    s.extend_from_slice(b"; do printf '%s\\t%s\\n' \"$p\" \"$(command -v \"$p\")\"; done; echo @@end");
    strdup(&s)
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

/// The programs of a compiler item in the "@@versions" lines (program, path,
/// version line, tab-separated), or NULL
unsafe fn remote_tools(item: &DiagItem, versions: Option<&[u8]>) -> *mut c_char {
    let mut s = Vec::new();
    let lines: Vec<&[u8]> = versions.unwrap_or_default().split(|&c| c == b'\n').collect();
    for program in strv_items(item.programs) {
        for line in &lines {
            let mut f = line.splitn(3, |&c| c == b'\t');
            let (Some(name), Some(path)) = (f.next(), f.next()) else { continue };
            if !path.is_empty() && name == program {
                append_tool(&mut s, name, path, f.next());
                break;
            }
        }
    }
    if s.is_empty() {
        null_mut()
    } else {
        strdup(&s)
    }
}

/// # Safety
/// `items` is NULL or an array of diagnostics_items(); `output` NULL or a C
/// string; `os_release` NULL or where to put a string to g_free.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_remote_apply(items: *mut GPtrArray, output: *const c_char, os_release: *mut *mut c_char) {
    let sec = sections(cstr(output).unwrap_or_default());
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
    for &item in items_of(items) {
        let item = &mut *item;
        if item.section == SECTION_CONNECTION {
            continue;
        }
        glib::g_free(item.found.cast());
        item.found = null_mut();
        let id = cstr(item.id).unwrap_or_default();
        if !item.version_arg.is_null() {
            item.found = remote_tools(item, versions);
        } else if id == b"find" {
            if let Some(f) = find.as_deref().filter(|f| f.windows(3).any(|w| w == b"GNU")) {
                item.found = strdup(f);
            }
        } else if id == b"jupyter" {
            item.found = opt_strdup(jupyter.as_deref());
        } else {
            let found = strv_items(item.programs).into_iter().find_map(|p| paths.iter().find(|(q, _)| *q == p).map(|(_, path)| path.as_slice()).filter(|path| !path.is_empty()));
            item.found = opt_strdup(found);
        }
        item.checked = 1;
    }
    if !os_release.is_null() {
        *os_release = opt_strdup(section_text(&sec, b"os").as_deref());
    }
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
fn family_of_id(id: &[u8]) -> c_int {
    const IDS: &[(&[u8], c_int)] = &[
        (b"debian", FAMILY_APT), (b"ubuntu", FAMILY_APT), (b"linuxmint", FAMILY_APT), (b"pop", FAMILY_APT), (b"raspbian", FAMILY_APT),
        (b"fedora", FAMILY_DNF), (b"rhel", FAMILY_DNF), (b"centos", FAMILY_DNF), (b"rocky", FAMILY_DNF), (b"almalinux", FAMILY_DNF),
        (b"arch", FAMILY_PACMAN), (b"manjaro", FAMILY_PACMAN), (b"endeavouros", FAMILY_PACMAN),
        (b"suse", FAMILY_ZYPPER), (b"opensuse", FAMILY_ZYPPER), (b"alpine", FAMILY_APK),
    ];
    let id = c_text(id);
    if let Some((_, f)) = IDS.iter().find(|(i, _)| i.eq_ignore_ascii_case(id)) {
        return *f;
    }
    if id.len() >= 8 && id[..8].eq_ignore_ascii_case(b"opensuse") {
        return FAMILY_ZYPPER;
    }
    FAMILY_UNKNOWN
}

fn family(os_release: &[u8]) -> c_int {
    if let Some(f) = os_value(os_release, b"ID").map(|id| family_of_id(&id)).filter(|&f| f != FAMILY_UNKNOWN) {
        return f;
    }
    let like = os_value(os_release, b"ID_LIKE").unwrap_or_default();
    like.split(|&c| c == b' ').filter(|i| !i.is_empty()).map(family_of_id).find(|&f| f != FAMILY_UNKNOWN).unwrap_or(FAMILY_UNKNOWN)
}

/// # Safety
/// `os_release` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_family(os_release: *const c_char) -> c_int {
    cstr(os_release).map_or(FAMILY_UNKNOWN, family)
}

#[no_mangle]
pub extern "C" fn diagnostics_local_family() -> c_int {
    #[cfg(target_os = "macos")]
    {
        FAMILY_BREW
    }
    #[cfg(not(target_os = "macos"))]
    {
        let text = std::fs::read("/etc/os-release").or_else(|_| std::fs::read("/usr/lib/os-release")).ok();
        text.map_or(FAMILY_UNKNOWN, |t| family(&t))
    }
}

/// # Safety
/// `os_release` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_os_name(os_release: *const c_char) -> *mut c_char {
    let Some(text) = cstr(os_release) else { return null_mut() };
    let name = os_value(text, b"PRETTY_NAME").filter(|n| !n.is_empty()).or_else(|| os_value(text, b"NAME"));
    opt_strdup(name.as_deref())
}

fn packages_of(key: &[u8]) -> Option<&'static Packages> {
    PACKAGES.iter().find(|p| p.key.as_bytes() == key)
}

/// Command installing p on family (its package, else the command for any
/// system)
fn packages_command(p: Option<&Packages>, family: c_int) -> Option<String> {
    let p = p?;
    let (package, command) = match family {
        FAMILY_APT => (p.apt, "sudo apt install"),
        FAMILY_DNF => (p.dnf, "sudo dnf install"),
        FAMILY_PACMAN => (p.pacman, "sudo pacman -S"),
        FAMILY_ZYPPER => (p.zypper, "sudo zypper install"),
        FAMILY_APK => (p.apk, "sudo apk add"),
        FAMILY_BREW => (p.brew, "brew install"),
        _ => (None, ""),
    };
    match package {
        Some(package) => Some(format!("{command} {package}")),
        None => p.any.map(str::to_string),
    }
}

/// # Safety
/// `item` is NULL or a DiagItem.
#[no_mangle]
pub unsafe extern "C" fn diagnostics_install_command(item: *const DiagItem, family: c_int) -> *mut c_char {
    let Some(item) = item.as_ref() else { return null_mut() };
    if !item.found.is_null() {
        return null_mut();
    }
    let command = if item.section != SECTION_LANG_SERVERS {
        cstr(item.id).and_then(|id| packages_command(packages_of(id), family))
    } else {
        // The first server that has an install command
        strv_items(item.programs).into_iter().find_map(|p| packages_command(packages_of(p), family))
    };
    opt_strdup(command.as_deref().map(str::as_bytes))
}

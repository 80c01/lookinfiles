//! Language server commands (src/code/lsp_config.h)

use crate::capi::code_symbol::*;
use crate::glib::{self, cstr, strdup};
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;

/// A language's key in lsp.ini and its candidate command lines, best first
struct ServerDefaults {
    lang: c_int,
    key: &'static CStr,
    defaults: &'static [&'static str],
}

const SERVERS: [ServerDefaults; 22] = [
    ServerDefaults { lang: LANG_C, key: c"c", defaults: &["clangd"] },
    ServerDefaults { lang: LANG_CPP, key: c"cpp", defaults: &["clangd"] },
    ServerDefaults { lang: LANG_OBJC, key: c"objective-c", defaults: &["clangd"] },
    ServerDefaults { lang: LANG_JAVA, key: c"java", defaults: &["jdtls"] },
    ServerDefaults { lang: LANG_CSHARP, key: c"csharp", defaults: &["csharp-ls", "OmniSharp -lsp"] },
    ServerDefaults { lang: LANG_PYTHON, key: c"python", defaults: &["pylsp", "pyright-langserver --stdio", "jedi-language-server"] },
    ServerDefaults { lang: LANG_SHELL, key: c"shellscript", defaults: &["bash-language-server start"] },
    ServerDefaults { lang: LANG_JS, key: c"javascript", defaults: &["typescript-language-server --stdio"] },
    ServerDefaults { lang: LANG_GO, key: c"go", defaults: &["gopls"] },
    ServerDefaults { lang: LANG_RUST, key: c"rust", defaults: &["rust-analyzer"] },
    ServerDefaults { lang: LANG_LUA, key: c"lua", defaults: &["lua-language-server"] },
    ServerDefaults { lang: LANG_RUBY, key: c"ruby", defaults: &["solargraph stdio", "ruby-lsp"] },
    ServerDefaults { lang: LANG_PHP, key: c"php", defaults: &["intelephense --stdio", "phpactor language-server"] },
    ServerDefaults { lang: LANG_PERL, key: c"perl", defaults: &["pls"] },
    ServerDefaults { lang: LANG_KOTLIN, key: c"kotlin", defaults: &["kotlin-language-server"] },
    ServerDefaults { lang: LANG_SWIFT, key: c"swift", defaults: &["sourcekit-lsp"] },
    ServerDefaults { lang: LANG_SCALA, key: c"scala", defaults: &["metals"] },
    ServerDefaults { lang: LANG_DART, key: c"dart", defaults: &["dart language-server"] },
    ServerDefaults { lang: LANG_HASKELL, key: c"haskell", defaults: &["haskell-language-server-wrapper --lsp"] },
    ServerDefaults { lang: LANG_ELIXIR, key: c"elixir", defaults: &["elixir-ls"] },
    ServerDefaults { lang: LANG_ERLANG, key: c"erlang", defaults: &["erlang_ls"] },
    ServerDefaults { lang: LANG_LATEX, key: c"latex", defaults: &["texlab"] },
];

extern "C" {
    fn g_shell_parse_argv(command_line: *const c_char, argcp: *mut c_int, argvp: *mut *mut *mut c_char, error: *mut *mut c_void) -> glib::Gboolean;
    fn g_find_program_in_path(program: *const c_char) -> *mut c_char;
    fn g_key_file_new() -> *mut c_void;
    fn g_key_file_free(kf: *mut c_void);
    fn g_key_file_load_from_file(kf: *mut c_void, file: *const c_char, flags: c_int, error: *mut *mut c_void) -> glib::Gboolean;
    fn g_key_file_get_string(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> *mut c_char;
}

fn defaults_of(lang: c_int) -> Option<&'static ServerDefaults> {
    SERVERS.iter().find(|d| d.lang == lang)
}

#[no_mangle]
pub extern "C" fn lsp_config_key(lang: c_int) -> *const c_char {
    defaults_of(lang).map_or(std::ptr::null(), |d| d.key.as_ptr())
}

/// The argv of a shell command line (g_shell_parse_argv)
fn parse_argv(line: &[u8]) -> Option<Vec<Vec<u8>>> {
    let l = CString::new(glib::until_nul(line)).unwrap_or_default();
    let mut argv: *mut *mut c_char = null_mut();
    // SAFETY: l is a C string; argv is a g_strfreev() vector read then freed
    unsafe {
        if g_shell_parse_argv(l.as_ptr(), null_mut(), &mut argv, null_mut()) == 0 {
            return None;
        }
        let mut out = Vec::new();
        let mut p = argv;
        while !(*p).is_null() {
            out.push(cstr(*p).unwrap_or_default().to_vec());
            p = p.add(1);
        }
        glib::g_strfreev_notify(argv.cast());
        Some(out)
    }
}

/// argv of a command line when its program is installed
fn installed(line: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut argv = parse_argv(line)?;
    let program = CString::new(argv[0].clone()).unwrap_or_default();
    // SAFETY: program is a C string; the path found is copied then freed
    let found = unsafe {
        let p = g_find_program_in_path(program.as_ptr());
        let v = cstr(p).map(<[u8]>::to_vec);
        glib::g_free(p.cast());
        v
    }?;
    argv[0] = found;
    Some(argv)
}

/// Configured command line of key: None when absent, empty when disabled
fn configured(config_path: Option<&[u8]>, key: &CStr) -> Option<Vec<u8>> {
    let path = CString::new(config_path?).unwrap_or_default();
    // SAFETY: GKeyFile calls on a key file freed here
    unsafe {
        let kf = g_key_file_new();
        let mut value = None;
        if g_key_file_load_from_file(kf, path.as_ptr(), 0, null_mut()) != 0 {
            let v = g_key_file_get_string(kf, c"servers".as_ptr(), key.as_ptr(), null_mut());
            value = cstr(v).map(|v| {
                let v = glib::strip(v);
                if v.eq_ignore_ascii_case(b"none") || v.eq_ignore_ascii_case(b"off") {
                    Vec::new()
                } else {
                    v.to_vec()
                }
            });
            glib::g_free(v.cast());
        }
        g_key_file_free(kf);
        value
    }
}

/// The configured line for lang (C++ and Objective-C fall back to "c")
fn configured_line(d: &ServerDefaults, lang: c_int, config_path: Option<&[u8]>) -> Option<Vec<u8>> {
    configured(config_path, d.key).or_else(|| {
        // SAFETY: a pure function of the language
        let c_family = unsafe { code_lang_family(lang) } == LANG_C && lang != LANG_C;
        if c_family {
            configured(config_path, c"c")
        } else {
            None
        }
    })
}

fn strv(items: &[Vec<u8>]) -> *mut *mut c_char {
    let refs: Vec<&[u8]> = items.iter().map(Vec::as_slice).collect();
    glib::strv(&refs)
}

/// # Safety
/// `config_path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn lsp_config_command_lines(lang: c_int, config_path: *const c_char) -> *mut *mut c_char {
    let Some(d) = defaults_of(lang) else { return null_mut() };
    match configured_line(d, lang, cstr(config_path)) {
        Some(line) if line.is_empty() => null_mut(),
        Some(line) => strv(&[line]),
        None => strv(&d.defaults.iter().map(|s| s.as_bytes().to_vec()).collect::<Vec<_>>()),
    }
}

/// # Safety
/// `config_path` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn lsp_config_command(lang: c_int, config_path: *const c_char) -> *mut *mut c_char {
    let Some(d) = defaults_of(lang) else { return null_mut() };
    let argv = match configured_line(d, lang, cstr(config_path)) {
        Some(line) if line.is_empty() => None,
        Some(line) => installed(&line),
        None => d.defaults.iter().find_map(|l| installed(l.as_bytes())),
    };
    argv.map_or(null_mut(), |a| strv(&a))
}

/// arg quoted for a POSIX shell
fn quoted(arg: &[u8]) -> Vec<u8> {
    let mut s = vec![b'\''];
    for &c in arg {
        if c == b'\'' {
            s.extend_from_slice(b"'\\''");
        } else {
            s.push(c);
        }
    }
    s.push(b'\'');
    s
}

pub fn launch_script(lines: &[&[u8]]) -> Vec<u8> {
    let mut s = Vec::new();
    for line in lines {
        let Some(argv) = parse_argv(line) else { continue };
        let cmd = argv.iter().map(|a| quoted(a)).collect::<Vec<_>>().join(&b' ');
        s.extend_from_slice(b"if command -v ");
        s.extend_from_slice(&quoted(&argv[0]));
        s.extend_from_slice(b" >/dev/null 2>&1; then exec ");
        s.extend_from_slice(&cmd);
        s.extend_from_slice(b"; fi; ");
    }
    s.extend_from_slice(b"exit 127");
    s
}

/// # Safety
/// `lines` is NULL or a NULL-terminated vector of C strings.
#[no_mangle]
pub unsafe extern "C" fn lsp_config_launch_script(lines: *mut *mut c_char) -> *mut c_char {
    let mut items = Vec::new();
    let mut p = lines;
    while !p.is_null() && !(*p).is_null() {
        items.push(cstr(*p).unwrap_or_default());
        p = p.add(1);
    }
    strdup(&launch_script(&items))
}

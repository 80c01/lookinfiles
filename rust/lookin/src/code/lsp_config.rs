//! Language server commands (code/lsp_config.rs)
#![forbid(unsafe_code)]

use crate::code::code_symbol::*;
use crate::glib::{self, path_bytes, path_from_bytes};
use std::ffi::{c_int, CStr};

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
    ServerDefaults {
        lang: LANG_PYTHON,
        key: c"python",
        defaults: &["pylsp", "pyright-langserver --stdio", "jedi-language-server"],
    },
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

fn defaults_of(lang: c_int) -> Option<&'static ServerDefaults> {
    SERVERS.iter().find(|d| d.lang == lang)
}

/// The key of lang in lsp.ini ("c", "python"...), None without a server
pub fn lsp_config_key(lang: c_int) -> Option<&'static CStr> {
    defaults_of(lang).map(|d| d.key)
}

/// The argv of a shell command line (g_shell_parse_argv), up to a NUL byte
fn parse_argv(line: &[u8]) -> Option<Vec<Vec<u8>>> {
    let line = path_from_bytes(glib::until_nul(line));
    let argv = gtk4::glib::shell_parse_argv(line.as_os_str()).ok()?;
    Some(argv.iter().map(|a| path_bytes(std::path::Path::new(a)).into_owned()).collect())
}

/// argv of a command line when its program is installed
fn installed(line: &[u8]) -> Option<Vec<Vec<u8>>> {
    let mut argv = parse_argv(line)?;
    let found = gtk4::glib::find_program_in_path(path_from_bytes(glib::until_nul(&argv[0])))?;
    argv[0] = path_bytes(&found).into_owned();
    Some(argv)
}

/// Configured command line of key: None when absent, empty when disabled
fn configured(config_path: Option<&[u8]>, key: &CStr) -> Option<Vec<u8>> {
    let path = path_from_bytes(glib::until_nul(config_path?));
    let kf = gtk4::glib::KeyFile::new();
    kf.load_from_file(path, gtk4::glib::KeyFileFlags::NONE).ok()?;
    let v = kf.string("servers", key.to_str().ok()?).ok()?;
    let v = glib::strip(v.as_bytes());
    if v.eq_ignore_ascii_case(b"none") || v.eq_ignore_ascii_case(b"off") {
        Some(Vec::new())
    } else {
        Some(v.to_vec())
    }
}

/// The configured line for lang (C++ and Objective-C fall back to "c")
fn configured_line(d: &ServerDefaults, lang: c_int, config_path: Option<&[u8]>) -> Option<Vec<u8>> {
    configured(config_path, d.key).or_else(|| {
        let c_family = code_lang_family(lang) == LANG_C && lang != LANG_C;
        if c_family {
            configured(config_path, c"c")
        } else {
            None
        }
    })
}

/// The command lines to try for lang, best first (for a remote machine):
/// the configured one, else the defaults; None when there is no server or
/// it is disabled
pub fn lsp_config_command_lines(lang: c_int, config_path: Option<&[u8]>) -> Option<Vec<Vec<u8>>> {
    let d = defaults_of(lang)?;
    match configured_line(d, lang, config_path) {
        Some(line) if line.is_empty() => None,
        Some(line) => Some(vec![line]),
        None => Some(d.defaults.iter().map(|s| s.as_bytes().to_vec()).collect()),
    }
}

/// The argv of the server of lang: the configured command line, else the
/// first default installed, its program as a full path; None when none is
pub fn lsp_config_command(lang: c_int, config_path: Option<&[u8]>) -> Option<Vec<Vec<u8>>> {
    let d = defaults_of(lang)?;
    match configured_line(d, lang, config_path) {
        Some(line) if line.is_empty() => None,
        Some(line) => installed(&line),
        None => d.defaults.iter().find_map(|l| installed(l.as_bytes())),
    }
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

/// A shell script running the first of lines installed (exit 127 when
/// none is)
pub fn lsp_config_launch_script<L: AsRef<[u8]>>(lines: &[L]) -> Vec<u8> {
    let mut s = Vec::new();
    for line in lines {
        let Some(argv) = parse_argv(line.as_ref()) else { continue };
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

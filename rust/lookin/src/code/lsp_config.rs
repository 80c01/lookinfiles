//! Language server commands (code/lsp_config.rs)
#![forbid(unsafe_code)]

use crate::code::code_symbol::CodeLang;
use crate::glib::{self, path_bytes, path_from_bytes};

/// A language's key in lsp.ini and its candidate command lines, best first
struct ServerDefaults {
    lang: CodeLang,
    key: &'static str,
    defaults: &'static [&'static str],
}

const SERVERS: [ServerDefaults; 22] = [
    ServerDefaults { lang: CodeLang::C, key: "c", defaults: &["clangd"] },
    ServerDefaults { lang: CodeLang::Cpp, key: "cpp", defaults: &["clangd"] },
    ServerDefaults { lang: CodeLang::Objc, key: "objective-c", defaults: &["clangd"] },
    ServerDefaults { lang: CodeLang::Java, key: "java", defaults: &["jdtls"] },
    ServerDefaults { lang: CodeLang::Csharp, key: "csharp", defaults: &["csharp-ls", "OmniSharp -lsp"] },
    ServerDefaults {
        lang: CodeLang::Python,
        key: "python",
        defaults: &["pylsp", "pyright-langserver --stdio", "jedi-language-server"],
    },
    ServerDefaults { lang: CodeLang::Shell, key: "shellscript", defaults: &["bash-language-server start"] },
    ServerDefaults { lang: CodeLang::Js, key: "javascript", defaults: &["typescript-language-server --stdio"] },
    ServerDefaults { lang: CodeLang::Go, key: "go", defaults: &["gopls"] },
    ServerDefaults { lang: CodeLang::Rust, key: "rust", defaults: &["rust-analyzer"] },
    ServerDefaults { lang: CodeLang::Lua, key: "lua", defaults: &["lua-language-server"] },
    ServerDefaults { lang: CodeLang::Ruby, key: "ruby", defaults: &["solargraph stdio", "ruby-lsp"] },
    ServerDefaults { lang: CodeLang::Php, key: "php", defaults: &["intelephense --stdio", "phpactor language-server"] },
    ServerDefaults { lang: CodeLang::Perl, key: "perl", defaults: &["pls"] },
    ServerDefaults { lang: CodeLang::Kotlin, key: "kotlin", defaults: &["kotlin-language-server"] },
    ServerDefaults { lang: CodeLang::Swift, key: "swift", defaults: &["sourcekit-lsp"] },
    ServerDefaults { lang: CodeLang::Scala, key: "scala", defaults: &["metals"] },
    ServerDefaults { lang: CodeLang::Dart, key: "dart", defaults: &["dart language-server"] },
    ServerDefaults { lang: CodeLang::Haskell, key: "haskell", defaults: &["haskell-language-server-wrapper --lsp"] },
    ServerDefaults { lang: CodeLang::Elixir, key: "elixir", defaults: &["elixir-ls"] },
    ServerDefaults { lang: CodeLang::Erlang, key: "erlang", defaults: &["erlang_ls"] },
    ServerDefaults { lang: CodeLang::Latex, key: "latex", defaults: &["texlab"] },
];

impl CodeLang {
    fn server_defaults(self) -> Option<&'static ServerDefaults> {
        SERVERS.iter().find(|d| d.lang == self)
    }

    /// The key of lang in lsp.ini ("", "python"...), None without a server
    pub fn server_key(self) -> Option<&'static str> {
        self.server_defaults().map(|d| d.key)
    }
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
fn configured(config_path: Option<&[u8]>, key: &str) -> Option<Vec<u8>> {
    let path = path_from_bytes(glib::until_nul(config_path?));
    let kf = gtk4::glib::KeyFile::new();
    kf.load_from_file(path, gtk4::glib::KeyFileFlags::NONE).ok()?;
    let v = kf.string("servers", key).ok()?;
    let v = glib::strip(v.as_bytes());
    if v.eq_ignore_ascii_case(b"none") || v.eq_ignore_ascii_case(b"off") {
        Some(Vec::new())
    } else {
        Some(v.to_vec())
    }
}

impl ServerDefaults {
    /// The configured line for lang (C++ and Objective-C fall back to "")
    fn configured_line(&self, lang: CodeLang, config_path: Option<&[u8]>) -> Option<Vec<u8>> {
        configured(config_path, self.key).or_else(|| {
            let c_family = lang.family() == CodeLang::C && lang != CodeLang::C;
            if c_family {
                configured(config_path, "c")
            } else {
                None
            }
        })
    }
}

impl CodeLang {
    /// The command lines to try for lang, best first (for a remote machine):
    /// the configured one, else the defaults; None when there is no server or
    /// it is disabled
    pub fn server_command_lines(self, config_path: Option<&[u8]>) -> Option<Vec<Vec<u8>>> {
        let d = self.server_defaults()?;
        match d.configured_line(self, config_path) {
            Some(line) if line.is_empty() => None,
            Some(line) => Some(vec![line]),
            None => Some(d.defaults.iter().map(|s| s.as_bytes().to_vec()).collect()),
        }
    }

    /// The argv of the server of lang: the configured command line, else the
    /// first default installed, its program as a full path; None when none is
    pub fn server_command(self, config_path: Option<&[u8]>) -> Option<Vec<Vec<u8>>> {
        let d = self.server_defaults()?;
        match d.configured_line(self, config_path) {
            Some(line) if line.is_empty() => None,
            Some(line) => installed(&line),
            None => d.defaults.iter().find_map(|l| installed(l.as_bytes())),
        }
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

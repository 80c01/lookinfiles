//! lsp_config: language server commands from the defaults and lsp.ini,
//! the command lines for a remote machine and their launch script.

use crate::support::{borrowed, cstr, owned, owned_strv, tmp_dir, Suite};
use lookin::code::code_symbol::{LANG_C, LANG_CPP, LANG_GO, LANG_JS, LANG_LATEX, LANG_MAKE, LANG_NONE, LANG_PYTHON, LANG_RUST};
use lookin::code::lsp_config::{lsp_config_command, lsp_config_command_lines, lsp_config_key, lsp_config_launch_script};
use std::ffi::{c_char, c_int};
use std::path::Path;
use std::ptr::null;

pub const SUITE: Suite = Suite {
    name: "lsp_config",
    display: false,
    cases: &[("keys", keys), ("config_file", config_file), ("defaults", defaults), ("remote_lines", remote_lines)],
    ..Suite::BASE
};

fn key(lang: c_int) -> Option<&'static str> {
    // SAFETY: the keys are static strings
    unsafe { borrowed(lsp_config_key(lang)) }
}

fn command(lang: c_int, ini: Option<&str>) -> Option<Vec<String>> {
    let ini = ini.map(cstr);
    let p: *const c_char = ini.as_ref().map_or(null(), |c| c.as_ptr());
    // SAFETY: NULL or a C string; the vector handed over
    unsafe { owned_strv(lsp_config_command(lang, p)) }
}

fn keys() {
    assert_eq!(key(LANG_C), Some("c"));
    assert_eq!(key(LANG_JS), Some("javascript"));
    assert_eq!(key(LANG_LATEX), Some("latex"));
    assert_eq!(key(LANG_MAKE), None);
    assert!(command(LANG_MAKE, None).is_none());
}

fn config_file() {
    let dir = tmp_dir("lsp_config_XXXXXX");
    let ini = dir.join("lsp.ini");
    // "sh" and "true" exist everywhere: stand-ins for servers
    std::fs::write(
        &ini,
        "[servers]\npython=sh -c 'exec my-server --stdio'\nc=true --background-index\nrust=none\ngo=lookin-missing-server\n",
    )
    .unwrap();
    let ini_s = ini.to_str().unwrap();
    let argv = command(LANG_PYTHON, Some(ini_s)).expect("a command");
    assert!(Path::new(&argv[0]).is_absolute());
    assert_eq!(argv[1], "-c");
    assert_eq!(argv[2], "exec my-server --stdio");
    // C++ uses the "c" entry
    let argv = command(LANG_CPP, Some(ini_s)).expect("a command");
    assert_eq!(argv[1], "--background-index");
    // Disabled, or configured but not installed: no server (no default either)
    assert!(command(LANG_RUST, Some(ini_s)).is_none());
    assert!(command(LANG_GO, Some(ini_s)).is_none());
    std::fs::remove_file(&ini).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn defaults() {
    // Whatever is installed: a default command is absolute when found
    if let Some(argv) = command(LANG_C, Some("/nonexistent/lsp.ini")) {
        assert!(Path::new(&argv[0]).is_absolute());
    }
}

fn remote_lines() {
    // SAFETY: NULL config path; the vector and the script handed over
    unsafe {
        let lines = lsp_config_command_lines(LANG_PYTHON, null());
        assert!(!lines.is_null());
        assert_eq!(borrowed(*lines), Some("pylsp"));
        assert_eq!(borrowed(*lines.add(1)), Some("pyright-langserver --stdio"));
        let script = owned(lsp_config_launch_script(lines)).expect("a script");
        assert!(script.starts_with(concat!(
            "if command -v 'pylsp' >/dev/null 2>&1; then exec 'pylsp'; fi; ",
            "if command -v 'pyright-langserver' >/dev/null 2>&1; then exec ",
            "'pyright-langserver' '--stdio'; fi; "
        )));
        assert!(script.ends_with("exit 127"));
        owned_strv(lines);
        assert!(lsp_config_command_lines(LANG_NONE, null()).is_null());
    }
}

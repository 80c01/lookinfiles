//! lsp_config: language server commands from the defaults and lsp.ini,
//! the command lines for a remote machine and their launch script.

use crate::support::{tmp_dir, Suite};
use lookin::code::code_symbol::{
    LANG_C, LANG_CPP, LANG_GO, LANG_JS, LANG_LATEX, LANG_MAKE, LANG_NONE, LANG_PYTHON, LANG_RUST,
};
use lookin::code::lsp_config::{
    lsp_config_command, lsp_config_command_lines, lsp_config_key, lsp_config_launch_script,
};
use std::ffi::c_int;
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "lsp_config",
    display: false,
    cases: &[("keys", keys), ("config_file", config_file), ("defaults", defaults), ("remote_lines", remote_lines)],
    ..Suite::BASE
};

fn key(lang: c_int) -> Option<&'static str> {
    lsp_config_key(lang).map(|k| k.to_str().unwrap())
}

fn strings(v: Vec<Vec<u8>>) -> Vec<String> {
    v.into_iter().map(|s| String::from_utf8(s).unwrap()).collect()
}

fn command(lang: c_int, ini: Option<&str>) -> Option<Vec<String>> {
    lsp_config_command(lang, ini.map(str::as_bytes)).map(strings)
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
    let lines = lsp_config_command_lines(LANG_PYTHON, None).expect("command lines");
    assert_eq!(lines[0], b"pylsp");
    assert_eq!(lines[1], b"pyright-langserver --stdio");
    let script = String::from_utf8(lsp_config_launch_script(&lines)).unwrap();
    assert!(script.starts_with(concat!(
        "if command -v 'pylsp' >/dev/null 2>&1; then exec 'pylsp'; fi; ",
        "if command -v 'pyright-langserver' >/dev/null 2>&1; then exec ",
        "'pyright-langserver' '--stdio'; fi; "
    )));
    assert!(script.ends_with("exit 127"));
    assert!(lsp_config_command_lines(LANG_NONE, None).is_none());
}

//! diagnostics: os-release parsing, install commands, the remote command run
//! by the local sh, and a made-up output.

use crate::support::Suite;
use lookin::core::diagnostics::{
    diagnostics_add_info, diagnostics_add_lang_server, diagnostics_build_tool_of, diagnostics_check_local, diagnostics_family,
    diagnostics_find, diagnostics_find_mut, diagnostics_install_command, diagnostics_items, diagnostics_os_name,
    diagnostics_parse_version, diagnostics_remote_apply, diagnostics_remote_command, DiagItem,
};
use std::ffi::{c_int, CStr};

pub const SUITE: Suite = Suite {
    name: "diagnostics",
    display: false,
    cases: &[
        ("family", family),
        ("os_name", os_name),
        ("items", items_case),
        ("lang_server", lang_server),
        ("install_command", install_command),
        ("check_local", check_local),
        ("remote_parse", remote_parse),
        ("remote_command_runs", remote_command_runs),
        ("parse_version", parse_version),
        ("build_tool_of", build_tool_of),
        ("compilers", compilers),
    ],
    ..Suite::BASE
};

// DiagSection of core/diagnostics.rs
const DIAG_SECTION_CONNECTION: c_int = 0;
const DIAG_SECTION_COMPILERS: c_int = 3;
const DIAG_SECTION_LANG_SERVERS: c_int = 4;
// DiagFamily of core/diagnostics.rs
const DIAG_FAMILY_UNKNOWN: c_int = 0;
const DIAG_FAMILY_APT: c_int = 1;
const DIAG_FAMILY_DNF: c_int = 2;
const DIAG_FAMILY_PACMAN: c_int = 3;
const DIAG_FAMILY_ZYPPER: c_int = 4;
const DIAG_FAMILY_APK: c_int = 5;
const DIAG_FAMILY_BREW: c_int = 6;

type Items = Vec<DiagItem>;

fn items(remote: bool) -> Items {
    diagnostics_items(remote)
}

/// diagnostics_find(): the item of an id
fn find<'a>(items: &'a Items, id: &str) -> Option<&'a DiagItem> {
    diagnostics_find(items, id.as_bytes())
}

/// The found text of an existing item
fn found<'a>(items: &'a Items, id: &str) -> Option<&'a str> {
    let item = find(items, id).unwrap_or_else(|| panic!("item {id}"));
    item.found.as_deref().map(|f| f.to_str().unwrap())
}

fn checked(items: &Items, id: &str) -> bool {
    find(items, id).unwrap_or_else(|| panic!("item {id}")).checked
}

fn fam(os: Option<&str>) -> c_int {
    // NULL was the empty text
    diagnostics_family(os.unwrap_or_default().as_bytes())
}

fn install(item: Option<&DiagItem>, family: c_int) -> Option<String> {
    item.and_then(|i| diagnostics_install_command(i, family)).map(|c| c.into_string().unwrap())
}

fn add_lang_server(items: &mut Items, key: &str, language: &CStr, lines: Option<&[&str]>) {
    diagnostics_add_lang_server(items, key.as_bytes(), language, lines.unwrap_or_default());
}

fn add_info(items: &mut Items, section: c_int, id: &str, feature: &CStr, detail: &str) {
    diagnostics_add_info(items, section, id.as_bytes(), feature, detail.as_bytes());
}

fn remote_apply(items: &mut Items, out: &str, os: Option<&mut Option<String>>) {
    let got = diagnostics_remote_apply(items, out.as_bytes());
    if let Some(os) = os {
        *os = got.map(|o| String::from_utf8(o).unwrap());
    }
}

fn family() {
    assert_eq!(fam(None), DIAG_FAMILY_UNKNOWN);
    assert_eq!(fam(Some("")), DIAG_FAMILY_UNKNOWN);
    assert_eq!(fam(Some("NAME=\"Ubuntu\"\nID=ubuntu\nID_LIKE=debian\n")), DIAG_FAMILY_APT);
    assert_eq!(fam(Some("ID=fedora\n")), DIAG_FAMILY_DNF);
    assert_eq!(fam(Some("ID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\n")), DIAG_FAMILY_DNF);
    assert_eq!(fam(Some("ID=arch\n")), DIAG_FAMILY_PACMAN);
    assert_eq!(fam(Some("ID=alpine\n")), DIAG_FAMILY_APK);
    assert_eq!(fam(Some("ID=\"opensuse-tumbleweed\"\nID_LIKE=\"opensuse suse\"\n")), DIAG_FAMILY_ZYPPER);
    // An unknown id falls back on ID_LIKE, in order
    assert_eq!(fam(Some("ID=elementary\nID_LIKE='ubuntu debian'\n")), DIAG_FAMILY_APT);
    assert_eq!(fam(Some("ID=garuda\nID_LIKE=arch\n")), DIAG_FAMILY_PACMAN);
    assert_eq!(fam(Some("ID=nixos\n")), DIAG_FAMILY_UNKNOWN);
    // IDENTIFIER=... is not ID
    assert_eq!(fam(Some("IDENTIFIER=ubuntu\n")), DIAG_FAMILY_UNKNOWN);
}

fn os_name() {
    let name = diagnostics_os_name(b"NAME=\"Debian GNU/Linux\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n");
    assert_eq!(name.as_deref(), Some(&b"Debian GNU/Linux 13 (trixie)"[..]));
    let name = diagnostics_os_name(b"NAME=Alpine\n");
    assert_eq!(name.as_deref(), Some(&b"Alpine"[..]));
    // No text (was NULL): no name
    assert!(diagnostics_os_name(b"").is_none());
}

fn items_case() {
    let local = items(false);
    let remote = items(true);
    assert!(find(&local, "vte").is_some());
    assert!(find(&local, "libssh").is_some());
    assert!(find(&local, "ctags").is_some());
    assert!(find(&local, "jupyter").is_some());
    assert!(find(&local, "find").is_none());
    assert!(find(&remote, "vte").is_none());
    assert!(find(&remote, "libssh").is_none());
    assert!(find(&remote, "latex").is_none());
    assert!(find(&remote, "find").is_some());
    assert!(find(&remote, "python").is_some());
    assert!(find(&local, "nothing").is_none());
}

fn lang_server() {
    let mut items = items(true);
    let n = items.len();
    add_lang_server(&mut items, "rust", c"Rust", None);
    assert_eq!(items.len(), n);
    add_lang_server(&mut items, "python", c"Python", Some(&["pylsp", "pyright-langserver --stdio", "pylsp --verbose"]));
    let item = find(&items, "lsp-python");
    let i = item.expect("lsp-python");
    assert_eq!(i.section, DIAG_SECTION_LANG_SERVERS);
    assert_eq!(i.feature.to_str(), Ok("Python"));
    assert_eq!(i.programs.len(), 2);
    assert_eq!(i.programs[1].to_str(), Ok("pyright-langserver"));
    assert_eq!(install(item, DIAG_FAMILY_APT).as_deref(), Some("sudo apt install python3-pylsp"));
    assert_eq!(install(item, DIAG_FAMILY_UNKNOWN).as_deref(), Some("pipx install python-lsp-server"));
}

fn install_command() {
    let mut items = items(false);
    let gs = find(&items, "gs");
    assert_eq!(install(gs, DIAG_FAMILY_APT).as_deref(), Some("sudo apt install ghostscript"));
    assert_eq!(install(gs, DIAG_FAMILY_PACMAN).as_deref(), Some("sudo pacman -S ghostscript"));
    assert_eq!(install(gs, DIAG_FAMILY_BREW).as_deref(), Some("brew install ghostscript"));
    assert!(install(gs, DIAG_FAMILY_UNKNOWN).is_none());
    let jupyter = find(&items, "jupyter");
    assert_eq!(install(jupyter, DIAG_FAMILY_ZYPPER).as_deref(), Some("pip install jupyter_client ipykernel"));
    let vte = find(&items, "vte");
    assert_eq!(install(vte, DIAG_FAMILY_DNF).as_deref(), Some("sudo dnf install vte291-gtk4-devel"));
    let libssh = find(&items, "libssh");
    assert_eq!(install(libssh, DIAG_FAMILY_APT).as_deref(), Some("sudo apt install libssh-dev"));
    // Found: nothing to install
    diagnostics_find_mut(&mut items, b"gs").unwrap().found = Some(c"/usr/bin/gs".to_owned());
    assert!(install(find(&items, "gs"), DIAG_FAMILY_APT).is_none());
    // No item (was NULL): no command
    assert!(install(None, DIAG_FAMILY_APT).is_none());
}

fn check_local() {
    let mut items = items(false);
    add_lang_server(&mut items, "shell", c"Shell", Some(&["sh"]));
    diagnostics_check_local(&mut items);
    for item in &items {
        assert!(item.checked);
    }
    assert!(found(&items, "lsp-shell").is_some());
}

fn remote_parse() {
    let mut items = items(true);
    add_info(&mut items, DIAG_SECTION_CONNECTION, "ssh-transport", c"SSH transport", "libssh (shared connection)");
    add_lang_server(&mut items, "c", c"C", Some(&["clangd"]));
    let out = "@@os\nID=debian\nPRETTY_NAME=\"Debian\"\n\
               @@find\nfind (GNU findutils) 4.9.0\n\
               @@jupyter\n/usr/bin/python3\n\
               @@path\npython3\t/usr/bin/python3\npython\t\ngit\t\ngrep\t/bin/grep\nclangd\t\n\
               @@end\n";
    let mut os = None;
    remote_apply(&mut items, out, Some(&mut os));
    assert_eq!(fam(os.as_deref()), DIAG_FAMILY_APT);
    // Connection info items are preserved across remote_apply
    let tr = find(&items, "ssh-transport").expect("ssh-transport");
    assert_eq!(tr.section, DIAG_SECTION_CONNECTION);
    assert!(tr.checked);
    assert_eq!(found(&items, "ssh-transport"), Some("libssh (shared connection)"));
    assert_eq!(found(&items, "python"), Some("/usr/bin/python3"));
    assert!(found(&items, "git").is_none());
    assert!(checked(&items, "git"));
    assert_eq!(found(&items, "grep"), Some("/bin/grep"));
    assert_eq!(found(&items, "jupyter"), Some("/usr/bin/python3"));
    assert!(found(&items, "find").is_some());
    assert!(found(&items, "lsp-c").is_none());
    // BSD find, no kernel
    remote_apply(&mut items, "@@find\n\n@@jupyter\n@@path\n@@end\n", None);
    assert!(found(&items, "find").is_none());
    assert!(found(&items, "jupyter").is_none());
    assert!(found(&items, "python").is_none());
    assert_eq!(found(&items, "ssh-transport"), Some("libssh (shared connection)"));
    let mut empty: Items = Vec::new();
    add_info(&mut empty, DIAG_SECTION_CONNECTION, "ssh-transport", c"SSH transport", "OpenSSH");
    assert_eq!(empty.len(), 1);
    assert_eq!(found(&empty, "ssh-transport"), Some("OpenSSH"));
}

/// The command runs in the local sh and its output reads back
fn remote_command_runs() {
    let mut items = items(true);
    add_lang_server(&mut items, "shell", c"Shell", Some(&["sh -s", "no-such-server-xyz"]));
    let cmd = diagnostics_remote_command(&items);
    let ran = std::process::Command::new("/bin/sh")
        .arg("-c")
        .arg(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(&cmd))
        .stdin(std::process::Stdio::null())
        .output()
        .expect("sh runs");
    let out = String::from_utf8(ran.stdout).unwrap();
    assert!(out.contains("@@end"));
    remote_apply(&mut items, &out, None);
    assert!(found(&items, "lsp-shell").is_some());
    assert!(found(&items, "grep").is_some());
    // make builds these tests: found with its version, as on this computer
    if let Some(make) = glib::find_program_in_path("make") {
        let found_make = found(&items, "make").expect("make found");
        assert!(found_make.starts_with("make "));
        assert!(found_make.contains(make.to_str().unwrap()));
        let mut local = self::items(false);
        diagnostics_check_local(&mut local);
        assert_eq!(found(&local, "make"), Some(found_make));
    }
}

fn parse_version() {
    const CASES: &[(&str, Option<&str>)] = &[
        ("gcc (Ubuntu 13.2.0-23ubuntu4) 13.2.0", Some("13.2.0")),
        ("Ubuntu clang version 18.1.3 (1ubuntu1)", Some("18.1.3")),
        ("Apple clang version 15.0.0 (clang-1500.1.0.2.5)", Some("15.0.0")),
        ("cargo 1.75.0 (1d8b05cdd 2023-11-20)", Some("1.75.0")),
        ("go version go1.22.2 linux/amd64", Some("1.22.2")),
        ("v20.10.0", Some("20.10.0")),
        ("javac 21.0.1", Some("21.0.1")),
        ("8.0.100", Some("8.0.100")),
        ("GNU Make 4.3", Some("4.3")),
        ("cmake version 3.28.3", Some("3.28.3")),
        ("no version here", None),
        ("", None),
    ];
    for &(line, version) in CASES {
        let v = diagnostics_parse_version(line.as_bytes()).map(|v| String::from_utf8(v).unwrap());
        assert_eq!(v.as_deref(), version, "{line}");
    }
}

fn tool_of(name: Option<&str>) -> Option<&'static str> {
    // NULL was the empty name
    diagnostics_build_tool_of(name.unwrap_or_default().as_bytes()).map(|t| t.to_str().unwrap())
}

fn build_tool_of() {
    assert_eq!(tool_of(Some("main.c")), Some("c"));
    assert_eq!(tool_of(Some("view.hpp")), Some("c"));
    assert_eq!(tool_of(Some("Makefile")), Some("make"));
    assert_eq!(tool_of(Some("CMakeLists.txt")), Some("cmake"));
    assert_eq!(tool_of(Some("meson.build")), Some("meson"));
    assert_eq!(tool_of(Some("Cargo.toml")), Some("rust"));
    assert_eq!(tool_of(Some("go.mod")), Some("go"));
    assert_eq!(tool_of(Some("App.java")), Some("java"));
    assert_eq!(tool_of(Some("app.csproj")), Some("dotnet"));
    assert_eq!(tool_of(Some("index.ts")), Some("node"));
    assert!(tool_of(Some("notes.txt")).is_none());
    assert!(tool_of(Some(".c")).is_none());
    assert!(tool_of(None).is_none());
}

/// Compilers: every program found, with its version
fn compilers() {
    let mut items = items(true);
    let c = find(&items, "c");
    assert_eq!(c.expect("c").section, DIAG_SECTION_COMPILERS);
    assert_eq!(install(c, DIAG_FAMILY_APT).as_deref(), Some("sudo apt install build-essential"));
    let out = "@@versions\n\
               gcc\t/usr/bin/gcc\tgcc (Debian 14.2.0-19) 14.2.0\n\
               clang\t/usr/bin/clang\tDebian clang version 19.1.7 (3)\n\
               go\t/usr/local/go/bin/go\tgo version go1.24.1 linux/amd64\n\
               cmake\t/usr/bin/cmake\t\n\
               @@path\n@@end\n";
    remote_apply(&mut items, out, None);
    assert_eq!(found(&items, "c"), Some("gcc 14.2.0 (/usr/bin/gcc) · clang 19.1.7 (/usr/bin/clang)"));
    assert_eq!(found(&items, "go"), Some("go 1.24.1 (/usr/local/go/bin/go)"));
    assert_eq!(found(&items, "cmake"), Some("cmake (/usr/bin/cmake)"));
    assert!(found(&items, "rust").is_none());
    assert!(checked(&items, "rust"));
}

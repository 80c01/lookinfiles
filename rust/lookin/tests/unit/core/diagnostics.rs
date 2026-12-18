//! diagnostics: os-release parsing, install commands, the remote command run
//! by the local sh, and a made-up output.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::{borrowed, cstr, owned, CStrv, Suite};
use glib::ffi::{g_find_program_in_path, g_ptr_array_unref, g_spawn_sync, g_strdup, g_strv_length, GPtrArray};
use lookin::core::diagnostics::{
    diagnostics_add_info, diagnostics_add_lang_server, diagnostics_build_tool_of, diagnostics_check_local, diagnostics_family,
    diagnostics_find, diagnostics_install_command, diagnostics_items, diagnostics_items_empty, diagnostics_os_name,
    diagnostics_parse_version, diagnostics_remote_apply, diagnostics_remote_command, DiagItem,
};
use std::ffi::{c_char, c_int};
use std::ptr::{null, null_mut};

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

// DiagSection of src/core/diagnostics.h
const DIAG_SECTION_CONNECTION: c_int = 0;
const DIAG_SECTION_COMPILERS: c_int = 3;
const DIAG_SECTION_LANG_SERVERS: c_int = 4;
// DiagFamily of src/core/diagnostics.h
const DIAG_FAMILY_UNKNOWN: c_int = 0;
const DIAG_FAMILY_APT: c_int = 1;
const DIAG_FAMILY_DNF: c_int = 2;
const DIAG_FAMILY_PACMAN: c_int = 3;
const DIAG_FAMILY_ZYPPER: c_int = 4;
const DIAG_FAMILY_APK: c_int = 5;
const DIAG_FAMILY_BREW: c_int = 6;

type Items = *mut GPtrArray;

fn items(remote: bool) -> Items {
    // SAFETY: a new array handed over
    unsafe { diagnostics_items(remote.into()).cast() }
}

fn unref(items: Items) {
    // SAFETY: an array of ours, freed once
    unsafe { g_ptr_array_unref(items) };
}

/// diagnostics_find(): NULL or an item the array keeps
fn find(items: Items, id: &str) -> *mut DiagItem {
    let i = cstr(id);
    // SAFETY: a live array; a C string
    unsafe { diagnostics_find(items.cast(), i.as_ptr()) }
}

/// The found text of an existing item
fn found(items: Items, id: &str) -> Option<&'static str> {
    let item = find(items, id);
    assert!(!item.is_null(), "item {id}");
    // SAFETY: a live item; its string kept while the array lives
    unsafe { borrowed((*item).found) }
}

fn checked(items: Items, id: &str) -> bool {
    let item = find(items, id);
    assert!(!item.is_null(), "item {id}");
    // SAFETY: a live item
    unsafe { (*item).checked != 0 }
}

fn fam(os: Option<&str>) -> c_int {
    let o = os.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { diagnostics_family(o.as_ref().map_or(null(), |c| c.as_ptr())) }
}

fn install(item: *const DiagItem, family: c_int) -> Option<String> {
    // SAFETY: NULL or a live item; the command handed over
    unsafe { owned(diagnostics_install_command(item, family)) }
}

fn add_lang_server(items: Items, key: &str, language: &str, lines: Option<&[&str]>) {
    let (k, l) = (cstr(key), cstr(language));
    let v = lines.map(CStrv::new);
    // SAFETY: a live array; C strings; NULL or a NULL-terminated vector
    // (only read)
    unsafe {
        diagnostics_add_lang_server(items.cast(), k.as_ptr(), l.as_ptr(), v.as_ref().map_or(null_mut(), |v| v.as_ptr() as *mut *mut c_char))
    };
}

fn add_info(items: Items, section: c_int, id: &str, feature: &str, detail: &str) {
    let (i, f, d) = (cstr(id), cstr(feature), cstr(detail));
    // SAFETY: a live array; C strings
    unsafe { diagnostics_add_info(items.cast(), section, i.as_ptr(), f.as_ptr(), d.as_ptr()) };
}

fn remote_apply(items: Items, out: &str, os: Option<&mut Option<String>>) {
    let o = cstr(out);
    let mut os_ptr: *mut c_char = null_mut();
    let want = os.is_some();
    // SAFETY: a live array; a C string; os NULL or a location handed over
    unsafe { diagnostics_remote_apply(items.cast(), o.as_ptr(), if want { &mut os_ptr } else { null_mut() }) };
    if let Some(os) = os {
        // SAFETY: NULL or a string handed over
        *os = unsafe { owned(os_ptr) };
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
    // SAFETY: C strings; the names handed over
    unsafe {
        let name = owned(diagnostics_os_name(
            c"NAME=\"Debian GNU/Linux\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n".as_ptr(),
        ));
        assert_eq!(name.as_deref(), Some("Debian GNU/Linux 13 (trixie)"));
        let name = owned(diagnostics_os_name(c"NAME=Alpine\n".as_ptr()));
        assert_eq!(name.as_deref(), Some("Alpine"));
        assert!(diagnostics_os_name(null()).is_null());
    }
}

fn items_case() {
    let local = items(false);
    let remote = items(true);
    assert!(!find(local, "vte").is_null());
    assert!(!find(local, "libssh").is_null());
    assert!(!find(local, "ctags").is_null());
    assert!(!find(local, "jupyter").is_null());
    assert!(find(local, "find").is_null());
    assert!(find(remote, "vte").is_null());
    assert!(find(remote, "libssh").is_null());
    assert!(find(remote, "latex").is_null());
    assert!(!find(remote, "find").is_null());
    assert!(!find(remote, "python").is_null());
    assert!(find(local, "nothing").is_null());
    unref(local);
    unref(remote);
}

fn lang_server() {
    let items = items(true);
    // SAFETY: a live array
    let n = unsafe { ptr_len(items) };
    add_lang_server(items, "rust", "Rust", None);
    // SAFETY: as above
    assert_eq!(unsafe { ptr_len(items) }, n);
    add_lang_server(items, "python", "Python", Some(&["pylsp", "pyright-langserver --stdio", "pylsp --verbose"]));
    let item = find(items, "lsp-python");
    assert!(!item.is_null());
    // SAFETY: a live item and its strings
    unsafe {
        assert_eq!((*item).section, DIAG_SECTION_LANG_SERVERS);
        assert_eq!(borrowed((*item).feature), Some("Python"));
        assert_eq!(g_strv_length((*item).programs), 2);
        assert_eq!(borrowed(*(*item).programs.add(1)), Some("pyright-langserver"));
    }
    assert_eq!(install(item, DIAG_FAMILY_APT).as_deref(), Some("sudo apt install python3-pylsp"));
    assert_eq!(install(item, DIAG_FAMILY_UNKNOWN).as_deref(), Some("pipx install python-lsp-server"));
    unref(items);
}

fn install_command() {
    let items = items(false);
    let gs = find(items, "gs");
    assert_eq!(install(gs, DIAG_FAMILY_APT).as_deref(), Some("sudo apt install ghostscript"));
    assert_eq!(install(gs, DIAG_FAMILY_PACMAN).as_deref(), Some("sudo pacman -S ghostscript"));
    assert_eq!(install(gs, DIAG_FAMILY_BREW).as_deref(), Some("brew install ghostscript"));
    assert!(install(gs, DIAG_FAMILY_UNKNOWN).is_none());
    let jupyter = find(items, "jupyter");
    assert_eq!(install(jupyter, DIAG_FAMILY_ZYPPER).as_deref(), Some("pip install jupyter_client ipykernel"));
    let vte = find(items, "vte");
    assert_eq!(install(vte, DIAG_FAMILY_DNF).as_deref(), Some("sudo dnf install vte291-gtk4-devel"));
    let libssh = find(items, "libssh");
    assert_eq!(install(libssh, DIAG_FAMILY_APT).as_deref(), Some("sudo apt install libssh-dev"));
    // Found: nothing to install
    // SAFETY: a live item; found NULL before (freed with the item)
    unsafe { (*gs).found = g_strdup(c"/usr/bin/gs".as_ptr()) };
    assert!(install(gs, DIAG_FAMILY_APT).is_none());
    assert!(install(null(), DIAG_FAMILY_APT).is_none());
    unref(items);
}

fn check_local() {
    let items = items(false);
    add_lang_server(items, "shell", "Shell", Some(&["sh"]));
    // SAFETY: a live array
    unsafe { diagnostics_check_local(items.cast()) };
    // SAFETY: the live array
    for i in 0..unsafe { ptr_len(items) } {
        // SAFETY: an item of the live array
        let item = unsafe { ptr_item::<DiagItem>(items, i) };
        assert!(item.checked != 0);
    }
    assert!(found(items, "lsp-shell").is_some());
    unref(items);
}

fn remote_parse() {
    let items = items(true);
    add_info(items, DIAG_SECTION_CONNECTION, "ssh-transport", "SSH transport", "libssh (shared connection)");
    add_lang_server(items, "c", "C", Some(&["clangd"]));
    let out = "@@os\nID=debian\nPRETTY_NAME=\"Debian\"\n\
               @@find\nfind (GNU findutils) 4.9.0\n\
               @@jupyter\n/usr/bin/python3\n\
               @@path\npython3\t/usr/bin/python3\npython\t\ngit\t\ngrep\t/bin/grep\nclangd\t\n\
               @@end\n";
    let mut os = None;
    remote_apply(items, out, Some(&mut os));
    assert_eq!(fam(os.as_deref()), DIAG_FAMILY_APT);
    // Connection info items are preserved across remote_apply
    let tr = find(items, "ssh-transport");
    assert!(!tr.is_null());
    // SAFETY: a live item
    unsafe {
        assert_eq!((*tr).section, DIAG_SECTION_CONNECTION);
        assert!((*tr).checked != 0);
    }
    assert_eq!(found(items, "ssh-transport"), Some("libssh (shared connection)"));
    assert_eq!(found(items, "python"), Some("/usr/bin/python3"));
    assert!(found(items, "git").is_none());
    assert!(checked(items, "git"));
    assert_eq!(found(items, "grep"), Some("/bin/grep"));
    assert_eq!(found(items, "jupyter"), Some("/usr/bin/python3"));
    assert!(found(items, "find").is_some());
    assert!(found(items, "lsp-c").is_none());
    // BSD find, no kernel
    remote_apply(items, "@@find\n\n@@jupyter\n@@path\n@@end\n", None);
    assert!(found(items, "find").is_none());
    assert!(found(items, "jupyter").is_none());
    assert!(found(items, "python").is_none());
    assert_eq!(found(items, "ssh-transport"), Some("libssh (shared connection)"));
    unref(items);
    let empty: Items = diagnostics_items_empty().cast();
    // SAFETY: a live array
    assert_eq!(unsafe { ptr_len(empty) }, 0);
    add_info(empty, DIAG_SECTION_CONNECTION, "ssh-transport", "SSH transport", "OpenSSH");
    // SAFETY: as above
    assert_eq!(unsafe { ptr_len(empty) }, 1);
    assert_eq!(found(empty, "ssh-transport"), Some("OpenSSH"));
    unref(empty);
}

/// The command runs in the local sh and its output reads back
fn remote_command_runs() {
    let items = items(true);
    add_lang_server(items, "shell", "Shell", Some(&["sh -s", "no-such-server-xyz"]));
    // SAFETY: a live array; the command handed over
    let cmd = unsafe { owned(diagnostics_remote_command(items.cast())) }.unwrap();
    let c = cstr(&cmd);
    let argv = [c"/bin/sh".as_ptr(), c"-c".as_ptr(), c.as_ptr(), null()];
    let mut out: *mut c_char = null_mut();
    let mut status: c_int = -1;
    // SAFETY: a NULL-terminated argv of live strings; out handed over
    let ok = unsafe {
        g_spawn_sync(
            null(),
            argv.as_ptr() as *mut *mut c_char,
            null_mut(),
            0,
            None,
            null_mut(),
            (&mut out as *mut *mut c_char).cast(),
            null_mut(),
            &mut status,
            null_mut(),
        )
    };
    assert!(ok != 0);
    // SAFETY: the output handed over
    let out = unsafe { owned(out) }.unwrap();
    assert!(out.contains("@@end"));
    remote_apply(items, &out, None);
    assert!(found(items, "lsp-shell").is_some());
    assert!(found(items, "grep").is_some());
    // make builds these tests: found with its version, as on this computer
    // SAFETY: a C string; the path handed over
    let make = unsafe { owned(g_find_program_in_path(c"make".as_ptr())) };
    if let Some(make) = make {
        let found_make = found(items, "make").expect("make found");
        assert!(found_make.starts_with("make "));
        assert!(found_make.contains(&make));
        let local = self::items(false);
        // SAFETY: a live array
        unsafe { diagnostics_check_local(local.cast()) };
        assert_eq!(found(local, "make"), Some(found_make));
        unref(local);
    }
    unref(items);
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
        let l = cstr(line);
        // SAFETY: a C string; the version handed over
        let v = unsafe { owned(diagnostics_parse_version(l.as_ptr())) };
        assert_eq!(v.as_deref(), version, "{line}");
    }
    // SAFETY: NULL is allowed
    assert!(unsafe { diagnostics_parse_version(null()) }.is_null());
}

fn tool_of(name: Option<&str>) -> Option<&'static str> {
    let n = name.map(cstr);
    // SAFETY: NULL or a C string; a static result
    unsafe { borrowed(diagnostics_build_tool_of(n.as_ref().map_or(null(), |c| c.as_ptr()))) }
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
    let items = items(true);
    let c = find(items, "c");
    assert!(!c.is_null());
    // SAFETY: a live item
    assert_eq!(unsafe { (*c).section }, DIAG_SECTION_COMPILERS);
    assert_eq!(install(c, DIAG_FAMILY_APT).as_deref(), Some("sudo apt install build-essential"));
    let out = "@@versions\n\
               gcc\t/usr/bin/gcc\tgcc (Debian 14.2.0-19) 14.2.0\n\
               clang\t/usr/bin/clang\tDebian clang version 19.1.7 (3)\n\
               go\t/usr/local/go/bin/go\tgo version go1.24.1 linux/amd64\n\
               cmake\t/usr/bin/cmake\t\n\
               @@path\n@@end\n";
    remote_apply(items, out, None);
    assert_eq!(found(items, "c"), Some("gcc 14.2.0 (/usr/bin/gcc) · clang 19.1.7 (/usr/bin/clang)"));
    assert_eq!(found(items, "go"), Some("go 1.24.1 (/usr/local/go/bin/go)"));
    assert_eq!(found(items, "cmake"), Some("cmake (/usr/bin/cmake)"));
    assert!(found(items, "rust").is_none());
    assert!(checked(items, "rust"));
    unref(items);
}

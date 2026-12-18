//! debug_config: the debug settings of each project kept in a file (the
//! defaults, saved when changed, the file of earlier versions), the program
//! path, the arguments and environment split, the environment merged.

use crate::support::{borrowed, cstr, owned, tmp_dir, CStrv, Suite};
use glib::ffi::{g_clear_error, g_environ_getenv, g_free, g_malloc0, g_strdup, g_strfreev, GError};
use lookin::debug::debug_config::*;
use std::ffi::c_char;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "debug_config",
    display: false,
    cases: &[("store", defaults_and_store), ("path", path), ("split", split), ("merge", merge)],
    ..Suite::BASE
};

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: a string living while the case checks it
    unsafe { borrowed(p) }
}

fn nth(v: *mut *mut c_char, i: usize) -> Option<&'static str> {
    // SAFETY: v has more than i items (its NULL end included)
    text(unsafe { *v.add(i) })
}

fn store_new(file: &std::ffi::CStr) -> *mut DebugConfigStore {
    // SAFETY: a C string
    unsafe { debug_config_store_new(file.as_ptr()) }
}

fn get(s: *mut DebugConfigStore, root: &str) -> *mut DebugConfig {
    let r = cstr(root);
    // SAFETY: a store, a C string
    unsafe { debug_config_store_get(s, r.as_ptr()) }
}

fn has(s: *mut DebugConfigStore, root: &str) -> bool {
    let r = cstr(root);
    // SAFETY: a store, a C string
    unsafe { debug_config_store_has(s, r.as_ptr()) != 0 }
}

fn defaults_and_store() {
    let dir = tmp_dir("debug_config_XXXXXX");
    let file = dir.join("sub").join("debug.ini");
    let file_c = cstr(file.to_str().unwrap());
    let s = store_new(&file_c); // missing: none
    assert!(!has(s, "/p"));
    let c = get(s, "/p");
    // SAFETY: the configurations live in their store until it is freed
    unsafe {
        assert_eq!(text((*c).program), Some(""));
        assert!((*c).build_first != 0);
        assert!((*c).just_my_code != 0);
        assert!((*c).stop_on_entry == 0);
        assert!(!has(s, "/p")); // defaults
        assert!(get(s, "/p") == c);
        g_free((*c).args.cast());
        (*c).args = g_strdup(c"-v \"a b\"".as_ptr());
        g_free((*c).env.cast());
        (*c).env = g_strdup(c"LOG=debug".as_ptr());
        (*c).build_first = 0;
        get(s, "/q"); // left with the defaults: not written
        assert!(has(s, "/p"));
        assert!(debug_config_store_save(s, null_mut()) != 0);
        debug_config_store_free(s);
    }
    let saved = std::fs::read_to_string(&file).unwrap();
    assert!(saved.contains("[/p]"));
    assert!(!saved.contains("[/q]"));
    let s = store_new(&file_c);
    let c = get(s, "/p");
    // SAFETY: as above
    unsafe {
        assert_eq!(text((*c).args), Some("-v \"a b\""));
        assert_eq!(text((*c).env), Some("LOG=debug"));
        assert!((*c).build_first == 0);
        assert!((*c).just_my_code != 0);
        debug_config_store_free(s);
    }
    // The file of the earlier versions: program and args only
    std::fs::write(&file, "[/old]\nprogram=build/app\nargs=-x\n").unwrap();
    let s = store_new(&file_c);
    let c = get(s, "/old");
    // SAFETY: as above
    unsafe {
        assert_eq!(text((*c).program), Some("build/app"));
        assert_eq!(text((*c).args), Some("-x"));
        assert_eq!(text((*c).cwd), Some(""));
        assert!((*c).build_first != 0);
        debug_config_store_free(s);
    }
    std::fs::remove_file(&file).unwrap();
    std::fs::remove_dir(file.parent().unwrap()).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

fn config_path(text_: Option<&str>) -> Option<String> {
    let t = text_.map(cstr);
    // SAFETY: C strings; the result is handed over
    unsafe { owned(debug_config_path(c"/p".as_ptr(), t.as_ref().map_or(null(), |t| t.as_ptr()))) }
}

fn path() {
    assert_eq!(config_path(Some("")), None);
    assert_eq!(config_path(Some("  ")), None);
    assert_eq!(config_path(None), None);
    assert_eq!(config_path(Some("build/app")).as_deref(), Some("/p/build/app"));
    assert_eq!(config_path(Some("./x/../y")).as_deref(), Some("/p/y"));
    assert_eq!(config_path(Some("/usr/bin/x")).as_deref(), Some("/usr/bin/x"));
    // SAFETY: GLib's home folder, a static string
    let home = unsafe { borrowed(glib::ffi::g_get_home_dir()) }.unwrap();
    let want = std::path::Path::new(home).join("a");
    assert_eq!(config_path(Some("~/a")).as_deref(), want.to_str());
}

fn split_args(t: &str, err: *mut *mut GError) -> *mut *mut c_char {
    let t = cstr(t);
    // SAFETY: a C string, err NULL or a location
    unsafe { debug_config_split_args(t.as_ptr(), err.cast()) }
}

fn split_env(t: &str, err: *mut *mut GError) -> *mut *mut c_char {
    let t = cstr(t);
    // SAFETY: a C string, err NULL or a location
    unsafe { debug_config_split_env(t.as_ptr(), err.cast()) }
}

fn split() {
    // SAFETY: the arrays and errors returned, freed
    unsafe {
        let v = split_args("", null_mut());
        assert!(!v.is_null());
        assert!((*v).is_null());
        g_strfreev(v);
        let v = split_args("  -v 'a b' c\\ d ", null_mut());
        assert_eq!(nth(v, 0), Some("-v"));
        assert_eq!(nth(v, 1), Some("a b"));
        assert_eq!(nth(v, 2), Some("c d"));
        assert_eq!(nth(v, 3), None);
        g_strfreev(v);
        let mut err: *mut GError = null_mut();
        assert!(split_args("\"open", &mut err).is_null());
        assert!(!err.is_null());
        g_clear_error(&mut err);
        let v = split_env("A=1 B_2=\"x y\" C=", null_mut());
        assert_eq!(nth(v, 0), Some("A=1"));
        assert_eq!(nth(v, 1), Some("B_2=x y"));
        assert_eq!(nth(v, 2), Some("C="));
        assert_eq!(nth(v, 3), None);
        g_strfreev(v);
        assert!(split_env("A=1 nope", &mut err).is_null());
        assert!(text((*err).message).unwrap().contains("nope"));
        g_clear_error(&mut err);
        assert!(split_env("1A=x", &mut err).is_null());
        g_clear_error(&mut err);
        assert!(split_env("=x", &mut err).is_null());
        g_clear_error(&mut err);
    }
}

fn merge() {
    // SAFETY: a g_malloc'd environment handed over and back, freed
    unsafe {
        let envp = g_malloc0(3 * std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;
        *envp = g_strdup(c"PATH=/bin".as_ptr());
        *envp.add(1) = g_strdup(c"A=old".as_ptr());
        let pairs = CStrv::new(&["A=new", "B=b=c"]);
        let envp = debug_config_merge_env(envp, pairs.as_ptr());
        assert_eq!(text(g_environ_getenv(envp, c"PATH".as_ptr())), Some("/bin"));
        assert_eq!(text(g_environ_getenv(envp, c"A".as_ptr())), Some("new"));
        assert_eq!(text(g_environ_getenv(envp, c"B".as_ptr())), Some("b=c"));
        g_strfreev(envp);
    }
}

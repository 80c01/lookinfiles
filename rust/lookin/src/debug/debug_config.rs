//! How a project's program is debugged (src/debug/debug_config.h)

use crate::gettext::tr;
use crate::glib::{self, cstr, strdup, Gboolean};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CString};
use std::ptr::null_mut;

/// DebugConfig: g_malloc'd, its strings too (C changes them in place)
#[repr(C)]
pub struct DebugConfig {
    pub program: *mut c_char,
    pub args: *mut c_char,
    pub cwd: *mut c_char,
    pub env: *mut c_char,
    pub python: *mut c_char,
    pub module: *mut c_char,
    pub stop_on_entry: Gboolean,
    pub build_first: Gboolean,
    pub just_my_code: Gboolean,
}

/// DebugConfigStore (opaque to C)
pub struct DebugConfigStore {
    file: Option<CString>,
    /// root -> configuration (owned)
    configs: HashMap<Vec<u8>, *mut DebugConfig>,
}

const SHELL_ERROR_FAILED: c_int = 2;

extern "C" {
    fn g_key_file_new() -> *mut c_void;
    fn g_key_file_free(kf: *mut c_void);
    fn g_key_file_load_from_file(kf: *mut c_void, file: *const c_char, flags: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_groups(kf: *mut c_void, length: *mut usize) -> *mut *mut c_char;
    fn g_key_file_get_string(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_key_file_get_boolean(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_set_string(kf: *mut c_void, group: *const c_char, key: *const c_char, string: *const c_char);
    fn g_key_file_set_boolean(kf: *mut c_void, group: *const c_char, key: *const c_char, value: Gboolean);
    fn g_key_file_save_to_file(kf: *mut c_void, filename: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_mkdir_with_parents(pathname: *const c_char, mode: c_int) -> c_int;
    fn g_path_is_absolute(file_name: *const c_char) -> Gboolean;
    fn g_shell_parse_argv(command_line: *const c_char, argcp: *mut c_int, argvp: *mut *mut *mut c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_shell_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_environ_setenv(envp: *mut *mut c_char, variable: *const c_char, value: *const c_char, overwrite: Gboolean) -> *mut *mut c_char;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

#[no_mangle]
pub extern "C" fn debug_config_new() -> *mut DebugConfig {
    // SAFETY: a g_malloc'd structure filled at once
    unsafe {
        let c = glib::g_malloc0(std::mem::size_of::<DebugConfig>()) as *mut DebugConfig;
        *c = DebugConfig {
            program: strdup(b""),
            args: strdup(b""),
            cwd: strdup(b""),
            env: strdup(b""),
            python: strdup(b""),
            module: strdup(b""),
            stop_on_entry: 0,
            build_first: 1,
            just_my_code: 1,
        };
        c
    }
}

/// # Safety
/// `c` is NULL or from debug_config_new().
#[no_mangle]
pub unsafe extern "C" fn debug_config_free(c: *mut DebugConfig) {
    if c.is_null() {
        return;
    }
    for s in [(*c).program, (*c).args, (*c).cwd, (*c).env, (*c).python, (*c).module] {
        glib::g_free(s.cast());
    }
    glib::g_free(c.cast());
}

unsafe fn is_default(c: &DebugConfig) -> bool {
    let empty = |s: *mut c_char| cstr(s).map_or(true, <[u8]>::is_empty);
    [c.program, c.args, c.cwd, c.env, c.python, c.module].into_iter().all(empty) && c.stop_on_entry == 0 && c.build_first != 0 && c.just_my_code != 0
}

/// # Safety
/// `file` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn debug_config_store_new(file: *const c_char) -> *mut DebugConfigStore {
    let mut s = DebugConfigStore { file: cstr(file).map(|f| CString::new(f).unwrap_or_default()), configs: HashMap::new() };
    let kf = g_key_file_new();
    if !file.is_null() && g_key_file_load_from_file(kf, file, 0, null_mut()) != 0 {
        let roots = g_key_file_get_groups(kf, null_mut());
        let mut g = roots;
        while !g.is_null() && !(*g).is_null() {
            let c = debug_config_new();
            let get = |key: &std::ffi::CStr| {
                let v = g_key_file_get_string(kf, *g, key.as_ptr(), null_mut());
                if v.is_null() {
                    strdup(b"")
                } else {
                    v
                }
            };
            let get_bool = |key: &std::ffi::CStr, fallback: bool| {
                let mut err: *mut c_void = null_mut();
                let v = g_key_file_get_boolean(kf, *g, key.as_ptr(), &mut err);
                if err.is_null() {
                    v
                } else {
                    glib::g_error_free(err);
                    fallback as Gboolean
                }
            };
            for (field, key) in [
                (&mut (*c).program, c"program"),
                (&mut (*c).args, c"args"),
                (&mut (*c).cwd, c"cwd"),
                (&mut (*c).env, c"env"),
                (&mut (*c).python, c"python"),
                (&mut (*c).module, c"module"),
            ] {
                glib::g_free((*field).cast());
                *field = get(key);
            }
            (*c).stop_on_entry = get_bool(c"stop-on-entry", false);
            (*c).build_first = get_bool(c"build-first", true);
            (*c).just_my_code = get_bool(c"just-my-code", true);
            if let Some(old) = s.configs.insert(cstr(*g).unwrap_or_default().to_vec(), c) {
                debug_config_free(old);
            }
            g = g.add(1);
        }
        glib::g_strfreev_notify(roots.cast());
    }
    g_key_file_free(kf);
    Box::into_raw(Box::new(s))
}

/// # Safety
/// `s` is NULL or from debug_config_store_new().
#[no_mangle]
pub unsafe extern "C" fn debug_config_store_free(s: *mut DebugConfigStore) {
    if s.is_null() {
        return;
    }
    let s = Box::from_raw(s);
    for (_, c) in s.configs {
        debug_config_free(c);
    }
}

/// # Safety
/// `s` is from debug_config_store_new(); `root` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn debug_config_store_get(s: *mut DebugConfigStore, root: *const c_char) -> *mut DebugConfig {
    let key = cstr(root).unwrap_or_default().to_vec();
    *(*s).configs.entry(key).or_insert_with(|| debug_config_new())
}

/// # Safety
/// `s` is from debug_config_store_new(); `root` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn debug_config_store_has(s: *mut DebugConfigStore, root: *const c_char) -> Gboolean {
    let c = cstr(root).and_then(|r| (*s).configs.get(r).copied());
    c.is_some_and(|c| !is_default(&*c)) as Gboolean
}

/// # Safety
/// `s` is from debug_config_store_new(); `error` is NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn debug_config_store_save(s: *mut DebugConfigStore, error: *mut *mut c_void) -> Gboolean {
    let s = &*s;
    let Some(file) = &s.file else { return 1 };
    let kf = g_key_file_new();
    let mut roots: Vec<(&Vec<u8>, *mut DebugConfig)> = s.configs.iter().filter(|(k, c)| !k.is_empty() && !is_default(&***c)).map(|(k, c)| (k, *c)).collect();
    roots.sort_by(|a, b| a.0.cmp(b.0)); // the same file for the same configurations
    for (root, c) in roots {
        let g = CString::new(root.as_slice()).unwrap_or_default();
        let c = &*c;
        for (key, value) in [(c"program", c.program), (c"args", c.args), (c"cwd", c.cwd), (c"env", c.env), (c"python", c.python), (c"module", c.module)] {
            g_key_file_set_string(kf, g.as_ptr(), key.as_ptr(), value);
        }
        g_key_file_set_boolean(kf, g.as_ptr(), c"stop-on-entry".as_ptr(), c.stop_on_entry);
        g_key_file_set_boolean(kf, g.as_ptr(), c"build-first".as_ptr(), c.build_first);
        g_key_file_set_boolean(kf, g.as_ptr(), c"just-my-code".as_ptr(), c.just_my_code);
    }
    let dir = glib::g_path_get_dirname(file.as_ptr());
    g_mkdir_with_parents(dir, 0o700);
    glib::g_free(dir.cast());
    let ok = g_key_file_save_to_file(kf, file.as_ptr(), error);
    g_key_file_free(kf);
    ok
}

/// # Safety
/// `root` and `text` are NULL or C strings.
#[no_mangle]
pub unsafe extern "C" fn debug_config_path(root: *const c_char, text: *const c_char) -> *mut c_char {
    let Some(text) = cstr(text) else { return null_mut() };
    let t = glib::strip(text);
    if t.is_empty() {
        return null_mut();
    }
    let home = cstr(glib::g_get_home_dir()).unwrap_or_default();
    let tc = CString::new(t).unwrap_or_default();
    let build = |a: &[u8], b: &[u8]| {
        let (a, b) = (CString::new(a).unwrap_or_default(), CString::new(b).unwrap_or_default());
        g_build_filename(a.as_ptr(), b.as_ptr(), std::ptr::null::<c_char>())
    };
    let out = if t == b"~" {
        strdup(home)
    } else if let Some(rest) = t.strip_prefix(b"~/") {
        build(home, rest)
    } else if g_path_is_absolute(tc.as_ptr()) != 0 || root.is_null() {
        strdup(t)
    } else {
        build(cstr(root).unwrap_or_default(), t)
    };
    let canon = glib::g_canonicalize_filename(out, std::ptr::null()); // "./build/app", "../x"
    glib::g_free(out.cast());
    canon
}

/// # Safety
/// `text` is NULL or a C string; `error` is NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn debug_config_split_args(text: *const c_char, error: *mut *mut c_void) -> *mut *mut c_char {
    let t = cstr(text).unwrap_or_default();
    let start = t.iter().take_while(|&&c| matches!(c, b' ' | b'\t' | b'\n')).count();
    if start == t.len() {
        return glib::g_malloc0(std::mem::size_of::<*mut c_char>()) as *mut *mut c_char;
    }
    let rest = CString::new(&t[start..]).unwrap_or_default();
    let mut argv: *mut *mut c_char = null_mut();
    if g_shell_parse_argv(rest.as_ptr(), null_mut(), &mut argv, error) == 0 {
        return null_mut();
    }
    argv
}

/// A variable name: letters, digits and '_', not starting with a digit
fn is_name(s: &[u8]) -> bool {
    !s.is_empty() && !s[0].is_ascii_digit() && s.iter().all(|&c| c.is_ascii_alphanumeric() || c == b'_')
}

/// # Safety
/// `text` is NULL or a C string; `error` is NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn debug_config_split_env(text: *const c_char, error: *mut *mut c_void) -> *mut *mut c_char {
    let pairs = debug_config_split_args(text, error);
    let mut p = pairs;
    while !p.is_null() && !(*p).is_null() {
        let pair = cstr(*p).unwrap_or_default();
        let named = pair.iter().position(|&c| c == b'=').is_some_and(|eq| is_name(&pair[..eq]));
        if !named {
            let message = glib::g_strdup_printf(tr("Not a NAME=value pair: %s").as_ptr(), *p);
            g_set_error_literal(error, g_shell_error_quark(), SHELL_ERROR_FAILED, message);
            glib::g_free(message.cast());
            glib::g_strfreev_notify(pairs.cast());
            return null_mut();
        }
        p = p.add(1);
    }
    pairs
}

/// # Safety
/// `envp` is NULL or a g_strfreev() vector (taken); `pairs` NULL or a
/// NULL-terminated vector of C strings.
#[no_mangle]
pub unsafe extern "C" fn debug_config_merge_env(mut envp: *mut *mut c_char, pairs: *const *const c_char) -> *mut *mut c_char {
    let mut p = pairs;
    while !p.is_null() && !(*p).is_null() {
        let pair = cstr(*p).unwrap_or_default();
        if let Some(eq) = pair.iter().position(|&c| c == b'=') {
            let (name, value) = (CString::new(&pair[..eq]).unwrap_or_default(), CString::new(&pair[eq + 1..]).unwrap_or_default());
            envp = g_environ_setenv(envp, name.as_ptr(), value.as_ptr(), 1);
        }
        p = p.add(1);
    }
    envp
}

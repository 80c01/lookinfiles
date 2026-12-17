//! A build or test task (src/tasks/task_def.h)

use crate::glib::{self, cstr, Gboolean};
use std::ffi::c_char;

extern "C" {
    fn g_strdupv(v: *const *mut c_char) -> *mut *mut c_char;
    fn g_strv_equal(a: *const *const c_char, b: *const *const c_char) -> Gboolean;
}

/// TaskDef
#[repr(C)]
pub struct TaskDef {
    pub label: *mut c_char,
    pub detail: *mut c_char,
    pub argv: *mut *mut c_char,
    pub dir: *mut c_char,
    pub env: *mut *mut c_char,
    pub matcher: *mut c_char,
    pub shell: Gboolean,
    pub tex_root: *mut c_char,
}

/// # Safety
/// `label` and `dir` are NULL or C strings; `argv` NULL or a NULL-ended
/// array of C strings.
#[no_mangle]
pub unsafe extern "C" fn task_def_new(label: *const c_char, argv: *const *const c_char, dir: *const c_char) -> *mut TaskDef {
    let def = glib::g_malloc0(std::mem::size_of::<TaskDef>()) as *mut TaskDef;
    (*def).label = glib::g_strdup(label);
    (*def).argv = g_strdupv(argv.cast());
    (*def).dir = glib::g_strdup(dir);
    def
}

/// # Safety
/// `def` is NULL or a TaskDef.
#[no_mangle]
pub unsafe extern "C" fn task_def_copy(def: *const TaskDef) -> *mut TaskDef {
    let Some(d) = def.as_ref() else { return std::ptr::null_mut() };
    let copy = task_def_new(d.label, d.argv.cast(), d.dir);
    (*copy).detail = glib::g_strdup(d.detail);
    (*copy).env = g_strdupv(d.env);
    (*copy).matcher = glib::g_strdup(d.matcher);
    (*copy).shell = d.shell;
    (*copy).tex_root = glib::g_strdup(d.tex_root);
    copy
}

/// # Safety
/// `def` is NULL or a TaskDef.
#[no_mangle]
pub unsafe extern "C" fn task_def_free(def: *mut TaskDef) {
    let Some(d) = def.as_ref() else { return };
    for p in [d.label, d.detail, d.dir, d.matcher, d.tex_root] {
        glib::g_free(p.cast());
    }
    glib::g_strfreev_notify(d.argv.cast());
    glib::g_strfreev_notify(d.env.cast());
    glib::g_free(def.cast());
}

/// NULL and an empty array are equal
unsafe fn strv_equal(a: *mut *mut c_char, b: *mut *mut c_char) -> bool {
    if a.is_null() || b.is_null() {
        return (a.is_null() || (*a).is_null()) && (b.is_null() || (*b).is_null());
    }
    g_strv_equal(a.cast(), b.cast()) != 0
}

/// # Safety
/// `a` and `b` are NULL or TaskDefs.
#[no_mangle]
pub unsafe extern "C" fn task_def_equal(a: *const TaskDef, b: *const TaskDef) -> Gboolean {
    let (Some(x), Some(y)) = (a.as_ref(), b.as_ref()) else { return (a == b) as Gboolean };
    (cstr(x.dir) == cstr(y.dir) && strv_equal(x.argv, y.argv) && strv_equal(x.env, y.env)) as Gboolean
}

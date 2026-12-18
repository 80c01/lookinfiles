//! git_mirror: the listing, and the copy read from a tar stream.

use crate::support::{borrowed, cstr, owned, tmp_dir, CStrv, Suite};
use glib::ffi::{g_clear_error, g_hash_table_destroy, g_hash_table_lookup, g_hash_table_size, g_ptr_array_unref, GError};
use gtk4::gio::ffi as gio;
use lookin::git::git_log::git_read_log;
use lookin::git::git_mirror::{git_mirror_extract, git_mirror_parse_listing};
use lookin::git::git_utils::git_read_branch;
use std::ffi::c_uint;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "git_mirror",
    display: false,
    cases: &[("listing", listing), ("extract", extract), ("copy_readable", copy_readable)],
    ..Suite::BASE
};

fn listing() {
    let out = b"41 1795343863.2 HEAD\0120 1795343800 refs/heads/main\0bad\x009 1 cut";
    // SAFETY: out and its length; the table is freed
    unsafe {
        let l = git_mirror_parse_listing(out.as_ptr().cast(), out.len()).cast::<glib::ffi::GHashTable>();
        assert_eq!(g_hash_table_size(l), 2);
        assert_eq!(borrowed(g_hash_table_lookup(l, c"HEAD".as_ptr().cast()).cast()), Some("41 1795343863.2"));
        assert_eq!(borrowed(g_hash_table_lookup(l, c"refs/heads/main".as_ptr().cast()).cast()), Some("120 1795343800"));
        g_hash_table_destroy(l);
    }
}

/// A ustar header for name (with prefix) of size bytes, type
fn header(a: &mut Vec<u8>, prefix: Option<&str>, name: &str, size: usize, kind: u8) {
    let mut h = [0u8; 512];
    let n = name.len().min(100);
    h[..n].copy_from_slice(&name.as_bytes()[..n]);
    let sz = format!("{size:011o}");
    h[124..124 + 11].copy_from_slice(sz.as_bytes());
    h[156] = kind;
    h[257..262].copy_from_slice(b"ustar");
    if let Some(p) = prefix {
        h[345..345 + p.len()].copy_from_slice(p.as_bytes());
    }
    a.extend_from_slice(&h);
}

fn data(a: &mut Vec<u8>, text: &str) {
    a.extend_from_slice(text.as_bytes());
    let n = text.len();
    if n % 512 != 0 {
        a.extend(std::iter::repeat_n(0u8, 512 - n % 512));
    }
}

fn extract_from(input: *mut gio::GInputStream, dir: &str, files: &mut c_uint, err: *mut *mut GError) -> bool {
    let d = cstr(dir);
    // SAFETY: a live stream, a C string, two locations
    unsafe { git_mirror_extract(input.cast(), d.as_ptr(), null_mut(), files, err.cast()) != 0 }
}

fn extract() {
    let mut a = Vec::new();
    header(&mut a, None, "./HEAD", 4, b'0');
    data(&mut a, "main");
    header(&mut a, Some("refs/heads"), "dev", 3, b'0');
    data(&mut a, "abc");
    header(&mut a, None, "refs/", 0, b'5');
    header(&mut a, None, "././@LongLink", 9, b'L');
    data(&mut a, "objects/x");
    header(&mut a, None, "ignored-short-name", 2, b'0');
    data(&mut a, "xy");
    header(&mut a, None, "../escape", 2, b'0');
    data(&mut a, "no");
    a.extend_from_slice(&[0u8; 1024]);
    let dir = tmp_dir("mirror-XXXXXX");
    let dir_s = dir.to_str().unwrap();
    let mut files: c_uint = 0;
    let mut err: *mut GError = null_mut();
    // SAFETY: a stream over a, which outlives it
    let input = unsafe { gio::g_memory_input_stream_new_from_data(a.as_ptr() as *mut u8, a.len() as isize, None) };
    assert!(extract_from(input, dir_s, &mut files, &mut err));
    assert!(err.is_null());
    assert_eq!(files, 3);
    assert_eq!(std::fs::read_to_string(dir.join("HEAD")).unwrap(), "main");
    assert!(dir.join("refs/heads/dev").is_file());
    assert_eq!(std::fs::read_to_string(dir.join("objects/x")).unwrap(), "xy"); // the long name
    assert!(!dir.parent().unwrap().join("escape").exists());
    // SAFETY: the stream made above
    unsafe { glib::gobject_ffi::g_object_unref(input.cast()) };
    // Cut short
    // SAFETY: a stream over the start of a
    let input = unsafe { gio::g_memory_input_stream_new_from_data(a.as_ptr() as *mut u8, 512 + 2, None) };
    assert!(!extract_from(input, dir_s, &mut files, &mut err));
    // SAFETY: the error set
    unsafe {
        assert!(!err.is_null());
        assert_eq!((*err).domain, gio::g_io_error_quark());
        assert_eq!((*err).code, gio::G_IO_ERROR_PARTIAL_INPUT);
        g_clear_error(&mut err);
        glib::gobject_ffi::g_object_unref(input.cast());
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A real .git sent through tar as the machine does: libgit2 reads its copy
fn copy_readable() {
    if glib::find_program_in_path("git").is_none() || glib::find_program_in_path("tar").is_none() {
        crate::support::skip("no git or tar");
        return;
    }
    let base = tmp_dir("mirror-repo-XXXXXX");
    let b = base.to_str().unwrap();
    let status = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!(
            "cd '{b}' && git init -q -b main src && cd src && echo a > a.txt && git add a.txt \
&& git -c user.name=t -c user.email=t@t commit -qm first"
        ))
        .status()
        .unwrap();
    if !status.success() {
        crate::support::skip("git could not make a repository");
        return;
    }
    let script = format!("cd '{b}/src/.git' && find . -type f -print0 | tar --format=ustar -cf - --null -T -");
    let argv = CStrv::new(&["sh", "-c", &script]);
    let gitdir = base.join("copy").join(".git");
    let mut files: c_uint = 0;
    // SAFETY: a subprocess of the case, waited for and dropped
    unsafe {
        let p = gio::g_subprocess_newv(argv.as_ptr(), gio::G_SUBPROCESS_FLAGS_STDOUT_PIPE, null_mut());
        assert!(!p.is_null());
        assert!(extract_from(gio::g_subprocess_get_stdout_pipe(p), gitdir.to_str().unwrap(), &mut files, null_mut()));
        gio::g_subprocess_wait(p, null_mut(), null_mut());
        glib::gobject_ffi::g_object_unref(p.cast());
    }
    assert!(files > 3);
    let copy = cstr(base.join("copy").to_str().unwrap());
    // SAFETY: a C string; the results are handed over
    unsafe {
        assert_eq!(owned(git_read_branch(copy.as_ptr())).as_deref(), Some("main"));
        let log = git_read_log(copy.as_ptr(), 0, 10, null_mut(), null(), 0, null_mut(), null_mut()).cast::<glib::ffi::GPtrArray>();
        assert!(!log.is_null());
        assert_eq!((*log).len, 1);
        g_ptr_array_unref(log);
    }
    let _ = std::fs::remove_dir_all(&base);
}

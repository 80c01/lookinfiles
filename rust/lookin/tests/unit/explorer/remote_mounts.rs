//! remote_mounts: mount points in the runtime directory, /proc/self/mounts
//! parsing, owner files. $XDG_RUNTIME_DIR points to a temporary directory;
//! nothing is mounted.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::explorer::remote_mounts::{
    remote_mounts_claim, remote_mounts_dir, remote_mounts_is_mounted, remote_mounts_owner, remote_mounts_parse,
    remote_mounts_unmount,
};
use std::cell::RefCell;
use std::path::{Path, PathBuf};

pub const SUITE: Suite = Suite {
    name: "remote_mounts",
    display: false,
    cases: &[("dir_in_runtime", dir_in_runtime), ("parse", parse), ("owner_and_unmount", owner_and_unmount)],
    init: Some(init),
    fini: Some(fini),
};

thread_local! {
    static TMP_RUN: RefCell<PathBuf> = RefCell::new(PathBuf::new());
}

fn init() {
    let tmp = crate::support::tmp_dir("remote_mounts_test_XXXXXX");
    crate::support::setenv("XDG_RUNTIME_DIR", tmp.to_str().unwrap());
    TMP_RUN.set(tmp);
}

fn fini() {
    let _ = std::fs::remove_dir_all(TMP_RUN.with_borrow(PathBuf::clone));
}

fn dir_of(id: Option<&str>) -> Option<String> {
    let i = id.map(cstr);
    // SAFETY: NULL or a C string; the result is NULL or g_malloc'd
    unsafe { owned(remote_mounts_dir(i.as_ref().map_or(std::ptr::null(), |i| i.as_ptr()))) }
}

fn is_mounted(dir: &str) -> bool {
    let d = cstr(dir);
    // SAFETY: a C string
    unsafe { remote_mounts_is_mounted(d.as_ptr()) != 0 }
}

fn owner(dir: &str) -> i32 {
    let d = cstr(dir);
    // SAFETY: a C string
    unsafe { remote_mounts_owner(d.as_ptr()) }
}

fn unmount(dir: &str) -> bool {
    let d = cstr(dir);
    // SAFETY: a C string
    unsafe { remote_mounts_unmount(d.as_ptr()) != 0 }
}

fn dir_in_runtime() {
    let dir = dir_of(Some("rem_1")).unwrap();
    let want = TMP_RUN.with_borrow(|t| t.join("lookinfiles").join("remotes").join("rem_1"));
    assert_eq!(dir, want.to_str().unwrap());
    assert!(Path::new(&dir).is_dir());
    assert!(!is_mounted(&dir));
    assert_eq!(dir_of(Some("")), None);
    assert_eq!(dir_of(None), None);
}

fn parse_list(text: Option<&str>, root: &str) -> Vec<String> {
    let (t, r) = (text.map(cstr), cstr(root));
    // SAFETY: NULL or C strings; the array (of g_malloc'd paths) is
    // unreferenced once read
    unsafe {
        let a = remote_mounts_parse(t.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()), r.as_ptr()) as *mut glib::ffi::GPtrArray;
        let v = (0..(*a).len as usize).map(|i| borrowed(*(*a).pdata.add(i) as *const _).unwrap().to_string()).collect();
        glib::ffi::g_ptr_array_unref(a);
        v
    }
}

fn parse() {
    let text = concat!(
        "proc /proc proc rw,nosuid 0 0\n",
        "me@host: /run/user/1000/lookinfiles/remotes/rem_1 fuse.sshfs rw,user_id=1000 0 0\n",
        "me@box:/srv /run/user/1000/lookinfiles/remotes/ssh_my\\040box fuse.sshfs rw 0 0\n",
        "tmpfs /run/user/1000/lookinfiles/remotes/rem_2 tmpfs rw 0 0\n",
        "me@other: /home/me/mnt fuse.sshfs rw 0 0\n",
        "me@x: /run/user/1000/lookinfiles/remotes fuse.sshfs rw 0 0\n",
        "me@y: /run/user/1000/lookinfiles/remotes2/a fuse.sshfs rw 0 0\n"
    );
    let found = parse_list(Some(text), "/run/user/1000/lookinfiles/remotes");
    assert_eq!(found.len(), 2);
    assert_eq!(found[0], "/run/user/1000/lookinfiles/remotes/rem_1");
    assert_eq!(found[1], "/run/user/1000/lookinfiles/remotes/ssh_my box");

    let found = parse_list(Some(text), "/run/user/1000/lookinfiles/remotes/");
    assert_eq!(found.len(), 2);

    let found = parse_list(None, "/x");
    assert_eq!(found.len(), 0);
}

fn owner_and_unmount() {
    let dir = dir_of(Some("rem_owner")).unwrap();
    assert_eq!(owner(&dir), 0);
    let d = cstr(&dir);
    // SAFETY: a C string
    unsafe { remote_mounts_claim(d.as_ptr()) };
    assert_eq!(owner(&dir), std::process::id() as i32);

    // Not mounted: the owner file and the empty mount point go
    assert!(unmount(&dir));
    assert_eq!(owner(&dir), 0);
    assert!(!Path::new(&dir).exists());

    // A folder with files (not a mount) is never emptied
    let dir = dir_of(Some("rem_full")).unwrap();
    let file = Path::new(&dir).join("keep.txt");
    std::fs::write(&file, "data").unwrap();
    assert!(unmount(&dir));
    assert!(file.is_file());
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_dir(&dir);
}

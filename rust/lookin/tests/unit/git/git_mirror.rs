//! git_mirror: the listing, and the copy read from a tar stream.

use crate::support::{cstr, tmp_dir, Suite};
use gtk4::gio;
use gtk4::prelude::*;
use lookin::git::git_log::git_read_log;
use lookin::git::git_mirror::{git_mirror_extract, git_mirror_parse_listing};
use lookin::git::git_utils::git_read_branch;

pub const SUITE: Suite = Suite {
    name: "git_mirror",
    display: false,
    cases: &[("listing", listing), ("extract", extract), ("copy_readable", copy_readable)],
    ..Suite::BASE
};

fn listing() {
    let out = b"41 1795343863.2 HEAD\x00120 1795343800 refs/heads/main\0bad\x009 1 cut";
    let l = git_mirror_parse_listing(out);
    assert_eq!(l.len(), 2);
    assert_eq!(l.get(&b"HEAD"[..]).map(Vec::as_slice), Some(&b"41 1795343863.2"[..]));
    assert_eq!(l.get(&b"refs/heads/main"[..]).map(Vec::as_slice), Some(&b"120 1795343800"[..]));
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

fn extract_from(input: &gio::InputStream, dir: &str, files: &mut u32, err: &mut Option<glib::Error>) -> bool {
    match git_mirror_extract(input, dir.as_bytes(), None, files) {
        Ok(()) => true,
        Err(e) => {
            *err = Some(e);
            false
        }
    }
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
    header(&mut a, None, "..\\escape", 2, b'0'); // out of the folder on Windows
    data(&mut a, "no");
    header(&mut a, None, "C:escape", 2, b'0');
    data(&mut a, "no");
    a.extend_from_slice(&[0u8; 1024]);
    let dir = tmp_dir("mirror-XXXXXX");
    let dir_s = dir.to_str().unwrap();
    let mut files: u32 = 0;
    let mut err: Option<glib::Error> = None;
    let input = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(&a[..]));
    assert!(extract_from(input.upcast_ref(), dir_s, &mut files, &mut err));
    assert!(err.is_none());
    assert_eq!(files, 3);
    assert_eq!(std::fs::read_to_string(dir.join("HEAD")).unwrap(), "main");
    assert!(dir.join("refs/heads/dev").is_file());
    assert_eq!(std::fs::read_to_string(dir.join("objects/x")).unwrap(), "xy"); // the long name
    assert!(!dir.parent().unwrap().join("escape").exists());
    assert!(!dir.join("..\\escape").exists());
    assert!(!dir.join("C:escape").exists());
    // Cut short
    let input = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(&a[..512 + 2]));
    assert!(!extract_from(input.upcast_ref(), dir_s, &mut files, &mut err));
    assert!(err.is_some());
    assert_eq!(err.unwrap().kind::<gio::IOErrorEnum>(), Some(gio::IOErrorEnum::PartialInput));
    // A long name of 8 GB announced: refused, not allocated
    let mut a = Vec::new();
    header(&mut a, None, "././@LongLink", 0o77777777777, b'L');
    let input = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(&a[..]));
    let mut err: Option<glib::Error> = None;
    assert!(!extract_from(input.upcast_ref(), dir_s, &mut files, &mut err));
    assert_eq!(err.unwrap().kind::<gio::IOErrorEnum>(), Some(gio::IOErrorEnum::InvalidData));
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
    let gitdir = base.join("copy").join(".git");
    let mut files: u32 = 0;
    let p = gio::Subprocess::newv(
        &[std::ffi::OsStr::new("sh"), std::ffi::OsStr::new("-c"), std::ffi::OsStr::new(&script)],
        gio::SubprocessFlags::STDOUT_PIPE,
    );
    assert!(p.is_ok());
    let p = p.unwrap();
    let mut err = None;
    assert!(extract_from(&p.stdout_pipe().unwrap(), gitdir.to_str().unwrap(), &mut files, &mut err));
    let _ = p.wait(gio::Cancellable::NONE);
    assert!(files > 3);
    let copy = cstr(base.join("copy").to_str().unwrap());
    assert_eq!(git_read_branch(copy.to_bytes()).as_deref(), Some(&b"main"[..]));
    let log = git_read_log(copy.to_bytes(), 0, 10, None, None, false, None);
    assert!(log.is_some());
    assert_eq!(log.unwrap().0.len(), 1);
    let _ = std::fs::remove_dir_all(&base);
}

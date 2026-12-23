//! file_save: in-place saves keep links, modes and read-only files.

use crate::support::{set_contents, skip, tmp_dir, Suite};
use lookin::editor::file_save::{file_save_text, file_save_text_soon, file_save_wait, Turn};
use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

pub const SUITE: Suite = Suite {
    name: "file_save",
    display: false,
    cases: &[
        ("new_and_existing", new_and_existing),
        ("soon", soon),
        #[cfg(not(windows))]
        ("mode_kept", mode_kept),
        #[cfg(not(windows))]
        ("symlink_kept", symlink_kept),
        #[cfg(not(windows))]
        ("read_only_refused", read_only_refused),
    ],
    ..Suite::BASE
};

/// file_save_text() of text (its first len bytes when len >= 0), its error
/// kept when asked
fn save(path: &std::path::Path, text: &str, len: isize, err: Option<&mut Option<glib::Error>>) -> bool {
    let t = if len >= 0 { &text.as_bytes()[..len as usize] } else { text.as_bytes() };
    match file_save_text(path.to_str().unwrap().as_bytes(), t) {
        Ok(()) => true,
        Err(e) => {
            if let Some(err) = err {
                *err = Some(e);
            }
            false
        }
    }
}

fn read_all(path: &std::path::Path) -> String {
    std::fs::read_to_string(path).expect("readable")
}

fn new_and_existing() {
    let dir = tmp_dir("file-save-XXXXXX");
    let path = dir.join("a.txt");
    assert!(save(&path, "one", -1, None));
    assert_eq!(read_all(&path), "one");
    assert!(save(&path, "two\r\nlines", 5, None));
    assert_eq!(read_all(&path), "two\r\n");
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

/// A write that waits (as for a busy disk) gives the hand back after its
/// patience, ends from the main loop, and the writes keep their order
fn soon() {
    let dir = tmp_dir("file-save-XXXXXX");
    let path = dir.join("a.txt");
    let name = path.to_str().unwrap().as_bytes().to_vec();
    let log: Rc<RefCell<Vec<&str>>> = Rc::default();
    let write = |text: &'static str, patience: Duration| {
        let log = log.clone();
        file_save_text_soon(name.clone(), text.into(), patience, move |r| {
            assert!(r.is_ok());
            log.borrow_mut().push(text);
        });
    };
    // the disk answers: done at once
    write("one", Duration::from_secs(10));
    assert_eq!(*log.borrow(), ["one"]);
    assert_eq!(read_all(&path), "one");
    // held up
    let busy = Turn::take();
    let start = Instant::now();
    write("two", Duration::from_millis(20));
    write("three", Duration::ZERO);
    assert!(start.elapsed() < Duration::from_secs(5));
    assert_eq!(log.borrow().len(), 1);
    assert_eq!(read_all(&path), "one");
    drop(busy);
    // a plain save comes after them
    assert!(save(&path, "four", -1, None));
    file_save_wait();
    assert_eq!(read_all(&path), "four");
    let context = glib::MainContext::default();
    while log.borrow().len() < 3 {
        context.iteration(true);
    }
    assert_eq!(log.borrow()[0], "one"); // (each once)
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[cfg(not(windows))]
fn mode_kept() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tmp_dir("file-save-XXXXXX");
    let path = dir.join("run.sh");
    set_contents(&path, "#!/bin/sh\n");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o750)).unwrap();
    assert!(save(&path, "#!/bin/sh\necho hi\n", -1, None));
    let st = std::fs::metadata(&path).unwrap();
    assert_eq!(st.permissions().mode() & 0o777, 0o750);
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[cfg(not(windows))]
fn symlink_kept() {
    let dir = tmp_dir("file-save-XXXXXX");
    let real = dir.join("real.txt");
    let link = dir.join("link.txt");
    set_contents(&real, "old");
    std::os::unix::fs::symlink("real.txt", &link).unwrap(); // relative target
    assert!(save(&link, "new", -1, None));
    let target = std::fs::read_link(&link).unwrap();
    assert_eq!(target.to_str(), Some("real.txt")); // still a link
    assert_eq!(read_all(&real), "new");
    std::fs::remove_file(&link).unwrap();
    std::fs::remove_file(&real).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

#[cfg(not(windows))]
fn read_only_refused() {
    use std::os::unix::fs::PermissionsExt;
    // SAFETY: no precondition
    if unsafe { libc::geteuid() } == 0 {
        skip("root writes read-only files");
        return;
    }
    let dir = tmp_dir("file-save-XXXXXX");
    let path = dir.join("ro.txt");
    set_contents(&path, "keep");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
    let mut err = None;
    assert!(!save(&path, "lost", -1, Some(&mut err)));
    assert!(err.expect("an error").matches(glib::FileError::Acces));
    assert_eq!(read_all(&path), "keep");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_dir(&dir).unwrap();
}

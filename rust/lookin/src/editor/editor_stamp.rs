//! Disk version tracking for open editor buffers (editor/editor_stamp.rs)

use crate::core::{vfs, vfs_watch};
use crate::glib::cstring;
use crate::preview::preview_cache::{stamp_of, FileStamp};

/// What is known of a file on disk
#[derive(Clone, Copy, Debug, Default)]
pub struct EditorStamp {
    pub valid: bool,
    pub exists: bool,
    pub file: FileStamp,
}

/// The last reading of a remote path over SFTP (no wait): exists, size,
/// mtime in seconds; None when unknown (no SFTP session)
fn remote_stamp(path: &[u8]) -> Option<(bool, i64, i64)> {
    let c = cstring(path);
    let (mut exists, mut size, mut mtime) = (0, 0i64, 0i64);
    // SAFETY: a C string and three locals
    let known = unsafe { vfs_watch::vfs_watch_stamp(c.as_ptr(), &mut exists, &mut size, &mut mtime) } != 0;
    known.then_some((exists != 0, size, mtime))
}

fn is_remote(path: &[u8]) -> bool {
    let c = cstring(path);
    // SAFETY: a C string
    unsafe { vfs::vfs_is_remote(c.as_ptr()) != 0 }
}

/// The stamp of path now (not valid for an empty path)
pub fn editor_stamp_read(path: &[u8]) -> EditorStamp {
    let mut out = EditorStamp::default();
    if path.is_empty() {
        return out;
    }
    out.valid = true;
    let stamp = if is_remote(path) {
        // The last reading over SFTP (no wait): seconds, no inode. Unknown
        // (no SFTP session): not valid, so nothing is taken as changed
        let Some((exists, size, mtime)) = remote_stamp(path) else {
            out.valid = false;
            return out;
        };
        exists.then_some(FileStamp { size, mtime_ns: mtime.wrapping_mul(1_000_000_000), inode: 0 })
    } else {
        stamp_of(path)
    };
    if let Some(s) = stamp {
        out.exists = true;
        out.file = s;
    }
    out
}

/// Both stamps valid and the same
pub fn editor_stamp_equal(a: &EditorStamp, b: &EditorStamp) -> bool {
    a.valid && b.valid && a.exists == b.exists && (!a.exists || a.file == b.file)
}

/// Whether path changed since recorded (both valid), and its stamp now
pub fn editor_stamp_changed(path: &[u8], recorded: &EditorStamp) -> (bool, EditorStamp) {
    let now = editor_stamp_read(path);
    (recorded.valid && now.valid && !editor_stamp_equal(recorded, &now), now)
}

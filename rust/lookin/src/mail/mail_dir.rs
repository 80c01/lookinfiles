//! Maildir and MH mail folders in the directory preview (see
//! src/mail/mail_dir.h): a table of the newest messages instead of the
//! plain listing.

use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, Gboolean};
use crate::preview::preview_doc as pd;
use crate::preview::preview_doc::PreviewDoc;
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::null_mut;

const HEADER_BYTES: usize = 64 * 1024;
const MAX_FILES: usize = 100000;

// MailDirKind
const MAIL_DIR_NONE: c_int = 0;
const MAIL_DIR_MAILDIR: c_int = 1;
const MAIL_DIR_MH: c_int = 2;

/// The beginning of MailMessage (src/mail/mail_message.h)
#[repr(C)]
struct MailMessage {
    from: *mut c_char,
    to: *mut c_char,
    cc: *mut c_char,
    subject: *mut c_char,
    date_raw: *mut c_char,
    date: i64,
}

extern "C" {
    // MailMessage* as c_void, as the other modules declare them
    fn mail_message_parse(data: *const c_char, len: usize, max_part: usize) -> *mut c_void;
    fn mail_message_free(msg: *mut c_void);
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    fn g_dir_open(path: *const c_char, flags: c_uint, error: *mut *mut c_void) -> *mut c_void;
    fn g_dir_read_name(dir: *mut c_void) -> *const c_char;
    fn g_dir_close(dir: *mut c_void);
}

struct Item {
    path: Vec<u8>,
    mtime: i64,
    unread: bool,
    replied: bool,
    flagged: bool,
    from: Option<Vec<u8>>,
    subject: Option<Vec<u8>>,
    date: i64,
}

fn join(dir: &[u8], child: &[u8]) -> Vec<u8> {
    let (d, c) = (glib::cstring(dir), glib::cstring(child));
    // SAFETY: C strings; the result is a new string
    unsafe { glib::take(g_build_filename(d.as_ptr(), c.as_ptr(), std::ptr::null::<c_char>())) }.unwrap_or_default()
}

fn metadata(path: &[u8]) -> Option<std::fs::Metadata> {
    std::fs::metadata(glib::path_from_bytes(path)).ok()
}

fn is_dir(dir: &[u8], child: &[u8]) -> bool {
    metadata(&join(dir, child)).is_some_and(|m| m.is_dir())
}

fn kind(path: &[u8]) -> c_int {
    if is_dir(path, b"cur") && is_dir(path, b"new") {
        return MAIL_DIR_MAILDIR;
    }
    // g_file_test(G_FILE_TEST_EXISTS) follows links, as metadata() does
    if metadata(&join(path, b".mh_sequences")).is_some() {
        MAIL_DIR_MH
    } else {
        MAIL_DIR_NONE
    }
}

/// # Safety
/// `path` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn mail_dir_kind(path: *const c_char) -> c_int {
    cstr(path).map_or(MAIL_DIR_NONE, kind)
}

#[cfg(unix)]
fn mtime_of(m: &std::fs::Metadata) -> i64 {
    std::os::unix::fs::MetadataExt::mtime(m)
}

#[cfg(not(unix))]
fn mtime_of(m: &std::fs::Metadata) -> i64 {
    match m.modified().map(|t| t.duration_since(std::time::UNIX_EPOCH)) {
        Ok(Ok(d)) => d.as_secs() as i64,
        Ok(Err(e)) => -(e.duration().as_secs_f64().ceil() as i64),
        Err(_) => 0,
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// The names of a folder, in the order g_dir_read_name() gives them
fn read_dir(dir: &[u8]) -> Option<Vec<Vec<u8>>> {
    let d = glib::cstring(dir);
    // SAFETY: a C string; the names are copied before the next read
    unsafe {
        let gdir = g_dir_open(d.as_ptr(), 0, null_mut());
        if gdir.is_null() {
            return None;
        }
        let mut names = Vec::new();
        loop {
            let name = g_dir_read_name(gdir);
            let Some(n) = cstr(name) else { break };
            names.push(n.to_vec());
        }
        g_dir_close(gdir);
        Some(names)
    }
}

/// Files of dir as Items (Maildir: unread in new/, flags after ":2,")
fn list_files(dir: &[u8], maildir_new: bool, mh: bool, out: &mut Vec<Item>) {
    let Some(names) = read_dir(dir) else { return };
    for name in names {
        if out.len() >= MAX_FILES {
            break;
        }
        if name[0] == b'.' || (mh && !name.iter().all(u8::is_ascii_digit)) {
            continue;
        }
        let path = join(dir, &name);
        let Some(m) = metadata(&path).filter(|m| m.is_file()) else { continue };
        let mut it = Item { path, mtime: mtime_of(&m), unread: false, replied: false, flagged: false, from: None, subject: None, date: -1 };
        if !mh {
            // Maildir names start with the delivery time
            if name[0].is_ascii_digit() {
                let t = glib::ascii_strtoll(&name).0;
                if t > 0 {
                    it.mtime = t;
                }
            }
            let info = find(&name, b":2,").or_else(|| find(&name, b";2,")).or_else(|| find(&name, b"!2,"));
            let flags = info.map_or(&b""[..], |i| &name[i + 3..]);
            it.unread = maildir_new || !flags.contains(&b'S');
            it.replied = flags.contains(&b'R');
            it.flagged = flags.contains(&b'F');
        } else {
            it.mtime = glib::ascii_strtoll(&name).0; // MH: the number orders
        }
        out.push(it);
    }
}

unsafe fn read_headers(it: &mut Item) {
    use std::io::Read;
    let Ok(f) = std::fs::File::open(glib::path_from_bytes(&it.path)) else { return };
    let mut buf = Vec::with_capacity(HEADER_BYTES);
    // What was read before an error is kept, as fread() does
    let _ = f.take(HEADER_BYTES as u64).read_to_end(&mut buf);
    // The header block only (g_strstr_len stops at a NUL byte)
    let text = glib::until_nul(&buf);
    let n = buf.len();
    let end = find(text, b"\n\n");
    let end_crlf = find(text, b"\r\n\r\n");
    let mut len = end.map_or(n, |e| e + 1);
    if let Some(e) = end_crlf {
        if e + 2 < len {
            len = e + 2;
        }
    }
    let m = mail_message_parse(buf.as_ptr().cast(), len, 0);
    let msg = &*m.cast::<MailMessage>();
    it.from = cstr(msg.from).map(<[u8]>::to_vec);
    it.subject = cstr(msg.subject).map(<[u8]>::to_vec);
    it.date = if msg.date >= 0 { msg.date } else { it.mtime };
    mail_message_free(m);
}

/// MH "unseen: 1-3 7" sequence marks
fn mh_unseen(path: &[u8], items: &mut [Item]) {
    let Ok(text) = std::fs::read(glib::path_from_bytes(&join(path, b".mh_sequences"))) else { return };
    for line in glib::until_nul(&text).split(|&c| c == b'\n') {
        let Some(rest) = line.strip_prefix(b"unseen:") else { continue };
        for range in rest.split(|&c| c == b' ' || c == b'\t') {
            if range.is_empty() {
                continue;
            }
            let lo = glib::ascii_strtoll(range).0;
            let hi = match range.iter().position(|&c| c == b'-') {
                Some(d) => glib::ascii_strtoll(&range[d + 1..]).0,
                None => lo,
            };
            for it in items.iter_mut() {
                if it.mtime >= lo && it.mtime <= hi {
                    it.unread = true;
                }
            }
        }
    }
}

fn format_date(t: i64) -> Vec<u8> {
    if t < 0 {
        return Vec::new();
    }
    // SAFETY: GLib calls on a date time owned here
    unsafe {
        let dt = glib::g_date_time_new_from_unix_local(t);
        if dt.is_null() {
            return Vec::new();
        }
        let s = glib::take(g_date_time_format(dt, c"%Y-%m-%d %H:%M".as_ptr()));
        glib::g_date_time_unref(dt);
        s.unwrap_or_default()
    }
}

/// # Safety
/// `path` and `name` are NULL or C strings; `cancellable` NULL or a GCancellable
#[no_mangle]
pub unsafe extern "C" fn mail_dir_preview(path: *const c_char, name: *const c_char, max_messages: c_uint, cancellable: *mut c_void) -> *mut PreviewDoc {
    let k = mail_dir_kind(path);
    if k == MAIL_DIR_NONE {
        return null_mut();
    }
    let path = cstr(path).unwrap_or_default();
    let mut items: Vec<Item> = Vec::new();
    let mut folders: Vec<Vec<u8>> = Vec::new();
    if k == MAIL_DIR_MAILDIR {
        list_files(&join(path, b"cur"), false, false, &mut items);
        list_files(&join(path, b"new"), true, false, &mut items);
        // Maildir++ subfolders: ".Sent", ".Archive.2026"
        for entry in read_dir(path).unwrap_or_default() {
            if entry[0] == b'.' && entry.len() > 1 && is_dir(path, &entry) {
                folders.push(entry[1..].to_vec());
            }
        }
        folders.sort();
    } else {
        list_files(path, false, true, &mut items);
        mh_unseen(path, &mut items);
    }
    let total = items.len() as c_uint;
    let unread = items.iter().filter(|it| it.unread).count() as c_uint;
    // The newest messages, shown oldest first (newest last, like a mail client)
    items.sort_by(|x, y| y.mtime.cmp(&x.mtime));
    items.truncate(max_messages as usize);
    for it in items.iter_mut() {
        if g_cancellable_is_cancelled(cancellable) != 0 {
            break;
        }
        read_headers(it);
    }
    for it in items.iter_mut() {
        it.mtime = it.date; // sort by the message dates read
    }
    items.sort_by(|x, y| x.mtime.cmp(&y.mtime));

    let doc = pd::preview_doc_new();
    (*doc).monospace = 1;
    (*doc).wrap = 0;
    let kind_label = if k == MAIL_DIR_MAILDIR { tr("Maildir folder") } else { tr("MH folder") };
    let format = ntr("%1$s · %2$u message, %3$u unread", "%1$s · %2$u messages, %3$u unread", total as std::ffi::c_ulong as u64);
    let subtitle = glib::g_strdup_printf(format.as_ptr(), kind_label.as_ptr(), total, unread);
    pd::preview_doc_title(doc, name, subtitle);
    glib::g_free(subtitle.cast());
    if !folders.is_empty() {
        let list = glib::cstring(&folders.join(" · ".as_bytes()));
        pd::preview_doc_field(doc, tr("Folders").as_ptr(), list.as_ptr());
    }
    if items.is_empty() {
        pd::preview_doc_note(doc, tr("\n(empty)").as_ptr());
    } else {
        let table = pd::preview_table_new(4);
        let header = [tr("Date"), tr("From"), tr("Subject"), tr("Status")];
        let header_ptrs: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
        pd::preview_table_set_header(table, header_ptrs.as_ptr());
        let no_subject = tr("(no subject)");
        for it in &items {
            let date = glib::cstring(&format_date(it.date));
            let mut status = if it.unread { tr("unread") } else if it.replied { tr("replied") } else { tr("read") }.into_bytes();
            if it.flagged {
                status.extend_from_slice(tr(", flagged").as_bytes());
            }
            let status = glib::cstring(&status);
            let from = glib::cstring(it.from.as_deref().unwrap_or_default());
            let subject = it.subject.as_deref().map(glib::cstring);
            let subject_ptr = subject.as_ref().map_or(no_subject.as_ptr(), |s| s.as_ptr());
            let row = [date.as_ptr(), from.as_ptr(), subject_ptr, status.as_ptr()];
            pd::preview_table_add_row(table, row.as_ptr(), 4);
        }
        pd::preview_doc_append_len(doc, c"\n".as_ptr(), 1);
        pd::preview_doc_add_table(doc, table);
        pd::preview_table_free(table);
        let shown = items.len() as c_uint;
        if total > shown {
            let note = glib::g_strdup_printf(tr("The newest %1$u of %2$u messages are shown.").as_ptr(), shown, total);
            pd::preview_doc_note(doc, note);
            glib::g_free(note.cast());
        }
    }
    doc
}

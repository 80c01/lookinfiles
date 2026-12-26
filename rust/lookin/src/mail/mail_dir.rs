//! Maildir and MH mail folders in the directory preview (see
//! mail/mail_dir.rs): a table of the newest messages instead of the
//! plain listing.

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::glib::{self, Arg};
use crate::mail::mail_message::mail_message_parse;
use crate::preview::preview_doc::{DocTable, OwnedDoc};
use gtk4::gio::prelude::*;

const HEADER_BYTES: usize = 64 * 1024;
const MAX_FILES: usize = 100000;

// MailDirKind
/// The kind of a mail folder
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum MailDir {
    None,
    Maildir,
    Mh,
}

struct Item {
    path: Vec<u8>,
    mtime: i64,
    unread: bool,
    replied: bool,
    flagged: bool,
    from: Option<Vec<u8>>,
    subject: Option<Vec<u8>>,
    date: Option<i64>,
}

/// g_build_filename() of a folder and a name
fn join(dir: &[u8], child: &[u8]) -> Vec<u8> {
    let path = glib::path_from_bytes(glib::until_nul(dir)).join(glib::path_from_bytes(glib::until_nul(child)));
    glib::path_bytes(&path).into_owned()
}

fn metadata(path: &[u8]) -> Option<std::fs::Metadata> {
    std::fs::metadata(glib::path_from_bytes(path)).ok()
}

fn is_dir(dir: &[u8], child: &[u8]) -> bool {
    metadata(&join(dir, child)).is_some_and(|m| m.is_dir())
}

/// MailDir::Maildir, MailDir::Mh or MailDir::None
pub fn mail_dir_kind(path: &[u8]) -> MailDir {
    if is_dir(path, b"cur") && is_dir(path, b"new") {
        return MailDir::Maildir;
    }
    // g_file_test(G_FILE_TEST_EXISTS) follows links, as metadata() does
    if metadata(&join(path, b".mh_sequences")).is_some() {
        MailDir::Mh
    } else {
        MailDir::None
    }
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
    let entries = std::fs::read_dir(glib::path_from_bytes(glib::until_nul(dir))).ok()?;
    // g_dir_read_name() stops at the first error
    Some(
        entries
            .map_while(Result::ok)
            .map(|e| glib::path_bytes(std::path::Path::new(&e.file_name())).into_owned())
            .collect(),
    )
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
        let mut it = Item {
            path,
            mtime: mtime_of(&m),
            unread: false,
            replied: false,
            flagged: false,
            from: None,
            subject: None,
            date: None,
        };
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

impl Item {
    fn read_headers(&mut self) {
        use std::io::Read;
        let Ok(f) = std::fs::File::open(glib::path_from_bytes(&self.path)) else { return };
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
        let msg = mail_message_parse(&buf[..len], 0);
        self.from = msg.from;
        self.subject = msg.subject;
        self.date = msg.date.or(Some(self.mtime));
    }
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

fn format_date(t: Option<i64>) -> Vec<u8> {
    t.and_then(|t| glib::format_local_time(t, "%Y-%m-%d %H:%M")).unwrap_or_default()
}

/// The table of the newest max_messages messages of a mail folder, None
/// when path is not one
pub fn mail_dir_preview(
    path: &[u8],
    name: &[u8],
    max_messages: u32,
    cancellable: Option<&gtk4::gio::Cancellable>,
) -> Option<OwnedDoc> {
    let k = mail_dir_kind(path);
    if k == MailDir::None {
        return None;
    }
    let mut items: Vec<Item> = Vec::new();
    let mut folders: Vec<Vec<u8>> = Vec::new();
    if k == MailDir::Maildir {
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
    let total = items.len() as u32;
    let unread = items.iter().filter(|it| it.unread).count() as u32;
    // The newest messages, shown oldest first (newest last, like a mail client)
    items.sort_by_key(|x| std::cmp::Reverse(x.mtime));
    items.truncate(max_messages as usize);
    for it in items.iter_mut() {
        if cancellable.is_some_and(|c| c.is_cancelled()) {
            break;
        }
        it.read_headers();
    }
    for it in items.iter_mut() {
        it.mtime = it.date.unwrap_or(-1); // sort by the message dates read
    }
    items.sort_by_key(|x| x.mtime);

    let mut owned = OwnedDoc::new();
    let mut doc = owned.writer();
    doc.set_layout(true, false);
    let kind_label = if k == MailDir::Maildir { tr("Maildir folder") } else { tr("MH folder") };
    let format = ntr("%1$s · %2$u message, %3$u unread", "%1$s · %2$u messages, %3$u unread", total as u64);
    let subtitle = glib::printf(&format, &[Arg::S(kind_label.as_bytes()), Arg::U(total), Arg::U(unread)]);
    doc.title(name, Some(&subtitle));
    if !folders.is_empty() {
        doc.field(tr("Folders").as_bytes(), &folders.join(" · ".as_bytes()));
    }
    if items.is_empty() {
        doc.note(tr("\n(empty)").as_bytes());
    } else {
        let mut table = DocTable::new(4);
        table.set_header(&[
            tr("Date").as_bytes(),
            tr("From").as_bytes(),
            tr("Subject").as_bytes(),
            tr("Status").as_bytes(),
        ]);
        let no_subject = tr("(no subject)");
        for it in &items {
            let date = format_date(it.date);
            let mut status = if it.unread {
                tr("unread")
            } else if it.replied {
                tr("replied")
            } else {
                tr("read")
            }
            .into_bytes();
            if it.flagged {
                status.extend_from_slice(tr(", flagged").as_bytes());
            }
            let from = it.from.as_deref().unwrap_or_default();
            let subject = it.subject.as_deref().unwrap_or(no_subject.as_bytes());
            table.add_row(&[&date[..], from, subject, &status]);
        }
        doc.append(b"\n");
        doc.add_table(&table);
        let shown = items.len() as u32;
        if total > shown {
            doc.note(&glib::printf_u(&tr("The newest %1$u of %2$u messages are shown."), &[shown, total]));
        }
    }
    drop(doc);
    Some(owned)
}

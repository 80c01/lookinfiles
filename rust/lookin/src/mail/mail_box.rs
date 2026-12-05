//! mbox mailboxes (see src/mail/mail_box.h): messages start at "From "
//! lines after a blank line; ">From " lines are unquoted, mboxcl
//! Content-Length headers honoured; only the beginning and the end of a
//! large file are scanned.

use crate::glib::{self, cstr, GPtrArray, Gboolean};
use std::ffi::{c_char, c_uint, c_void};
use std::ptr::null_mut;

/// Files up to this size are scanned whole
const FULL_SCAN: usize = 16 * 1024 * 1024;
/// Larger ones: this much of their beginning and of their end
const PART_SCAN: usize = 4 * 1024 * 1024;
const MAX_ENTRIES: c_uint = 20000;
const HEADER_LIMIT: usize = 64 * 1024;

/// MailBoxEntry
#[repr(C)]
pub struct MailBoxEntry {
    pub offset: usize,
    pub length: usize,
    pub from: *mut c_char,
    pub subject: *mut c_char,
    pub date: i64,
    pub attachments: Gboolean,
}

/// MailBox
#[repr(C)]
pub struct MailBox {
    pub entries: *mut GPtrArray,
    pub complete: Gboolean,
    pub head_count: c_uint,
}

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
    // MailMessage* as c_void, as preview_formats_docs and capi declare them
    fn mail_message_parse(data: *const c_char, len: usize, max_part: usize) -> *mut c_void;
    fn mail_message_free(msg: *mut c_void);
    fn mail_message_header(msg: *const c_void, name: *const c_char) -> *const c_char;
    fn mail_parse_date(text: *const c_char) -> i64;
    fn g_ptr_array_steal_index(array: *mut GPtrArray, index: c_uint) -> *mut c_void;
}

fn find_byte(s: &[u8], c: u8) -> Option<usize> {
    s.iter().position(|&b| b == c)
}

/// g_strstr_len(): the first needle in s, not past a NUL byte
fn strstr_len(s: &[u8], needle: &[u8]) -> Option<usize> {
    let s = glib::until_nul(s);
    s.windows(needle.len()).position(|w| w == needle)
}

/// A "From " separator line at p: "From " then a sender and a date (a
/// digit somewhere: the year); data[end] is the end
fn from_line(data: &[u8], p: usize) -> bool {
    let s = &data[p..];
    if s.len() < 6 || !s.starts_with(b"From ") {
        return false;
    }
    let le = find_byte(s, b'\n').unwrap_or(s.len());
    le <= 512 && s[5..le].iter().any(u8::is_ascii_digit)
}

fn looks_like(data: &[u8]) -> bool {
    if !from_line(data, 0) {
        return false;
    }
    let Some(nl) = find_byte(data, b'\n') else { return false };
    // The next line is a header
    let p = &data[nl + 1..];
    let Some(colon) = find_byte(&p[..p.len().min(80)], b':') else { return false };
    colon != 0 && p[..colon].iter().all(|&c| c > b' ' && c <= b'~')
}

unsafe fn bytes<'a>(data: *const c_char, len: usize) -> &'a [u8] {
    if data.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(data.cast(), len)
    }
}

/// # Safety
/// `data` is NULL or holds len bytes
#[no_mangle]
pub unsafe extern "C" fn mail_box_looks_like(data: *const c_char, len: usize) -> Gboolean {
    (!data.is_null() && looks_like(bytes(data, len))) as Gboolean
}

unsafe extern "C" fn entry_free(p: *mut c_void) {
    let e = p.cast::<MailBoxEntry>();
    glib::g_free((*e).from.cast());
    glib::g_free((*e).subject.cast());
    glib::g_free(e.cast());
}

/// # Safety
/// `mailbox` is NULL or a MailBox of mail_box_scan()
#[no_mangle]
pub unsafe extern "C" fn mail_box_free(mailbox: *mut MailBox) {
    if mailbox.is_null() {
        return;
    }
    glib::g_ptr_array_unref((*mailbox).entries);
    glib::g_free(mailbox.cast());
}

unsafe fn dup(p: *const c_char) -> *mut c_char {
    match cstr(p) {
        Some(s) => glib::strdup(s),
        None => null_mut(),
    }
}

/// The entry of the message whose From line is at p; returns it, the start
/// of its body and its Content-Length (-1 when none)
unsafe fn read_entry(data: &[u8], p: usize) -> (*mut MailBoxEntry, usize, i64) {
    let end = data.len();
    let nl = find_byte(&data[p..], b'\n').map(|i| p + i);
    let h = nl.map_or(end, |n| n + 1);
    // Headers end at the first blank line
    let mut he = h;
    let limit = end.min(h + HEADER_LIMIT);
    while he < limit {
        let Some(l) = find_byte(&data[he..limit], b'\n').map(|i| he + i) else {
            he = limit;
            break;
        };
        if l == he || (l == he + 1 && data[he] == b'\r') {
            he = l + 1;
            break;
        }
        he = l + 1;
    }
    let m = mail_message_parse(data[h..].as_ptr().cast(), he - h, 0).cast::<MailMessage>();
    let e = glib::g_malloc0(std::mem::size_of::<MailBoxEntry>()).cast::<MailBoxEntry>();
    (*e).offset = p;
    (*e).from = dup((*m).from);
    (*e).subject = dup((*m).subject);
    (*e).date = (*m).date;
    if let (true, Some(nl)) = ((*e).date < 0, nl) {
        // No Date header: the date of the From line ("From a@b Mon Nov  2 08:00:00 2026")
        let line = glib::until_nul(&data[p + 5..nl]);
        (*e).date = match find_byte(line, b' ') {
            Some(sp) => {
                let c = glib::cstring(&line[sp + 1..]);
                mail_parse_date(c.as_ptr())
            }
            None => -1,
        };
    }
    let ct = cstr(mail_message_header(m.cast(), c"Content-Type".as_ptr()));
    (*e).attachments = ct.is_some_and(|ct| ct.len() >= 15 && ct[..15].eq_ignore_ascii_case(b"multipart/mixed")) as Gboolean;
    let cl = cstr(mail_message_header(m.cast(), c"Content-Length".as_ptr()));
    let content_length = cl.map_or(-1, |cl| glib::ascii_strtoll(cl).0);
    mail_message_free(m.cast());
    (e, he, content_length)
}

/// Entries of [from, to) (whole messages only when to < end of data)
unsafe fn scan_range(data: &[u8], from: usize, to: usize, out: *mut GPtrArray, max: c_uint) {
    let end = data.len();
    // Start at a separator: after a blank line, or at the very start
    let mut p = if from > 0 {
        let mut q = from;
        let mut start = None;
        while q < to {
            let Some(hit) = strstr_len(&data[q..to], b"\n\nFrom ").map(|i| q + i) else { break };
            if from_line(data, hit + 2) {
                start = Some(hit + 2);
                break;
            }
            q = hit + 1;
        }
        match start {
            Some(s) => s,
            None => return,
        }
    } else if from_line(data, from) {
        from
    } else {
        return;
    };
    loop {
        if p >= to || (*out).len >= max {
            break;
        }
        let (e, body, clen) = read_entry(data, p);
        glib::g_ptr_array_add(out, e.cast());
        // Next separator: after Content-Length bytes (mboxcl), else the next
        // "From " line after a blank line
        if clen >= 0 && clen <= (end - body) as i64 {
            let mut cand = body + clen as usize;
            if cand < end && data[cand] == b'\n' {
                cand += 1;
            }
            if cand == end || from_line(data, cand) {
                (*e).length = cand - p;
                if cand < end {
                    p = cand;
                    continue;
                }
                break;
            }
        }
        let mut next = None;
        if from_line(data, body) && body > 0 && data[body - 1] == b'\n' {
            next = Some(body); // empty body
        }
        let mut q = body;
        while next.is_none() && q < end {
            let Some(hit) = strstr_len(&data[q..], b"\nFrom ").map(|i| q + i) else { break };
            // A blank line before (or the message body is empty)
            if hit > 0 && data[hit - 1] == b'\n' && from_line(data, hit + 1) {
                next = Some(hit + 1);
            }
            q = hit + 1;
        }
        (*e).length = next.unwrap_or(end) - p;
        match next {
            Some(n) => p = n,
            None => break,
        }
    }
}

unsafe fn entry(array: *mut GPtrArray, i: c_uint) -> *mut MailBoxEntry {
    (*(*array).pdata.add(i as usize)).cast()
}

/// # Safety
/// `data` is NULL or holds len bytes
#[no_mangle]
pub unsafe extern "C" fn mail_box_scan(data: *const c_char, len: usize) -> *mut MailBox {
    if mail_box_looks_like(data, len) == 0 {
        return null_mut();
    }
    let d = bytes(data, len);
    let mailbox = glib::g_malloc0(std::mem::size_of::<MailBox>()).cast::<MailBox>();
    let entries = glib::g_ptr_array_new_with_free_func(Some(entry_free));
    (*mailbox).entries = entries;
    if len <= FULL_SCAN {
        scan_range(d, 0, len, entries, MAX_ENTRIES);
        (*mailbox).complete = ((*entries).len < MAX_ENTRIES) as Gboolean;
        return mailbox;
    }
    // The beginning, then the end of a large mailbox
    scan_range(d, 0, PART_SCAN, entries, MAX_ENTRIES / 2);
    let head_count = (*entries).len;
    (*mailbox).head_count = head_count;
    let tail = glib::g_ptr_array_new_with_free_func(Some(entry_free));
    scan_range(d, len - PART_SCAN, len, tail, MAX_ENTRIES / 2);
    let mut i = 0;
    while i < (*tail).len {
        let e = entry(tail, i);
        let n = (*entries).len;
        if n > 0 && (*e).offset <= (*entry(entries, n - 1)).offset {
            i += 1;
            continue;
        }
        glib::g_ptr_array_add(entries, g_ptr_array_steal_index(tail, i));
    }
    glib::g_ptr_array_unref(tail);
    // The last head entry ran into the middle: stop it at the scanned part
    if head_count > 0 {
        let e = entry(entries, head_count - 1);
        let next = if head_count < (*entries).len { (*entry(entries, head_count)).offset } else { len };
        (*e).length = (*e).length.min(next.wrapping_sub((*e).offset));
    }
    mailbox
}

/// # Safety
/// `mailbox` is NULL or a MailBox of `data` (len bytes)
#[no_mangle]
pub unsafe extern "C" fn mail_box_message(mailbox: *const MailBox, i: c_uint, data: *const c_char, len: usize, max_part: usize) -> *mut c_void {
    if mailbox.is_null() || i >= (*(*mailbox).entries).len {
        return null_mut();
    }
    let e = &*entry((*mailbox).entries, i);
    if e.offset >= len {
        return null_mut();
    }
    let n = e.length.min(len - e.offset);
    let msg = &bytes(data, len)[e.offset..e.offset + n];
    // Skip the From line, unquote ">From " lines (mboxo / mboxrd)
    let mut s = find_byte(msg, b'\n').map_or(n, |nl| nl + 1);
    let mut text = Vec::with_capacity(n - s);
    while s < n {
        let le = find_byte(&msg[s..], b'\n').map_or(n, |l| s + l + 1);
        let mut q = s;
        while q < le && msg[q] == b'>' {
            q += 1;
        }
        if q > s && le - q >= 5 && msg[q..].starts_with(b"From ") {
            s += 1;
        }
        text.extend_from_slice(&msg[s..le]);
        s = le;
    }
    // A NUL after the text, as a GString has
    text.push(0);
    mail_message_parse(text.as_ptr().cast(), text.len() - 1, max_part)
}

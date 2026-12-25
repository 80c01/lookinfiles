//! mbox mailboxes (see mail/mail_box.rs): messages start at "From "
//! lines after a blank line; ">From " lines are unquoted, mboxcl
//! Content-Length headers honoured; only the beginning and the end of a
//! large file are scanned.

#![forbid(unsafe_code)]

use super::mail_view::MailMessage;
use crate::glib;
use crate::mail::mail_message::{mail_message_header, mail_message_parse, mail_parse_date};

/// Files up to this size are scanned whole
const FULL_SCAN: usize = 16 * 1024 * 1024;
/// Larger ones: this much of their beginning and of their end
const PART_SCAN: usize = 4 * 1024 * 1024;
const MAX_ENTRIES: usize = 20000;
const HEADER_LIMIT: usize = 64 * 1024;

/// A message of a mailbox: where it is, what its headers say
#[derive(Debug, Default)]
pub struct MailBoxEntry {
    /// Of its From line
    pub offset: usize,
    pub length: usize,
    pub from: Option<Vec<u8>>,
    pub subject: Option<Vec<u8>>,
    pub date: i64,
    /// multipart/mixed
    pub attachments: bool,
}

/// The messages found
#[derive(Debug, Default)]
pub struct MailBox {
    pub entries: Vec<MailBoxEntry>,
    /// Scanned to the end (else the beginning and the end only)
    pub complete: bool,
    /// The entries of the beginning (when not complete)
    pub head_count: u32,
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

/// Whether data is an mbox
pub fn mail_box_looks_like(data: &[u8]) -> bool {
    looks_like(data)
}

/// The entry of the message whose From line is at p; returns it, the start
/// of its body and its Content-Length (-1 when none)
fn read_entry(data: &[u8], p: usize) -> (MailBoxEntry, usize, i64) {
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
    let m: MailMessage = mail_message_parse(&data[h..he], 0);
    let mut e = MailBoxEntry {
        offset: p,
        from: m.from.clone(),
        subject: m.subject.clone(),
        date: m.date,
        ..MailBoxEntry::default()
    };
    if let (true, Some(nl)) = (e.date < 0, nl) {
        // No Date header: the date of the From line ("From a@b Mon Nov  2 08:00:00 2026")
        let line = glib::until_nul(&data[p + 5..nl]);
        e.date = match find_byte(line, b' ') {
            Some(sp) => mail_parse_date(&line[sp + 1..]),
            None => -1,
        };
    }
    let ct = mail_message_header(&m, b"Content-Type");
    e.attachments = ct.is_some_and(|ct| ct.len() >= 15 && ct[..15].eq_ignore_ascii_case(b"multipart/mixed"));
    let cl = mail_message_header(&m, b"Content-Length");
    let content_length = cl.map_or(-1, |cl| glib::ascii_strtoll(cl).0);
    (e, he, content_length)
}

/// Entries of [from, to) (whole messages only when to < end of data)
fn scan_range(data: &[u8], from: usize, to: usize, out: &mut Vec<MailBoxEntry>, max: usize) {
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
        if p >= to || out.len() >= max {
            break;
        }
        let (e, body, clen) = read_entry(data, p);
        out.push(e);
        let e = out.last_mut().expect("just added");
        // Next separator: after Content-Length bytes (mboxcl), else the next
        // "From " line after a blank line
        if clen >= 0 && clen <= (end - body) as i64 {
            let mut cand = body + clen as usize;
            if cand < end && data[cand] == b'\n' {
                cand += 1;
            }
            if cand == end || from_line(data, cand) {
                e.length = cand - p;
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
        e.length = next.unwrap_or(end) - p;
        match next {
            Some(n) => p = n,
            None => break,
        }
    }
}

/// The messages of an mbox; None when it is not one
pub fn mail_box_scan(data: &[u8]) -> Option<MailBox> {
    if !looks_like(data) {
        return None;
    }
    let len = data.len();
    let mut mailbox = MailBox::default();
    let entries = &mut mailbox.entries;
    if len <= FULL_SCAN {
        scan_range(data, 0, len, entries, MAX_ENTRIES);
        mailbox.complete = entries.len() < MAX_ENTRIES;
        return Some(mailbox);
    }
    // The beginning, then the end of a large mailbox
    scan_range(data, 0, PART_SCAN, entries, MAX_ENTRIES / 2);
    let head_count = entries.len();
    let mut tail = Vec::new();
    scan_range(data, len - PART_SCAN, len, &mut tail, MAX_ENTRIES / 2);
    for e in tail {
        if entries.last().is_some_and(|last| e.offset <= last.offset) {
            continue;
        }
        entries.push(e);
    }
    // The last head entry ran into the middle: stop it at the scanned part
    if head_count > 0 {
        let next = entries.get(head_count).map_or(len, |e| e.offset);
        let e = &mut entries[head_count - 1];
        e.length = e.length.min(next.wrapping_sub(e.offset));
    }
    mailbox.head_count = head_count as u32;
    Some(mailbox)
}

/// Message i of a mailbox scanned from data
pub fn mail_box_message(mailbox: &MailBox, i: u32, data: &[u8], max_part: usize) -> Option<MailMessage> {
    let e = mailbox.entries.get(i as usize)?;
    let len = data.len();
    if e.offset >= len {
        return None;
    }
    let n = e.length.min(len - e.offset);
    let msg = &data[e.offset..e.offset + n];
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
    Some(mail_message_parse(&text, max_part))
}

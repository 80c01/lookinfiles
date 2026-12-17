//! Mail messages (src/mail/mail_message.h): RFC 5322 headers, RFC 2047 and
//! 2231 encodings, the MIME tree with transfer decodings, charsets to
//! UTF-8, and the queries the viewers use (body, attachments, cid parts).
//! The MailMessage and MailPart structs are those of mail_view.rs.

use super::mail_view::{MailMessage, MailPart};
use crate::glib::{self, cstr, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

const MAX_DEPTH: c_int = 10;
const MAX_PARTS: u32 = 500;

extern "C" {
    fn g_convert(s: *const c_char, len: isize, to: *const c_char, from: *const c_char, read: *mut usize, written: *mut usize, error: *mut *mut c_void) -> *mut c_char;
    fn g_utf8_validate(s: *const c_char, max_len: isize, end: *mut *const c_char) -> Gboolean;
    fn g_utf8_make_valid(s: *const c_char, len: isize) -> *mut c_char;
    fn g_strndup(s: *const c_char, n: usize) -> *mut c_char;
    fn g_bytes_new(data: *const c_void, size: usize) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_ptr_array_new() -> *mut GPtrArray;
    fn g_date_time_new_utc(year: c_int, month: c_int, day: c_int, hour: c_int, minute: c_int, seconds: f64) -> *mut glib::GDateTime;
}

/// The byte at i, NUL past the end (C reads up to the terminator)
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// strchr() from i: the index of c, None at the end
fn find(s: &[u8], i: usize, c: u8) -> Option<usize> {
    s.get(i..)?.iter().position(|&x| x == c).map(|k| i + k)
}

// --- Charsets ---

/// # Safety
/// `data` is NULL or holds len bytes; `charset` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn mail_to_utf8(data: *const c_char, len: usize, charset: *const c_char) -> *mut c_char {
    // g_bytes_get_data() gives NULL for an empty part
    let (data, len) = if data.is_null() { (c"".as_ptr(), 0) } else { (data, len) };
    let cs = cstr(charset).map(|c| {
        let c = glib::strip(c).to_ascii_lowercase();
        // Mail clients write Windows-1252 and call it ISO-8859-1 or ASCII
        match &c[..] {
            b"iso-8859-1" | b"latin1" | b"us-ascii" | b"ascii" | b"iso8859-1" => b"windows-1252".to_vec(),
            b"utf8" => b"utf-8".to_vec(),
            _ => c,
        }
    });
    let n = len as isize;
    let valid = || g_utf8_validate(data, n, null_mut()) != 0;
    let mut out = null_mut();
    match &cs {
        None => {
            if valid() {
                out = g_strndup(data, len);
            }
        }
        Some(c) if c == b"utf-8" => {
            if valid() {
                out = g_strndup(data, len);
            }
        }
        Some(c) => {
            let c = glib::cstring(c);
            out = g_convert(data, n, c"UTF-8".as_ptr(), c.as_ptr(), null_mut(), null_mut(), null_mut());
        }
    }
    if out.is_null() && valid() {
        out = g_strndup(data, len);
    }
    if out.is_null() {
        out = g_convert(data, n, c"UTF-8".as_ptr(), c"WINDOWS-1252".as_ptr(), null_mut(), null_mut(), null_mut());
    }
    if out.is_null() {
        out = g_utf8_make_valid(data, n);
    }
    out
}

/// mail_to_utf8() of bytes, as C reads the result (up to a NUL)
fn to_utf8(data: &[u8], charset: Option<&[u8]>) -> Vec<u8> {
    let cs = charset.map(glib::cstring);
    // SAFETY: data holds data.len() bytes; the result is a new string
    unsafe { glib::take(mail_to_utf8(data.as_ptr().cast(), data.len(), cs.as_ref().map_or(null(), |c| c.as_ptr()))) }
        .map(|v| glib::until_nul(&v).to_vec())
        .unwrap_or_default()
}

// --- Transfer encodings ---

fn hexval(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'A'..=b'F' => Some(c - b'A' + 10),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

fn decode_qp(s: &[u8], header: bool) -> Vec<u8> {
    let len = s.len();
    let mut out = Vec::with_capacity(len);
    let mut i = 0;
    while i < len {
        let mut c = s[i];
        if c == b'=' && !header && i + 1 < len && (s[i + 1] == b'\n' || s[i + 1] == b'\r') {
            // Soft line break
            i += 1;
            if s[i] == b'\r' && i + 1 < len && s[i + 1] == b'\n' {
                i += 1;
            }
            i += 1;
            continue;
        }
        if let (true, Some(h), Some(l)) = (c == b'=' && i + 2 < len, hexval(at(s, i + 1)), hexval(at(s, i + 2))) {
            c = h * 16 + l;
            i += 2;
        } else if c == b'_' && header {
            c = b' ';
        }
        out.push(c);
        i += 1;
    }
    out
}

fn b64val(c: u8) -> Option<u32> {
    match c {
        b'A'..=b'Z' => Some((c - b'A') as u32),
        b'a'..=b'z' => Some((c - b'a') as u32 + 26),
        b'0'..=b'9' => Some((c - b'0') as u32 + 52),
        b'+' | b'-' => Some(62),
        b'/' | b'_' => Some(63),
        _ => None,
    }
}

/// Lenient base64: other characters are skipped, padding ends nothing
fn decode_b64(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4 + 3);
    let mut acc: u32 = 0;
    let mut bits = 0;
    for &c in s {
        let Some(v) = b64val(c) else { continue };
        acc = (acc << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    out
}

// --- Headers ---

fn decode_header(raw: &[u8]) -> Vec<u8> {
    let raw = glib::until_nul(raw);
    let mut out = Vec::new();
    let mut pending_ws: Vec<u8> = Vec::new();
    let mut last_encoded = false;
    let mut p = 0;
    while p < raw.len() {
        if raw[p] == b'=' && at(raw, p + 1) == b'?' {
            let cs = p + 2;
            if let Some(q1) = find(raw, cs, b'?') {
                let kind = at(raw, q1 + 1);
                if matches!(kind, b'B' | b'b' | b'Q' | b'q') && at(raw, q1 + 2) == b'?' {
                    let text = q1 + 3;
                    let end = raw.get(text..).and_then(|t| t.windows(2).position(|w| w == b"?=")).map(|k| text + k);
                    if let Some(end) = end {
                        let mut charset = &raw[cs..q1];
                        if let Some(star) = charset.iter().position(|&c| c == b'*') {
                            charset = &charset[..star]; // RFC 2231 language
                        }
                        let bytes = if matches!(kind, b'B' | b'b') { decode_b64(&raw[text..end]) } else { decode_qp(&raw[text..end], true) };
                        let utf8 = to_utf8(&bytes, Some(charset));
                        // White space between encoded words is dropped
                        if !last_encoded {
                            out.extend_from_slice(&pending_ws);
                        }
                        pending_ws.clear();
                        out.extend_from_slice(&utf8);
                        p = end + 2;
                        last_encoded = true;
                        continue;
                    }
                }
            }
        }
        let c = raw[p];
        if matches!(c, b' ' | b'\t' | b'\r' | b'\n') {
            if pending_ws.is_empty() {
                pending_ws.push(b' '); // folding: one space
            }
            p += 1;
            continue;
        }
        out.extend_from_slice(&pending_ws);
        pending_ws.clear();
        last_encoded = false;
        out.push(c);
        p += 1;
    }
    // Raw 8-bit headers (not allowed, common): UTF-8 or Windows-1252
    if std::str::from_utf8(&out).is_err() {
        out = to_utf8(&out, None);
    }
    glib::strip(&out).to_vec()
}

/// # Safety
/// `raw` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn mail_decode_header(raw: *const c_char) -> *mut c_char {
    match cstr(raw) {
        Some(r) => glib::strdup(&decode_header(r)),
        None => null_mut(),
    }
}

const MONTHS: [&[u8]; 12] = [b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov", b"dec"];

/// %d of sscanf(): white space, a sign, digits (as glibc: strtol() cast to
/// int); the value and the rest, None without a digit
fn scan_int(s: &[u8]) -> Option<(c_int, &[u8])> {
    let mut i = 0;
    while i < s.len() && glib::c_isspace(s[i]) {
        i += 1;
    }
    let start = i;
    if i < s.len() && (s[i] == b'+' || s[i] == b'-') {
        i += 1;
    }
    let digits = i;
    while i < s.len() && s[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits {
        return None;
    }
    Some((glib::atoi(&s[start..i]), &s[i..]))
}

fn parse_date(text: &[u8]) -> i64 {
    let (mut day, mut month, mut year, mut hh, mut mm, mut ss) = (-1, -1, -1, -1, -1, 0);
    let mut zone: c_int = 0;
    for t in text.split(|&c| c == b' ' || c == b'\t' || c == b',') {
        if t.is_empty() {
            continue;
        }
        if t.contains(&b':') && hh < 0 {
            // sscanf(t, "%d:%d:%d", &hh, &mm, &ss)
            if let Some((h, rest)) = scan_int(t) {
                hh = h;
                if let Some((m, rest)) = rest.strip_prefix(b":").and_then(scan_int) {
                    mm = m;
                    if let Some((s, _)) = rest.strip_prefix(b":").and_then(scan_int) {
                        ss = s;
                    }
                }
            }
        } else if (t[0] == b'+' || t[0] == b'-') && t.len() == 5 && t[1].is_ascii_digit() {
            let v = glib::atoi(&t[1..]);
            zone = (v / 100 * 60 + v % 100) * if t[0] == b'-' { -1 } else { 1 };
        } else if t[0].is_ascii_digit() {
            let v = glib::atoi(t);
            if day < 0 && (1..=31).contains(&v) && t.len() <= 2 {
                day = v;
            } else if year < 0 {
                year = if v < 50 {
                    2000 + v
                } else if v < 100 {
                    1900 + v
                } else {
                    v
                };
            }
        } else if t.eq_ignore_ascii_case(b"EST") || t.eq_ignore_ascii_case(b"CDT") {
            zone = -300;
        } else if t.eq_ignore_ascii_case(b"EDT") {
            zone = -240;
        } else if t.eq_ignore_ascii_case(b"CST") || t.eq_ignore_ascii_case(b"MDT") {
            zone = -360;
        } else if t.eq_ignore_ascii_case(b"MST") || t.eq_ignore_ascii_case(b"PDT") {
            zone = -420;
        } else if t.eq_ignore_ascii_case(b"PST") {
            zone = -480;
        } else if month < 0 {
            for (m, name) in MONTHS.iter().enumerate() {
                if t.len() >= 3 && t[..3].eq_ignore_ascii_case(name) {
                    month = m as c_int + 1;
                }
            }
        }
    }
    if day < 0 || month < 0 || year < 0 || hh < 0 || mm < 0 {
        return -1;
    }
    // SAFETY: plain GLib calls; the date is freed here
    unsafe {
        let dt = g_date_time_new_utc(year, month, day, hh, mm, ss as f64);
        if dt.is_null() {
            return -1;
        }
        let t = glib::g_date_time_to_unix(dt) - zone as i64 * 60;
        glib::g_date_time_unref(dt);
        t
    }
}

/// # Safety
/// `text` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn mail_parse_date(text: *const c_char) -> i64 {
    cstr(text).map_or(-1, parse_date)
}

/// The value of the first header named so in a header array
unsafe fn header_in(headers: *mut GPtrArray, name: &[u8]) -> *const c_char {
    if headers.is_null() {
        return null();
    }
    let n = name.len();
    for i in 0..(*headers).len as usize {
        let h = *(*headers).pdata.add(i) as *const c_char;
        let hb = CStr::from_ptr(h).to_bytes();
        if hb.len() >= n && hb[..n].eq_ignore_ascii_case(name) && at(hb, n) == b':' {
            let mut v = n + 1;
            while matches!(at(hb, v), b' ' | b'\t') {
                v += 1;
            }
            return h.add(v);
        }
    }
    null()
}

/// # Safety
/// `msg` is NULL or a MailMessage; `name` a C string
#[no_mangle]
pub unsafe extern "C" fn mail_message_header(msg: *const MailMessage, name: *const c_char) -> *const c_char {
    match msg.as_ref() {
        Some(m) => header_in(m.headers, CStr::from_ptr(name).to_bytes()),
        None => null(),
    }
}

/// Header lines of s up to the blank line (a GPtrArray of C strings) and
/// the offset of the body
unsafe fn read_headers(s: &[u8]) -> (*mut GPtrArray, usize) {
    let headers = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    let mut cur: Option<Vec<u8>> = None;
    let end = s.len();
    let mut p = 0;
    let push = |cur: Vec<u8>| glib::g_ptr_array_add(headers, glib::strdup(glib::until_nul(&cur)).cast());
    while p < end {
        let nl = find(s, p, b'\n');
        let le = nl.unwrap_or(end);
        let mut ll = le - p;
        if ll > 0 && s[p + ll - 1] == b'\r' {
            ll -= 1;
        }
        let next = nl.map_or(end, |n| n + 1);
        if ll == 0 {
            p = next;
            break;
        }
        let line = &s[p..p + ll];
        if (line[0] == b' ' || line[0] == b'\t') && cur.is_some() {
            let c = cur.as_mut().expect("checked above");
            c.push(b' ');
            c.extend_from_slice(line);
        } else {
            let colon = line.iter().position(|&c| c == b':');
            let header = colon.is_some_and(|k| k > 0 && line[..k].iter().all(|&c| c > b' ' && c <= b'~'));
            if !header {
                // Not a header: the body starts here (no blank line)
                break;
            }
            if let Some(c) = cur.take() {
                push(c);
            }
            cur = Some(line.to_vec());
        }
        p = next;
    }
    if let Some(c) = cur {
        push(c);
    }
    (headers, p)
}

/// Value of a parameter of a structured header (Content-Type...), with
/// quotes, RFC 2231 encodings and continuations; None when absent
fn header_param(value: Option<&[u8]>, name: &[u8]) -> Option<Vec<u8>> {
    let value = value?;
    let n = name.len();
    let mut plain: Option<Vec<u8>> = None;
    let mut parts: Vec<u8> = Vec::new();
    let mut encoded = false;
    let mut charset: Option<Vec<u8>> = None;
    let mut p = find(value, 0, b';');
    while let Some(mut q) = p.filter(|&q| q < value.len()) {
        q += 1;
        while matches!(at(value, q), b' ' | b'\t') {
            q += 1;
        }
        let eq = find(value, q, b'=');
        let semi = find(value, q, b';');
        let Some(eq) = eq.filter(|&e| semi.map_or(true, |s| s >= e)) else {
            p = semi;
            continue;
        };
        let key = glib::strip(&value[q..eq]);
        let mut v = eq + 1;
        while at(value, v) == b' ' {
            v += 1;
        }
        let val: Vec<u8>;
        let next;
        if at(value, v) == b'"' {
            let mut qv = Vec::new();
            v += 1;
            while v < value.len() && value[v] != b'"' {
                if value[v] == b'\\' && at(value, v + 1) != 0 {
                    v += 1;
                }
                qv.push(value[v]);
                v += 1;
            }
            val = qv;
            next = find(value, if at(value, v) == b'"' { v + 1 } else { v }, b';');
        } else {
            let e = find(value, v, b';');
            val = glib::strip(&value[v.min(value.len())..e.unwrap_or(value.len())]).to_vec();
            next = e;
        }
        if key.len() >= n && key[..n].eq_ignore_ascii_case(name) {
            let rest = &key[n..];
            if rest.is_empty() && plain.is_none() {
                plain = Some(val.clone());
            } else if rest.first() == Some(&b'*') {
                // name* (encoded), name*0, name*1*... (continuations)
                let enc = rest[rest.len() - 1] == b'*';
                let first = rest.len() == 1 || (rest[1] == b'0' && (rest.len() == 2 || rest[2] == b'*'));
                let mut text = &val[..];
                if enc && first {
                    if let Some(q1) = val.iter().position(|&c| c == b'\'') {
                        if let Some(q2) = find(&val, q1 + 1, b'\'') {
                            charset = Some(val[..q1].to_vec());
                            text = &val[q2 + 1..];
                        }
                    }
                    encoded = true;
                }
                if enc {
                    let mut c = 0;
                    while c < text.len() {
                        if let (b'%', Some(h), Some(l)) = (text[c], hexval(at(text, c + 1)), hexval(at(text, c + 2))) {
                            parts.push(h * 16 + l);
                            c += 3;
                        } else {
                            parts.push(text[c]);
                            c += 1;
                        }
                    }
                } else {
                    parts.extend_from_slice(text);
                }
            }
        }
        p = next;
    }
    if !parts.is_empty() {
        Some(if encoded { to_utf8(&parts, charset.as_deref()) } else { glib::until_nul(&parts).to_vec() })
    } else {
        plain.map(|pl| decode_header(&pl))
    }
}

fn main_value(value: Option<&[u8]>) -> Option<Vec<u8>> {
    let v = value?;
    let v = &v[..v.iter().position(|&c| c == b';').unwrap_or(v.len())];
    Some(glib::strip(v).to_ascii_lowercase())
}

// --- MIME tree ---

fn opt_dup(v: Option<Vec<u8>>) -> *mut c_char {
    v.map_or(null_mut(), |v| glib::strdup(&v))
}

unsafe fn parse_part(headers: *mut GPtrArray, body: &[u8], max_part: usize, depth: c_int, count: &mut u32) -> *mut MailPart {
    let part = &mut *glib::g_malloc0(std::mem::size_of::<MailPart>()).cast::<MailPart>();
    *count += 1;
    let ctype = cstr(header_in(headers, b"Content-Type"));
    let content_type = main_value(ctype).filter(|t| !t.is_empty() && t.contains(&b'/')).unwrap_or_else(|| b"text/plain".to_vec());
    part.content_type = glib::strdup(&content_type);
    part.charset = opt_dup(header_param(ctype, b"charset").map(|c| c.to_ascii_lowercase()));
    let disp = cstr(header_in(headers, b"Content-Disposition"));
    part.attachment = (main_value(disp).as_deref() == Some(b"attachment")) as Gboolean;
    part.filename = opt_dup(header_param(disp, b"filename").or_else(|| header_param(ctype, b"name")));
    if let Some(cid) = cstr(header_in(headers, b"Content-ID")) {
        let mut c = glib::strip(cid);
        if c.len() >= 2 && c[0] == b'<' && c[c.len() - 1] == b'>' {
            c = &c[1..c.len() - 1];
        }
        part.content_id = glib::strdup(c);
    }
    let body_len = body.len();
    if content_type.starts_with(b"multipart/") && depth < MAX_DEPTH {
        let boundary = header_param(ctype, b"boundary");
        part.children = glib::g_ptr_array_new_with_free_func(Some(part_free));
        if let Some(boundary) = boundary.filter(|b| !b.is_empty()) {
            let delim = [&b"--"[..], &boundary].concat();
            let dl = delim.len();
            let end = body_len;
            let mut p = 0;
            let mut part_start: Option<usize> = None;
            let add = |count: &mut u32, from: usize, to: usize| {
                let (sub_headers, sub_body) = read_headers(&body[from..to]);
                let child = parse_part(sub_headers, &body[from + sub_body..to], max_part, depth + 1, count);
                glib::g_ptr_array_add(part.children, child.cast());
                glib::g_ptr_array_unref(sub_headers);
            };
            while p < end && *count < MAX_PARTS {
                let nl = find(body, p, b'\n');
                let le = nl.unwrap_or(end);
                let line = &body[p..le];
                if line.len() >= dl && line[..dl] == delim[..] {
                    if let Some(start) = part_start {
                        // The line break before the delimiter belongs to it
                        let mut pe = p;
                        if pe > start && body[pe - 1] == b'\n' {
                            pe -= 1;
                        }
                        if pe > start && body[pe - 1] == b'\r' {
                            pe -= 1;
                        }
                        add(count, start, pe);
                    }
                    if line.len() >= dl + 2 && line[dl] == b'-' && line[dl + 1] == b'-' {
                        part_start = None;
                        break;
                    }
                    part_start = Some(nl.map_or(end, |n| n + 1));
                }
                p = nl.map_or(end, |n| n + 1);
            }
            if let Some(start) = part_start.filter(|&s| s < end) {
                // Truncated: the last part runs to the end
                add(count, start, end);
            }
        }
        part.size = body_len;
        return part;
    }
    let enc = main_value(cstr(header_in(headers, b"Content-Transfer-Encoding")));
    let b64 = enc.as_deref() == Some(b"base64");
    let qp = enc.as_deref() == Some(b"quoted-printable");
    part.size = if b64 { body_len * 3 / 4 } else { body_len };
    if body_len <= max_part.wrapping_mul(if b64 { 2 } else { 1 }) {
        let bytes = if b64 {
            decode_b64(body)
        } else if qp {
            decode_qp(body, false)
        } else {
            body.to_vec()
        };
        part.size = bytes.len();
        part.data = g_bytes_new(bytes.as_ptr().cast(), bytes.len());
        if content_type.starts_with(b"message/rfc822") && depth < MAX_DEPTH {
            part.message = parse_message(&bytes, max_part, depth + 1, count);
        }
    }
    part
}

unsafe extern "C" fn part_free(p: *mut c_void) {
    let Some(part) = p.cast::<MailPart>().as_mut() else { return };
    for s in [part.content_type, part.charset, part.filename, part.content_id] {
        glib::g_free(s.cast());
    }
    if !part.data.is_null() {
        g_bytes_unref(part.data);
    }
    if !part.children.is_null() {
        glib::g_ptr_array_unref(part.children);
    }
    mail_message_free(part.message);
    glib::g_free(p);
}

unsafe fn parse_message(data: &[u8], max_part: usize, depth: c_int, count: &mut u32) -> *mut MailMessage {
    let msg = &mut *glib::g_malloc0(std::mem::size_of::<MailMessage>()).cast::<MailMessage>();
    let (headers, body) = read_headers(data);
    msg.headers = headers;
    let decoded = |name: &[u8]| cstr(header_in(headers, name)).map_or(null_mut(), |v| glib::strdup(&decode_header(v)));
    msg.from = decoded(b"From");
    msg.to = decoded(b"To");
    msg.cc = decoded(b"Cc");
    msg.subject = decoded(b"Subject");
    let date = cstr(header_in(headers, b"Date"));
    msg.date_raw = date.map_or(null_mut(), glib::strdup);
    msg.date = date.map_or(-1, parse_date);
    msg.message_id = cstr(header_in(headers, b"Message-ID")).map_or(null_mut(), glib::strdup);
    msg.root = parse_part(headers, &data[body..], max_part, depth, count);
    let ct = CStr::from_ptr((*msg.root).content_type).to_bytes();
    msg.encrypted = matches!(ct, b"multipart/encrypted" | b"application/pkcs7-mime" | b"application/x-pkcs7-mime") as Gboolean;
    msg
}

/// # Safety
/// `data` is NULL or holds len bytes
#[no_mangle]
pub unsafe extern "C" fn mail_message_parse(data: *const c_char, len: usize, max_part: usize) -> *mut MailMessage {
    let mut data: &[u8] = if data.is_null() || len == 0 { &[] } else { std::slice::from_raw_parts(data.cast(), len) };
    // emlx: a byte count line comes first
    let mut i = 0;
    while i < data.len() && i < 12 && data[i].is_ascii_digit() {
        i += 1;
    }
    if i > 0 && i < data.len() && (data[i] == b'\n' || (data[i] == b' ' && i + 1 < data.len())) {
        if let Some(nl) = data[..data.len().min(64)].iter().position(|&c| c == b'\n') {
            let declared = glib::ascii_strtoull(data, 10).0;
            data = &data[nl + 1..];
            if declared > 0 && declared < data.len() as u64 {
                data = &data[..declared as usize];
            }
        }
    }
    let mut count = 0;
    parse_message(data, max_part, 0, &mut count)
}

/// # Safety
/// `msg` is NULL or a MailMessage
#[no_mangle]
pub unsafe extern "C" fn mail_message_free(msg: *mut MailMessage) {
    let Some(m) = msg.as_mut() else { return };
    for s in [m.from, m.to, m.cc, m.subject, m.date_raw, m.message_id] {
        glib::g_free(s.cast());
    }
    part_free(m.root.cast());
    glib::g_ptr_array_unref(m.headers);
    glib::g_free(msg.cast());
}

// --- Queries ---

unsafe fn children<'a>(part: &MailPart) -> &'a [*mut MailPart] {
    let a = part.children;
    if a.is_null() || (*a).len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts((*a).pdata.cast::<*mut MailPart>(), (*a).len as usize)
    }
}

unsafe fn find_body(part: *const MailPart, kind: &[u8], depth: c_int) -> *const MailPart {
    let Some(p) = part.as_ref().filter(|_| depth <= MAX_DEPTH) else { return null() };
    if !p.children.is_null() {
        // message/rfc822 children are attachments: not searched
        return children(p).iter().map(|&c| find_body(c, kind, depth + 1)).find(|h| !h.is_null()).unwrap_or(null());
    }
    if p.attachment == 0 && CStr::from_ptr(p.content_type).to_bytes() == kind && !p.data.is_null() {
        part
    } else {
        null()
    }
}

/// # Safety
/// `msg` is NULL or a MailMessage
#[no_mangle]
pub unsafe extern "C" fn mail_message_body(msg: *const MailMessage, html: Gboolean) -> *const MailPart {
    match msg.as_ref() {
        Some(m) => find_body(m.root, if html != 0 { b"text/html" } else { b"text/plain" }, 0),
        None => null(),
    }
}

unsafe fn collect_attachments(part: *const MailPart, plain: *const MailPart, html: *const MailPart, out: *mut GPtrArray, depth: c_int) {
    let Some(p) = part.as_ref().filter(|_| depth <= MAX_DEPTH) else { return };
    if !p.children.is_null() {
        for &c in children(p) {
            collect_attachments(c, plain, html, out, depth + 1);
        }
        return;
    }
    if part == plain || part == html {
        return;
    }
    let text_body = CStr::from_ptr(p.content_type).to_bytes().starts_with(b"text/") && p.filename.is_null() && p.attachment == 0;
    if !p.filename.is_null() || p.attachment != 0 || !p.message.is_null() || (!text_body && p.content_id.is_null()) {
        glib::g_ptr_array_add(out, part as *mut c_void);
    }
}

/// # Safety
/// `msg` is NULL or a MailMessage
#[no_mangle]
pub unsafe extern "C" fn mail_message_attachments(msg: *const MailMessage) -> *mut GPtrArray {
    let out = g_ptr_array_new();
    if let Some(m) = msg.as_ref() {
        collect_attachments(m.root, mail_message_body(msg, 0), mail_message_body(msg, 1), out, 0);
    }
    out
}

unsafe fn find_cid(part: *const MailPart, cid: &[u8], depth: c_int) -> *const MailPart {
    let Some(p) = part.as_ref().filter(|_| depth <= MAX_DEPTH) else { return null() };
    if cstr(p.content_id) == Some(cid) {
        return part;
    }
    children(p).iter().map(|&c| find_cid(c, cid, depth + 1)).find(|h| !h.is_null()).unwrap_or(null())
}

/// # Safety
/// `msg` is NULL or a MailMessage; `cid` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn mail_message_find_cid(msg: *const MailMessage, cid: *const c_char) -> *const MailPart {
    match (msg.as_ref(), cstr(cid)) {
        (Some(m), Some(c)) => find_cid(m.root, c, 0),
        _ => null(),
    }
}

/// # Safety
/// `part` is NULL or a MailPart
#[no_mangle]
pub unsafe extern "C" fn mail_part_text(part: *const MailPart) -> *mut c_char {
    let Some(p) = part.as_ref().filter(|p| !p.data.is_null()) else { return null_mut() };
    let mut n = 0;
    let d = g_bytes_get_data(p.data, &mut n);
    mail_to_utf8(d.cast(), n, p.charset)
}

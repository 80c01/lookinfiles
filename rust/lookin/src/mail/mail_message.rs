//! Mail messages (mail/mail_message.rs): RFC 5322 headers, RFC 2047 and
//! 2231 encodings, the MIME tree with transfer decodings, charsets to
//! UTF-8, and the queries the viewers use (body, attachments, cid parts).
//! The MailMessage and MailPart structs are those of mail_view.rs.

#![forbid(unsafe_code)]

use super::mail_view::{MailMessage, MailPart};
use crate::glib;

const MAX_DEPTH: i32 = 10;
const MAX_PARTS: u32 = 500;

/// The byte at i, NUL past the end (C reads up to the terminator)
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// strchr() from i: the index of c, None at the end
fn find(s: &[u8], i: usize, c: u8) -> Option<usize> {
    s.get(i..)?.iter().position(|&x| x == c).map(|k| i + k)
}

// --- Charsets ---

/// Text of a charset as UTF-8 (up to a NUL byte, as C reads it): the
/// declared charset, else UTF-8, else Windows-1252, else made valid
pub fn mail_to_utf8(data: &[u8], charset: Option<&[u8]>) -> Vec<u8> {
    let cs = charset.map(|c| {
        let c = glib::strip(glib::until_nul(c)).to_ascii_lowercase();
        // Mail clients write Windows-1252 and call it ISO-8859-1 or ASCII
        match &c[..] {
            b"iso-8859-1" | b"latin1" | b"us-ascii" | b"ascii" | b"iso8859-1" => b"windows-1252".to_vec(),
            b"utf8" => b"utf-8".to_vec(),
            _ => c,
        }
    });
    let valid = || glib::utf8_valid(data);
    let mut out = None;
    match &cs {
        None => {
            if valid() {
                out = Some(data.to_vec());
            }
        }
        Some(c) if c == b"utf-8" => {
            if valid() {
                out = Some(data.to_vec());
            }
        }
        Some(c) => out = glib::convert(data, "UTF-8", &glib::lossy(c)),
    }
    if out.is_none() && valid() {
        out = Some(data.to_vec());
    }
    let out = out.or_else(|| glib::convert(data, "UTF-8", "WINDOWS-1252")).unwrap_or_else(|| glib::make_valid(data));
    glib::until_nul(&out).to_vec()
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

/// A header value decoded: encoded words, folding, raw 8-bit text
pub fn mail_decode_header(raw: &[u8]) -> Vec<u8> {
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
                        let bytes = if matches!(kind, b'B' | b'b') {
                            decode_b64(&raw[text..end])
                        } else {
                            decode_qp(&raw[text..end], true)
                        };
                        let utf8 = mail_to_utf8(&bytes, Some(charset));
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
        out = mail_to_utf8(&out, None);
    }
    glib::strip(&out).to_vec()
}

const MONTHS: [&[u8]; 12] =
    [b"jan", b"feb", b"mar", b"apr", b"may", b"jun", b"jul", b"aug", b"sep", b"oct", b"nov", b"dec"];

/// %d of sscanf(): white space, a sign, digits (as glibc: strtol() cast to
/// int); the value and the rest, None without a digit
fn scan_int(s: &[u8]) -> Option<(i32, &[u8])> {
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

fn parse_date(text: &[u8]) -> Option<i64> {
    let (mut day, mut month, mut year, mut hh, mut mm, mut ss) = (-1, -1, -1, -1, -1, 0);
    let mut zone: i32 = 0;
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
                    month = m as i32 + 1;
                }
            }
        }
    }
    if day < 0 || month < 0 || year < 0 || hh < 0 || mm < 0 {
        return None;
    }
    match gtk4::glib::DateTime::from_utc(year, month, day, hh, mm, ss as f64) {
        Ok(dt) => Some(dt.to_unix() - zone as i64 * 60),
        Err(_) => None,
    }
}

/// A Date header as Unix time, None when it is not a date
pub fn mail_parse_date(text: &[u8]) -> Option<i64> {
    parse_date(glib::until_nul(text))
}

/// The value of the first header named so in a header array
fn header_in<'a>(headers: &'a [Vec<u8>], name: &[u8]) -> Option<&'a [u8]> {
    let n = name.len();
    for hb in headers {
        if hb.len() >= n && hb[..n].eq_ignore_ascii_case(name) && at(hb, n) == b':' {
            let mut v = n + 1;
            while matches!(at(hb, v), b' ' | b'\t') {
                v += 1;
            }
            return Some(&hb[v.min(hb.len())..]);
        }
    }
    None
}

impl MailMessage {
    /// The value of the first header named so (not decoded)
    pub fn header(&self, name: &[u8]) -> Option<&[u8]> {
        header_in(&self.headers, name)
    }
}

/// Header lines of s up to the blank line and the offset of the body
fn read_headers(s: &[u8]) -> (Vec<Vec<u8>>, usize) {
    let mut headers = Vec::new();
    let mut cur: Option<Vec<u8>> = None;
    let end = s.len();
    let mut p = 0;
    let push = |headers: &mut Vec<Vec<u8>>, cur: Vec<u8>| headers.push(glib::until_nul(&cur).to_vec());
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
        if let Some(c) = cur.as_mut().filter(|_| line[0] == b' ' || line[0] == b'\t') {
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
                push(&mut headers, c);
            }
            cur = Some(line.to_vec());
        }
        p = next;
    }
    if let Some(c) = cur {
        push(&mut headers, c);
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
        let Some(eq) = eq.filter(|&e| semi.is_none_or(|s| s >= e)) else {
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
        Some(if encoded { mail_to_utf8(&parts, charset.as_deref()) } else { glib::until_nul(&parts).to_vec() })
    } else {
        plain.map(|pl| mail_decode_header(&pl))
    }
}

fn main_value(value: Option<&[u8]>) -> Option<Vec<u8>> {
    let v = value?;
    let v = &v[..v.iter().position(|&c| c == b';').unwrap_or(v.len())];
    Some(glib::strip(v).to_ascii_lowercase())
}

// --- MIME tree ---

fn parse_part(headers: &[Vec<u8>], body: &[u8], max_part: usize, depth: i32, count: &mut u32) -> MailPart {
    let mut part = MailPart::default();
    *count += 1;
    let ctype = header_in(headers, b"Content-Type");
    let content_type =
        main_value(ctype).filter(|t| !t.is_empty() && t.contains(&b'/')).unwrap_or_else(|| b"text/plain".to_vec());
    part.content_type = glib::until_nul(&content_type).to_vec();
    part.charset = header_param(ctype, b"charset").map(|c| glib::until_nul(&c).to_ascii_lowercase());
    let disp = header_in(headers, b"Content-Disposition");
    part.attachment = main_value(disp).as_deref() == Some(b"attachment");
    part.filename =
        header_param(disp, b"filename").or_else(|| header_param(ctype, b"name")).map(|f| glib::until_nul(&f).to_vec());
    if let Some(cid) = header_in(headers, b"Content-ID") {
        let mut c = glib::strip(cid);
        if c.len() >= 2 && c[0] == b'<' && c[c.len() - 1] == b'>' {
            c = &c[1..c.len() - 1];
        }
        part.content_id = Some(glib::until_nul(c).to_vec());
    }
    let body_len = body.len();
    if content_type.starts_with(b"multipart/") && depth < MAX_DEPTH {
        let boundary = header_param(ctype, b"boundary");
        let mut children = Vec::new();
        if let Some(boundary) = boundary.filter(|b| !b.is_empty()) {
            let delim = [&b"--"[..], &boundary].concat();
            let dl = delim.len();
            let end = body_len;
            let mut p = 0;
            let mut part_start: Option<usize> = None;
            let add = |children: &mut Vec<MailPart>, count: &mut u32, from: usize, to: usize| {
                let (sub_headers, sub_body) = read_headers(&body[from..to]);
                children.push(parse_part(&sub_headers, &body[from + sub_body..to], max_part, depth + 1, count));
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
                        add(&mut children, count, start, pe);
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
                add(&mut children, count, start, end);
            }
        }
        part.children = Some(children);
        part.size = body_len;
        return part;
    }
    let enc = main_value(header_in(headers, b"Content-Transfer-Encoding"));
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
        if content_type.starts_with(b"message/rfc822") && depth < MAX_DEPTH {
            part.message = Some(Box::new(parse_message(&bytes, max_part, depth + 1, count)));
        }
        part.data = Some(bytes);
    }
    part
}

fn parse_message(data: &[u8], max_part: usize, depth: i32, count: &mut u32) -> MailMessage {
    let (headers, body) = read_headers(data);
    let decoded = |name: &[u8]| header_in(&headers, name).map(|v| glib::until_nul(&mail_decode_header(v)).to_vec());
    let date = header_in(&headers, b"Date");
    let mut msg = MailMessage {
        from: decoded(b"From"),
        to: decoded(b"To"),
        cc: decoded(b"Cc"),
        subject: decoded(b"Subject"),
        date_raw: date.map(<[u8]>::to_vec),
        date: date.and_then(parse_date),
        message_id: header_in(&headers, b"Message-ID").map(<[u8]>::to_vec),
        ..MailMessage::default()
    };
    msg.root = parse_part(&headers, &data[body..], max_part, depth, count);
    msg.headers = headers;
    let ct = &msg.root.content_type[..];
    msg.encrypted = matches!(ct, b"multipart/encrypted" | b"application/pkcs7-mime" | b"application/x-pkcs7-mime");
    msg
}

/// A message (or an emlx file); parts over max_part bytes are not decoded
pub fn mail_message_parse(data: &[u8], max_part: usize) -> MailMessage {
    let mut data = data;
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

// --- Queries ---

impl MailPart {
    fn find_body(&self, kind: &[u8], depth: i32) -> Option<&MailPart> {
        if depth > MAX_DEPTH {
            return None;
        }
        if let Some(children) = &self.children {
            // message/rfc822 children are attachments: not searched
            return children.iter().find_map(|c| c.find_body(kind, depth + 1));
        }
        if !self.attachment && self.content_type == kind && self.data.is_some() {
            Some(self)
        } else {
            None
        }
    }
}

impl MailMessage {
    /// The plain text (or HTML) body
    pub fn body(&self, html: bool) -> Option<&MailPart> {
        self.root.find_body(if html { b"text/html" } else { b"text/plain" }, 0)
    }
}

impl MailPart {
    fn collect_attachments<'a>(
        &'a self,
        plain: Option<&MailPart>,
        html: Option<&MailPart>,
        out: &mut Vec<&'a MailPart>,
        depth: i32,
    ) {
        if depth > MAX_DEPTH {
            return;
        }
        if let Some(children) = &self.children {
            for c in children {
                c.collect_attachments(plain, html, out, depth + 1);
            }
            return;
        }
        let is = |b: Option<&MailPart>| b.is_some_and(|b| std::ptr::eq(b, self));
        if is(plain) || is(html) {
            return;
        }
        let text_body = self.content_type.starts_with(b"text/") && self.filename.is_none() && !self.attachment;
        if self.filename.is_some()
            || self.attachment
            || self.message.is_some()
            || (!text_body && self.content_id.is_none())
        {
            out.push(self);
        }
    }
}

impl MailMessage {
    /// The attachments (forwarded messages too), in order
    pub fn attachments(&self) -> Vec<&MailPart> {
        let mut out = Vec::new();
        self.root.collect_attachments(self.body(false), self.body(true), &mut out, 0);
        out
    }
}

impl MailPart {
    fn find_cid(&self, cid: &[u8], depth: i32) -> Option<&MailPart> {
        if depth > MAX_DEPTH {
            return None;
        }
        if self.content_id.as_deref() == Some(cid) {
            return Some(self);
        }
        self.children.as_deref().unwrap_or_default().iter().find_map(|c| c.find_cid(cid, depth + 1))
    }
}

impl MailMessage {
    /// The part of a Content-ID (a cid: URL without its scheme)
    pub fn find_cid(&self, cid: &[u8]) -> Option<&MailPart> {
        self.root.find_cid(glib::until_nul(cid), 0)
    }
}

impl MailPart {
    /// The text of a part as UTF-8, None when it was not read
    pub fn text(&self) -> Option<Vec<u8>> {
        let data = self.data.as_deref()?;
        Some(mail_to_utf8(data, self.charset.as_deref()))
    }
}

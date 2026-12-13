//! BitTorrent metainfo (.torrent) parser and preview
//! (src/formats/torrent_info.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc, STYLE_PLAIN};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, strdup, GArray, GPtrArray, Gboolean};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

const IO_ERROR_INVALID_DATA: c_int = 35;
const MAX_DEPTH: u32 = 24;
const MAX_FILES_SHOWN: usize = 500;

/// TorrentFile
#[repr(C)]
#[derive(Clone, Copy)]
pub struct TorrentFile {
    pub path: *mut c_char,
    pub size: u64,
}

/// TorrentInfo
#[repr(C)]
pub struct TorrentInfo {
    pub name: *mut c_char,
    pub total_size: u64,
    pub piece_length: u64,
    pub n_pieces: c_uint,
    pub creation_date: i64,
    pub created_by: *mut c_char,
    pub comment: *mut c_char,
    pub trackers: *mut GPtrArray,
    pub files: *mut GArray,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_ptr_array_free(array: *mut GPtrArray, free_seg: Gboolean) -> *mut *mut c_void;
    fn g_array_free(array: *mut GArray, free_seg: Gboolean) -> *mut c_char;
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
}

enum Value {
    Int(i64),
    /// The bytes, as long as written (the C kept them cut at a NUL, with
    /// that length)
    Str(Vec<u8>),
    List(Vec<Value>),
    Dict(HashMap<Vec<u8>, Value>),
}

impl Value {
    /// The string as C saw it: up to a NUL
    fn str(&self) -> Option<&[u8]> {
        match self {
            Value::Str(s) => Some(glib::until_nul(s)),
            _ => None,
        }
    }
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn peek(&self) -> Option<u8> {
        self.data.get(self.pos).copied()
    }

    fn digits(&mut self) {
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
    }

    fn int(&mut self) -> Option<Value> {
        self.pos += 1; // 'i'
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        self.digits();
        if self.peek() != Some(b'e') || self.pos == start {
            return None;
        }
        let num = glib::ascii_strtoll(&self.data[start..self.pos]).0;
        self.pos += 1;
        Some(Value::Int(num))
    }

    fn str(&mut self) -> Option<Value> {
        let start = self.pos;
        self.digits();
        if self.peek() != Some(b':') || self.pos == start {
            self.pos = start;
            return None;
        }
        let n = glib::ascii_strtoll(&self.data[start..self.pos]).0;
        if n < 0 {
            return None;
        }
        self.pos += 1;
        let end = self.pos.checked_add(n as usize).filter(|&e| e <= self.data.len())?;
        let s = self.data[self.pos..end].to_vec();
        self.pos = end;
        Some(Value::Str(s))
    }

    fn list(&mut self, depth: u32) -> Option<Value> {
        self.pos += 1; // 'l'
        let mut items = Vec::new();
        while self.peek().is_some_and(|c| c != b'e') {
            items.push(self.value(depth + 1)?);
        }
        self.peek()?;
        self.pos += 1;
        Some(Value::List(items))
    }

    fn dict(&mut self, depth: u32) -> Option<Value> {
        self.pos += 1; // 'd'
        let mut dict = HashMap::new();
        while self.peek().is_some_and(|c| c != b'e') {
            let key = self.str()?;
            let value = self.value(depth + 1)?;
            dict.insert(key.str().unwrap_or_default().to_vec(), value);
        }
        self.peek()?;
        self.pos += 1;
        Some(Value::Dict(dict))
    }

    fn value(&mut self, depth: u32) -> Option<Value> {
        if depth > MAX_DEPTH {
            return None;
        }
        match self.peek()? {
            b'i' => self.int(),
            b'l' => self.list(depth),
            b'd' => self.dict(depth),
            c if c.is_ascii_digit() => self.str(),
            _ => None,
        }
    }
}

fn get_int(d: &HashMap<Vec<u8>, Value>, key: &[u8], def: i64) -> i64 {
    match d.get(key) {
        Some(Value::Int(n)) => *n,
        _ => def,
    }
}

fn get_str<'a>(d: &'a HashMap<Vec<u8>, Value>, key: &[u8]) -> Option<&'a [u8]> {
    d.get(key).and_then(Value::str)
}

/// A torrent as read
struct Parsed {
    name: Vec<u8>,
    total_size: u64,
    piece_length: u64,
    n_pieces: u32,
    creation_date: i64,
    created_by: Option<Vec<u8>>,
    comment: Option<Vec<u8>>,
    trackers: Vec<Vec<u8>>,
    files: Vec<(Vec<u8>, u64)>,
}

fn parse(data: &[u8]) -> Result<Parsed, std::ffi::CString> {
    if data.len() < 10 {
        return Err(tr("file too small for torrent"));
    }
    let Some(Value::Dict(d)) = (Reader { data, pos: 0 }).value(0) else { return Err(tr("invalid bencode root dictionary")) };
    let Some(Value::Dict(info)) = d.get(&b"info"[..]) else { return Err(tr("torrent missing 'info' dictionary")) };

    let mut trackers = Vec::new();
    let ann = get_str(&d, b"announce");
    if let Some(a) = ann {
        trackers.push(a.to_vec());
    }
    if let Some(Value::List(tiers)) = d.get(&b"announce-list"[..]) {
        for tier in tiers {
            if let Value::List(urls) = tier {
                for url in urls {
                    if let Some(u) = url.str().filter(|u| Some(*u) != ann) {
                        trackers.push(u.to_vec());
                    }
                }
            }
        }
    }
    let name = get_str(info, b"name").unwrap_or(b"unnamed").to_vec();
    let n_pieces = match info.get(&b"pieces"[..]) {
        Some(Value::Str(s)) => (s.len() / 20) as u32,
        _ => 0,
    };
    let mut total_size = 0u64;
    let mut files = Vec::new();
    if let Some(Value::List(list)) = info.get(&b"files"[..]) {
        // multi-file mode
        for entry in list {
            let Value::Dict(fe) = entry else { continue };
            let len = get_int(fe, b"length", 0).max(0) as u64;
            total_size = total_size.wrapping_add(len);
            if let (Some(Value::List(parts)), true) = (fe.get(&b"path"[..]), files.len() < MAX_FILES_SHOWN) {
                let mut path = Vec::new();
                for (p, part) in parts.iter().enumerate() {
                    if let Some(s) = part.str() {
                        if p > 0 {
                            path.push(b'/');
                        }
                        path.extend_from_slice(s);
                    }
                }
                files.push((path, len));
            }
        }
    } else {
        total_size = get_int(info, b"length", 0).max(0) as u64;
        files.push((name.clone(), total_size));
    }
    Ok(Parsed {
        name,
        total_size,
        piece_length: get_int(info, b"piece length", 0) as u64,
        n_pieces,
        creation_date: get_int(&d, b"creation date", -1),
        created_by: get_str(&d, b"created by").map(<[u8]>::to_vec),
        comment: get_str(&d, b"comment").map(<[u8]>::to_vec),
        trackers,
        files,
    })
}

/// # Safety
/// `data` holds len bytes (or is NULL); `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn torrent_info_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut TorrentInfo {
    let bytes = if data.is_null() { &[][..] } else { std::slice::from_raw_parts(data, len) };
    let p = match parse(bytes) {
        Ok(p) => p,
        Err(message) => {
            g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
            return null_mut();
        }
    };
    let trackers: Vec<*mut c_char> = p.trackers.iter().map(|t| strdup(t)).collect();
    let files: Vec<TorrentFile> = p.files.iter().map(|(path, size)| TorrentFile { path: strdup(path), size: *size }).collect();
    let dup = |v: &Option<Vec<u8>>| v.as_ref().map_or(null_mut(), |v| strdup(v));
    let info = glib::g_malloc0(std::mem::size_of::<TorrentInfo>()) as *mut TorrentInfo;
    info.write(TorrentInfo {
        name: strdup(&p.name),
        total_size: p.total_size,
        piece_length: p.piece_length,
        n_pieces: p.n_pieces,
        creation_date: p.creation_date,
        created_by: dup(&p.created_by),
        comment: dup(&p.comment),
        trackers: glib::ptr_array_from(&trackers, glib::g_free),
        files: glib::array_from(&files),
    });
    info
}

/// # Safety
/// `info` is NULL or from torrent_info_parse().
#[no_mangle]
pub unsafe extern "C" fn torrent_info_free(info: *mut TorrentInfo) {
    let Some(i) = info.as_ref() else { return };
    for p in [i.name, i.created_by, i.comment] {
        glib::g_free(p.cast());
    }
    if !i.trackers.is_null() {
        g_ptr_array_free(i.trackers, 1);
    }
    if !i.files.is_null() {
        for f in files(i) {
            glib::g_free(f.path.cast());
        }
        g_array_free(i.files, 1);
    }
    glib::g_free(info.cast());
}

unsafe fn files(i: &TorrentInfo) -> &[TorrentFile] {
    match i.files.as_ref() {
        Some(a) if a.len > 0 => std::slice::from_raw_parts(a.data as *const TorrentFile, a.len as usize),
        _ => &[],
    }
}

/// g_format_size()
fn format_size(size: u64) -> Vec<u8> {
    // SAFETY: GLib returns a new string
    unsafe { glib::take(g_format_size(size)) }.unwrap_or_default()
}

unsafe fn field(doc: *mut PreviewDoc, label: &CStr, value: &[u8]) {
    pd::preview_doc_field(doc, label.as_ptr(), cstring(value).as_ptr());
}

/// # Safety
/// `doc` is a PreviewDoc; `data` holds len bytes; `error` NULL or a GError
/// location.
#[no_mangle]
pub unsafe extern "C" fn torrent_info_append(doc: *mut PreviewDoc, data: *const u8, len: usize, error: *mut *mut c_void) -> Gboolean {
    let info = torrent_info_parse(data, len, error);
    let Some(i) = info.as_ref() else { return 0 };
    pd::set_layout(doc, true, false);
    let files = files(i);
    let trackers: &[*mut c_char] = glib::ptr_array_items(i.trackers);

    field(doc, &tr("Name"), glib::cstr(i.name).unwrap_or_default());
    field(doc, &tr("Total size"), &format_size(i.total_size));
    let n = files.len();
    field(doc, &tr("Files"), format!("{n} {}", if n == 1 { "file" } else { "files" }).as_bytes());
    if i.piece_length > 0 {
        let size = cstring(&format_size(i.piece_length));
        let format = ntr("%1$s (%2$u piece)", "%1$s (%2$u pieces)", i.n_pieces as u64);
        let text = glib::take(glib::g_strdup_printf(format.as_ptr(), size.as_ptr(), i.n_pieces)).unwrap_or_default();
        field(doc, &tr("Piece size"), &text);
    }
    if i.creation_date > 0 {
        let dt = glib::g_date_time_new_from_unix_local(i.creation_date);
        if !dt.is_null() {
            let text = glib::take(g_date_time_format(dt, c"%Y-%m-%d %H:%M".as_ptr())).unwrap_or_default();
            field(doc, &tr("Created"), &text);
            glib::g_date_time_unref(dt);
        }
    }
    if !i.created_by.is_null() {
        pd::preview_doc_field(doc, tr("Created by").as_ptr(), i.created_by);
    }
    if !i.comment.is_null() {
        pd::preview_doc_field(doc, tr("Comment").as_ptr(), i.comment);
    }
    if let Some(&first) = trackers.first() {
        pd::preview_doc_field(doc, tr("Primary tracker").as_ptr(), first);
    }
    if !files.is_empty() {
        pd::append(doc, b"\n");
        let table = pd::preview_table_new(2);
        let header = [tr("File Path"), tr("Size")];
        let hp: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
        pd::preview_table_set_header(table, hp.as_ptr());
        pd::preview_table_set_right_aligned(table, 1);
        pd::preview_table_set_max_cell_width(table, 80);
        for f in files {
            let size = cstring(&format_size(f.size));
            let row = [f.path as *const c_char, size.as_ptr()];
            pd::preview_table_add_row(table, row.as_ptr(), 2);
        }
        pd::preview_doc_add_table(doc, table);
        pd::preview_table_free(table);
    }
    if trackers.len() > 1 {
        pd::preview_doc_section(doc, tr("Trackers").as_ptr());
        for &t in trackers {
            pd::preview_doc_append(doc, STYLE_PLAIN, c"  • ".as_ptr());
            pd::preview_doc_append(doc, STYLE_PLAIN, t);
            pd::append(doc, b"\n");
        }
    }
    torrent_info_free(info);
    1
}

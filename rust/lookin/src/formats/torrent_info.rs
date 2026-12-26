//! BitTorrent metainfo (.torrent) parser and preview
//! (formats/torrent_info.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{DocTable, DocWriter};
use std::collections::HashMap;

const MAX_DEPTH: u32 = 24;
const MAX_FILES_SHOWN: usize = 500;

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
#[derive(Debug)]
pub struct TorrentInfo {
    pub name: Vec<u8>,
    pub total_size: u64,
    pub piece_length: u64,
    pub n_pieces: u32,
    /// -1 when not given
    pub creation_date: i64,
    pub created_by: Option<Vec<u8>>,
    pub comment: Option<Vec<u8>>,
    pub trackers: Vec<Vec<u8>>,
    /// path and size, at most MAX_FILES_SHOWN
    pub files: Vec<(Vec<u8>, u64)>,
}

fn parse(data: &[u8]) -> Result<TorrentInfo, ParseError> {
    if data.len() < 10 {
        return Err(tr("file too small for torrent").into());
    }
    let Some(Value::Dict(d)) = (Reader { data, pos: 0 }).value(0) else {
        return Err(tr("invalid bencode root dictionary").into());
    };
    let Some(Value::Dict(info)) = d.get(&b"info"[..]) else {
        return Err(tr("torrent missing 'info' dictionary").into());
    };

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
    Ok(TorrentInfo {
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

/// The torrent's metainfo, or why it cannot be read
pub fn torrent_info_parse(data: &[u8]) -> Result<TorrentInfo, ParseError> {
    parse(data)
}

/// The preview of a torrent, or why it cannot be read
pub fn torrent_info_append(doc: &mut DocWriter, data: &[u8]) -> Result<(), ParseError> {
    let i = torrent_info_parse(data)?;
    doc.set_layout(true, false);
    doc.field(tr("Name").as_bytes(), &i.name);
    doc.field(tr("Total size").as_bytes(), &glib::format_size(i.total_size));
    let n = i.files.len();
    doc.field(tr("Files").as_bytes(), format!("{n} {}", if n == 1 { "file" } else { "files" }).as_bytes());
    if i.piece_length > 0 {
        let format = ntr("%1$s (%2$u piece)", "%1$s (%2$u pieces)", i.n_pieces as u64);
        doc.field(
            tr("Piece size").as_bytes(),
            &glib::printf_su(&format, &glib::format_size(i.piece_length), &[i.n_pieces]),
        );
    }
    if i.creation_date > 0 {
        if let Some(text) = glib::format_local_time(i.creation_date, "%Y-%m-%d %H:%M") {
            doc.field(tr("Created").as_bytes(), &text);
        }
    }
    if let Some(by) = &i.created_by {
        doc.field(tr("Created by").as_bytes(), by);
    }
    if let Some(comment) = &i.comment {
        doc.field(tr("Comment").as_bytes(), comment);
    }
    if let Some(first) = i.trackers.first() {
        doc.field(tr("Primary tracker").as_bytes(), first);
    }
    if !i.files.is_empty() {
        doc.append(b"\n");
        let mut table = DocTable::new(2);
        table.set_header(&[tr("File Path").as_bytes(), tr("Size").as_bytes()]);
        table.set_right_aligned(1);
        table.set_max_cell_width(80);
        for (path, size) in &i.files {
            table.add_row(&[&path[..], &glib::format_size(*size)]);
        }
        doc.add_table(&table);
    }
    if i.trackers.len() > 1 {
        doc.section(tr("Trackers").as_bytes());
        for t in &i.trackers {
            doc.append_styled(PreviewStyle::Plain, "  • ".as_bytes());
            doc.append_styled(PreviewStyle::Plain, t);
            doc.append(b"\n");
        }
    }
    Ok(())
}

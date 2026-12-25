//! Python compiled bytecode (.pyc, .pyo) parser and preview builder
//! (formats/pyc_info.rs)

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{DocTable, DocWriter};
use std::ffi::CStr;

const MAX_PYC_DEPTH: u32 = 40;
const MAX_FUNCS_SHOWN: usize = 80;
const MAX_NAMES_SHOWN: usize = 60;

/// What a .pyc file holds
#[derive(Debug)]
pub struct PycInfo {
    pub magic: u16,
    pub python_version: &'static CStr,
    pub flags: u32,
    pub hash_based: bool,
    pub check_hash: bool,
    pub source_mtime: i64,
    pub source_size: u32,
    pub hash_hex: Option<Vec<u8>>,
    pub filename: Option<Vec<u8>>,
    /// None when the root object is no code object
    pub main_name: Option<Vec<u8>>,
    pub main_firstlineno: u32,
    pub main_argcount: u32,
    pub main_flags: u32,
    pub functions: Vec<PycFunction>,
    pub names: Vec<Vec<u8>>,
    pub varnames: Vec<Vec<u8>>,
}

fn magic_to_version(magic: u16) -> &'static CStr {
    match magic {
        62211 => c"Python 2.7",
        3000 => c"Python 3.0",
        3140 | 3150 => c"Python 3.1 / 3.2",
        3180 => c"Python 3.3",
        3310 => c"Python 3.4",
        3350 | 3351 => c"Python 3.5",
        3360 | 3370 | 3379 => c"Python 3.6",
        3390 | 3394 => c"Python 3.7",
        3410 | 3413 => c"Python 3.8",
        3414 => c"Python 3.9",
        3439 => c"Python 3.10",
        3495 => c"Python 3.11",
        3531 => c"Python 3.12",
        3570 | 3571 => c"Python 3.13",
        3600 => c"Python 3.14",
        m if m > 3571 => c"Python 3.13+",
        m if m >= 3390 => c"Python 3.7+",
        m if m >= 3000 => c"Python 3.x",
        _ => c"Python",
    }
}

/// A value of the marshal format; tuples and code objects point to others
/// by their index in the reader's pool
#[derive(Default)]
struct Code {
    name: Option<Vec<u8>>,
    qualname: Option<Vec<u8>>,
    filename: Option<Vec<u8>>,
    firstlineno: i32,
    argcount: i32,
    flags: i32,
    consts: Option<usize>,
    names: Option<usize>,
    varnames: Option<usize>,
}

enum MValue {
    Other,
    Str(Vec<u8>),
    Tuple(Vec<Option<usize>>),
    Code(Box<Code>),
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
    magic: u16,
    pool: Vec<MValue>,
    ref_table: Vec<Option<usize>>,
}

impl Reader<'_> {
    fn int32(&mut self) -> i32 {
        if self.pos + 4 > self.data.len() {
            return 0;
        }
        let d = &self.data[self.pos..self.pos + 4];
        self.pos += 4;
        i32::from_le_bytes([d[0], d[1], d[2], d[3]])
    }

    fn byte(&mut self) -> u8 {
        let b = self.data[self.pos];
        self.pos += 1;
        b
    }

    /// Skip n bytes when there are that many
    fn skip(&mut self, n: usize) {
        if self.pos.checked_add(n).is_some_and(|e| e <= self.data.len()) {
            self.pos += n;
        }
    }

    fn alloc(&mut self, v: MValue) -> usize {
        self.pool.push(v);
        self.pool.len() - 1
    }

    fn tuple(&mut self, count: u32, depth: u32) -> usize {
        let at = self.alloc(MValue::Tuple(Vec::new()));
        let mut items = Vec::new();
        for _ in 0..count {
            // Past the end or too deep every item is NULL: the C version
            // still added them one by one (up to 4 billion)
            if self.pos >= self.data.len() || depth + 1 > MAX_PYC_DEPTH {
                break;
            }
            items.push(self.object(depth + 1));
        }
        self.pool[at] = MValue::Tuple(items);
        at
    }

    /// A string of n bytes as g_strndup() then g_utf8_make_valid(raw, n)
    /// made it: cut at a NUL, the bytes after it zeros (each a U+FFFD)
    fn string(&mut self, n: usize) -> usize {
        let raw = &self.data[self.pos..self.pos + n];
        self.pos += n;
        let k = raw.iter().position(|&c| c == 0).unwrap_or(n);
        let mut padded = raw[..k].to_vec();
        padded.resize(n, 0);
        let s = glib::make_valid(&padded);
        self.alloc(MValue::Str(s))
    }

    fn str_of(&self, v: Option<usize>) -> Option<Vec<u8>> {
        match v.map(|i| &self.pool[i]) {
            Some(MValue::Str(s)) => Some(s.clone()),
            _ => None,
        }
    }

    fn code(&mut self, depth: u32) -> usize {
        let at = self.alloc(MValue::Other);
        let mut c = Code::default();
        let d = depth + 1;
        if self.magic >= 3495 {
            // Python 3.11+
            c.argcount = self.int32();
            self.int32(); // posonly
            self.int32(); // kwonly
            self.int32(); // stacksize
            c.flags = self.int32();
            self.object(d); // code
            c.consts = self.object(d);
            c.names = self.object(d);
            c.varnames = self.object(d); // localsplusnames
            self.object(d); // localspluskinds
            let f = self.object(d);
            c.filename = self.str_of(f);
            let n = self.object(d);
            c.name = self.str_of(n);
            let q = self.object(d);
            c.qualname = self.str_of(q);
            c.firstlineno = self.int32();
            self.object(d); // linetable
            self.object(d); // exceptiontable
        } else {
            c.argcount = self.int32();
            if self.magic >= 3410 {
                // Python 3.8 - 3.10
                self.int32(); // posonly
                self.int32(); // kwonly
            } else if self.magic >= 3000 {
                self.int32(); // kwonly
            }
            self.int32(); // nlocals
            self.int32(); // stacksize
            c.flags = self.int32();
            self.object(d); // code
            c.consts = self.object(d);
            c.names = self.object(d);
            c.varnames = self.object(d);
            self.object(d); // freevars
            self.object(d); // cellvars
            let f = self.object(d);
            c.filename = self.str_of(f);
            let n = self.object(d);
            c.name = self.str_of(n);
            c.firstlineno = self.int32();
            self.object(d); // lnotab
        }
        self.pool[at] = MValue::Code(Box::new(c));
        at
    }

    fn object(&mut self, depth: u32) -> Option<usize> {
        if self.pos >= self.data.len() || depth > MAX_PYC_DEPTH {
            return None;
        }
        let raw_tag = self.byte();
        let is_ref = raw_tag & 0x80 != 0;
        let tag = raw_tag & 0x7F;
        let ref_idx = self.ref_table.len();
        if is_ref {
            self.ref_table.push(None);
        }
        let res = match tag {
            b'i' => {
                self.int32();
                Some(self.alloc(MValue::Other))
            }
            b'I' | b'g' => {
                self.skip(8);
                Some(self.alloc(MValue::Other))
            }
            b'f' | b'x' => {
                for _ in 0..if tag == b'x' { 2 } else { 1 } {
                    if self.pos < self.data.len() {
                        let n = self.byte() as usize;
                        self.skip(n);
                    }
                }
                Some(self.alloc(MValue::Other))
            }
            b'y' => {
                self.skip(16);
                Some(self.alloc(MValue::Other))
            }
            b'l' => {
                let n = self.int32();
                self.skip(n.unsigned_abs() as usize * 2);
                Some(self.alloc(MValue::Other))
            }
            b's' | b'u' | b'a' | b'A' | b't' => {
                let n = self.int32() as u32 as usize;
                if self.pos + n <= self.data.len() {
                    Some(self.string(n))
                } else {
                    Some(self.alloc(MValue::Other))
                }
            }
            b'z' | b'Z' => {
                if self.pos < self.data.len() {
                    let n = self.byte() as usize;
                    if self.pos + n <= self.data.len() {
                        Some(self.string(n))
                    } else {
                        Some(self.alloc(MValue::Other))
                    }
                } else {
                    None
                }
            }
            b'r' => {
                let i = self.int32() as u32 as usize;
                self.ref_table.get(i).copied().flatten()
            }
            b'R' => {
                self.int32();
                Some(self.alloc(MValue::Other))
            }
            b'(' | b'[' | b'<' | b'>' => {
                let count = self.int32() as u32;
                let t = self.tuple(count, depth);
                if is_ref {
                    self.ref_table[ref_idx] = Some(t);
                }
                Some(t)
            }
            b')' => {
                if self.pos < self.data.len() {
                    let count = self.byte() as u32;
                    let t = self.tuple(count, depth);
                    if is_ref {
                        self.ref_table[ref_idx] = Some(t);
                    }
                    Some(t)
                } else {
                    None
                }
            }
            b'{' => {
                let d = self.alloc(MValue::Other);
                if is_ref {
                    self.ref_table[ref_idx] = Some(d);
                }
                while self.pos < self.data.len() {
                    let k = self.object(depth + 1);
                    if k.is_none() || self.pos >= self.data.len() {
                        break;
                    }
                    self.object(depth + 1);
                }
                Some(d)
            }
            b'c' => {
                let c = self.code(depth);
                if is_ref {
                    self.ref_table[ref_idx] = Some(c);
                }
                Some(c)
            }
            // None, False, True, StopIteration, Ellipsis, NULL and the others
            _ => Some(self.alloc(MValue::Other)),
        };
        if is_ref && self.ref_table[ref_idx].is_none() {
            self.ref_table[ref_idx] = res;
        }
        res
    }
}

/// A function or class of the module, at most MAX_FUNCS_SHOWN
#[derive(Debug)]
pub struct PycFunction {
    pub name: Vec<u8>,
    pub qualname: Option<Vec<u8>>,
    pub firstlineno: u32,
    pub argcount: u32,
    pub flags: u32,
}

fn collect_code(pool: &[MValue], code: usize, funcs: &mut Vec<PycFunction>) {
    let MValue::Code(c) = &pool[code] else { return };
    let Some(MValue::Tuple(items)) = c.consts.map(|i| &pool[i]) else { return };
    for &item in items {
        if funcs.len() >= MAX_FUNCS_SHOWN {
            break;
        }
        let Some(i) = item else { continue };
        if let MValue::Code(f) = &pool[i] {
            funcs.push(PycFunction {
                name: f.name.clone().unwrap_or_else(|| b"<unnamed>".to_vec()),
                qualname: f.qualname.clone(),
                firstlineno: f.firstlineno.max(0) as u32,
                argcount: f.argcount.max(0) as u32,
                flags: f.flags as u32,
            });
            // Recurse for nested functions / methods
            collect_code(pool, i, funcs);
        }
    }
}

fn collect_strings(pool: &[MValue], tuple: Option<usize>, out: &mut Vec<Vec<u8>>) {
    let Some(MValue::Tuple(items)) = tuple.map(|i| &pool[i]) else { return };
    for &item in items {
        if out.len() >= MAX_NAMES_SHOWN {
            break;
        }
        if let Some(MValue::Str(s)) = item.map(|i| &pool[i]) {
            if !s.is_empty() && !out.contains(s) {
                out.push(s.clone());
            }
        }
    }
}

fn le32(d: &[u8]) -> u32 {
    u32::from_le_bytes([d[0], d[1], d[2], d[3]])
}

/// The contents of a .pyc file, or why it cannot be read
pub fn pyc_info_parse(data: &[u8]) -> Result<PycInfo, Vec<u8>> {
    if data.len() < 16 {
        return Err(tr("file too small for Python bytecode").into_bytes());
    }
    if data[2] != b'\r' || data[3] != b'\n' {
        return Err(tr("invalid .pyc magic delimiter").into_bytes());
    }
    let magic = u16::from_le_bytes([data[0], data[1]]);
    let (mut flags, mut hash_based, mut check_hash, mut source_mtime, mut source_size) =
        (0u32, false, false, 0i64, 0u32);
    let mut hash_hex = None;
    let pos;
    if magic >= 3390 {
        // Python 3.7+ (PEP 552)
        flags = le32(&data[4..]);
        hash_based = flags & 0x01 != 0;
        check_hash = flags & 0x02 != 0;
        if hash_based {
            hash_hex = Some(crate::glib::hex(&data[8..16]).into_bytes());
        } else {
            source_mtime = le32(&data[8..]) as i32 as i64;
            source_size = le32(&data[12..]);
        }
        pos = 16;
    } else if magic >= 3180 {
        // Python 3.3 - 3.6
        source_mtime = le32(&data[4..]) as i32 as i64;
        source_size = le32(&data[8..]);
        pos = 12;
    } else {
        source_mtime = le32(&data[4..]) as i32 as i64;
        pos = 8;
    }

    let mut r = Reader { data, pos, magic, pool: Vec::new(), ref_table: Vec::new() };
    let root = r.object(0);

    let mut i = PycInfo {
        magic,
        python_version: magic_to_version(magic),
        flags,
        hash_based,
        check_hash,
        source_mtime,
        source_size,
        hash_hex,
        filename: None,
        main_name: None,
        main_firstlineno: 0,
        main_argcount: 0,
        main_flags: 0,
        functions: Vec::new(),
        names: Vec::new(),
        varnames: Vec::new(),
    };
    if let Some(MValue::Code(c)) = root.map(|x| &r.pool[x]) {
        i.filename = c.filename.clone();
        i.main_name = Some(c.name.clone().unwrap_or_else(|| b"<module>".to_vec()));
        i.main_firstlineno = if c.firstlineno > 0 { c.firstlineno as u32 } else { 1 };
        i.main_argcount = c.argcount.max(0) as u32;
        i.main_flags = c.flags as u32;
        collect_code(&r.pool, root.unwrap_or_default(), &mut i.functions);
        collect_strings(&r.pool, c.names, &mut i.names);
        collect_strings(&r.pool, c.varnames, &mut i.varnames);
    }
    Ok(i)
}

fn line_of(doc: &mut DocWriter, text: &[u8]) {
    doc.append_styled(PreviewStyle::Plain, text);
    doc.append(b"\n");
}

/// The preview of a .pyc file, or why it cannot be read
pub fn pyc_info_append(doc: &mut DocWriter, data: &[u8]) -> Result<(), Vec<u8>> {
    let i = pyc_info_parse(data)?;
    doc.set_layout(true, false);

    let ver = glib::printf_su(&tr("%1$s (magic %2$u)"), i.python_version.to_bytes(), &[i.magic as u32]);
    doc.field(tr("Version").as_bytes(), &ver);
    if let Some(f) = &i.filename {
        doc.field(tr("Source file").as_bytes(), f);
    }
    if i.hash_based {
        let state: &[u8] = if i.check_hash { b"checked" } else { b"unchecked" };
        let h = [i.hash_hex.as_deref().unwrap_or_default(), b" (", state, b")"].concat();
        doc.field(tr("Hash (PEP 552)").as_bytes(), &h);
    } else {
        if i.source_size > 0 {
            doc.field(tr("Source size").as_bytes(), &glib::format_size(i.source_size as u64));
        }
        if i.source_mtime > 0 {
            if let Some(d) = glib::format_local_time(i.source_mtime, c"%Y-%m-%d %H:%M:%S") {
                doc.field(tr("Source modified").as_bytes(), &d);
            }
        }
    }
    if let Some(main_name) = &i.main_name {
        let main = glib::printf_su(&tr("%1$s (starts line %2$u)"), main_name, &[i.main_firstlineno]);
        doc.field(tr("Entry point").as_bytes(), &main);
    }

    if !i.functions.is_empty() {
        doc.append(b"\n");
        doc.section(tr("Functions and Classes").as_bytes());
        let mut table = DocTable::new(3);
        table.set_header(&[tr("Name").as_bytes(), tr("Line").as_bytes(), tr("Args").as_bytes()]);
        table.set_right_aligned(1);
        table.set_right_aligned(2);
        table.set_max_cell_width(60);
        for f in &i.functions {
            let name = f.qualname.as_deref().unwrap_or(&f.name);
            table.add_row(&[name, f.firstlineno.to_string().as_bytes(), f.argcount.to_string().as_bytes()]);
        }
        doc.add_table(&table);
    }

    if !i.names.is_empty() {
        doc.append(b"\n");
        doc.section(tr("Referenced Symbols").as_bytes());
        let mut line = b"  ".to_vec();
        for sym in &i.names {
            if line.len() > 2 {
                line.extend_from_slice(b", ");
            }
            if line.len() + sym.len() > 80 {
                line_of(doc, &line);
                line = b"  ".to_vec();
            }
            line.extend_from_slice(sym);
        }
        if line.len() > 2 {
            line_of(doc, &line);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(magic_to_version(3495), c"Python 3.11");
        assert_eq!(magic_to_version(3580), c"Python 3.13+");
        assert_eq!(magic_to_version(3395), c"Python 3.7+");
        assert_eq!(magic_to_version(100), c"Python");
    }

    #[test]
    fn deep_and_long_tuples() {
        // A tuple of 4 billion items in 6 bytes: read at once
        let data = [b'(', 0xff, 0xff, 0xff, 0xff, b'N'];
        let mut r = Reader { data: &data, pos: 0, magic: 3531, pool: Vec::new(), ref_table: Vec::new() };
        let t = r.object(0);
        assert!(matches!(t.map(|i| &r.pool[i]), Some(MValue::Tuple(items)) if items.len() == 1));
    }
}

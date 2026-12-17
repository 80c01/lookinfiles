//! Python compiled bytecode (.pyc, .pyo) parser and preview builder
//! (src/formats/pyc_info.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc};
use crate::gettext::tr;
use crate::glib::{self, cstring, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::null_mut;

const MAX_PYC_DEPTH: u32 = 40;
const MAX_FUNCS_SHOWN: usize = 80;
const MAX_NAMES_SHOWN: usize = 60;
const IO_ERROR_INVALID_DATA: c_int = 35;

/// PycFunction
#[repr(C)]
pub struct PycFunction {
    name: *mut c_char,
    qualname: *mut c_char,
    firstlineno: u32,
    argcount: u32,
    flags: u32,
}

/// PycInfo
#[repr(C)]
pub struct PycInfo {
    magic: u16,
    python_version: *const c_char,
    flags: u32,
    hash_based: Gboolean,
    check_hash: Gboolean,
    source_mtime: i64,
    source_size: u32,
    hash_hex: *mut c_char,
    filename: *mut c_char,
    main_name: *mut c_char,
    main_firstlineno: u32,
    main_argcount: u32,
    main_flags: u32,
    functions: *mut GPtrArray,
    names: *mut GPtrArray,
    varnames: *mut GPtrArray,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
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

struct Function {
    name: Vec<u8>,
    qualname: Option<Vec<u8>>,
    firstlineno: u32,
    argcount: u32,
    flags: u32,
}

fn collect_code(pool: &[MValue], code: usize, funcs: &mut Vec<Function>) {
    let MValue::Code(c) = &pool[code] else { return };
    let Some(MValue::Tuple(items)) = c.consts.map(|i| &pool[i]) else { return };
    for &item in items {
        if funcs.len() >= MAX_FUNCS_SHOWN {
            break;
        }
        let Some(i) = item else { continue };
        if let MValue::Code(f) = &pool[i] {
            funcs.push(Function {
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

fn opt_strdup(s: &Option<Vec<u8>>) -> *mut c_char {
    s.as_ref().map_or(null_mut(), |s| strdup(s))
}

unsafe fn set_error(error: *mut *mut c_void, message: &CStr) {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
}

fn le32(d: &[u8]) -> u32 {
    u32::from_le_bytes([d[0], d[1], d[2], d[3]])
}

/// # Safety
/// `data` holds len bytes; `error` is NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn pyc_info_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut PycInfo {
    if data.is_null() || len < 16 {
        set_error(error, &tr("file too small for Python bytecode"));
        return null_mut();
    }
    let data = std::slice::from_raw_parts(data, len);
    if data[2] != b'\r' || data[3] != b'\n' {
        set_error(error, &tr("invalid .pyc magic delimiter"));
        return null_mut();
    }
    let magic = u16::from_le_bytes([data[0], data[1]]);
    let (mut flags, mut hash_based, mut check_hash, mut source_mtime, mut source_size) = (0u32, false, false, 0i64, 0u32);
    let mut hash_hex = None;
    let pos;
    if magic >= 3390 {
        // Python 3.7+ (PEP 552)
        flags = le32(&data[4..]);
        hash_based = flags & 0x01 != 0;
        check_hash = flags & 0x02 != 0;
        if hash_based {
            hash_hex = Some(data[8..16].iter().map(|b| format!("{b:02x}")).collect::<String>().into_bytes());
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

    let info = glib::g_malloc0(std::mem::size_of::<PycInfo>()) as *mut PycInfo;
    let i = &mut *info;
    i.magic = magic;
    i.python_version = magic_to_version(magic).as_ptr();
    i.flags = flags;
    i.hash_based = hash_based as Gboolean;
    i.check_hash = check_hash as Gboolean;
    i.source_mtime = source_mtime;
    i.source_size = source_size;
    i.hash_hex = opt_strdup(&hash_hex);
    i.functions = glib::g_ptr_array_new_with_free_func(None);
    i.names = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    i.varnames = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));

    if let Some(MValue::Code(c)) = root.map(|x| &r.pool[x]) {
        i.filename = opt_strdup(&c.filename);
        i.main_name = strdup(c.name.as_deref().unwrap_or(b"<module>"));
        i.main_firstlineno = if c.firstlineno > 0 { c.firstlineno as u32 } else { 1 };
        i.main_argcount = c.argcount.max(0) as u32;
        i.main_flags = c.flags as u32;
        let mut funcs = Vec::new();
        collect_code(&r.pool, root.unwrap_or_default(), &mut funcs);
        for f in funcs {
            let p = glib::g_malloc0(std::mem::size_of::<PycFunction>()) as *mut PycFunction;
            *p = PycFunction { name: strdup(&f.name), qualname: opt_strdup(&f.qualname), firstlineno: f.firstlineno, argcount: f.argcount, flags: f.flags };
            glib::g_ptr_array_add(i.functions, p.cast());
        }
        for (tuple, out) in [(c.names, i.names), (c.varnames, i.varnames)] {
            let mut strings = Vec::new();
            collect_strings(&r.pool, tuple, &mut strings);
            for s in strings {
                glib::g_ptr_array_add(out, strdup(&s).cast());
            }
        }
    }
    info
}

/// # Safety
/// `info` is NULL or from pyc_info_parse().
#[no_mangle]
pub unsafe extern "C" fn pyc_info_free(info: *mut PycInfo) {
    let Some(i) = info.as_mut() else { return };
    glib::g_free(i.hash_hex.cast());
    glib::g_free(i.filename.cast());
    glib::g_free(i.main_name.cast());
    if !i.functions.is_null() {
        for &f in glib::ptr_array_items::<PycFunction>(i.functions) {
            glib::g_free((*f).name.cast());
            glib::g_free((*f).qualname.cast());
            glib::g_free(f.cast());
        }
        glib::g_ptr_array_unref(i.functions);
    }
    for a in [i.names, i.varnames] {
        if !a.is_null() {
            glib::g_ptr_array_unref(a);
        }
    }
    glib::g_free(info.cast());
}

unsafe fn field(doc: *mut PreviewDoc, label: &CStr, value: &[u8]) {
    let v = cstring(value);
    pd::preview_doc_field(doc, label.as_ptr(), v.as_ptr());
}

fn line_of(doc: *mut PreviewDoc, text: &[u8]) {
    let t = cstring(text);
    // SAFETY: a document and a C string
    unsafe {
        pd::preview_doc_append(doc, pd::STYLE_PLAIN, t.as_ptr());
        pd::append(doc, b"\n");
    }
}

/// # Safety
/// `doc` is a PreviewDoc; `data` holds len bytes; `error` is NULL or a
/// GError location.
#[no_mangle]
pub unsafe extern "C" fn pyc_info_append(doc: *mut PreviewDoc, data: *const u8, len: usize, error: *mut *mut c_void) -> Gboolean {
    let info = pyc_info_parse(data, len, error);
    let Some(i) = info.as_ref() else { return 0 };
    pd::set_layout(doc, true, false);

    let ver = glib::take(g_strdup_printf(tr("%1$s (magic %2$u)").as_ptr(), i.python_version, i.magic as u32)).unwrap_or_default();
    field(doc, &tr("Version"), &ver);
    if let Some(f) = glib::cstr(i.filename) {
        field(doc, &tr("Source file"), f);
    }
    if i.hash_based != 0 {
        let state: &[u8] = if i.check_hash != 0 { b"checked" } else { b"unchecked" };
        let h = [glib::cstr(i.hash_hex).unwrap_or_default(), b" (", state, b")"].concat();
        field(doc, &tr("Hash (PEP 552)"), &h);
    } else {
        if i.source_size > 0 {
            field(doc, &tr("Source size"), &glib::take(g_format_size(i.source_size as u64)).unwrap_or_default());
        }
        if i.source_mtime > 0 {
            let dt = glib::g_date_time_new_from_unix_local(i.source_mtime);
            if !dt.is_null() {
                let d = glib::take(g_date_time_format(dt, c"%Y-%m-%d %H:%M:%S".as_ptr())).unwrap_or_default();
                field(doc, &tr("Source modified"), &d);
                glib::g_date_time_unref(dt);
            }
        }
    }
    if !i.main_name.is_null() {
        let main = glib::take(g_strdup_printf(tr("%1$s (starts line %2$u)").as_ptr(), i.main_name, i.main_firstlineno)).unwrap_or_default();
        field(doc, &tr("Entry point"), &main);
    }

    let functions = glib::ptr_array_items::<PycFunction>(i.functions);
    if !functions.is_empty() {
        pd::append(doc, b"\n");
        pd::preview_doc_section(doc, tr("Functions and Classes").as_ptr());
        let table = pd::preview_table_new(3);
        let header = [tr("Name"), tr("Line"), tr("Args")];
        let header_ptrs: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
        pd::preview_table_set_header(table, header_ptrs.as_ptr());
        pd::preview_table_set_right_aligned(table, 1);
        pd::preview_table_set_right_aligned(table, 2);
        pd::preview_table_set_max_cell_width(table, 60);
        for &f in functions {
            let f = &*f;
            let line = cstring(f.firstlineno.to_string().as_bytes());
            let args = cstring(f.argcount.to_string().as_bytes());
            let name = if f.qualname.is_null() { f.name } else { f.qualname };
            let row = [name as *const c_char, line.as_ptr(), args.as_ptr()];
            pd::preview_table_add_row(table, row.as_ptr(), 3);
        }
        pd::preview_doc_add_table(doc, table);
        pd::preview_table_free(table);
    }

    let names = glib::ptr_array_items::<c_char>(i.names);
    if !names.is_empty() {
        pd::append(doc, b"\n");
        pd::preview_doc_section(doc, tr("Referenced Symbols").as_ptr());
        let mut line = b"  ".to_vec();
        for &sym in names {
            let sym = glib::cstr(sym).unwrap_or_default();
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
    pyc_info_free(info);
    1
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

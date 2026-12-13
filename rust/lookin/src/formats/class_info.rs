//! Java bytecode (.class): the class, its fields and methods
//! (src/formats/class_info.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc, STYLE_PLAIN};
use crate::gettext::tr;
use crate::glib::{self, cstring, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int, c_uint, c_void, CString};
use std::ptr::null_mut;

const JAVA_CLASS_MAGIC: u32 = 0xCAFEBABE;
const MAX_FIELDS_SHOWN: u32 = 200;
const MAX_METHODS_SHOWN: u32 = 300;
// GIOErrorEnum
const IO_ERROR_INVALID_DATA: c_int = 35;

/// ClassInfo
#[repr(C)]
pub struct ClassInfo {
    major: u16,
    minor: u16,
    access_flags: u16,
    this_class: *mut c_char,
    super_class: *mut c_char,
    interfaces: *mut GPtrArray,
    source_file: *mut c_char,
    fields: *mut GPtrArray,
    methods: *mut GPtrArray,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_ptr_array_free(array: *mut GPtrArray, free_segment: Gboolean) -> *mut *mut c_void;
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn has(&self, n: usize) -> bool {
        self.pos + n <= self.data.len()
    }

    fn u8(&mut self) -> Option<u8> {
        let v = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }

    fn u16(&mut self) -> Option<u16> {
        self.has(2).then(|| {
            self.pos += 2;
            u16::from_be_bytes([self.data[self.pos - 2], self.data[self.pos - 1]])
        })
    }

    fn u32(&mut self) -> Option<u32> {
        self.has(4).then(|| {
            self.pos += 4;
            u32::from_be_bytes(self.data[self.pos - 4..self.pos].try_into().unwrap_or_default())
        })
    }

    fn skip(&mut self, n: usize) -> bool {
        if !self.has(n) {
            return false;
        }
        self.pos += n;
        true
    }

    fn more(&self) -> bool {
        self.pos < self.data.len()
    }

    /// Skip the attributes of a field or method (stop at the first that
    /// does not fit)
    fn skip_attributes(&mut self, n: u16) {
        for _ in 0..n {
            let ok = self.u16().is_some() && self.u32().is_some_and(|len| self.skip(len as usize));
            if !ok {
                break;
            }
        }
    }
}

#[derive(Clone, Default)]
struct CpEntry {
    tag: u8,
    str: Option<Vec<u8>>,
    idx1: u16,
    idx2: u16,
}

fn cp_utf8(cp: &[CpEntry], idx: u16) -> Option<&[u8]> {
    let e = cp.get(idx as usize).filter(|e| idx != 0 && e.tag == 1)?;
    e.str.as_deref()
}

fn cp_class_name(cp: &[CpEntry], idx: u16) -> Option<&[u8]> {
    let e = cp.get(idx as usize).filter(|e| idx != 0 && e.tag == 7)?;
    cp_utf8(cp, e.idx1)
}

fn class_name(raw: &[u8]) -> Vec<u8> {
    raw.iter().map(|&c| if c == b'/' { b'.' } else { c }).collect()
}

fn java_version_name(major: u16) -> Option<&'static str> {
    Some(match major {
        45 => "Java 1.1",
        46 => "Java 1.2",
        47 => "Java 1.3",
        48 => "Java 1.4",
        49 => "Java 5",
        50 => "Java 6",
        51 => "Java 7",
        52 => "Java 8",
        53 => "Java 9",
        54 => "Java 10",
        55 => "Java 11 (LTS)",
        56 => "Java 12",
        57 => "Java 13",
        58 => "Java 14",
        59 => "Java 15",
        60 => "Java 16",
        61 => "Java 17 (LTS)",
        62 => "Java 18",
        63 => "Java 19",
        64 => "Java 20",
        65 => "Java 21 (LTS)",
        66 => "Java 22",
        67 => "Java 23",
        68 => "Java 24",
        69 => "Java 25 (LTS)",
        _ => return None,
    })
}

/// The type at d[*p..] of a descriptor, *p moved past it
fn descriptor_type(d: &[u8], p: &mut usize) -> Vec<u8> {
    let at = |i: usize| d.get(i).copied().unwrap_or(0);
    let mut dims = 0;
    while at(*p) == b'[' {
        dims += 1;
        *p += 1;
    }
    let ch = at(*p);
    if ch != 0 {
        *p += 1;
    }
    let mut s: Vec<u8> = match ch {
        b'B' => b"byte".to_vec(),
        b'C' => b"char".to_vec(),
        b'D' => b"double".to_vec(),
        b'F' => b"float".to_vec(),
        b'I' => b"int".to_vec(),
        b'J' => b"long".to_vec(),
        b'S' => b"short".to_vec(),
        b'Z' => b"boolean".to_vec(),
        b'V' => b"void".to_vec(),
        b'L' => match d[*p..].iter().position(|&c| c == b';') {
            Some(semi) => {
                let name = class_name(&d[*p..*p + semi]);
                *p += semi + 1;
                name.strip_prefix(b"java.lang.").map_or(name.clone(), <[u8]>::to_vec)
            }
            None => {
                *p = d.len();
                b"Object".to_vec()
            }
        },
        _ => b"?".to_vec(),
    };
    for _ in 0..dims {
        s.extend_from_slice(b"[]");
    }
    s
}

fn method_signature(name: &[u8], desc: &[u8]) -> Vec<u8> {
    if desc.first() != Some(&b'(') {
        return name.to_vec();
    }
    let mut p = 1;
    let mut args = b"(".to_vec();
    let mut first = true;
    while p < desc.len() && desc[p] != b')' {
        if !first {
            args.extend_from_slice(b", ");
        }
        args.extend(descriptor_type(desc, &mut p));
        first = false;
    }
    args.push(b')');
    if desc.get(p) == Some(&b')') {
        p += 1;
    }
    let ret = descriptor_type(desc, &mut p);
    match name {
        b"<init>" => [&b"new "[..], &args].concat(),
        b"<clinit>" => tr("static block").into_bytes(),
        _ => [&ret[..], b" ", name, &args].concat(),
    }
}

fn member_flags(flags: u16) -> Vec<u8> {
    let names: [(u16, &str); 8] = [(0x0001, "public "), (0x0002, "private "), (0x0004, "protected "), (0x0008, "static "), (0x0010, "final "), (0x0400, "abstract "), (0x0040, "volatile "), (0x0080, "transient ")];
    names.iter().filter(|(bit, _)| flags & bit != 0).flat_map(|(_, n)| n.bytes()).collect()
}

/// # Safety
/// `info` is NULL or a ClassInfo of class_info_parse().
#[no_mangle]
pub unsafe extern "C" fn class_info_free(info: *mut ClassInfo) {
    let Some(i) = info.as_ref() else { return };
    for p in [i.this_class, i.super_class, i.source_file] {
        glib::g_free(p.cast());
    }
    for a in [i.interfaces, i.fields, i.methods] {
        if !a.is_null() {
            g_ptr_array_free(a, 1);
        }
    }
    glib::g_free(info.cast());
}

unsafe fn fail(error: *mut *mut c_void, message: &[u8]) -> *mut ClassInfo {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, cstring(message).as_ptr());
    null_mut()
}

/// The constant pool, None when it is corrupted
fn read_pool(r: &mut Reader, count: u16) -> Option<Vec<CpEntry>> {
    let mut cp = vec![CpEntry::default(); count as usize];
    // u16 as in C: a long entry in the last slot can wrap the index
    let mut i: u16 = 1;
    while i < count {
        let tag = r.u8()?;
        cp[i as usize].tag = tag;
        let ok = match tag {
            1 => {
                let ulen = r.u16()? as usize;
                if !r.has(ulen) {
                    return None;
                }
                // g_strndup(): up to a NUL
                cp[i as usize].str = Some(glib::until_nul(&r.data[r.pos..r.pos + ulen]).to_vec());
                r.pos += ulen;
                true
            }
            3 | 4 => r.skip(4),
            5 | 6 => {
                // 8-byte entries take two slots
                i = i.wrapping_add(1);
                r.skip(8)
            }
            7 | 8 | 16 | 19 | 20 => r.u16().map(|v| cp[i as usize].idx1 = v).is_some(),
            9..=12 | 17 | 18 => match (r.u16(), r.u16()) {
                (Some(a), Some(b)) => {
                    cp[i as usize].idx1 = a;
                    cp[i as usize].idx2 = b;
                    true
                }
                (Some(a), None) => {
                    cp[i as usize].idx1 = a;
                    false
                }
                _ => false,
            },
            15 => r.skip(3),
            _ => false,
        };
        if !ok {
            return None;
        }
        i = i.wrapping_add(1);
    }
    Some(cp)
}

/// A GPtrArray of g_malloc'd strings
unsafe fn string_array(items: &[Vec<u8>]) -> *mut GPtrArray {
    let a = glib::g_ptr_array_new_with_free_func(Some(glib::g_free));
    for s in items {
        glib::g_ptr_array_add(a, strdup(s).cast());
    }
    a
}

/// # Safety
/// `data` is NULL or len bytes; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn class_info_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut ClassInfo {
    if data.is_null() || len < 10 {
        return fail(error, tr("file too small for Java class").as_bytes());
    }
    let mut r = Reader { data: std::slice::from_raw_parts(data, len), pos: 0 };
    let magic = r.u32().unwrap_or(0);
    if magic != JAVA_CLASS_MAGIC {
        let msg = glib::take(glib::g_strdup_printf(tr("not a Java class (bad magic 0x%08X)").as_ptr(), magic as c_uint)).unwrap_or_default();
        return fail(error, &msg);
    }
    let (Some(minor), Some(major)) = (r.u16(), r.u16()) else { return fail(error, tr("truncated class header").as_bytes()) };
    let cp_count = r.u16().unwrap_or(0);
    if cp_count == 0 {
        return fail(error, tr("invalid constant pool count").as_bytes());
    }
    let Some(cp) = read_pool(&mut r, cp_count) else { return fail(error, tr("corrupted constant pool").as_bytes()) };
    let (Some(access_flags), Some(this_idx), Some(super_idx), Some(interfaces_count)) = (r.u16(), r.u16(), r.u16(), r.u16()) else {
        return fail(error, tr("truncated class declaration").as_bytes());
    };
    let info = &mut *(glib::g_malloc0(std::mem::size_of::<ClassInfo>()) as *mut ClassInfo);
    info.major = major;
    info.minor = minor;
    info.access_flags = access_flags;
    info.this_class = cp_class_name(&cp, this_idx).map_or(null_mut(), |n| strdup(&class_name(n)));
    if let Some(s) = cp_class_name(&cp, super_idx).filter(|s| *s != b"java/lang/Object") {
        info.super_class = strdup(&class_name(s));
    }
    let mut interfaces = Vec::new();
    for _ in 0..interfaces_count {
        if let Some(idx) = r.u16() {
            if let Some(n) = cp_class_name(&cp, idx) {
                interfaces.push(class_name(n));
            }
        }
    }
    info.interfaces = string_array(&interfaces);
    // Fields
    let mut fields = Vec::new();
    if let Some(count) = r.u16() {
        let mut i = 0;
        while i < count && r.more() {
            let (Some(flags), Some(name), Some(desc), Some(attrs)) = (r.u16(), r.u16(), r.u16(), r.u16()) else { break };
            if let (Some(name), Some(desc)) = (cp_utf8(&cp, name), cp_utf8(&cp, desc)) {
                if (fields.len() as u32) < MAX_FIELDS_SHOWN {
                    let ty = descriptor_type(desc, &mut 0);
                    fields.push([&member_flags(flags)[..], &ty, b" ", name].concat());
                }
            }
            r.skip_attributes(attrs);
            i += 1;
        }
    }
    info.fields = string_array(&fields);
    // Methods
    let mut methods = Vec::new();
    if let Some(count) = r.u16() {
        let mut i = 0;
        while i < count && r.more() {
            let (Some(flags), Some(name), Some(desc), Some(attrs)) = (r.u16(), r.u16(), r.u16(), r.u16()) else { break };
            if let (Some(name), Some(desc)) = (cp_utf8(&cp, name), cp_utf8(&cp, desc)) {
                if (methods.len() as u32) < MAX_METHODS_SHOWN {
                    methods.push([member_flags(flags), method_signature(name, desc)].concat());
                }
            }
            r.skip_attributes(attrs);
            i += 1;
        }
    }
    info.methods = string_array(&methods);
    // Attributes (look for SourceFile)
    if let Some(count) = r.u16() {
        let mut a = 0;
        while a < count && r.more() {
            let (Some(name), Some(alen)) = (r.u16(), r.u32()) else { break };
            if cp_utf8(&cp, name) == Some(b"SourceFile") && alen == 2 {
                if let Some(sidx) = r.u16() {
                    glib::g_free(info.source_file.cast());
                    info.source_file = cp_utf8(&cp, sidx).map_or(null_mut(), strdup);
                }
            } else if !r.skip(alen as usize) {
                break;
            }
            a += 1;
        }
    }
    info
}

/// # Safety
/// `doc` is a PreviewDoc; `data` NULL or len bytes; `error` NULL or a
/// GError location.
#[no_mangle]
pub unsafe extern "C" fn class_info_append(doc: *mut PreviewDoc, data: *const u8, len: usize, error: *mut *mut c_void) -> Gboolean {
    let info = class_info_parse(data, len, error);
    let Some(i) = info.as_ref() else { return 0 };
    pd::set_layout(doc, true, false);
    let (major, minor) = (i.major as c_uint, i.minor as c_uint);
    let target = match java_version_name(i.major) {
        Some(v) => glib::g_strdup_printf(tr("%1$s (class %2$u.%3$u)").as_ptr(), cstring(v.as_bytes()).as_ptr(), major, minor),
        None => glib::g_strdup_printf(tr("class %1$u.%2$u").as_ptr(), major, minor),
    };
    let target = glib::take(target).unwrap_or_default();
    let this = if i.this_class.is_null() { c"(unnamed)".as_ptr() } else { i.this_class };
    pd::preview_doc_field(doc, tr("Class").as_ptr(), this);
    pd::preview_doc_field(doc, tr("Target").as_ptr(), cstring(&target).as_ptr());
    if !i.super_class.is_null() {
        pd::preview_doc_field(doc, tr("Extends").as_ptr(), i.super_class);
    }
    let ifaces = glib::ptr_array_items::<c_char>(i.interfaces);
    if !ifaces.is_empty() {
        let joined: Vec<&[u8]> = ifaces.iter().map(|&p| glib::cstr(p).unwrap_or_default()).collect();
        pd::preview_doc_field(doc, tr("Implements").as_ptr(), cstring(&joined.join(&b", "[..])).as_ptr());
    }
    if !i.source_file.is_null() {
        pd::preview_doc_field(doc, tr("Source file").as_ptr(), i.source_file);
    }
    for (items, title) in [(i.fields, tr("Fields (%u)")), (i.methods, tr("Methods (%u)"))] {
        let list = glib::ptr_array_items::<c_char>(items);
        if list.is_empty() {
            continue;
        }
        let title: CString = cstring(&glib::printf_u(&title, &[list.len() as u32]));
        pd::preview_doc_section(doc, title.as_ptr());
        for &m in list {
            pd::preview_doc_append(doc, STYLE_PLAIN, c"  ".as_ptr());
            pd::preview_doc_append(doc, STYLE_PLAIN, m);
            pd::append(doc, b"\n");
        }
    }
    class_info_free(info);
    1
}

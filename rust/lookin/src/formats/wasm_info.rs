//! WebAssembly (.wasm) binary parser and preview (src/formats/wasm_info.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc, STYLE_PLAIN};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, strdup, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::null_mut;

const IO_ERROR_INVALID_DATA: c_int = 35;
const MAX_IMPORTS: usize = 100;
const MAX_EXPORTS: usize = 150;

/// WasmInfo
#[repr(C)]
pub struct WasmInfo {
    pub version: u32,
    pub n_types: c_uint,
    pub n_imported_funcs: c_uint,
    pub n_imported_mems: c_uint,
    pub n_imported_tables: c_uint,
    pub n_imported_globals: c_uint,
    pub n_defined_funcs: c_uint,
    pub n_tables: c_uint,
    pub n_mems: c_uint,
    pub mem_initial_pages: u64,
    pub mem_max_pages: u64,
    pub has_mem_max: Gboolean,
    pub n_globals: c_uint,
    pub n_exports: c_uint,
    pub n_data_segments: c_uint,
    pub total_data_bytes: u64,
    pub imports: *mut GPtrArray,
    pub exports: *mut GPtrArray,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_ptr_array_free(array: *mut GPtrArray, free_seg: Gboolean) -> *mut *mut c_void;
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn u8(&mut self) -> Option<u8> {
        let v = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }

    fn u32_le(&mut self) -> Option<u32> {
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn leb128(&mut self) -> Option<u64> {
        let mut result = 0u64;
        let mut shift = 0;
        while self.pos < self.data.len() {
            let byte = self.data[self.pos];
            self.pos += 1;
            result |= ((byte & 0x7F) as u64) << shift;
            if byte & 0x80 == 0 {
                return Some(result);
            }
            shift += 7;
            if shift >= 64 {
                return None;
            }
        }
        None
    }

    fn leb128_u32(&mut self) -> Option<u32> {
        self.leb128().filter(|&v| v <= u32::MAX as u64).map(|v| v as u32)
    }

    /// A length-prefixed name, cut at a NUL as g_strndup() does
    fn string(&mut self) -> Option<Vec<u8>> {
        let n = self.leb128_u32()? as usize;
        let s = self.data.get(self.pos..self.pos + n)?;
        self.pos += n;
        Some(glib::until_nul(s).to_vec())
    }
}

/// The parsed module, its lists as Rust strings
#[derive(Default)]
struct Parsed {
    version: u32,
    n_types: u32,
    n_imported_funcs: u32,
    n_imported_mems: u32,
    n_imported_tables: u32,
    n_imported_globals: u32,
    n_defined_funcs: u32,
    n_tables: u32,
    n_mems: u32,
    mem_initial_pages: u64,
    mem_max_pages: u64,
    has_mem_max: bool,
    n_globals: u32,
    n_exports: u32,
    n_data_segments: u32,
    imports: Vec<Vec<u8>>,
    exports: Vec<Vec<u8>>,
}

fn parse_imports(r: &mut Reader, end: usize, info: &mut Parsed) {
    let Some(count) = r.leb128_u32() else { return };
    let mut i = 0;
    while i < count && r.pos < end {
        i += 1;
        let (Some(module), Some(name)) = (r.string(), r.string()) else { break };
        let Some(kind) = r.u8() else { break };
        let kind_name: &[u8] = match kind {
            0 => {
                r.leb128_u32();
                info.n_imported_funcs += 1;
                b"func"
            }
            1 => {
                r.u8();
                let flags = r.u8().unwrap_or(0);
                r.leb128_u32();
                if flags & 1 != 0 {
                    r.leb128_u32();
                }
                info.n_imported_tables += 1;
                b"table"
            }
            2 => {
                let flags = r.u8().unwrap_or(0);
                r.leb128_u32();
                if flags & 1 != 0 {
                    r.leb128_u32();
                }
                info.n_imported_mems += 1;
                b"memory"
            }
            3 => {
                r.u8();
                r.u8();
                info.n_imported_globals += 1;
                b"global"
            }
            _ => b"unknown",
        };
        if info.imports.len() < MAX_IMPORTS {
            info.imports.push([&module[..], b".", &name, b" (", kind_name, b")"].concat());
        }
    }
}

fn parse_exports(r: &mut Reader, end: usize, info: &mut Parsed) {
    let Some(count) = r.leb128_u32() else { return };
    info.n_exports = count;
    let mut i = 0;
    while i < count && r.pos < end {
        i += 1;
        let Some(name) = r.string() else { break };
        let Some(kind) = r.u8() else { break };
        let Some(idx) = r.leb128_u32() else { break };
        if info.exports.len() < MAX_EXPORTS {
            let entry = if kind == 0 {
                let (n, f) = (cstring(&name), tr("%1$s (func #%2$u)"));
                // SAFETY: a format of one string then one number
                unsafe { glib::take(glib::g_strdup_printf(f.as_ptr(), n.as_ptr(), idx as c_uint)) }.unwrap_or_default()
            } else {
                let desc: &[u8] = match kind {
                    1 => b"table",
                    2 => b"memory",
                    3 => b"global",
                    _ => b"unknown",
                };
                [&name[..], b" (", desc, b")"].concat()
            };
            info.exports.push(entry);
        }
    }
}

fn parse_memory(r: &mut Reader, info: &mut Parsed) {
    let Some(count) = r.leb128_u32() else { return };
    info.n_mems = count;
    for i in 0..count {
        let Some(flags) = r.u8() else { break };
        let Some(min) = r.leb128_u32() else { break };
        if i == 0 {
            info.mem_initial_pages = min as u64;
        }
        if flags & 1 != 0 {
            if let Some(max) = r.leb128_u32() {
                if i == 0 {
                    info.mem_max_pages = max as u64;
                    info.has_mem_max = true;
                }
            }
        }
    }
}

fn parse(data: &[u8]) -> Result<Parsed, CString> {
    if data.len() < 8 {
        return Err(tr("file too small for WebAssembly binary"));
    }
    if &data[..4] != b"\0asm" {
        return Err(tr("not a WebAssembly binary (bad magic)"));
    }
    let mut r = Reader { data, pos: 4 };
    let version = r.u32_le().ok_or_else(|| tr("truncated version header"))?;
    let mut info = Parsed { version, ..Default::default() };
    while r.pos < data.len() {
        let Some(id) = r.u8() else { break };
        let Some(len) = r.leb128_u32() else { break };
        let end = (r.pos + len as usize).min(data.len());
        match id {
            1 => info.n_types = r.leb128_u32().unwrap_or(info.n_types),
            2 => parse_imports(&mut r, end, &mut info),
            3 => info.n_defined_funcs = r.leb128_u32().unwrap_or(info.n_defined_funcs),
            4 => info.n_tables = r.leb128_u32().unwrap_or(info.n_tables),
            5 => parse_memory(&mut r, &mut info),
            6 => info.n_globals = r.leb128_u32().unwrap_or(info.n_globals),
            7 => parse_exports(&mut r, end, &mut info),
            11 => info.n_data_segments = r.leb128_u32().unwrap_or(info.n_data_segments),
            _ => {}
        }
        r.pos = end;
    }
    Ok(info)
}

/// # Safety
/// `data` holds len bytes (or is NULL); `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn wasm_info_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut WasmInfo {
    let bytes = if data.is_null() { &[][..] } else { std::slice::from_raw_parts(data, len) };
    let p = match parse(bytes) {
        Ok(p) => p,
        Err(message) => {
            g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
            return null_mut();
        }
    };
    let list = |items: &[Vec<u8>]| glib::ptr_array_from(&items.iter().map(|s| strdup(s)).collect::<Vec<_>>(), glib::g_free);
    let info = glib::g_malloc0(std::mem::size_of::<WasmInfo>()) as *mut WasmInfo;
    info.write(WasmInfo {
        version: p.version,
        n_types: p.n_types,
        n_imported_funcs: p.n_imported_funcs,
        n_imported_mems: p.n_imported_mems,
        n_imported_tables: p.n_imported_tables,
        n_imported_globals: p.n_imported_globals,
        n_defined_funcs: p.n_defined_funcs,
        n_tables: p.n_tables,
        n_mems: p.n_mems,
        mem_initial_pages: p.mem_initial_pages,
        mem_max_pages: p.mem_max_pages,
        has_mem_max: p.has_mem_max as Gboolean,
        n_globals: p.n_globals,
        n_exports: p.n_exports,
        n_data_segments: p.n_data_segments,
        total_data_bytes: 0,
        imports: list(&p.imports),
        exports: list(&p.exports),
    });
    info
}

/// # Safety
/// `info` is NULL or from wasm_info_parse().
#[no_mangle]
pub unsafe extern "C" fn wasm_info_free(info: *mut WasmInfo) {
    let Some(i) = info.as_ref() else { return };
    if !i.imports.is_null() {
        g_ptr_array_free(i.imports, 1);
    }
    if !i.exports.is_null() {
        g_ptr_array_free(i.exports, 1);
    }
    glib::g_free(info.cast());
}

unsafe fn field(doc: *mut PreviewDoc, label: &CStr, value: &[u8]) {
    pd::preview_doc_field(doc, label.as_ptr(), cstring(value).as_ptr());
}

/// g_strdup_printf() of a translated format and string arguments
unsafe fn printf_s(format: &CStr, args: &[&[u8]]) -> Vec<u8> {
    let c: Vec<_> = args.iter().map(|a| cstring(a)).collect();
    let p = match c.as_slice() {
        [a, b] => glib::g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr()),
        [a, b, d] => glib::g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr(), d.as_ptr()),
        _ => glib::g_strdup_printf(format.as_ptr()),
    };
    glib::take(p).unwrap_or_default()
}

unsafe fn list(doc: *mut PreviewDoc, title: &CStr, items: &[*mut c_char]) {
    if items.is_empty() {
        return;
    }
    let t = cstring(&glib::printf_u(title, &[items.len() as c_uint]));
    pd::preview_doc_section(doc, t.as_ptr());
    for &item in items {
        pd::preview_doc_append(doc, STYLE_PLAIN, c"  • ".as_ptr());
        pd::preview_doc_append(doc, STYLE_PLAIN, item);
        pd::append(doc, b"\n");
    }
}

/// # Safety
/// `doc` is a PreviewDoc; `data` holds len bytes; `error` NULL or a GError
/// location.
#[no_mangle]
pub unsafe extern "C" fn wasm_info_append(doc: *mut PreviewDoc, data: *const u8, len: usize, error: *mut *mut c_void) -> Gboolean {
    let info = wasm_info_parse(data, len, error);
    let Some(i) = info.as_ref() else { return 0 };
    pd::set_layout(doc, true, false);
    field(doc, &tr("Format"), &glib::printf_u(&tr("Version %u"), &[i.version]));
    let total_funcs = i.n_imported_funcs.wrapping_add(i.n_defined_funcs);
    field(doc, &tr("Functions"), &glib::printf_u(&tr("%1$u (%2$u defined, %3$u imported)"), &[total_funcs, i.n_defined_funcs, i.n_imported_funcs]));
    if i.n_types > 0 {
        field(doc, &tr("Types"), i.n_types.to_string().as_bytes());
    }
    if i.n_mems.wrapping_add(i.n_imported_mems) > 0 {
        let pages = i.mem_initial_pages.to_string();
        let kbs = i.mem_initial_pages.wrapping_mul(64).to_string();
        let max = i.mem_max_pages.to_string();
        let text = if i.has_mem_max != 0 {
            printf_s(&tr("%1$s pages (%2$s KB), max %3$s pages"), &[pages.as_bytes(), kbs.as_bytes(), max.as_bytes()])
        } else {
            printf_s(&tr("%1$s pages (%2$s KB), unbounded"), &[pages.as_bytes(), kbs.as_bytes()])
        };
        field(doc, &tr("Memory"), &text);
    }
    let tables = i.n_tables.wrapping_add(i.n_imported_tables);
    if tables > 0 {
        field(doc, &tr("Tables"), tables.to_string().as_bytes());
    }
    let globals = i.n_globals.wrapping_add(i.n_imported_globals);
    if globals > 0 {
        field(doc, &tr("Globals"), globals.to_string().as_bytes());
    }
    if i.n_data_segments > 0 {
        let n = i.n_data_segments;
        field(doc, &tr("Data"), &glib::printf_u(&ntr("%u segment", "%u segments", n as u64), &[n]));
    }
    list(doc, &tr("Imports (%u)"), glib::ptr_array_items(i.imports));
    list(doc, &tr("Exports (%u)"), glib::ptr_array_items(i.exports));
    wasm_info_free(info);
    1
}

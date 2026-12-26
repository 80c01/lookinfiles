//! WebAssembly (.wasm) binary parser and preview (formats/wasm_info.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::DocWriter;
use crate::preview::preview_doc::PreviewStyle;

const MAX_IMPORTS: usize = 100;
const MAX_EXPORTS: usize = 150;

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
/// What a WebAssembly module declares
#[derive(Debug, Default)]
pub struct WasmInfo {
    pub version: u32,
    pub n_types: u32,
    pub n_imported_funcs: u32,
    pub n_imported_mems: u32,
    pub n_imported_tables: u32,
    pub n_imported_globals: u32,
    pub n_defined_funcs: u32,
    pub n_tables: u32,
    pub n_mems: u32,
    pub mem_initial_pages: u64,
    pub mem_max_pages: u64,
    pub has_mem_max: bool,
    pub n_globals: u32,
    pub n_exports: u32,
    pub n_data_segments: u32,
    pub imports: Vec<Vec<u8>>,
    pub exports: Vec<Vec<u8>>,
}

impl Reader<'_> {
    fn parse_imports(&mut self, end: usize, info: &mut WasmInfo) {
        let Some(count) = self.leb128_u32() else { return };
        let mut i = 0;
        while i < count && self.pos < end {
            i += 1;
            let (Some(module), Some(name)) = (self.string(), self.string()) else { break };
            let Some(kind) = self.u8() else { break };
            let kind_name: &[u8] = match kind {
                0 => {
                    self.leb128_u32();
                    info.n_imported_funcs += 1;
                    b"func"
                }
                1 => {
                    self.u8();
                    let flags = self.u8().unwrap_or(0);
                    self.leb128_u32();
                    if flags & 1 != 0 {
                        self.leb128_u32();
                    }
                    info.n_imported_tables += 1;
                    b"table"
                }
                2 => {
                    let flags = self.u8().unwrap_or(0);
                    self.leb128_u32();
                    if flags & 1 != 0 {
                        self.leb128_u32();
                    }
                    info.n_imported_mems += 1;
                    b"memory"
                }
                3 => {
                    self.u8();
                    self.u8();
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

    fn parse_exports(&mut self, end: usize, info: &mut WasmInfo) {
        let Some(count) = self.leb128_u32() else { return };
        info.n_exports = count;
        let mut i = 0;
        while i < count && self.pos < end {
            i += 1;
            let Some(name) = self.string() else { break };
            let Some(kind) = self.u8() else { break };
            let Some(idx) = self.leb128_u32() else { break };
            if info.exports.len() < MAX_EXPORTS {
                let entry = if kind == 0 {
                    glib::printf_su(&tr("%1$s (func #%2$u)"), &name, &[idx])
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

    fn parse_memory(&mut self, info: &mut WasmInfo) {
        let Some(count) = self.leb128_u32() else { return };
        info.n_mems = count;
        for i in 0..count {
            let Some(flags) = self.u8() else { break };
            let Some(min) = self.leb128_u32() else { break };
            if i == 0 {
                info.mem_initial_pages = min as u64;
            }
            if flags & 1 != 0 {
                if let Some(max) = self.leb128_u32() {
                    if i == 0 {
                        info.mem_max_pages = max as u64;
                        info.has_mem_max = true;
                    }
                }
            }
        }
    }
}

/// The module's declarations, or why it cannot be read
pub fn wasm_info_parse(data: &[u8]) -> Result<WasmInfo, ParseError> {
    if data.len() < 8 {
        return Err(tr("file too small for WebAssembly binary").into());
    }
    if &data[..4] != b"\0asm" {
        return Err(tr("not a WebAssembly binary (bad magic)").into());
    }
    let mut r = Reader { data, pos: 4 };
    let version = r.u32_le().ok_or_else(|| ParseError::from(tr("truncated version header")))?;
    let mut info = WasmInfo { version, ..Default::default() };
    while r.pos < data.len() {
        let Some(id) = r.u8() else { break };
        let Some(len) = r.leb128_u32() else { break };
        let end = (r.pos + len as usize).min(data.len());
        match id {
            1 => info.n_types = r.leb128_u32().unwrap_or(info.n_types),
            2 => r.parse_imports(end, &mut info),
            3 => info.n_defined_funcs = r.leb128_u32().unwrap_or(info.n_defined_funcs),
            4 => info.n_tables = r.leb128_u32().unwrap_or(info.n_tables),
            5 => r.parse_memory(&mut info),
            6 => info.n_globals = r.leb128_u32().unwrap_or(info.n_globals),
            7 => r.parse_exports(end, &mut info),
            11 => info.n_data_segments = r.leb128_u32().unwrap_or(info.n_data_segments),
            _ => {}
        }
        r.pos = end;
    }
    Ok(info)
}

fn list(doc: &mut DocWriter, title: &str, items: &[Vec<u8>]) {
    if items.is_empty() {
        return;
    }
    doc.section(&glib::printf_u(title, &[items.len() as u32]));
    for item in items {
        doc.append_styled(PreviewStyle::Plain, "  • ".as_bytes());
        doc.append_styled(PreviewStyle::Plain, item);
        doc.append(b"\n");
    }
}

/// The preview of a module, or why it cannot be read
pub fn wasm_info_append(doc: &mut DocWriter, data: &[u8]) -> Result<(), ParseError> {
    let i = wasm_info_parse(data)?;
    doc.set_layout(true, false);
    doc.field(tr("Format").as_bytes(), &glib::printf_u(&tr("Version %u"), &[i.version]));
    let total_funcs = i.n_imported_funcs.wrapping_add(i.n_defined_funcs);
    doc.field(
        tr("Functions").as_bytes(),
        &glib::printf_u(
            &tr("%1$u (%2$u defined, %3$u imported)"),
            &[total_funcs, i.n_defined_funcs, i.n_imported_funcs],
        ),
    );
    if i.n_types > 0 {
        doc.field(tr("Types").as_bytes(), i.n_types.to_string().as_bytes());
    }
    if i.n_mems.wrapping_add(i.n_imported_mems) > 0 {
        let pages = i.mem_initial_pages.to_string();
        let kbs = i.mem_initial_pages.wrapping_mul(64).to_string();
        let max = i.mem_max_pages.to_string();
        let text = if i.has_mem_max {
            glib::printf_strs(
                &tr("%1$s pages (%2$s KB), max %3$s pages"),
                &[pages.as_bytes(), kbs.as_bytes(), max.as_bytes()],
            )
        } else {
            glib::printf_strs(&tr("%1$s pages (%2$s KB), unbounded"), &[pages.as_bytes(), kbs.as_bytes()])
        };
        doc.field(tr("Memory").as_bytes(), &text);
    }
    let tables = i.n_tables.wrapping_add(i.n_imported_tables);
    if tables > 0 {
        doc.field(tr("Tables").as_bytes(), tables.to_string().as_bytes());
    }
    let globals = i.n_globals.wrapping_add(i.n_imported_globals);
    if globals > 0 {
        doc.field(tr("Globals").as_bytes(), globals.to_string().as_bytes());
    }
    if i.n_data_segments > 0 {
        let n = i.n_data_segments;
        doc.field(tr("Data").as_bytes(), &glib::printf_u(&ntr("%u segment", "%u segments", n as u64), &[n]));
    }
    list(doc, &tr("Imports (%u)"), &i.imports);
    list(doc, &tr("Exports (%u)"), &i.exports);
    Ok(())
}

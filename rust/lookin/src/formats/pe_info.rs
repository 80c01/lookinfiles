//! Windows programs and libraries (PE: .exe, .dll, .sys...): architecture,
//! version details, imported libraries and exported functions
//! (formats/pe_info.rs). Only the headers and the tables shown are read.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::byte_source::{ByteSource, Fields};
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::{count_text, DocWriter, PreviewStyle};

/// Names of a list shown (the count is exact)
pub const MAX_NAMES: usize = 500;
/// Limits against damaged files
const MAX_SECTIONS: usize = 96;
const MAX_LIBRARIES: u32 = 1024;
const MAX_FUNCTIONS: usize = 16384;
const MAX_EXPORTS: u32 = 65536;
const MAX_NAME: usize = 512;
const MAX_VERSION_BYTES: usize = 64 * 1024;

const FILE_DLL: u16 = 0x2000;
const DIR_EXPORT: usize = 0;
const DIR_IMPORT: usize = 1;
const DIR_RESOURCE: usize = 2;
const DIR_CERTIFICATE: usize = 4;
const DIR_DEBUG: usize = 6;
const DIR_CLR: usize = 14;
const RESOURCE_VERSION: u32 = 16;
const DEBUG_REPRO: u32 = 16;

struct Section {
    address: u32,
    size: u32,
    offset: u32,
    file_size: u32,
}

/// A library and how many of its functions are imported
#[derive(Debug, PartialEq, Eq)]
pub struct Import {
    pub library: Vec<u8>,
    pub functions: usize,
}

/// What a PE file says of itself
#[derive(Default)]
pub struct PeInfo {
    pub machine: u16,
    pub is_64: bool,
    pub is_dll: bool,
    pub subsystem: u16,
    pub entry: u32,
    pub image_base: u64,
    pub n_sections: usize,
    /// Unix time; None when the build is reproducible (it is a hash then)
    pub built: Option<u32>,
    pub signed: bool,
    pub dotnet: bool,
    /// ProductName, FileVersion...
    pub version: Vec<(String, String)>,
    pub imports: Vec<Import>,
    pub n_exports: u32,
    pub exports: Vec<Vec<u8>>,
}

struct Reader<'a, 'b> {
    source: &'a mut ByteSource<'b>,
    sections: Vec<Section>,
    /// Address and size of each data directory
    directories: Vec<(u32, u32)>,
}

impl Reader<'_, '_> {
    /// The offset in the file of an address of the loaded image
    fn offset(&self, address: u32) -> Option<u64> {
        let s = self
            .sections
            .iter()
            .find(|s| address.checked_sub(s.address).is_some_and(|d| d < s.size.max(s.file_size) && d < s.file_size))?;
        Some(u64::from(s.offset) + u64::from(address - s.address))
    }

    fn at(&mut self, address: u32, len: usize) -> Option<Vec<u8>> {
        let offset = self.offset(address)?;
        self.source.read(offset, len)
    }

    fn name(&mut self, address: u32) -> Option<Vec<u8>> {
        let offset = self.offset(address)?;
        self.source.read_name(offset, MAX_NAME)
    }

    fn directory(&self, index: usize) -> Option<(u32, u32)> {
        self.directories.get(index).copied().filter(|d| d.0 != 0 && d.1 != 0)
    }

    /// The functions of an import table, up to its null entry
    fn count_functions(&mut self, address: u32, is_64: bool) -> usize {
        let width = if is_64 { 8 } else { 4 };
        let Some(offset) = self.offset(address) else { return 0 };
        let table = self.source.read_up_to(offset, MAX_FUNCTIONS * width);
        table.chunks_exact(width).take_while(|entry| entry.iter().any(|&b| b != 0)).count()
    }

    fn imports(&mut self, is_64: bool) -> Vec<Import> {
        let mut found = Vec::new();
        let Some((address, _)) = self.directory(DIR_IMPORT) else { return found };
        for i in 0..MAX_LIBRARIES {
            let Some(entry) = address.checked_add(i * 20).and_then(|a| self.at(a, 20)) else { break };
            let f = Fields::le(&entry);
            let (lookup, name, bound) = (f.u32(0).unwrap_or(0), f.u32(12).unwrap_or(0), f.u32(16).unwrap_or(0));
            if name == 0 {
                break;
            }
            let Some(library) = self.name(name) else { break };
            let functions = self.count_functions(if lookup != 0 { lookup } else { bound }, is_64);
            found.push(Import { library, functions });
        }
        found
    }

    fn exports(&mut self, info: &mut PeInfo) -> Option<()> {
        let (address, _) = self.directory(DIR_EXPORT)?;
        let table = self.at(address, 40)?;
        let f = Fields::le(&table);
        let count = f.u32(24)?.min(MAX_EXPORTS);
        let names = self.at(f.u32(32)?, count as usize * 4)?;
        info.n_exports = count;
        for entry in names.chunks_exact(4).take(MAX_NAMES) {
            let Some(name) = Fields::le(entry).u32(0).and_then(|a| self.name(a)) else { break };
            info.exports.push(name);
        }
        Some(())
    }

    /// The entry of a resource directory: the one of an id, else the first
    fn resource(&mut self, root: u32, at: u32, id: Option<u32>) -> Option<u32> {
        let base = root.checked_add(at & 0x7fff_ffff)?;
        let header = self.at(base, 16)?;
        let f = Fields::le(&header);
        let count = usize::from(f.u16(12)?) + usize::from(f.u16(14)?);
        let entries = self.at(base.checked_add(16)?, count.min(4096) * 8)?;
        let entry = entries.chunks_exact(8).find(|e| id.is_none_or(|id| Fields::le(e).u32(0) == Some(id)))?;
        Fields::le(entry).u32(4)
    }

    fn version(&mut self) -> Option<Vec<(String, String)>> {
        let (root, _) = self.directory(DIR_RESOURCE)?;
        let kind = self.resource(root, 0, Some(RESOURCE_VERSION))?;
        let name = self.resource(root, kind, None)?;
        let language = self.resource(root, name, None)?;
        let data = self.at(root.checked_add(language)?, 16)?;
        let f = Fields::le(&data);
        let block = self.at(f.u32(0)?, (f.u32(4)? as usize).min(MAX_VERSION_BYTES))?;
        let mut strings = Vec::new();
        version_strings(&block, 0, &mut strings);
        Some(strings)
    }

    /// The build is reproducible: its date is a hash
    fn is_reproducible(&mut self) -> bool {
        let Some((address, size)) = self.directory(DIR_DEBUG) else { return false };
        let table = self.at(address, (size as usize).min(28 * 64)).unwrap_or_default();
        table.chunks_exact(28).any(|e| Fields::le(e).u32(12) == Some(DEBUG_REPRO))
    }
}

/// UTF-16 text up to its NUL, and the bytes it takes with it
fn utf16_text(data: &[u8]) -> (String, usize) {
    let units: Vec<u16> =
        data.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&u| u != 0).collect();
    (String::from_utf16_lossy(&units), (units.len() + 1) * 2)
}

/// The strings of a version block: blocks of a length, a value length, a
/// type, a key and a value, then more blocks inside (VS_VERSIONINFO >
/// StringFileInfo > a language > the strings)
fn version_strings(block: &[u8], depth: u32, found: &mut Vec<(String, String)>) {
    let align = |n: usize| (n + 3) & !3;
    let f = Fields::le(block);
    let (Some(value_len), Some(is_text)) = (f.u16(2), f.u16(4)) else { return };
    let (key, key_bytes) = utf16_text(&block[6..]);
    let value = align(6 + key_bytes);
    if depth == 3 {
        let (text, _) = utf16_text(block.get(value..).unwrap_or_default());
        let text = text.trim();
        if !text.is_empty() && !found.iter().any(|(k, _)| *k == key) {
            found.push((key, text.to_owned()));
        }
        return;
    }
    if depth == 1 && key != "StringFileInfo" {
        return;
    }
    let value_bytes = usize::from(value_len) * if is_text == 1 { 2 } else { 1 };
    let mut at = align(value + value_bytes);
    while let Some(len) = Fields::le(block).u16(at).map(usize::from).filter(|&len| len >= 8) {
        let Some(child) = block.get(at..(at + len).min(block.len())) else { break };
        version_strings(child, depth + 1, found);
        at = align(at + len);
    }
}

/// The details of a PE file, or why there are none
pub fn pe_info_read(source: &mut ByteSource) -> Result<PeInfo, ParseError> {
    read_headers(source).ok_or_else(|| tr("Not a Windows program, or a damaged one").into())
}

fn read_headers(source: &mut ByteSource) -> Option<PeInfo> {
    let dos = source.read(0, 64)?;
    if !dos.starts_with(b"MZ") {
        return None;
    }
    let start = u64::from(Fields::le(&dos).u32(0x3c)?);
    let coff = source.read(start, 24)?;
    if !coff.starts_with(b"PE\0\0") {
        return None;
    }
    let f = Fields::le(&coff);
    let (n_sections, date, optional_size) = (usize::from(f.u16(6)?), f.u32(8)?, usize::from(f.u16(20)?));
    let optional = source.read(start + 24, optional_size)?;
    let o = Fields::le(&optional);
    let is_64 = match o.u16(0)? {
        0x10b => false,
        0x20b => true,
        _ => return None,
    };
    let mut info = PeInfo {
        machine: f.u16(4)?,
        is_64,
        is_dll: f.u16(22)? & FILE_DLL != 0,
        subsystem: o.u16(68)?,
        entry: o.u32(16)?,
        image_base: if is_64 { o.u64(24)? } else { u64::from(o.u32(28)?) },
        n_sections,
        ..Default::default()
    };
    let first = if is_64 { 112 } else { 96 };
    let n_directories = (o.u32(first - 4)? as usize).min(16);
    let directories =
        (0..n_directories).map_while(|i| Some((o.u32(first + i * 8)?, o.u32(first + i * 8 + 4)?))).collect();

    let table = source.read_up_to(start + 24 + optional_size as u64, n_sections.min(MAX_SECTIONS) * 40);
    let sections = table
        .chunks_exact(40)
        .filter_map(|s| {
            let s = Fields::le(s);
            Some(Section { size: s.u32(8)?, address: s.u32(12)?, file_size: s.u32(16)?, offset: s.u32(20)? })
        })
        .collect();

    let mut r = Reader { source, sections, directories };
    info.signed = r.directory(DIR_CERTIFICATE).is_some();
    info.dotnet = r.directory(DIR_CLR).is_some();
    info.built = Some(date).filter(|&d| d != 0 && d != u32::MAX && !r.is_reproducible());
    info.version = r.version().unwrap_or_default();
    info.imports = r.imports(is_64);
    r.exports(&mut info);
    Some(info)
}

fn machine_name(machine: u16) -> String {
    match machine {
        0x14c => "x86 (i386)".into(),
        0x1c0 | 0x1c2 | 0x1c4 => "ARM".into(),
        0x200 => "IA-64".into(),
        0x5032 => "RISC-V 32".into(),
        0x5064 => "RISC-V 64".into(),
        0x6264 => "LoongArch 64".into(),
        0x8664 => "x86-64".into(),
        0xa641 => "ARM64EC".into(),
        0xaa64 => "ARM64".into(),
        _ => format!("0x{machine:04x}"),
    }
}

fn subsystem_name(subsystem: u16) -> String {
    match subsystem {
        1 => tr("Driver or native program"),
        2 => tr("Window"),
        3 => tr("Console"),
        7 => "POSIX".into(),
        9 | 14 => "Windows CE".into(),
        10..=13 => "EFI".into(),
        16 => tr("Boot application"),
        _ => subsystem.to_string(),
    }
}

/// The translated name of a string of the version block, None for the ones
/// that say nothing more
fn version_label(key: &str) -> Option<String> {
    Some(match key {
        "ProductName" => tr("Product"),
        "FileDescription" => tr("Description"),
        "CompanyName" => tr("Company"),
        "FileVersion" => tr("File version"),
        "ProductVersion" => tr("Version"),
        "LegalCopyright" => tr("Copyright"),
        "OriginalFilename" => tr("Original name"),
        "Comments" => tr("Comments"),
        _ => return None,
    })
}

/// A list of names under a title with their exact count
pub(crate) fn append_names(doc: &mut DocWriter, title: &str, names: &[Vec<u8>], count: u64) {
    if names.is_empty() {
        return;
    }
    doc.section(&[title.as_bytes(), b" (", &count_text(count), b")"].concat());
    for name in names {
        doc.item(glib::lossy(name).as_bytes());
    }
    if count > names.len() as u64 {
        doc.note(&glib::printf_s(&tr("Only the first %s are shown."), &count_text(names.len() as u64)));
    }
}

impl PeInfo {
    pub fn type_name(&self) -> String {
        if self.is_dll {
            tr("Windows library")
        } else {
            tr("Windows program")
        }
    }

    /// Write the details, without the title
    pub fn append(&self, doc: &mut DocWriter) {
        doc.set_layout(true, false);
        let bits = if self.is_64 { tr("64-bit") } else { tr("32-bit") };
        doc.field(tr("Architecture").as_bytes(), format!("{} ({bits})", machine_name(self.machine)).as_bytes());
        doc.field(tr("Interface").as_bytes(), subsystem_name(self.subsystem).as_bytes());
        if self.dotnet {
            doc.field(tr("Runtime").as_bytes(), b".NET");
        }
        if let Some(date) = self.built.and_then(|d| glib::format_local_time(i64::from(d), "%Y-%m-%d %H:%M")) {
            doc.field(tr("Built").as_bytes(), &date);
        }
        let signature = if self.signed { tr("present (not verified)") } else { tr("none") };
        doc.field(tr("Signature").as_bytes(), signature.as_bytes());
        if self.entry != 0 {
            let entry = self.image_base.wrapping_add(u64::from(self.entry));
            doc.field(tr("Entry point").as_bytes(), format!("0x{entry:x}").as_bytes());
        }
        doc.field(tr("Sections").as_bytes(), self.n_sections.to_string().as_bytes());
        let details: Vec<_> = self.version.iter().filter_map(|(k, v)| Some((version_label(k)?, v))).collect();
        if !details.is_empty() {
            doc.section(tr("Version details").as_bytes());
            for (label, value) in details {
                doc.field(label.as_bytes(), value.replace(['\r', '\n'], " ").as_bytes());
            }
        }
        if !self.imports.is_empty() {
            let count = count_text(self.imports.len() as u64);
            doc.section(&[tr("Imported libraries").as_bytes(), b" (", &count, b")"].concat());
            for import in &self.imports {
                doc.append(b"  ");
                doc.append(glib::lossy(&import.library).as_bytes());
                if import.functions > 0 {
                    // TRANSLATORS: the number of functions used of a library
                    let used = glib::printf_s(&tr("%s functions"), &count_text(import.functions as u64));
                    doc.append_styled(PreviewStyle::Dim, &[" · ".as_bytes(), &used].concat());
                }
                doc.append(b"\n");
            }
        }
        append_names(doc, &tr("Exported functions"), &self.exports, u64::from(self.n_exports));
    }
}

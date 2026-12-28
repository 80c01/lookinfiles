//! macOS and iOS programs and libraries (Mach-O, universal files too):
//! architectures, system needed, libraries and exported symbols
//! (formats/macho_info.rs). Only the headers and the symbol table are read.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::byte_source::{ByteSource, Fields};
use crate::formats::pe_info::{append_names, MAX_NAMES};
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::DocWriter;

const MAX_ARCHITECTURES: u32 = 44; // (45 and more: a Java class)
const MAX_COMMAND_BYTES: usize = 4 * 1024 * 1024;
const MAX_TABLE_BYTES: usize = 16 * 1024 * 1024;

const LC_SYMTAB: u32 = 0x2;
const LC_LOAD_DYLIB: u32 = 0xc;
const LC_ID_DYLIB: u32 = 0xd;
const LC_UUID: u32 = 0x1b;
const LC_CODE_SIGNATURE: u32 = 0x1d;
const LC_ENCRYPTION_INFO: u32 = 0x21;
const LC_VERSION_MIN_MACOSX: u32 = 0x24;
const LC_VERSION_MIN_IPHONEOS: u32 = 0x25;
const LC_ENCRYPTION_INFO_64: u32 = 0x2c;
const LC_BUILD_VERSION: u32 = 0x32;
const LC_LOAD_WEAK_DYLIB: u32 = 0x8000_0018;
const LC_RPATH: u32 = 0x8000_001c;
const LC_REEXPORT_DYLIB: u32 = 0x8000_001f;

/// What a Mach-O file says of itself; for a universal file, the details of
/// its first architecture
#[derive(Default)]
pub struct MachoInfo {
    /// The architectures of the file (one when it is not universal)
    pub architectures: Vec<String>,
    pub file_type: u32,
    /// "macOS 11.0"
    pub system: Option<String>,
    pub sdk: Option<String>,
    pub uuid: Option<Vec<u8>>,
    pub install_name: Option<Vec<u8>>,
    pub libraries: Vec<Vec<u8>>,
    pub run_paths: Vec<Vec<u8>>,
    pub signed: bool,
    pub encrypted: bool,
    pub n_exported: u64,
    pub exported: Vec<Vec<u8>>,
}

fn architecture_name(cpu: u32, subtype: u32) -> String {
    match (cpu, subtype & 0x00ff_ffff) {
        (7, _) => "x86 (i386)".into(),
        (0x0100_0007, 8) => "x86-64h".into(),
        (0x0100_0007, _) => "x86-64".into(),
        (12, _) => "ARM".into(),
        (0x0100_000c, 2) => "arm64e".into(),
        (0x0100_000c, _) => "arm64".into(),
        (0x0200_000c, _) => "arm64_32".into(),
        (18, _) => "PowerPC".into(),
        (0x0100_0012, _) => "PowerPC 64".into(),
        _ => format!("cpu 0x{cpu:x}"),
    }
}

fn version_text(v: u32) -> String {
    let (major, minor, patch) = (v >> 16, (v >> 8) & 0xff, v & 0xff);
    if patch == 0 {
        format!("{major}.{minor}")
    } else {
        format!("{major}.{minor}.{patch}")
    }
}

fn platform_name(platform: u32) -> String {
    match platform {
        1 => "macOS".into(),
        2 => "iOS".into(),
        3 => "tvOS".into(),
        4 => "watchOS".into(),
        6 => "Mac Catalyst".into(),
        7 => tr("iOS Simulator"),
        11 => "visionOS".into(),
        _ => format!("platform {platform}"),
    }
}

/// The details of a Mach-O file, or why there are none
pub fn macho_info_read(source: &mut ByteSource) -> Result<MachoInfo, ParseError> {
    read_file(source).ok_or_else(|| tr("Not a macOS program, or a damaged one").into())
}

fn read_file(source: &mut ByteSource) -> Option<MachoInfo> {
    let magic = Fields::be(&source.read(0, 4)?).u32(0)?;
    let wide = magic == 0xcafe_babf;
    if magic != 0xcafe_babe && !wide {
        return read_image(source, 0);
    }
    let count = Fields::be(&source.read(4, 4)?).u32(0)?;
    if !(1..=MAX_ARCHITECTURES).contains(&count) {
        return None;
    }
    let entry = if wide { 32 } else { 20 };
    let table = source.read(8, count as usize * entry)?;
    let mut architectures = Vec::new();
    let mut first = None;
    for e in table.chunks_exact(entry) {
        let f = Fields::be(e);
        architectures.push(architecture_name(f.u32(0)?, f.u32(4)?));
        let offset = if wide { f.u64(8)? } else { u64::from(f.u32(8)?) };
        first.get_or_insert(offset);
    }
    // (an archive of objects per architecture has no Mach-O header)
    let info = read_image(source, first?).unwrap_or_default();
    Some(MachoInfo { architectures, ..info })
}

/// The image that starts at base
fn read_image(source: &mut ByteSource, base: u64) -> Option<MachoInfo> {
    let head = source.read(base, 28)?;
    let (big_endian, is_64) = match Fields::be(&head).u32(0)? {
        0xfeed_face => (true, false),
        0xfeed_facf => (true, true),
        0xcefa_edfe => (false, false),
        0xcffa_edfe => (false, true),
        _ => return None,
    };
    let f = Fields { data: &head, big_endian };
    let mut info = MachoInfo {
        architectures: vec![architecture_name(f.u32(4)?, f.u32(8)?)],
        file_type: f.u32(12)?,
        ..Default::default()
    };
    let start = base + if is_64 { 32 } else { 28 };
    let commands = source.read_up_to(start, (f.u32(20)? as usize).min(MAX_COMMAND_BYTES));
    let mut at = 0;
    for _ in 0..f.u32(16)? {
        let Some(rest) = commands.get(at..) else { break };
        let c = Fields { data: rest, big_endian };
        let (Some(kind), Some(size)) = (c.u32(0), c.u32(4).map(|s| s as usize)) else { break };
        if size < 8 || size > rest.len() {
            break;
        }
        let command = Fields { data: &rest[..size], big_endian };
        // (none when the command is too short: the others still count)
        let _ = read_command(source, base, is_64, kind, command, &mut info);
        at += size;
    }
    Some(info)
}

fn read_command(
    source: &mut ByteSource,
    base: u64,
    is_64: bool,
    kind: u32,
    c: Fields,
    info: &mut MachoInfo,
) -> Option<()> {
    // The text whose offset in the command is its third word
    let text = || Some(glib::until_nul(c.data.get(c.u32(8)? as usize..)?).to_vec());
    match kind {
        LC_LOAD_DYLIB | LC_LOAD_WEAK_DYLIB | LC_REEXPORT_DYLIB => info.libraries.push(text()?),
        LC_ID_DYLIB => info.install_name = text(),
        LC_RPATH => info.run_paths.push(text()?),
        LC_UUID => info.uuid = Some(c.data.get(8..24)?.to_vec()),
        LC_CODE_SIGNATURE => info.signed = true,
        LC_ENCRYPTION_INFO | LC_ENCRYPTION_INFO_64 => info.encrypted = c.u32(16)? != 0,
        LC_VERSION_MIN_MACOSX | LC_VERSION_MIN_IPHONEOS => {
            let platform = if kind == LC_VERSION_MIN_MACOSX { "macOS" } else { "iOS" };
            info.system = Some(format!("{platform} {}", version_text(c.u32(8)?)));
            info.sdk = c.u32(12).filter(|&v| v != 0).map(version_text);
        }
        LC_BUILD_VERSION => {
            info.system = Some(format!("{} {}", platform_name(c.u32(8)?), version_text(c.u32(12)?)));
            info.sdk = c.u32(16).filter(|&v| v != 0).map(version_text);
        }
        LC_SYMTAB => {
            let entry = if is_64 { 16 } else { 12 };
            let table_len = (c.u32(12)? as usize).checked_mul(entry)?;
            let strings_len = c.u32(20)? as usize;
            if table_len > MAX_TABLE_BYTES || strings_len > MAX_TABLE_BYTES {
                return None;
            }
            let table = source.read(base + u64::from(c.u32(8)?), table_len)?;
            let strings = source.read(base + u64::from(c.u32(16)?), strings_len)?;
            read_symbols(&table, entry, &strings, c.big_endian, info);
        }
        _ => {}
    }
    Some(())
}

/// The symbols the image defines for others
fn read_symbols(table: &[u8], entry: usize, strings: &[u8], big_endian: bool, info: &mut MachoInfo) {
    let mut names: Vec<&[u8]> = table
        .chunks_exact(entry)
        .filter_map(|e| {
            let f = Fields { data: e, big_endian };
            let kind = f.u8(4)?;
            // External, not private, not a debugger entry, defined here
            let exported = kind & 0x01 != 0 && kind & 0xf0 == 0 && kind & 0x0e != 0;
            exported.then_some(glib::until_nul(strings.get(f.u32(0)? as usize..)?))
        })
        .filter(|name| !name.is_empty())
        .collect();
    names.sort_unstable();
    info.n_exported = names.len() as u64;
    info.exported = names.iter().take(MAX_NAMES).map(|n| n.to_vec()).collect();
}

impl MachoInfo {
    pub fn type_name(&self) -> String {
        match self.file_type {
            1 => tr("macOS object file"),
            2 => tr("macOS program"),
            6 | 9 => tr("macOS library"),
            8 => tr("macOS plug-in"),
            10 => tr("macOS debug symbols"),
            11 => tr("macOS system extension"),
            _ => tr("macOS binary"),
        }
    }

    /// Write the details, without the title
    pub fn append(&self, doc: &mut DocWriter) {
        doc.set_layout(true, false);
        doc.field(tr("Architecture").as_bytes(), self.architectures.join(" · ").as_bytes());
        if let Some(system) = &self.system {
            // TRANSLATORS: the oldest system the program runs on
            doc.field(tr("Needs").as_bytes(), system.as_bytes());
        }
        if let Some(sdk) = &self.sdk {
            doc.field(b"SDK", sdk.as_bytes());
        }
        if let Some(name) = &self.install_name {
            doc.field(tr("Install name").as_bytes(), glib::lossy(name).as_bytes());
        }
        for path in &self.run_paths {
            doc.field(tr("Run path").as_bytes(), glib::lossy(path).as_bytes());
        }
        if let Some(uuid) = &self.uuid {
            doc.field(b"UUID", glib::hex(uuid).as_bytes());
        }
        let signature = if self.signed { tr("present (not verified)") } else { tr("none") };
        doc.field(tr("Signature").as_bytes(), signature.as_bytes());
        if self.encrypted {
            doc.field(tr("Encrypted").as_bytes(), tr("yes").as_bytes());
        }
        if self.architectures.len() > 1 {
            doc.note(&glib::printf_s(&tr("The details below are those of %s."), self.architectures[0].as_bytes()));
        }
        append_names(doc, &tr("Linked libraries"), &self.libraries, self.libraries.len() as u64);
        append_names(doc, &tr("Exported symbols"), &self.exported, self.n_exported);
    }
}

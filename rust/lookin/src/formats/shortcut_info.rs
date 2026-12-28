//! Windows shortcuts (.lnk): what they open, with which arguments
//! (formats/shortcut_info.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::byte_source::Fields;
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::DocWriter;

const HEADER: usize = 0x4c;
const HAS_ID_LIST: u32 = 1;
const HAS_LINK_INFO: u32 = 1 << 1;
/// The strings after the link information, in order: their flags
const STRINGS: std::ops::Range<u32> = 2..7;
const IS_UNICODE: u32 = 1 << 7;
/// Seconds from 1601 to 1970
const EPOCH_1601: i64 = 11_644_473_600;

/// What a shortcut says
#[derive(Debug, Default, PartialEq, Eq)]
pub struct ShortcutInfo {
    pub target: Option<String>,
    /// Description, relative path, folder it starts in, arguments, icon
    pub strings: [Option<String>; 5],
    pub target_size: u32,
    /// When the target was last changed (Unix time)
    pub modified: Option<i64>,
    pub window: u32,
}

/// The Windows-1252 text at offset, up to its NUL
fn ansi(data: &[u8], offset: usize) -> Option<String> {
    let text = glib::until_nul(data.get(offset..)?);
    let utf8 = gtk4::glib::convert(text, "UTF-8", "WINDOWS-1252").ok().map(|(t, _)| glib::lossy(&t));
    Some(utf8.unwrap_or_else(|| glib::lossy(text)))
}

/// The UTF-16 text at offset, up to its NUL
fn wide(data: &[u8], offset: usize) -> Option<String> {
    let units = data.get(offset..)?.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]]));
    Some(String::from_utf16_lossy(&units.take_while(|&u| u != 0).collect::<Vec<_>>()))
}

/// The path of a link information block: on a disk, or on the network
fn link_target(block: &[u8]) -> Option<String> {
    let f = Fields::le(block);
    let at = |offset: usize| f.u32(offset).map(|v| v as usize).filter(|&v| v != 0);
    let has_wide = f.u32(4)? >= 0x24;
    let text = |short: usize, long: usize| {
        let wide_text = at(long).filter(|_| has_wide).and_then(|o| wide(block, o));
        wide_text.or_else(|| ansi(block, at(short)?)).unwrap_or_default()
    };
    let suffix = text(0x18, 0x20);
    let base = if f.u32(8)? & 1 != 0 {
        text(0x10, 0x1c)
    } else {
        let network = block.get(at(0x14)?..)?;
        let mut share = ansi(network, Fields::le(network).u32(8)? as usize)?;
        if !suffix.is_empty() && !share.ends_with('\\') {
            share.push('\\');
        }
        share
    };
    Some(base + &suffix).filter(|p| !p.is_empty())
}

/// The details of a shortcut, or why there are none
pub fn shortcut_info_parse(data: &[u8]) -> Result<ShortcutInfo, ParseError> {
    parse(data).ok_or_else(|| tr("Not a Windows shortcut, or a damaged one").into())
}

fn parse(data: &[u8]) -> Option<ShortcutInfo> {
    if !data.starts_with(b"\x4c\0\0\0\x01\x14\x02\0") || data.len() < HEADER {
        return None;
    }
    let f = Fields::le(data);
    let flags = f.u32(0x14)?;
    let changed = f.u64(0x2c)?;
    let mut info = ShortcutInfo {
        target_size: f.u32(0x34)?,
        modified: (changed != 0).then_some((changed / 10_000_000) as i64 - EPOCH_1601),
        window: f.u32(0x3c)?,
        ..Default::default()
    };
    let mut at = HEADER;
    if flags & HAS_ID_LIST != 0 {
        at += 2 + usize::from(f.u16(at)?);
    }
    if flags & HAS_LINK_INFO != 0 {
        let size = f.u32(at)? as usize;
        info.target = link_target(data.get(at..at.checked_add(size)?)?);
        at += size;
    }
    for bit in STRINGS {
        if flags & (1 << bit) == 0 {
            continue;
        }
        // (cut here: what was read is still worth showing)
        let Some(count) = f.u16(at).map(usize::from) else { break };
        let len = if flags & IS_UNICODE != 0 { count * 2 } else { count };
        let Some(text) = data.get(at + 2..at + 2 + len) else { break };
        let text = if flags & IS_UNICODE != 0 { wide(text, 0) } else { ansi(text, 0) };
        info.strings[(bit - STRINGS.start) as usize] = text.filter(|t| !t.is_empty());
        at += 2 + len;
    }
    Some(info)
}

/// The preview of a shortcut, or why there is none
pub fn shortcut_info_append(doc: &mut DocWriter, data: &[u8]) -> Result<(), ParseError> {
    let info = shortcut_info_parse(data)?;
    doc.set_layout(true, false);
    let [description, relative, folder, arguments, icon] = &info.strings;
    let mut field = |label: String, value: Option<&String>| {
        if let Some(value) = value {
            doc.field(label.as_bytes(), value.as_bytes());
        }
    };
    // TRANSLATORS: the file a shortcut opens
    field(tr("Target"), info.target.as_ref().or(relative.as_ref()));
    field(tr("Arguments"), arguments.as_ref());
    field(tr("Starts in"), folder.as_ref());
    field(tr("Description"), description.as_ref());
    field(tr("Icon"), icon.as_ref());
    let window = match info.window {
        3 => Some(tr("maximized")),
        7 => Some(tr("minimized")),
        _ => None,
    };
    field(tr("Window"), window.as_ref());
    if info.target_size > 0 {
        doc.field(tr("Target size").as_bytes(), &glib::format_size(u64::from(info.target_size)));
    }
    if let Some(date) = info.modified.and_then(|t| glib::format_local_time(t, "%Y-%m-%d %H:%M")) {
        doc.field(tr("Target changed").as_bytes(), &date);
    }
    if info.target.is_none() && relative.is_none() {
        doc.note(
            tr("The target is not a file: an item of Windows, such as a settings page or an application.").as_bytes(),
        );
    }
    Ok(())
}

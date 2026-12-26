//! gettext catalogs for the preview (formats/gettext_view.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::{DocTable, DocWriter};

/// Messages shown in the table (GETTEXT_VIEW_MAX_ROWS)
const MAX_ROWS: u32 = 500;

/// A message as read
#[derive(Debug, Default, PartialEq)]
pub struct Message {
    pub context: Option<Vec<u8>>,
    pub id: Vec<u8>,
    pub plural: Option<Vec<u8>>,
    pub translation: Vec<u8>,
    pub fuzzy: bool,
}

/// A catalog as read
#[derive(Debug, Default)]
pub struct Catalog {
    pub messages: Vec<Message>,
    pub header: Option<Vec<u8>>,
}

impl Catalog {
    /// Add a message; the entry with an empty msgid is the header
    fn add(&mut self, m: Message) {
        if m.context.is_none() && m.id.is_empty() {
            self.header = Some(m.translation);
        } else {
            self.messages.push(m);
        }
    }
}

/// The bytes of s from start up to a NUL (the C string there)
fn c_at(s: &[u8], start: usize) -> &[u8] {
    glib::until_nul(s.get(start..).unwrap_or_default())
}

/// A .mo file (both byte orders), None when it is not one
pub fn parse_mo(data: &[u8]) -> Option<Catalog> {
    let le = match data.get(..4) {
        Some(b"\xDE\x12\x04\x95") if data.len() >= 28 => true,
        Some(b"\x95\x04\x12\xDE") if data.len() >= 28 => false,
        _ => return None,
    };
    let len = data.len() as u64;
    let u32_at = |off: u64| {
        let b: [u8; 4] = data[off as usize..off as usize + 4].try_into().unwrap_or_default();
        if le {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let (n, orig, trans) = (u32_at(8), u32_at(12) as u64, u32_at(16) as u64);
    let mut c = Catalog::default();
    for i in 0..n as u64 {
        let (oe, te) = (orig + i * 8, trans + i * 8);
        if oe + 8 > len || te + 8 > len {
            break;
        }
        let (olen, ooff) = (u32_at(oe) as u64, u32_at(oe + 4) as u64);
        let (tlen, toff) = (u32_at(te) as u64, u32_at(te + 4) as u64);
        if ooff + olen > len || toff + tlen > len {
            break;
        }
        // "context\x04id\0plural" and "translation\0plural translation"
        let o = &data[ooff as usize..(ooff + olen) as usize];
        let eot = o.iter().position(|&b| b == 0x04);
        let context = eot.map(|e| glib::make_valid(&o[..e]));
        let id_start = eot.map_or(0, |e| e + 1);
        let id_room = &o[id_start..];
        let id_len = glib::until_nul(id_room).len();
        let id = glib::make_valid(&id_room[..id_len]);
        // The C read the plural as a C string, past olen when it had to
        let plural =
            (id_len + 1 < id_room.len()).then(|| glib::make_valid(c_at(data, ooff as usize + id_start + id_len + 1)));
        let t = &data[toff as usize..(toff + tlen) as usize];
        let translation = glib::make_valid(glib::until_nul(t));
        c.add(Message { context, id, plural, translation, fuzzy: false });
    }
    Some(c)
}

/// Append the "..." strings of a .po value, unescaped
fn append_po_string(out: &mut Vec<u8>, p: &[u8]) {
    let Some(q) = p.iter().position(|&c| c == b'"') else { return };
    let mut i = q + 1;
    while i < p.len() && p[i] != b'"' {
        if p[i] == b'\\' && i + 1 < p.len() {
            i += 1;
            out.push(match p[i] {
                b'n' => b'\n',
                b't' => b'\t',
                c => c,
            });
        } else {
            out.push(p[i]);
        }
        i += 1;
    }
}

/// Which string the next "..." lines continue
#[derive(Clone, Copy, PartialEq)]
enum Current {
    None,
    Ctx,
    Id,
    Plural,
    Str,
}

#[derive(Default)]
struct Entry {
    ctx: Option<Vec<u8>>,
    id: Option<Vec<u8>>,
    plural: Option<Vec<u8>>,
    str: Option<Vec<u8>>,
}

/// A .po text, None when it has no messages
pub fn parse_po(text: &[u8]) -> Option<Catalog> {
    let text = glib::until_nul(text);
    let mut c = Catalog::default();
    let mut e = Entry::default();
    let mut current = Current::None;
    let (mut fuzzy, mut next_fuzzy, mut any) = (false, false, false);
    let flush = |c: &mut Catalog, e: &mut Entry, fuzzy: bool| {
        let e = std::mem::take(e);
        if let Some(id) = e.id {
            c.add(Message { context: e.ctx, id, plural: e.plural, translation: e.str.unwrap_or_default(), fuzzy });
        }
    };
    for raw in text.split(|&b| b == b'\n') {
        let line = glib::strip(raw);
        if line.starts_with(b"#,") {
            next_fuzzy = line.windows(5).any(|w| w == b"fuzzy");
            continue;
        }
        if line.is_empty() || line[0] == b'#' {
            continue; // comments, obsolete entries (#~)
        }
        if line.starts_with(b"msgctxt") {
            flush(&mut c, &mut e, fuzzy);
            fuzzy = next_fuzzy;
            next_fuzzy = false;
            let mut s = Vec::new();
            append_po_string(&mut s, &line[7..]);
            e.ctx = Some(s);
            current = Current::Ctx;
            any = true;
        } else if line.starts_with(b"msgid_plural") {
            let mut s = Vec::new();
            append_po_string(&mut s, &line[12..]);
            e.plural = Some(s);
            current = Current::Plural;
        } else if line.starts_with(b"msgid") {
            // A new entry, unless its msgctxt came first
            if e.id.is_some() || e.ctx.is_none() {
                flush(&mut c, &mut e, fuzzy);
                fuzzy = next_fuzzy;
                next_fuzzy = false;
            }
            let mut s = Vec::new();
            append_po_string(&mut s, &line[5..]);
            e.id = Some(s);
            current = Current::Id;
            any = true;
        } else if line.starts_with(b"msgstr") {
            // msgstr or msgstr[0]: the first translation is kept
            if e.str.is_none() {
                let mut s = Vec::new();
                append_po_string(&mut s, &line[6..]);
                e.str = Some(s);
                current = Current::Str;
            } else {
                current = Current::None;
            }
        } else if line[0] == b'"' {
            let target = match current {
                Current::Ctx => e.ctx.as_mut(),
                Current::Id => e.id.as_mut(),
                Current::Plural => e.plural.as_mut(),
                Current::Str => e.str.as_mut(),
                Current::None => None,
            };
            if let Some(t) = target {
                append_po_string(t, line);
            }
        }
        // A flush leaves no string to continue
        if e.ctx.is_none() && e.id.is_none() && e.plural.is_none() && e.str.is_none() {
            current = Current::None;
        }
    }
    flush(&mut c, &mut e, fuzzy);
    any.then_some(c)
}

/// The value of a header field, any case
pub fn header_field(header: Option<&[u8]>, field: &[u8]) -> Option<Vec<u8>> {
    header?.split(|&b| b == b'\n').find_map(|line| {
        let matches =
            line.len() > field.len() && line[..field.len()].eq_ignore_ascii_case(field) && line[field.len()] == b':';
        matches.then(|| glib::strip(&line[field.len() + 1..]).to_vec()).filter(|v| !v.is_empty())
    })
}

/// A .mo catalog, or why it cannot be read
pub fn gettext_parse_mo(data: &[u8]) -> Result<Catalog, ParseError> {
    parse_mo(data).ok_or_else(|| ParseError::from(tr("not a gettext catalog")))
}

/// A .po catalog, or why it cannot be read
pub fn gettext_parse_po(text: &[u8]) -> Result<Catalog, ParseError> {
    parse_po(text).ok_or_else(|| ParseError::from(tr("no messages")))
}

/// The header fields, the counts, then the first messages of a catalog
pub fn gettext_view_append(doc: &mut DocWriter, catalog: &Catalog) {
    let fields = [
        ("Project-Id-Version", tr("Project")),
        ("Language", tr("Language")),
        ("Last-Translator", tr("Translator")),
        ("Language-Team", tr("Team")),
        ("PO-Revision-Date", tr("Revised")),
        ("Plural-Forms", tr("Plural forms")),
    ];
    // The strings were C strings: each ends at a NUL it may hold
    let header = catalog.header.as_deref().map(glib::until_nul);
    for (field, label) in &fields {
        let v = header_field(header, field.as_bytes());
        doc.field(label.as_bytes(), v.as_deref().unwrap_or_default());
    }
    let items = &catalog.messages;
    let fuzzy = items.iter().filter(|m| m.fuzzy).count() as u32;
    let translated = items.iter().filter(|m| !m.fuzzy && !glib::until_nul(&m.translation).is_empty()).count() as u32;
    let total = items.len() as u32;
    let counts = glib::printf_u(
        &tr("%1$u translated, %2$u fuzzy, %3$u untranslated"),
        &[translated, fuzzy, total - translated - fuzzy],
    );
    doc.field(tr("Messages").as_bytes(), total.to_string().as_bytes());
    doc.field(b"", &counts);
    doc.append(b"\n");
    if total == 0 {
        return;
    }
    let mut t = DocTable::new(2);
    t.set_header(&[tr("Original"), tr("Translation")].map(|h| h.into_bytes()));
    t.set_max_cell_width(60);
    let fuzzy_format = tr("%s (fuzzy)");
    for m in items.iter().take(MAX_ROWS as usize) {
        let id = glib::until_nul(&m.id);
        let original = match &m.context {
            Some(ctx) => [id, b" [", glib::until_nul(ctx), b"]"].concat(),
            None => id.to_vec(),
        };
        let translation = if m.fuzzy {
            glib::printf_s(&fuzzy_format, &m.translation)
        } else {
            glib::until_nul(&m.translation).to_vec()
        };
        t.add_row(&[original, translation]);
    }
    doc.add_table(&t);
    if total > MAX_ROWS {
        doc.note(&glib::printf_u(&tr("Showing the first %u messages."), &[MAX_ROWS]));
    }
}

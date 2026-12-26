//! PowerPoint presentations (.pptx) drawn like PowerPoint
//! (office/pptx.rs)

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_attr, xml_dirname, xml_local, xml_resolve, zip_xml_read, zip_xml_rels};
use crate::gettext::{ntr, tr};
use crate::glib::{self, MarkupFlow, MarkupHandler};
use crate::office::pptx_build::{pptx_build_slide, pptx_tree_notes, PptxTheme, PptxTree};
use crate::office::pptx_shapes::pptx_tree_read;
use crate::office::pptx_theme::{pptx_theme_font, pptx_theme_read};
use crate::office::slide_render::{slide_deck_preview, SlideDeck};
use crate::preview::preview_doc::OwnedDoc;
use std::collections::HashMap;
use std::ffi::c_uint;

const MAX_PART: usize = 32 * 1024 * 1024;
const EMU_PER_PT: f64 = 12700.0;
const MAX_SLIDES: usize = 2000;

struct PresParse {
    /// r:id of each slide, in order
    ids: Vec<Vec<u8>>,
    /// Points
    width: f64,
    height: f64,
}

impl MarkupHandler for PresParse {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        let local = xml_local(name);
        if local == b"sldId" && self.ids.len() < MAX_SLIDES {
            for (n, v) in attrs {
                if n.ends_with(b":id") {
                    self.ids.push(glib::until_nul(v).to_vec());
                }
            }
        } else if local == b"sldSz" {
            if let (Some(cx), Some(cy)) = (xml_attr(attrs, b"cx"), xml_attr(attrs, b"cy")) {
                self.width = glib::ascii_strtod(cx).0 / EMU_PER_PT;
                self.height = glib::ascii_strtod(cy).0 / EMU_PER_PT;
            }
        }
        MarkupFlow::Go
    }
}

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Target of the first relationship of a part whose type ends with suffix
fn related_part(zip: &ZipReader, part: &[u8], suffix: &[u8]) -> Option<Vec<u8>> {
    let dir = xml_dirname(part);
    let base = glib::basename(part);
    let rels_name = if dir.is_empty() {
        [&b"_rels/"[..], base, b".rels"].concat()
    } else {
        [dir, b"/_rels/", base, b".rels"].concat()
    };
    if !zip.has(&rels_name) {
        return None;
    }
    let data = zip.read(&rels_name, MAX_PART).ok()?;
    // g_strndup(): up to a NUL
    let xml = glib::until_nul(&data);
    // Types are full URIs or (in hand-made files) short names
    let mut at = find(xml, b"<Relationship");
    while let Some(p) = at {
        let Some(end) = xml[p..].iter().position(|&c| c == b'>').map(|i| p + i) else { break };
        let tag = &xml[p..end];
        if let (Some(ty), Some(tg)) = (find(tag, b"Type=\""), find(tag, b"Target=\"")) {
            let (ty, tg) = (&tag[ty + 6..], &tag[tg + 8..]);
            if let (Some(te), Some(ge)) = (ty.iter().position(|&c| c == b'"'), tg.iter().position(|&c| c == b'"')) {
                let t = &ty[..te];
                if (t.ends_with(suffix) || t == &suffix[1..]) && find(tag, b"External").is_none() {
                    return Some(xml_resolve(dir, &tg[..ge]));
                }
            }
        }
        at = find(&xml[p + 1..], b"<Relationship").map(|i| p + 1 + i);
    }
    None
}

/// Trees read once per part
struct Cache<'a> {
    zip: &'a ZipReader,
    theme: Option<PptxTheme>,
    masters: HashMap<Vec<u8>, PptxTree>,
    layouts: HashMap<Vec<u8>, PptxTree>,
}

impl Cache<'_> {
    /// Reads a master once (and the theme with the first one)
    fn load_master(&mut self, part: &[u8]) {
        if self.masters.contains_key(part) {
            return;
        }
        if self.theme.is_none() {
            let theme = related_part(self.zip, part, b"/theme");
            self.theme = Some(pptx_theme_read(self.zip, theme.as_deref()));
        }
        let t = pptx_tree_read(self.zip, part, self.theme.as_ref().expect("a theme"), None);
        self.masters.insert(part.to_vec(), t);
    }
}

/// The slides of a presentation
pub fn pptx_read_deck(path: &[u8]) -> Result<SlideDeck, ::glib::Error> {
    let zip = ZipReader::open(path)?;
    let mut pres = PresParse { ids: Vec::new(), width: 720.0, height: 540.0 };
    let presentation = b"ppt/presentation.xml";
    zip_xml_read(&zip, presentation, MAX_PART, false, &mut pres)?;
    let rels = zip_xml_rels(&zip, presentation);
    let mut c = Cache { zip: &zip, theme: None, masters: HashMap::new(), layouts: HashMap::new() };
    let mut deck = SlideDeck::new(pres.width, pres.height);
    for id in &pres.ids {
        let Some(part) = rels.get(id).filter(|p| zip.has(p)) else { continue };
        let layout_part = related_part(&zip, part, b"/slideLayout");
        let master_part = layout_part.as_ref().and_then(|l| related_part(&zip, l, b"/slideMaster"));
        if let Some(m) = &master_part {
            c.load_master(m);
        }
        if c.theme.is_none() {
            c.theme = Some(pptx_theme_read(&zip, None));
        }
        if let Some(lp) = &layout_part {
            if !c.layouts.contains_key(lp) {
                let master = master_part.as_ref().and_then(|m| c.masters.get(m));
                let l = pptx_tree_read(&zip, lp, c.theme.as_ref().expect("a theme"), master);
                c.layouts.insert(lp.clone(), l);
            }
        }
        let theme = c.theme.as_ref().expect("a theme");
        let master = master_part.as_ref().and_then(|m| c.masters.get(m));
        let layout = layout_part.as_ref().and_then(|l| c.layouts.get(l));
        let tree = pptx_tree_read(&zip, part, theme, master);
        let mut slide = pptx_build_slide(&tree, layout, master, theme, deck.width, deck.height);
        if let Some(notes_part) = related_part(&zip, part, b"/notesSlide") {
            let notes = pptx_tree_read(&zip, &notes_part, theme, master);
            slide.notes = pptx_tree_notes(&notes);
        }
        deck.slides.push(slide);
    }
    deck.font = pptx_theme_font(c.theme.as_ref()).map(<[u8]>::to_vec);
    Ok(deck)
}

/// The preview of a presentation and its number of slides (size_text:
/// the file's size, written in the subtitle)
pub fn pptx_file_preview(
    path: &[u8],
    name: &[u8],
    size_text: Option<&[u8]>,
    zoom: f64,
    max_drawn: c_uint,
) -> Result<(OwnedDoc, c_uint), ::glib::Error> {
    let deck = pptx_read_deck(path)?;
    let n = deck.slides.len() as c_uint;
    let mut subtitle = tr("PowerPoint presentation").into_bytes();
    subtitle.extend_from_slice(" · ".as_bytes());
    subtitle.extend(glib::printf_u(&ntr("%u slide", "%u slides", n as u64), &[n]));
    if let Some(s) = size_text {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(s);
    }
    Ok((slide_deck_preview(&deck, name, Some(&subtitle), max_drawn, zoom), n))
}

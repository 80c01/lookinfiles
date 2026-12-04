//! PowerPoint presentations (.pptx) drawn like PowerPoint
//! (src/office/pptx.h)

use crate::capi::preview_doc::PreviewDoc;
use crate::formats::zip_xml::{zip_xml_attr, zip_xml_dirname, zip_xml_local, zip_xml_parse, zip_xml_relationships, zip_xml_resolve};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, cstring, Gboolean, GMarkupParser, GPtrArray};
use std::collections::HashMap;
use std::ffi::{c_char, c_uint, c_void, CString};
use std::ptr::null_mut;

const MAX_PART: usize = 32 * 1024 * 1024;
const EMU_PER_PT: f64 = 12700.0;
const MAX_SLIDES: usize = 2000;

type ZipReader = c_void;
type PptxTheme = c_void;
type PptxTree = c_void;

/// Slide (slide_render.h): the field set here
#[repr(C)]
pub(crate) struct Slide {
    pub(crate) title: *mut c_char,
    pub(crate) background: u32,
    pub(crate) background_end: u32,
    pub(crate) background_picture: *mut c_void,
    pub(crate) background_tile_w: f64,
    pub(crate) background_tile_h: f64,
    pub(crate) shapes: *mut GPtrArray,
    pub(crate) notes: *mut c_char,
}

/// SlideDeck (slide_render.h)
#[repr(C)]
pub struct SlideDeck {
    pub(crate) width: f64,
    pub(crate) height: f64,
    pub(crate) font: *mut c_char,
    pub(crate) slides: *mut GPtrArray,
}

extern "C" {
    fn zip_reader_open(path: *const c_char, error: *mut *mut c_void) -> *mut ZipReader;
    fn zip_reader_free(zip: *mut ZipReader);
    fn zip_reader_has(zip: *mut ZipReader, path: *const c_char) -> Gboolean;
    fn zip_reader_read(zip: *mut ZipReader, path: *const c_char, max_size: usize, error: *mut *mut c_void) -> *mut c_void;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_path_get_basename(file_name: *const c_char) -> *mut c_char;
    fn g_hash_table_destroy(table: *mut glib::GHashTable);
    fn pptx_theme_read(zip: *mut ZipReader, part: *const c_char) -> *mut PptxTheme;
    fn pptx_theme_free(theme: *mut PptxTheme);
    fn pptx_theme_font(theme: *const PptxTheme) -> *const c_char;
    fn pptx_tree_read(zip: *mut ZipReader, part: *const c_char, theme: *const PptxTheme, master: *const PptxTree) -> *mut PptxTree;
    fn pptx_tree_free(tree: *mut PptxTree);
    fn pptx_tree_notes(notes: *const PptxTree) -> *mut c_char;
    fn pptx_build_slide(slide: *const PptxTree, layout: *const PptxTree, master: *const PptxTree, theme: *const PptxTheme, width: f64, height: f64) -> *mut Slide;
    fn slide_deck_new(width: f64, height: f64) -> *mut SlideDeck;
    fn slide_deck_free(deck: *mut SlideDeck);
    fn slide_deck_preview(deck: *const SlideDeck, title: *const c_char, subtitle: *const c_char, max_drawn: c_uint, zoom: f64) -> *mut PreviewDoc;
}

struct PresParse {
    /// r:id of each slide, in order
    ids: Vec<CString>,
    /// Points
    width: f64,
    height: f64,
}

unsafe extern "C" fn pres_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let p = &mut *(data as *mut PresParse);
    let local = cstr(zip_xml_local(name)).unwrap_or_default();
    if local == b"sldId" && p.ids.len() < MAX_SLIDES {
        let mut i = 0;
        while !(*names.add(i)).is_null() {
            if cstr(*names.add(i)).unwrap_or_default().ends_with(b":id") {
                p.ids.push(CString::from(std::ffi::CStr::from_ptr(*values.add(i))));
            }
            i += 1;
        }
    } else if local == b"sldSz" {
        let cx = zip_xml_attr(names.cast(), values.cast(), c"cx".as_ptr());
        let cy = zip_xml_attr(names.cast(), values.cast(), c"cy".as_ptr());
        if !cx.is_null() && !cy.is_null() {
            p.width = glib::g_ascii_strtod(cx, null_mut()) / EMU_PER_PT;
            p.height = glib::g_ascii_strtod(cy, null_mut()) / EMU_PER_PT;
        }
    }
}

static PRES_PARSER: GMarkupParser = GMarkupParser { start_element: Some(pres_start), ..GMarkupParser::NONE };

fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}

/// Target of the first relationship of a part whose type ends with suffix
unsafe fn related_part(zip: *mut ZipReader, part: *const c_char, suffix: &[u8]) -> Option<CString> {
    let dir = glib::take(zip_xml_dirname(part)).unwrap_or_default();
    let base = glib::take(g_path_get_basename(part)).unwrap_or_default();
    let rels_name = cstring(&if dir.is_empty() { [&b"_rels/"[..], &base, b".rels"].concat() } else { [&dir[..], b"/_rels/", &base, b".rels"].concat() });
    if zip_reader_has(zip, rels_name.as_ptr()) == 0 {
        return None;
    }
    let bytes = zip_reader_read(zip, rels_name.as_ptr(), MAX_PART, null_mut());
    if bytes.is_null() {
        return None;
    }
    let mut len = 0;
    let data = g_bytes_get_data(bytes, &mut len) as *const u8;
    // g_strndup(): up to a NUL
    let xml = if len == 0 { Vec::new() } else { glib::until_nul(std::slice::from_raw_parts(data, len)).to_vec() };
    g_bytes_unref(bytes);
    // Types are full URIs or (in hand-made files) short names
    let dir_c = cstring(&dir);
    let mut found = None;
    let mut at = find(&xml, b"<Relationship");
    while let Some(p) = at {
        let Some(end) = xml[p..].iter().position(|&c| c == b'>').map(|i| p + i) else { break };
        let tag = &xml[p..end];
        if let (Some(ty), Some(tg)) = (find(tag, b"Type=\""), find(tag, b"Target=\"")) {
            let (ty, tg) = (&tag[ty + 6..], &tag[tg + 8..]);
            if let (Some(te), Some(ge)) = (ty.iter().position(|&c| c == b'"'), tg.iter().position(|&c| c == b'"')) {
                let t = &ty[..te];
                if (t.ends_with(suffix) || t == &suffix[1..]) && find(tag, b"External").is_none() {
                    found = glib::take(zip_xml_resolve(dir_c.as_ptr(), cstring(&tg[..ge]).as_ptr())).map(|v| cstring(&v));
                    break;
                }
            }
        }
        at = find(&xml[p + 1..], b"<Relationship").map(|i| p + 1 + i);
    }
    found
}

/// Trees read once per part
struct Cache {
    zip: *mut ZipReader,
    theme: *mut PptxTheme,
    masters: HashMap<CString, *mut PptxTree>,
    layouts: HashMap<CString, *mut PptxTree>,
}

impl Cache {
    unsafe fn master_of(&mut self, part: &CString) -> *mut PptxTree {
        if let Some(&t) = self.masters.get(part) {
            return t;
        }
        if self.theme.is_null() {
            let theme = related_part(self.zip, part.as_ptr(), b"/theme");
            self.theme = pptx_theme_read(self.zip, theme.as_ref().map_or(std::ptr::null(), |t| t.as_ptr()));
        }
        let t = pptx_tree_read(self.zip, part.as_ptr(), self.theme, std::ptr::null());
        self.masters.insert(part.clone(), t);
        t
    }
}

/// # Safety
/// `path` is a C string; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn pptx_read_deck(path: *const c_char, error: *mut *mut c_void) -> *mut SlideDeck {
    let zip = zip_reader_open(path, error);
    if zip.is_null() {
        return null_mut();
    }
    let mut pres = PresParse { ids: Vec::new(), width: 720.0, height: 540.0 };
    let presentation = c"ppt/presentation.xml";
    if zip_xml_parse(zip, presentation.as_ptr(), MAX_PART, 0, &PRES_PARSER, (&mut pres as *mut PresParse).cast(), error) == 0 {
        zip_reader_free(zip);
        return null_mut();
    }
    let rels = zip_xml_relationships(zip, presentation.as_ptr());
    let mut c = Cache { zip, theme: null_mut(), masters: HashMap::new(), layouts: HashMap::new() };
    let deck = slide_deck_new(pres.width, pres.height);
    for id in &pres.ids {
        let part = glib::g_hash_table_lookup(rels, id.as_ptr().cast()) as *const c_char;
        if part.is_null() || zip_reader_has(zip, part) == 0 {
            continue;
        }
        let layout_part = related_part(zip, part, b"/slideLayout");
        let master_part = layout_part.as_ref().and_then(|l| related_part(zip, l.as_ptr(), b"/slideMaster"));
        let master = master_part.as_ref().map_or(null_mut(), |m| c.master_of(m));
        if c.theme.is_null() {
            c.theme = pptx_theme_read(zip, std::ptr::null());
        }
        let mut layout: *mut PptxTree = null_mut();
        if let Some(lp) = &layout_part {
            layout = match c.layouts.get(lp) {
                Some(&l) => l,
                None => {
                    let l = pptx_tree_read(zip, lp.as_ptr(), c.theme, master);
                    c.layouts.insert(lp.clone(), l);
                    l
                }
            };
        }
        let tree = pptx_tree_read(zip, part, c.theme, master);
        let slide = pptx_build_slide(tree, layout, master, c.theme, (*deck).width, (*deck).height);
        pptx_tree_free(tree);
        if let Some(notes_part) = related_part(zip, part, b"/notesSlide") {
            let notes = pptx_tree_read(zip, notes_part.as_ptr(), c.theme, master);
            (*slide).notes = pptx_tree_notes(notes);
            pptx_tree_free(notes);
        }
        glib::g_ptr_array_add((*deck).slides, slide.cast());
    }
    (*deck).font = glib::g_strdup(pptx_theme_font(c.theme));
    pptx_theme_free(c.theme);
    for (_, t) in c.masters.drain().chain(c.layouts.drain()) {
        pptx_tree_free(t);
    }
    g_hash_table_destroy(rels);
    zip_reader_free(zip);
    deck
}

/// # Safety
/// `path` is a C string; `name` and `size_text` NULL or C strings;
/// `n_slides` NULL or a location; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn pptx_file_preview(path: *const c_char, name: *const c_char, size_text: *const c_char, n_slides: *mut c_uint, zoom: f64, max_drawn: c_uint, error: *mut *mut c_void) -> *mut PreviewDoc {
    let deck = pptx_read_deck(path, error);
    if deck.is_null() {
        return null_mut();
    }
    let n = (*(*deck).slides).len;
    if !n_slides.is_null() {
        *n_slides = n;
    }
    let mut subtitle = tr("PowerPoint presentation").into_bytes();
    subtitle.extend_from_slice(" · ".as_bytes());
    subtitle.extend(glib::printf_u(&ntr("%u slide", "%u slides", n as u64), &[n]));
    if let Some(s) = cstr(size_text) {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(s);
    }
    let title = if name.is_null() { c"".as_ptr() } else { name };
    let doc = slide_deck_preview(deck, title, cstring(&subtitle).as_ptr(), max_drawn, zoom);
    slide_deck_free(deck);
    doc
}

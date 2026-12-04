//! OpenDocument presentations drawn like Impress (src/office/odp_reader.h):
//! the pages read into the slide model of slide_render.c; odp_styles,
//! odp_geometry and odp_text stay in C.

use crate::capi::preview_doc::PreviewDoc;
use crate::formats::zip_reader::{zip_reader_free, zip_reader_has, zip_reader_open, zip_reader_read, ZipReader};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstr, cstring, GArray, GHashTable, GPtrArray, Gboolean};
use crate::office::odt_reader::{OdpCascade, OdpList, OdpNode, OdpStyles};
use crate::office::pptx::{Slide, SlideDeck};
use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

const MAX_PART: usize = 64 * 1024 * 1024;
const MAX_PICTURE: usize = 16 * 1024 * 1024;
const MAX_SLIDES: u32 = 2000;
const MAX_SHAPES: u32 = 4000;
const MAX_GROUP_DEPTH: c_int = 32;
const MAX_EQUATIONS: u32 = 512;
const CM: f64 = 72.0 / 2.54;
const DEFAULT_FILL: u32 = 0x729FCF; // LibreOffice's default shape colours
const DEFAULT_LINE: u32 = 0x3465A4;
const NO_COLOR: u32 = 0xFFFF_FFFF; // SLIDE_NO_COLOR
const IO_ERROR_INVALID_DATA: c_int = 35;
// SlideAnchor
const ANCHOR_TOP: c_int = 0;
const ANCHOR_MIDDLE: c_int = 1;
const ANCHOR_BOTTOM: c_int = 2;
// SlideGeometry
const GEOM_ROUND_RECT: c_int = 1;
const GEOM_ELLIPSE: c_int = 2;
const GEOM_LINE: c_int = 3;
const GEOM_PATH: c_int = 15;
// SlidePathOp
const PATH_CLOSE: c_int = 3;

/// SlideShape (slide_render.h)
#[repr(C)]
struct SlideShape {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    rotation: f64,
    flip_h: Gboolean,
    flip_v: Gboolean,
    geometry: c_int,
    path: *mut GArray,
    path_w: f64,
    path_h: f64,
    fill: u32,
    fill_end: u32,
    gradient_angle: f64,
    line: u32,
    line_width: f64,
    fill_opacity: f64,
    line_opacity: f64,
    line_dashed: Gboolean,
    shadow: u32,
    shadow_dx: f64,
    shadow_dy: f64,
    shadow_opacity: f64,
    picture: *mut c_void,
    picture_tile_w: f64,
    picture_tile_h: f64,
    paragraphs: *mut GPtrArray,
    anchor: c_int,
    inset_left: f64,
    inset_top: f64,
    inset_right: f64,
    inset_bottom: f64,
    no_wrap: Gboolean,
    font_scale: f64,
    shrink_to_fit: Gboolean,
    table: *mut c_void,
}

/// SlidePathStep (slide_render.h)
#[repr(C)]
struct SlidePathStep {
    op: c_int,
    x: [f64; 3],
    y: [f64; 3],
}

/// OdpGradient (odp_styles.h)
#[repr(C)]
struct OdpGradient {
    start: u32,
    end: u32,
    angle: f64,
    axial: Gboolean,
    radial: Gboolean,
}

/// OdpEnhanced (odp_geometry.h)
#[repr(C)]
struct OdpEnhanced {
    path: *const c_char,
    modifiers: *const c_char,
    eq_names: *const *const c_char,
    eq_formulas: *const *const c_char,
    n_equations: c_uint,
    box_: [f64; 4],
    width: f64,
    height: f64,
}

/// OdpTextContext (odp_text.h)
#[repr(C)]
struct OdpTextContext {
    styles: *const OdpStyles,
    base: OdpCascade,
    outline_prefix: *const c_char,
    list: *const OdpList,
    page_number: c_uint,
    footer: *const c_char,
    date_time: *const c_char,
    header: *const c_char,
    background: u32,
    default_size: f64,
}

extern "C" {
    fn odp_node_parse(zip: *mut c_void, part: *const c_char, max_size: usize, optional: Gboolean, error: *mut *mut c_void) -> *mut OdpNode;
    fn odp_node_free(node: *mut OdpNode);
    fn odp_node_attr(node: *const OdpNode, name: *const c_char) -> *const c_char;
    fn odp_node_child(node: *const OdpNode, name: *const c_char) -> *mut OdpNode;
    fn odp_node_is(node: *const OdpNode, name: *const c_char) -> Gboolean;
    fn odp_node_text(node: *const OdpNode) -> *mut c_char;
    fn odp_length(value: *const c_char, fallback: f64) -> f64;
    fn odp_color(value: *const c_char, fallback: u32) -> u32;
    fn odp_percent(value: *const c_char) -> f64;
    fn odp_first_family(families: *const c_char) -> *mut c_char;
    fn odp_styles_new() -> *mut OdpStyles;
    fn odp_styles_free(styles: *mut OdpStyles);
    fn odp_styles_add(styles: *mut OdpStyles, root: *const OdpNode);
    fn odp_styles_font(styles: *const OdpStyles, face: *const c_char) -> *const c_char;
    fn odp_styles_style_list(styles: *const OdpStyles, family: *const c_char, name: *const c_char) -> *const OdpList;
    fn odp_styles_page_size(styles: *const OdpStyles, master: *const c_char, width: *mut f64, height: *mut f64) -> Gboolean;
    fn odp_cascade_add(c: *mut OdpCascade, styles: *const OdpStyles, family: *const c_char, name: *const c_char);
    fn odp_cascade_add_default(c: *mut OdpCascade, styles: *const OdpStyles, family: *const c_char);
    fn odp_cascade_get(c: *const OdpCascade, key: *const c_char) -> *const c_char;
    fn odp_cascade_get_explicit(c: *const OdpCascade, key: *const c_char) -> *const c_char;
    fn odp_geometry_viewbox(value: *const c_char, box_: *mut f64) -> Gboolean;
    fn odp_geometry_svg_path(d: *const c_char, min_x: f64, min_y: f64) -> *mut GArray;
    fn odp_geometry_points(points: *const c_char, min_x: f64, min_y: f64, close: Gboolean) -> *mut GArray;
    fn odp_geometry_enhanced(g: *const OdpEnhanced) -> *mut GArray;
    fn odp_text_paragraphs(ctx: *const OdpTextContext, container: *const OdpNode, out: *mut GPtrArray);
    fn odp_text_table(ctx: *const OdpTextContext, table: *const OdpNode, width: f64, height: f64) -> *mut c_void;
    fn slide_deck_new(width: f64, height: f64) -> *mut SlideDeck;
    fn slide_deck_free(deck: *mut SlideDeck);
    fn slide_deck_preview(deck: *const SlideDeck, title: *const c_char, subtitle: *const c_char, max_drawn: c_uint, zoom: f64) -> *mut PreviewDoc;
    fn slide_new() -> *mut Slide;
    fn slide_shape_new() -> *mut SlideShape;
    fn slide_shape_free(shape: *mut SlideShape);
    fn g_hash_table_contains(table: *mut GHashTable, key: *const c_void) -> Gboolean;
    fn g_bytes_ref(bytes: *mut c_void) -> *mut c_void;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_date_time_new_now_local() -> *mut glib::GDateTime;
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
    fn g_date_time_unref(datetime: *mut glib::GDateTime);
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

struct Reader {
    zip: *mut ZipReader,
    styles: *mut OdpStyles,
    deck: *mut SlideDeck,
    pictures: HashMap<Vec<u8>, *mut c_void>, // href -> GBytes (NULL: unreadable)
    decls: HashMap<Vec<u8>, CString>,        // "footer/name", "date-time/name", "header/name" -> text
    picture_pages: c_uint,                   // pages whose pictures are read
    // Current page
    page_index: c_uint,
    master_name: *const c_char,
    master: *const OdpNode,
    in_master: bool,
    show_footer: bool,
    show_date_time: bool,
    show_header: bool,
    show_page_number: bool,
    footer: *const c_char,
    date_time: *const c_char,
    header: *const c_char,
    slide: *mut Slide,
}

unsafe fn is(n: *const OdpNode, name: &CStr) -> bool {
    odp_node_is(n, name.as_ptr()) != 0
}

unsafe fn attr(n: *const OdpNode, name: &CStr) -> *const c_char {
    odp_node_attr(n, name.as_ptr())
}

unsafe fn attr_bytes<'a>(n: *const OdpNode, name: &CStr) -> Option<&'a [u8]> {
    cstr(attr(n, name))
}

unsafe fn children<'a>(n: *const OdpNode) -> &'a [*mut OdpNode] {
    glib::ptr_array_items::<OdpNode>((*n).children)
}

unsafe fn get(c: &OdpCascade, key: &CStr) -> *const c_char {
    odp_cascade_get(c, key.as_ptr())
}

unsafe fn get_bytes<'a>(c: &OdpCascade, key: &CStr) -> Option<&'a [u8]> {
    cstr(get(c, key))
}

fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len()).position(|w| w == needle)
}

// ---- Pictures ----

unsafe fn picture(r: &mut Reader, href: Option<&[u8]>) -> *mut c_void {
    let Some(mut href) = href else {
        return null_mut();
    };
    if find(href, b"://").is_some() || r.page_index >= r.picture_pages {
        return null_mut();
    }
    while href.starts_with(b"./") {
        href = &href[2..];
    }
    let b = match r.pictures.get(href) {
        Some(&b) => b,
        None => {
            let h = cstring(href);
            let b = if zip_reader_has(r.zip, h.as_ptr()) != 0 { zip_reader_read(r.zip, h.as_ptr(), MAX_PICTURE, null_mut()) } else { null_mut() };
            r.pictures.insert(href.to_vec(), b);
            b
        }
    };
    if b.is_null() {
        null_mut()
    } else {
        g_bytes_ref(b)
    }
}

/// Pictures cairo cannot draw through gdk-pixbuf (metafiles)
fn drawable_picture(href: Option<&[u8]>) -> bool {
    let Some(href) = href else {
        return false;
    };
    match href.iter().rposition(|&c| c == b'.') {
        None => true,
        Some(dot) => ![&b".svm"[..], b".wmf", b".emf", b".pdf"].iter().any(|e| href[dot..].eq_ignore_ascii_case(e)),
    }
}

/// The picture of a frame: a raster image before an SVG one, never a metafile
unsafe fn frame_picture<'a>(frame: *const OdpNode) -> Option<&'a [u8]> {
    let mut svg = None;
    for &n in children(frame) {
        let href = if is(n, c"draw:image") { attr_bytes(n, c"xlink:href") } else { None };
        if !drawable_picture(href) {
            continue;
        }
        let href = href?;
        if href.ends_with(b".svg") || href.ends_with(b".SVG") {
            if svg.is_none() {
                svg = Some(href);
            }
            continue;
        }
        return Some(href);
    }
    svg
}

// ---- Geometry ----

/// x' = a x + c y + e, y' = b x + d y + f
#[derive(Clone, Copy)]
struct Matrix {
    a: f64,
    b: f64,
    c: f64,
    d: f64,
    e: f64,
    f: f64,
}

const IDENTITY: Matrix = Matrix { a: 1.0, b: 0.0, c: 0.0, d: 1.0, e: 0.0, f: 0.0 };

fn matrix_then(m: &mut Matrix, op: &Matrix) {
    *m = Matrix {
        a: op.a * m.a + op.c * m.b,
        b: op.b * m.a + op.d * m.b,
        c: op.a * m.c + op.c * m.d,
        d: op.b * m.c + op.d * m.d,
        e: op.a * m.e + op.c * m.f + op.e,
        f: op.b * m.e + op.d * m.f + op.f,
    };
}

fn matrix_apply(m: &Matrix, x: f64, y: f64) -> (f64, f64) {
    (m.a * x + m.c * y + m.e, m.b * x + m.d * y + m.f)
}

/// Arguments of a transform operation at t[*p..]: up to 6 values, lengths
/// in points
fn transform_args(t: &[u8], p: &mut usize, v: &mut [f64; 6]) -> usize {
    let at = |i: usize| t.get(i).copied().unwrap_or(0);
    let mut s = *p;
    while at(s) == b' ' {
        s += 1;
    }
    if at(s) != b'(' {
        return 0;
    }
    s += 1;
    let mut n = 0;
    while at(s) != 0 && at(s) != b')' && n < 6 {
        while at(s) == b' ' || at(s) == b',' {
            s += 1;
        }
        let (x, read) = glib::ascii_strtod(&t[s.min(t.len())..]);
        if read == 0 {
            break;
        }
        let unit = s + read;
        let mut end = unit;
        while at(end).is_ascii_alphabetic() {
            end += 1;
        }
        v[n] = if unit != end {
            let token = cstring(&t[s..end]);
            // SAFETY: a C string
            unsafe { odp_length(token.as_ptr(), x) }
        } else {
            x
        };
        n += 1;
        s = end;
        while at(s) == b' ' || at(s) == b',' {
            s += 1;
        }
    }
    while at(s) != 0 && at(s) != b')' {
        s += 1;
    }
    if at(s) == b')' {
        s += 1;
    }
    *p = s;
    n
}

/// draw:transform applied after m, operations in their written order
fn parse_transform(t: &[u8], m: &mut Matrix) {
    let at = |i: usize| t.get(i).copied().unwrap_or(0);
    let mut p = 0;
    while at(p) != 0 {
        while at(p) == b' ' || at(p) == b',' {
            p += 1;
        }
        let name_start = p;
        while at(p).is_ascii_alphabetic() {
            p += 1;
        }
        let name = &t[name_start..p];
        if name.is_empty() {
            break;
        }
        let mut v = [0.0; 6];
        let n = transform_args(t, &mut p, &mut v);
        let mut op = IDENTITY;
        if name == b"rotate" && n >= 1 {
            // Radians, counter-clockwise on the screen
            op.a = v[0].cos();
            op.b = -v[0].sin();
            op.c = v[0].sin();
            op.d = v[0].cos();
        } else if name == b"translate" && n >= 1 {
            op.e = v[0];
            op.f = if n >= 2 { v[1] } else { 0.0 };
        } else if name == b"scale" && n >= 1 {
            op.a = v[0];
            op.d = if n >= 2 { v[1] } else { v[0] };
        } else if name == b"matrix" && n == 6 {
            op = Matrix { a: v[0], b: v[1], c: v[2], d: v[3], e: v[4], f: v[5] };
        } else if name == b"skew" {
            continue;
        }
        matrix_then(m, &op);
    }
}

/// Box of a shape from svg:x/y/width/height and draw:transform; false if it
/// has no size
unsafe fn shape_box(n: *const OdpNode, s: &mut SlideShape) -> bool {
    let width = attr(n, c"svg:width");
    let height = attr(n, c"svg:height");
    if width.is_null() || height.is_null() {
        return false;
    }
    let (w, h) = (odp_length(width, 0.0), odp_length(height, 0.0));
    let mut m = Matrix { e: odp_length(attr(n, c"svg:x"), 0.0), f: odp_length(attr(n, c"svg:y"), 0.0), ..IDENTITY };
    if let Some(t) = attr_bytes(n, c"draw:transform") {
        parse_transform(t, &mut m);
    }
    let (cx, cy) = matrix_apply(&m, w / 2.0, h / 2.0);
    let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
    s.w = w * sx;
    s.h = h * sy;
    s.x = cx - s.w / 2.0;
    s.y = cy - s.h / 2.0;
    s.rotation = m.b.atan2(m.a) * 180.0 / std::f64::consts::PI;
    if s.rotation.abs() < 1e-6 {
        s.rotation = 0.0;
    }
    if m.a * m.d - m.b * m.c < 0.0 {
        s.flip_v = (s.flip_v == 0) as Gboolean;
    }
    true
}

/// MIN() of two doubles as the C macro compares
fn min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

unsafe fn line_box(n: *const OdpNode, s: &mut SlideShape) {
    let len = |k: &CStr| odp_length(attr(n, k), 0.0);
    let (mut x1, mut y1, mut x2, mut y2) = (len(c"svg:x1"), len(c"svg:y1"), len(c"svg:x2"), len(c"svg:y2"));
    if let Some(t) = attr_bytes(n, c"draw:transform") {
        let mut m = IDENTITY;
        parse_transform(t, &mut m);
        (x1, y1) = matrix_apply(&m, x1, y1);
        (x2, y2) = matrix_apply(&m, x2, y2);
    }
    s.geometry = GEOM_LINE;
    s.x = min(x1, x2);
    s.y = min(y1, y2);
    s.w = (x2 - x1).abs();
    s.h = (y2 - y1).abs();
    s.flip_h = (x2 < x1) as Gboolean;
    s.flip_v = (y2 < y1) as Gboolean;
}

fn set_path(s: &mut SlideShape, steps: *mut GArray, w: f64, h: f64) {
    if steps.is_null() {
        return;
    }
    s.geometry = GEOM_PATH;
    s.path = steps;
    s.path_w = if w > 0.0 { w } else { 1.0 };
    s.path_h = if h > 0.0 { h } else { 1.0 };
}

/// Path of a polygon, polyline or path element in its viewBox
unsafe fn viewbox_path(n: *const OdpNode, s: &mut SlideShape) {
    let mut b = [0.0f64; 4];
    if odp_geometry_viewbox(attr(n, c"svg:viewBox"), b.as_mut_ptr()) == 0 {
        b = [0.0, 0.0, s.w, s.h];
    }
    let steps = if is(n, c"draw:path") { odp_geometry_svg_path(attr(n, c"svg:d"), b[0], b[1]) } else { odp_geometry_points(attr(n, c"draw:points"), b[0], b[1], is(n, c"draw:polygon") as Gboolean) };
    set_path(s, steps, b[2], b[3]);
}

/// Whether a path is closed: open paths are not filled
unsafe fn path_closed(s: &SlideShape) -> bool {
    s.path.is_null() || glib::array_items::<SlidePathStep>(s.path).iter().any(|st| st.op == PATH_CLOSE)
}

unsafe fn custom_geometry(geo: *const OdpNode, s: &mut SlideShape) {
    if geo.is_null() {
        return;
    }
    if attr_bytes(geo, c"draw:mirror-horizontal") == Some(b"true") {
        s.flip_h = (s.flip_h == 0) as Gboolean;
    }
    if attr_bytes(geo, c"draw:mirror-vertical") == Some(b"true") {
        s.flip_v = (s.flip_v == 0) as Gboolean;
    }
    let kind = attr_bytes(geo, c"draw:type");
    if matches!(kind, Some(b"rectangle" | b"ooxml-rect")) {
        return;
    }
    if matches!(kind, Some(b"ellipse" | b"ooxml-ellipse")) {
        s.geometry = GEOM_ELLIPSE;
        return;
    }
    let mut names: Vec<*const c_char> = Vec::new();
    let mut formulas: Vec<*const c_char> = Vec::new();
    for &eq in children(geo) {
        if names.len() as u32 >= MAX_EQUATIONS {
            break;
        }
        if is(eq, c"draw:equation") {
            names.push(attr(eq, c"draw:name"));
            formulas.push(attr(eq, c"draw:formula"));
        }
    }
    let mut g = OdpEnhanced {
        path: attr(geo, c"draw:enhanced-path"),
        modifiers: attr(geo, c"draw:modifiers"),
        eq_names: if names.is_empty() { null() } else { names.as_ptr() },
        eq_formulas: if formulas.is_empty() { null() } else { formulas.as_ptr() },
        n_equations: names.len() as c_uint,
        box_: [0.0, 0.0, 21600.0, 21600.0],
        width: s.w,
        height: s.h,
    };
    let mut b = [0.0f64; 4];
    if odp_geometry_viewbox(attr(geo, c"svg:viewBox"), b.as_mut_ptr()) != 0 {
        g.box_ = b;
    }
    let steps = odp_geometry_enhanced(&g);
    if !steps.is_null() {
        set_path(s, steps, g.box_[2], g.box_[3]);
    } else if let Some(kind) = kind {
        // No path: the shapes the model knows
        const TYPES: [(&[u8], c_int); 12] = [
            (b"round-rectangle", 1),
            (b"isosceles-triangle", 4),
            (b"right-triangle", 5),
            (b"diamond", 6),
            (b"parallelogram", 7),
            (b"hexagon", 8),
            (b"right-arrow", 9),
            (b"left-arrow", 10),
            (b"up-arrow", 11),
            (b"down-arrow", 12),
            (b"chevron", 13),
            (b"pentagon-right", 14),
        ];
        if let Some(&(_, geometry)) = TYPES.iter().find(|t| t.0 == kind) {
            s.geometry = geometry;
        }
    }
}

// ---- Fill and outline ----

struct Fill {
    color: u32,
    end: u32, // gradient, NO_COLOR: solid
    angle: f64,
    picture: *mut c_void,
    tile_w: f64, // repeated picture
    tile_h: f64,
}

/// Colour, gradient or picture of a fill described by a cascade; None if it
/// sets no fill. frame: frames and pages have no fill by default.
unsafe fn read_fill(r: &mut Reader, c: &OdpCascade, frame: bool) -> Option<Fill> {
    let mut out = Fill { color: NO_COLOR, end: NO_COLOR, angle: 0.0, picture: null_mut(), tile_w: 0.0, tile_h: 0.0 };
    let fill_color = get(c, c"draw:fill-color");
    let fill = match get_bytes(c, c"draw:fill") {
        Some(f) => f,
        None if frame || fill_color.is_null() => return None,
        None => b"solid",
    };
    match fill {
        b"solid" => {
            out.color = odp_color(fill_color, DEFAULT_FILL);
            Some(out)
        }
        b"gradient" => {
            let name = get(c, c"draw:fill-gradient-name");
            let g = if name.is_null() { null_mut() } else { glib::g_hash_table_lookup((*r.styles).gradients, name.cast()) }.cast::<OdpGradient>();
            if g.is_null() {
                out.color = odp_color(fill_color, DEFAULT_FILL);
                return Some(out);
            }
            let g = &*g;
            if g.radial != 0 {
                // Drawn as the average of its colours
                let avg = |shift: u32| ((((g.start >> shift) & 0xFF) + ((g.end >> shift) & 0xFF)) / 2) << shift;
                out.color = avg(16) | avg(8) | avg(0);
                return Some(out);
            }
            // Axial: from the edge to the middle colour, on half the length
            out.color = g.start;
            out.end = g.end;
            out.angle = 90.0 - g.angle;
            Some(out)
        }
        b"bitmap" => {
            let name = get(c, c"draw:fill-image-name");
            let href = if name.is_null() { None } else { cstr(glib::g_hash_table_lookup((*r.styles).images, name.cast()).cast::<c_char>()) };
            out.picture = if drawable_picture(href) { picture(r, href) } else { null_mut() };
            if get_bytes(c, c"style:repeat") == Some(b"repeat") {
                out.tile_w = odp_length(get(c, c"draw:fill-image-width"), 0.0);
                out.tile_h = odp_length(get(c, c"draw:fill-image-height"), 0.0);
            }
            (!out.picture.is_null()).then_some(out)
        }
        b"hatch" if get_bytes(c, c"draw:fill-hatch-solid") == Some(b"true") => {
            out.color = odp_color(fill_color, DEFAULT_FILL);
            Some(out)
        }
        _ => None,
    }
}

fn clamp01(x: f64) -> f64 {
    if x > 1.0 {
        1.0
    } else if x < 0.0 {
        0.0
    } else {
        x
    }
}

unsafe fn apply_graphic(r: &mut Reader, c: &OdpCascade, s: &mut SlideShape, frame: bool) {
    if let Some(fill) = read_fill(r, c, frame) {
        if !fill.picture.is_null() {
            if s.picture.is_null() {
                s.picture = fill.picture;
                s.picture_tile_w = fill.tile_w;
                s.picture_tile_h = fill.tile_h;
            } else {
                g_bytes_unref(fill.picture);
            }
        } else {
            s.fill = fill.color;
            s.fill_end = fill.end;
            s.gradient_angle = fill.angle;
        }
    }
    let opacity = odp_percent(get(c, c"draw:opacity"));
    if opacity >= 0.0 {
        s.fill_opacity = clamp01(opacity);
    }
    let stroke = get_bytes(c, c"draw:stroke");
    if stroke.map_or(!frame, |st| st != b"none") {
        s.line = odp_color(get(c, c"svg:stroke-color"), DEFAULT_LINE);
        s.line_dashed = (stroke == Some(b"dash")) as Gboolean;
        let w = odp_length(get(c, c"svg:stroke-width"), 0.0);
        s.line_width = if w > 0.5 { w } else { 0.5 };
        let line_opacity = odp_percent(get(c, c"svg:stroke-opacity"));
        if line_opacity >= 0.0 {
            s.line_opacity = clamp01(line_opacity);
        }
    }
    if get_bytes(c, c"draw:shadow") == Some(b"visible") {
        s.shadow = odp_color(get(c, c"draw:shadow-color"), 0x808080);
        s.shadow_dx = odp_length(get(c, c"draw:shadow-offset-x"), 0.2 * CM);
        s.shadow_dy = odp_length(get(c, c"draw:shadow-offset-y"), 0.2 * CM);
        let opacity_shadow = odp_percent(get(c, c"draw:shadow-opacity"));
        s.shadow_opacity = if opacity_shadow >= 0.0 { opacity_shadow } else { 1.0 };
    }
    let padding = get(c, c"fo:padding");
    s.inset_left = odp_length(get(c, c"fo:padding-left"), odp_length(padding, 0.25 * CM));
    s.inset_right = odp_length(get(c, c"fo:padding-right"), odp_length(padding, 0.25 * CM));
    s.inset_top = odp_length(get(c, c"fo:padding-top"), odp_length(padding, 0.125 * CM));
    s.inset_bottom = odp_length(get(c, c"fo:padding-bottom"), odp_length(padding, 0.125 * CM));
    s.anchor = match get_bytes(c, c"draw:textarea-vertical-align") {
        Some(b"middle") => ANCHOR_MIDDLE,
        Some(b"bottom") => ANCHOR_BOTTOM,
        _ => ANCHOR_TOP,
    };
    if !frame {
        // Only an explicit setting: the default style says no-wrap
        s.no_wrap = (cstr(odp_cascade_get_explicit(c, c"fo:wrap-option".as_ptr())) == Some(b"no-wrap")) as Gboolean;
    }
    let fit = get_bytes(c, c"draw:fit-to-size");
    s.shrink_to_fit = (get_bytes(c, c"style:shrink-to-fit") == Some(b"true") || fit == Some(b"shrink-to-fit") || fit == Some(b"autofit")) as Gboolean;
}

// ---- Shapes ----

unsafe fn shape_class<'a>(n: *const OdpNode) -> Option<&'a [u8]> {
    attr_bytes(n, c"presentation:class")
}

/// Styles of a shape: its text style, its presentation or graphic style,
/// then the defaults
unsafe fn shape_cascade(r: &Reader, n: *const OdpNode) -> OdpCascade {
    let mut c = OdpCascade::new();
    let st = r.styles;
    odp_cascade_add(&mut c, st, c"paragraph".as_ptr(), attr(n, c"draw:text-style-name"));
    let pres = attr(n, c"presentation:style-name");
    if !pres.is_null() {
        odp_cascade_add(&mut c, st, c"presentation".as_ptr(), pres);
    } else if let (Some(cls), Some(master)) = (shape_class(n), cstr(r.master_name)) {
        // No style: the master's style of the class
        let cls: &[u8] = if cls == b"outline" { b"outline1" } else { cls };
        let name = cstring(&[master, b"-", cls].concat());
        odp_cascade_add(&mut c, st, c"presentation".as_ptr(), name.as_ptr());
    }
    odp_cascade_add(&mut c, st, c"graphic".as_ptr(), attr(n, c"draw:style-name"));
    odp_cascade_add_default(&mut c, st, c"graphic".as_ptr());
    odp_cascade_add_default(&mut c, st, c"paragraph".as_ptr());
    c
}

/// The master's frame of a presentation class, NULL if none
unsafe fn master_frame(r: &Reader, cls: Option<&[u8]>) -> *const OdpNode {
    let Some(cls) = cls.filter(|_| !r.master.is_null()) else {
        return null();
    };
    let alt: Option<&[u8]> = match cls {
        b"subtitle" => Some(b"outline"),
        b"outline" => Some(b"subtitle"),
        _ => None,
    };
    let mut found: *const OdpNode = null();
    for &n in children(r.master) {
        let Some(c) = shape_class(n) else {
            continue;
        };
        if c == cls {
            return n;
        }
        if found.is_null() && alt == Some(c) {
            found = n;
        }
    }
    found
}

/// Box of a frame without its own: the master's frame, or Impress' layout
unsafe fn placeholder_box(r: &Reader, n: *const OdpNode, s: &mut SlideShape) {
    let m = master_frame(r, shape_class(n));
    if !m.is_null() && shape_box(m, s) {
        return;
    }
    let (w, h) = ((*r.deck).width, (*r.deck).height);
    let title = shape_class(n) == Some(b"title");
    s.x = 0.05 * w;
    s.w = 0.9 * w;
    s.y = if title { 0.04 * h } else { 0.25 * h };
    s.h = if title { 0.17 * h } else { 0.68 * h };
}

unsafe fn text_background(r: &Reader, s: &SlideShape) -> u32 {
    if s.fill != NO_COLOR && s.fill_opacity >= 0.5 {
        s.fill
    } else {
        (*r.slide).background
    }
}

unsafe fn text_context(r: &Reader, c: &OdpCascade, s: &SlideShape) -> OdpTextContext {
    OdpTextContext { styles: r.styles, base: *c, outline_prefix: null(), list: null(), page_number: r.page_index + 1, footer: r.footer, date_time: r.date_time, header: r.header, background: text_background(r, s), default_size: 0.0 }
}

unsafe fn shape_text(r: &Reader, n: *const OdpNode, c: &OdpCascade, s: &mut SlideShape, container: *const OdpNode) {
    let mut ctx = text_context(r, c, s);
    let cls = shape_class(n);
    let mut prefix = None;
    if cls == Some(b"outline") {
        if let Some(master) = cstr(r.master_name) {
            let p = cstring(&[master, b"-outline"].concat());
            ctx.outline_prefix = p.as_ptr();
            prefix = Some(p);
        }
    }
    ctx.list = odp_styles_style_list(r.styles, c"presentation".as_ptr(), attr(n, c"presentation:style-name"));
    if ctx.list.is_null() {
        ctx.list = odp_styles_style_list(r.styles, c"graphic".as_ptr(), attr(n, c"draw:style-name"));
    }
    // Sizes of Impress' default styles when the file has none
    let body = cls == Some(b"outline") || cls == Some(b"subtitle");
    ctx.default_size = if cls == Some(b"title") {
        44.0
    } else if body {
        32.0
    } else {
        18.0
    };
    odp_text_paragraphs(&ctx, container, s.paragraphs);
    drop(prefix);
}

unsafe fn frame_shape(r: &mut Reader, n: *const OdpNode) -> *mut SlideShape {
    let sp = slide_shape_new();
    let s = &mut *sp;
    if !shape_box(n, s) {
        placeholder_box(r, n, s);
    }
    let c = shape_cascade(r, n);
    apply_graphic(r, &c, s, true);
    let text_box = odp_node_child(n, c"draw:text-box".as_ptr());
    let table = odp_node_child(n, c"table:table".as_ptr());
    if !table.is_null() {
        // A table paints its cells, not the frame
        s.fill = NO_COLOR;
        s.line = NO_COLOR;
        s.shadow = NO_COLOR;
        if !s.picture.is_null() {
            g_bytes_unref(s.picture);
            s.picture = null_mut();
        }
        let ctx = text_context(r, &c, s);
        s.table = odp_text_table(&ctx, table, s.w, s.h);
    } else if !text_box.is_null() {
        shape_text(r, n, &c, s, text_box);
    } else {
        let href = frame_picture(n);
        let pic = if href.is_some() { picture(r, href) } else { null_mut() };
        if !pic.is_null() {
            if !s.picture.is_null() {
                g_bytes_unref(s.picture);
            }
            s.picture = pic;
        }
    }
    sp
}

unsafe fn drawing_shape(r: &mut Reader, n: *const OdpNode) -> *mut SlideShape {
    let sp = slide_shape_new();
    let s = &mut *sp;
    let line = is(n, c"draw:line") || is(n, c"draw:connector");
    if line {
        line_box(n, s);
    } else if !shape_box(n, s) {
        slide_shape_free(sp);
        return null_mut();
    }
    if is(n, c"draw:ellipse") || is(n, c"draw:circle") {
        s.geometry = GEOM_ELLIPSE;
    } else if is(n, c"draw:rect") && !attr(n, c"draw:corner-radius").is_null() && odp_length(attr(n, c"draw:corner-radius"), 0.0) > 0.0 {
        s.geometry = GEOM_ROUND_RECT;
    } else if is(n, c"draw:polygon") || is(n, c"draw:polyline") || is(n, c"draw:path") {
        viewbox_path(n, s);
    } else if is(n, c"draw:custom-shape") {
        custom_geometry(odp_node_child(n, c"draw:enhanced-geometry".as_ptr()), s);
    }
    let c = shape_cascade(r, n);
    apply_graphic(r, &c, s, false);
    if line || is(n, c"draw:polyline") || (is(n, c"draw:path") && !path_closed(s)) {
        s.fill = NO_COLOR;
        if !s.picture.is_null() {
            g_bytes_unref(s.picture);
            s.picture = null_mut();
        }
    }
    shape_text(r, n, &c, s, n);
    sp
}

fn field_hidden(r: &Reader, cls: Option<&[u8]>) -> bool {
    match cls {
        Some(b"footer") => !r.show_footer,
        Some(b"date-time") => !r.show_date_time,
        Some(b"header") => !r.show_header,
        Some(b"page-number") => !r.show_page_number,
        _ => false,
    }
}

const DRAWINGS: [&CStr; 10] = [c"draw:rect", c"draw:ellipse", c"draw:circle", c"draw:line", c"draw:connector", c"draw:polygon", c"draw:polyline", c"draw:path", c"draw:custom-shape", c"draw:caption"];

unsafe fn add_shape(r: &mut Reader, n: *const OdpNode, depth: c_int) {
    if (*(*r.slide).shapes).len >= MAX_SHAPES || (*n).name.is_null() {
        return;
    }
    if is(n, c"draw:g") || is(n, c"draw:a") {
        if depth < MAX_GROUP_DEPTH {
            add_shapes(r, n, depth + 1);
        }
        return;
    }
    // Placeholders show nothing in a slide show; a master's fields only
    // when the page shows them
    if attr_bytes(n, c"presentation:placeholder") == Some(b"true") {
        return;
    }
    if r.in_master && field_hidden(r, shape_class(n)) {
        return;
    }
    let s = if is(n, c"draw:frame") {
        frame_shape(r, n)
    } else if DRAWINGS.iter().any(|d| is(n, d)) {
        drawing_shape(r, n)
    } else {
        null_mut()
    };
    if !s.is_null() {
        glib::g_ptr_array_add((*r.slide).shapes, s.cast());
    }
}

unsafe fn add_shapes(r: &mut Reader, parent: *const OdpNode, depth: c_int) {
    for &n in children(parent) {
        add_shape(r, n, depth);
    }
}

// ---- Pages ----

unsafe fn page_background(r: &mut Reader, slide: *mut Slide, page: *const OdpNode) {
    let mut c = OdpCascade::new();
    odp_cascade_add(&mut c, r.styles, c"drawing-page".as_ptr(), attr(page, c"draw:style-name"));
    let kind = get_bytes(&c, c"draw:fill");
    if (kind.is_none() || kind == Some(b"none")) && get_bytes(&c, c"presentation:background-visible") != Some(b"false") {
        c.n = 0;
        odp_cascade_add(&mut c, r.styles, c"drawing-page".as_ptr(), attr(r.master, c"draw:style-name"));
    }
    if let Some(fill) = read_fill(r, &c, true) {
        let slide = &mut *slide;
        if !fill.picture.is_null() {
            slide.background_picture = fill.picture;
            slide.background_tile_w = fill.tile_w;
            slide.background_tile_h = fill.tile_h;
        } else {
            slide.background = fill.color;
            slide.background_end = fill.end;
        }
    }
}

/// Whether the page (or its master) shows a field; default otherwise
unsafe fn page_shows(r: &Reader, page: *const OdpNode, key: &CStr, fallback: bool) -> bool {
    let mut c = OdpCascade::new();
    odp_cascade_add(&mut c, r.styles, c"drawing-page".as_ptr(), attr(page, c"draw:style-name"));
    odp_cascade_add(&mut c, r.styles, c"drawing-page".as_ptr(), attr(r.master, c"draw:style-name"));
    get_bytes(&c, key).map_or(fallback, |v| v == b"true")
}

unsafe fn read_decls(r: &mut Reader, presentation: *const OdpNode) {
    for &n in children(presentation) {
        let kind: &[u8] = if is(n, c"presentation:footer-decl") {
            b"footer"
        } else if is(n, c"presentation:header-decl") {
            b"header"
        } else if is(n, c"presentation:date-time-decl") {
            b"date-time"
        } else {
            continue;
        };
        let Some(name) = attr_bytes(n, c"presentation:name") else {
            continue;
        };
        let text = if kind == b"date-time" && attr_bytes(n, c"presentation:source") != Some(b"fixed") {
            let now = g_date_time_new_now_local();
            let t = glib::take(g_date_time_format(now, c"%x".as_ptr()));
            g_date_time_unref(now);
            t
        } else {
            glib::take(odp_node_text(n))
        };
        r.decls.insert([kind, b"/", name].concat(), cstring(&text.unwrap_or_default()));
    }
}

fn decl(r: &Reader, kind: &[u8], name: Option<&[u8]>) -> *const c_char {
    name.and_then(|n| r.decls.get(&[kind, b"/", n].concat())).map_or(null(), |t| t.as_ptr())
}

/// Text of a frame's text box (empty: None)
unsafe fn box_text(n: *const OdpNode) -> Option<Vec<u8>> {
    glib::take(odp_node_text(odp_node_child(n, c"draw:text-box".as_ptr()))).filter(|t| !t.is_empty())
}

unsafe fn page_notes(page: *const OdpNode) -> *mut c_char {
    let notes = odp_node_child(page, c"presentation:notes".as_ptr());
    if notes.is_null() {
        return null_mut();
    }
    let mut out = Vec::new();
    for &n in children(notes) {
        if is(n, c"draw:frame") && shape_class(n).map_or(true, |c| c == b"notes") {
            if let Some(text) = box_text(n) {
                if !out.is_empty() {
                    out.push(b'\n');
                }
                out.extend_from_slice(&text);
            }
        }
    }
    if out.is_empty() {
        null_mut()
    } else {
        glib::strdup(&out)
    }
}

unsafe fn page_title(page: *const OdpNode) -> *mut c_char {
    for &n in children(page) {
        if is(n, c"draw:frame") && shape_class(n) == Some(b"title") {
            if let Some(text) = box_text(n) {
                return glib::strdup(&text);
            }
        }
    }
    null_mut()
}

unsafe fn read_page(r: &mut Reader, page: *const OdpNode) -> *mut Slide {
    let slide = slide_new();
    r.slide = slide;
    let masters = (*r.styles).masters;
    r.master_name = attr(page, c"draw:master-page-name");
    if r.master_name.is_null() || g_hash_table_contains(masters, r.master_name.cast()) == 0 {
        r.master_name = (*r.styles).first_master;
    }
    r.master = if r.master_name.is_null() { null() } else { glib::g_hash_table_lookup(masters, r.master_name.cast()) as *const OdpNode };
    page_background(r, slide, page);
    r.show_footer = page_shows(r, page, c"presentation:display-footer", true);
    r.show_date_time = page_shows(r, page, c"presentation:display-date-time", true);
    r.show_header = page_shows(r, page, c"presentation:display-header", true);
    r.show_page_number = page_shows(r, page, c"presentation:display-page-number", false);
    r.footer = decl(r, b"footer", attr_bytes(page, c"presentation:use-footer-name"));
    r.date_time = decl(r, b"date-time", attr_bytes(page, c"presentation:use-date-time-name"));
    r.header = decl(r, b"header", attr_bytes(page, c"presentation:use-header-name"));
    if !r.master.is_null() && page_shows(r, page, c"presentation:background-objects-visible", true) {
        r.in_master = true;
        add_shapes(r, r.master, 0);
        r.in_master = false;
    }
    add_shapes(r, page, 0);
    (*slide).title = page_title(page);
    (*slide).notes = page_notes(page);
    slide
}

unsafe fn read_deck(path: *const c_char, picture_pages: c_uint, error: *mut *mut c_void) -> *mut SlideDeck {
    let zip = zip_reader_open(path, error.cast());
    if zip.is_null() {
        return null_mut();
    }
    if zip_reader_has(zip, c"content.xml".as_ptr()) == 0 {
        zip_reader_free(zip);
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not an OpenDocument file (no content.xml)").as_ptr());
        return null_mut();
    }
    let content = odp_node_parse(zip.cast(), c"content.xml".as_ptr(), MAX_PART, 0, error);
    if content.is_null() {
        zip_reader_free(zip);
        return null_mut();
    }
    let body = odp_node_child(content, c"office:body".as_ptr());
    let presentation = odp_node_child(body, c"office:presentation".as_ptr());
    if presentation.is_null() {
        odp_node_free(content);
        zip_reader_free(zip);
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, tr("not an OpenDocument presentation").as_ptr());
        return null_mut();
    }
    let styles_root = odp_node_parse(zip.cast(), c"styles.xml".as_ptr(), MAX_PART, 1, null_mut());
    let mut r = Reader {
        zip,
        styles: odp_styles_new(),
        deck: null_mut(),
        pictures: HashMap::new(),
        decls: HashMap::new(),
        picture_pages,
        page_index: 0,
        master_name: null(),
        master: null(),
        in_master: false,
        show_footer: false,
        show_date_time: false,
        show_header: false,
        show_page_number: false,
        footer: null(),
        date_time: null(),
        header: null(),
        slide: null_mut(),
    };
    odp_styles_add(r.styles, styles_root);
    odp_styles_add(r.styles, content);
    read_decls(&mut r, presentation);

    // Page size of the first page's master
    let first = odp_node_child(presentation, c"draw:page".as_ptr());
    let master = attr(first, c"draw:master-page-name");
    let (mut width, mut height) = (28.0 * CM, 15.75 * CM);
    if odp_styles_page_size(r.styles, master, &mut width, &mut height) == 0 {
        odp_styles_page_size(r.styles, (*r.styles).first_master, &mut width, &mut height);
    }
    r.deck = slide_deck_new(width, height);
    let mut defaults = OdpCascade::new();
    odp_cascade_add_default(&mut defaults, r.styles, c"graphic".as_ptr());
    let face = get(&defaults, c"style:font-name");
    let family = odp_styles_font(r.styles, face);
    (*r.deck).font = if family.is_null() { odp_first_family(get(&defaults, c"fo:font-family")) } else { glib::g_strdup(family) };

    let slides = (*r.deck).slides;
    for &page in children(presentation) {
        if (*slides).len >= MAX_SLIDES {
            break;
        }
        if !is(page, c"draw:page") {
            continue;
        }
        r.page_index = (*slides).len;
        let slide = read_page(&mut r, page);
        glib::g_ptr_array_add(slides, slide.cast());
    }
    let deck = r.deck;
    for (_, b) in r.pictures.drain() {
        if !b.is_null() {
            g_bytes_unref(b);
        }
    }
    odp_styles_free(r.styles);
    odp_node_free(styles_root);
    odp_node_free(content);
    zip_reader_free(zip);
    deck
}

/// # Safety
/// `path` is a C string, `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn odp_read_deck(path: *const c_char, error: *mut *mut c_void) -> *mut SlideDeck {
    read_deck(path, c_uint::MAX, error)
}

/// # Safety
/// `path` is a C string; `name` and `size_text` NULL or C strings;
/// `n_slides` NULL or writable; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn odp_file_preview(path: *const c_char, name: *const c_char, size_text: *const c_char, n_slides: *mut c_uint, zoom: f64, max_drawn: c_uint, error: *mut *mut c_void) -> *mut PreviewDoc {
    // Pictures of the slides drawn only
    let deck = read_deck(path, max_drawn, error);
    if deck.is_null() {
        return null_mut();
    }
    let n = (*(*deck).slides).len;
    if !n_slides.is_null() {
        *n_slides = n;
    }
    let mut subtitle = tr("OpenDocument presentation").into_bytes();
    subtitle.extend_from_slice(" · ".as_bytes());
    subtitle.extend(glib::printf_u(&ntr("%u slide", "%u slides", n as u64), &[n]));
    if let Some(s) = cstr(size_text) {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(s);
    }
    let title = if name.is_null() { c"".as_ptr() } else { name };
    let subtitle = cstring(&subtitle);
    let doc = slide_deck_preview(deck, title, subtitle.as_ptr(), max_drawn, zoom);
    slide_deck_free(deck);
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matrices() {
        let mut m = Matrix { e: 10.0, f: 20.0, ..IDENTITY };
        matrix_then(&mut m, &Matrix { a: 2.0, d: 2.0, ..IDENTITY });
        assert_eq!((m.a, m.d, m.e, m.f), (2.0, 2.0, 20.0, 40.0));
        assert_eq!(matrix_apply(&m, 1.0, 1.0), (22.0, 42.0));
    }

    #[test]
    fn pictures() {
        assert!(drawable_picture(Some(b"Pictures/a.png")));
        assert!(!drawable_picture(Some(b"Pictures/a.SVM")));
        assert!(drawable_picture(Some(b"noext")));
        assert!(!drawable_picture(None));
    }
}

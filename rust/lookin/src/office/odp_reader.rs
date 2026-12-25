//! OpenDocument presentations drawn like Impress (office/odp_reader.rs):
//! the pages read into the slide model of slide_render, with the trees
//! and styles of odp_styles.

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::office::odp_geometry::{
    odp_geometry_enhanced, odp_geometry_points, odp_geometry_svg_path, odp_geometry_viewbox, OdpEnhanced,
};
use crate::office::odp_styles::{
    odp_cascade_add, odp_cascade_add_default, odp_cascade_get, odp_cascade_get_explicit, odp_color, odp_first_family,
    odp_length, odp_node_parse, odp_node_text, odp_percent, odp_styles_font, odp_styles_page_size,
    odp_styles_style_list, OdpCascade, OdpNode, OdpStyles,
};
use crate::office::odp_text::{odp_text_paragraphs, odp_text_table, OdpTextContext};
use crate::office::slide_render::{slide_deck_preview, Slide, SlideDeck, SlidePathStep, SlideShape};
use crate::preview::preview_doc::OwnedDoc;
use std::collections::HashMap;
use std::ffi::{c_int, c_uint};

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

struct Reader<'a> {
    zip: &'a ZipReader,
    styles: &'a OdpStyles<'a>,
    deck: SlideDeck,
    pictures: HashMap<Vec<u8>, Option<::glib::Bytes>>, // href -> data (None: unreadable)
    decls: HashMap<Vec<u8>, Vec<u8>>,                  // "footer/name", "date-time/name", "header/name" -> text
    picture_pages: c_uint,                             // pages whose pictures are read
    // Current page
    page_index: c_uint,
    master_name: Option<&'a [u8]>,
    master: Option<&'a OdpNode>,
    in_master: bool,
    show_footer: bool,
    show_date_time: bool,
    show_header: bool,
    show_page_number: bool,
    footer: Option<Vec<u8>>,
    date_time: Option<Vec<u8>>,
    header: Option<Vec<u8>>,
    slide: Slide, // the page being read
}

fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    s.windows(needle.len()).position(|w| w == needle)
}

// ---- Pictures ----

fn picture(r: &mut Reader, href: Option<&[u8]>) -> Option<::glib::Bytes> {
    let mut href = href?;
    if find(href, b"://").is_some() || r.page_index >= r.picture_pages {
        return None;
    }
    while href.starts_with(b"./") {
        href = &href[2..];
    }
    if let Some(b) = r.pictures.get(href) {
        return b.clone();
    }
    // A name stops at a NUL, as the C string it was
    let h = glib::until_nul(href);
    let b = if r.zip.has(h) { r.zip.read(h, MAX_PICTURE).ok().map(::glib::Bytes::from_owned) } else { None };
    r.pictures.insert(href.to_vec(), b.clone());
    b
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
fn frame_picture(frame: &OdpNode) -> Option<&[u8]> {
    let mut svg = None;
    for n in &frame.children {
        let href = if n.is(b"draw:image") { n.attr(b"xlink:href") } else { None };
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
        v[n] = if unit != end { odp_length(Some(&t[s..end]), x) } else { x };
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
fn shape_box(n: &OdpNode, s: &mut SlideShape) -> bool {
    let (Some(width), Some(height)) = (n.attr(b"svg:width"), n.attr(b"svg:height")) else {
        return false;
    };
    let (w, h) = (odp_length(Some(width), 0.0), odp_length(Some(height), 0.0));
    let mut m = Matrix { e: odp_length(n.attr(b"svg:x"), 0.0), f: odp_length(n.attr(b"svg:y"), 0.0), ..IDENTITY };
    if let Some(t) = n.attr(b"draw:transform") {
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
        s.flip_v = !s.flip_v;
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

fn line_box(n: &OdpNode, s: &mut SlideShape) {
    let len = |k: &[u8]| odp_length(n.attr(k), 0.0);
    let (mut x1, mut y1, mut x2, mut y2) = (len(b"svg:x1"), len(b"svg:y1"), len(b"svg:x2"), len(b"svg:y2"));
    if let Some(t) = n.attr(b"draw:transform") {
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
    s.flip_h = x2 < x1;
    s.flip_v = y2 < y1;
}

fn set_path(s: &mut SlideShape, steps: Option<Vec<SlidePathStep>>, w: f64, h: f64) {
    let Some(steps) = steps else { return };
    s.geometry = GEOM_PATH;
    s.path = Some(steps);
    s.path_w = if w > 0.0 { w } else { 1.0 };
    s.path_h = if h > 0.0 { h } else { 1.0 };
}

/// Path of a polygon, polyline or path element in its viewBox
fn viewbox_path(n: &OdpNode, s: &mut SlideShape) {
    let b = odp_geometry_viewbox(n.attr(b"svg:viewBox")).unwrap_or([0.0, 0.0, s.w, s.h]);
    let steps = if n.is(b"draw:path") {
        odp_geometry_svg_path(n.attr(b"svg:d"), b[0], b[1])
    } else {
        odp_geometry_points(n.attr(b"draw:points"), b[0], b[1], n.is(b"draw:polygon"))
    };
    set_path(s, steps, b[2], b[3]);
}

/// Whether a path is closed: open paths are not filled
fn path_closed(s: &SlideShape) -> bool {
    s.path.as_ref().is_none_or(|path| path.iter().any(|st| st.op == PATH_CLOSE))
}

fn custom_geometry(geo: Option<&OdpNode>, s: &mut SlideShape) {
    let Some(geo) = geo else { return };
    if geo.attr(b"draw:mirror-horizontal") == Some(b"true") {
        s.flip_h = !s.flip_h;
    }
    if geo.attr(b"draw:mirror-vertical") == Some(b"true") {
        s.flip_v = !s.flip_v;
    }
    let kind = geo.attr(b"draw:type");
    if matches!(kind, Some(b"rectangle" | b"ooxml-rect")) {
        return;
    }
    if matches!(kind, Some(b"ellipse" | b"ooxml-ellipse")) {
        s.geometry = GEOM_ELLIPSE;
        return;
    }
    let mut names = Vec::new();
    let mut formulas = Vec::new();
    for eq in &geo.children {
        if names.len() as u32 >= MAX_EQUATIONS {
            break;
        }
        if eq.is(b"draw:equation") {
            names.push(eq.attr(b"draw:name"));
            formulas.push(eq.attr(b"draw:formula"));
        }
    }
    let mut g = OdpEnhanced {
        path: geo.attr(b"draw:enhanced-path"),
        modifiers: geo.attr(b"draw:modifiers"),
        eq_names: names,
        eq_formulas: formulas,
        box_: [0.0, 0.0, 21600.0, 21600.0],
        width: s.w,
        height: s.h,
    };
    if let Some(b) = odp_geometry_viewbox(geo.attr(b"svg:viewBox")) {
        g.box_ = b;
    }
    let steps = odp_geometry_enhanced(&g);
    if steps.is_some() {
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
    picture: Option<::glib::Bytes>,
    tile_w: f64, // repeated picture
    tile_h: f64,
}

/// Colour, gradient or picture of a fill described by a cascade; None if it
/// sets no fill. frame: frames and pages have no fill by default.
fn read_fill(r: &mut Reader, c: &OdpCascade, frame: bool) -> Option<Fill> {
    let get = |key: &[u8]| odp_cascade_get(c, key);
    let mut out = Fill { color: NO_COLOR, end: NO_COLOR, angle: 0.0, picture: None, tile_w: 0.0, tile_h: 0.0 };
    let fill_color = get(b"draw:fill-color");
    let fill = match get(b"draw:fill") {
        Some(f) => f,
        None if frame || fill_color.is_none() => return None,
        None => b"solid",
    };
    match fill {
        b"solid" => {
            out.color = odp_color(fill_color, DEFAULT_FILL);
            Some(out)
        }
        b"gradient" => {
            let Some(g) = get(b"draw:fill-gradient-name").and_then(|name| r.styles.gradients.get(name)) else {
                out.color = odp_color(fill_color, DEFAULT_FILL);
                return Some(out);
            };
            if g.radial {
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
            let styles = r.styles;
            let href = get(b"draw:fill-image-name").and_then(|name| styles.images.get(name)).map(Vec::as_slice);
            out.picture = if drawable_picture(href) { picture(r, href) } else { None };
            if get(b"style:repeat") == Some(b"repeat") {
                out.tile_w = odp_length(get(b"draw:fill-image-width"), 0.0);
                out.tile_h = odp_length(get(b"draw:fill-image-height"), 0.0);
            }
            out.picture.is_some().then_some(out)
        }
        b"hatch" if get(b"draw:fill-hatch-solid") == Some(b"true") => {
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

fn apply_graphic(r: &mut Reader, c: &OdpCascade, s: &mut SlideShape, frame: bool) {
    if let Some(fill) = read_fill(r, c, frame) {
        if fill.picture.is_some() {
            if s.picture.is_none() {
                s.picture = fill.picture;
                s.picture_tile_w = fill.tile_w;
                s.picture_tile_h = fill.tile_h;
            }
        } else {
            s.fill = fill.color;
            s.fill_end = fill.end;
            s.gradient_angle = fill.angle;
        }
    }
    let get = |key: &[u8]| odp_cascade_get(c, key);
    let opacity = odp_percent(get(b"draw:opacity"));
    if opacity >= 0.0 {
        s.fill_opacity = clamp01(opacity);
    }
    let stroke = get(b"draw:stroke");
    if stroke.map_or(!frame, |st| st != b"none") {
        s.line = odp_color(get(b"svg:stroke-color"), DEFAULT_LINE);
        s.line_dashed = stroke == Some(b"dash");
        let w = odp_length(get(b"svg:stroke-width"), 0.0);
        s.line_width = if w > 0.5 { w } else { 0.5 };
        let line_opacity = odp_percent(get(b"svg:stroke-opacity"));
        if line_opacity >= 0.0 {
            s.line_opacity = clamp01(line_opacity);
        }
    }
    if get(b"draw:shadow") == Some(b"visible") {
        s.shadow = odp_color(get(b"draw:shadow-color"), 0x808080);
        s.shadow_dx = odp_length(get(b"draw:shadow-offset-x"), 0.2 * CM);
        s.shadow_dy = odp_length(get(b"draw:shadow-offset-y"), 0.2 * CM);
        let opacity_shadow = odp_percent(get(b"draw:shadow-opacity"));
        s.shadow_opacity = if opacity_shadow >= 0.0 { opacity_shadow } else { 1.0 };
    }
    let padding = get(b"fo:padding");
    s.inset_left = odp_length(get(b"fo:padding-left"), odp_length(padding, 0.25 * CM));
    s.inset_right = odp_length(get(b"fo:padding-right"), odp_length(padding, 0.25 * CM));
    s.inset_top = odp_length(get(b"fo:padding-top"), odp_length(padding, 0.125 * CM));
    s.inset_bottom = odp_length(get(b"fo:padding-bottom"), odp_length(padding, 0.125 * CM));
    s.anchor = match get(b"draw:textarea-vertical-align") {
        Some(b"middle") => ANCHOR_MIDDLE,
        Some(b"bottom") => ANCHOR_BOTTOM,
        _ => ANCHOR_TOP,
    };
    if !frame {
        // Only an explicit setting: the default style says no-wrap
        s.no_wrap = odp_cascade_get_explicit(c, b"fo:wrap-option") == Some(b"no-wrap");
    }
    let fit = get(b"draw:fit-to-size");
    s.shrink_to_fit =
        get(b"style:shrink-to-fit") == Some(b"true") || fit == Some(b"shrink-to-fit") || fit == Some(b"autofit");
}

// ---- Shapes ----

fn shape_class(n: &OdpNode) -> Option<&[u8]> {
    n.attr(b"presentation:class")
}

/// Styles of a shape: its text style, its presentation or graphic style,
/// then the defaults
fn shape_cascade<'a>(r: &Reader<'a>, n: &OdpNode) -> OdpCascade<'a> {
    let mut c = OdpCascade::new();
    let st = r.styles;
    odp_cascade_add(&mut c, st, b"paragraph", n.attr(b"draw:text-style-name"));
    if let Some(pres) = n.attr(b"presentation:style-name") {
        odp_cascade_add(&mut c, st, b"presentation", Some(pres));
    } else if let (Some(cls), Some(master)) = (shape_class(n), r.master_name) {
        // No style: the master's style of the class
        let cls: &[u8] = if cls == b"outline" { b"outline1" } else { cls };
        let name = [glib::until_nul(master), b"-", cls].concat();
        odp_cascade_add(&mut c, st, b"presentation", Some(glib::until_nul(&name)));
    }
    odp_cascade_add(&mut c, st, b"graphic", n.attr(b"draw:style-name"));
    odp_cascade_add_default(&mut c, st, b"graphic");
    odp_cascade_add_default(&mut c, st, b"paragraph");
    c
}

/// The master's frame of a presentation class, None if none
fn master_frame<'a>(r: &Reader<'a>, cls: Option<&[u8]>) -> Option<&'a OdpNode> {
    let master = r.master?;
    let cls = cls?;
    let alt: Option<&[u8]> = match cls {
        b"subtitle" => Some(b"outline"),
        b"outline" => Some(b"subtitle"),
        _ => None,
    };
    let mut found = None;
    for n in &master.children {
        let Some(c) = shape_class(n) else {
            continue;
        };
        if c == cls {
            return Some(n);
        }
        if found.is_none() && alt == Some(c) {
            found = Some(n);
        }
    }
    found
}

/// Box of a frame without its own: the master's frame, or Impress' layout
fn placeholder_box(r: &Reader, n: &OdpNode, s: &mut SlideShape) {
    if let Some(m) = master_frame(r, shape_class(n)) {
        if shape_box(m, s) {
            return;
        }
    }
    let (w, h) = (r.deck.width, r.deck.height);
    let title = shape_class(n) == Some(b"title");
    s.x = 0.05 * w;
    s.w = 0.9 * w;
    s.y = if title { 0.04 * h } else { 0.25 * h };
    s.h = if title { 0.17 * h } else { 0.68 * h };
}

fn text_background(r: &Reader, s: &SlideShape) -> u32 {
    if s.fill != NO_COLOR && s.fill_opacity >= 0.5 {
        s.fill
    } else {
        r.slide.background
    }
}

fn text_context<'r>(r: &'r Reader, c: &OdpCascade<'r>, s: &SlideShape) -> OdpTextContext<'r> {
    OdpTextContext {
        styles: r.styles,
        base: *c,
        outline_prefix: None,
        list: None,
        page_number: r.page_index + 1,
        footer: r.footer.as_deref(),
        date_time: r.date_time.as_deref(),
        header: r.header.as_deref(),
        background: text_background(r, s),
        default_size: 0.0,
    }
}

fn shape_text(r: &Reader, n: &OdpNode, c: &OdpCascade, s: &mut SlideShape, container: &OdpNode) {
    let cls = shape_class(n);
    let prefix = match (cls, r.master_name) {
        (Some(b"outline"), Some(master)) => Some([glib::until_nul(master), b"-outline"].concat()),
        _ => None,
    };
    let mut ctx = text_context(r, c, s);
    ctx.outline_prefix = prefix.as_deref();
    ctx.list = odp_styles_style_list(r.styles, b"presentation", n.attr(b"presentation:style-name"));
    if ctx.list.is_none() {
        ctx.list = odp_styles_style_list(r.styles, b"graphic", n.attr(b"draw:style-name"));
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
    odp_text_paragraphs(&ctx, Some(container), &mut s.paragraphs);
}

fn frame_shape(r: &mut Reader, n: &OdpNode) -> Option<SlideShape> {
    let mut shape = SlideShape::new();
    let s = &mut shape;
    if !shape_box(n, s) {
        placeholder_box(r, n, s);
    }
    let c = shape_cascade(r, n);
    apply_graphic(r, &c, s, true);
    let text_box = n.child(b"draw:text-box");
    if let Some(table) = n.child(b"table:table") {
        // A table paints its cells, not the frame
        s.fill = NO_COLOR;
        s.line = NO_COLOR;
        s.shadow = NO_COLOR;
        s.picture = None;
        let ctx = text_context(r, &c, s);
        s.table = odp_text_table(&ctx, table, s.w, s.h);
    } else if let Some(text_box) = text_box {
        shape_text(r, n, &c, s, text_box);
    } else {
        let href = frame_picture(n);
        let pic = if href.is_some() { picture(r, href) } else { None };
        if pic.is_some() {
            s.picture = pic;
        }
    }
    Some(shape)
}

fn drawing_shape(r: &mut Reader, n: &OdpNode) -> Option<SlideShape> {
    let mut shape = SlideShape::new();
    let s = &mut shape;
    let line = n.is(b"draw:line") || n.is(b"draw:connector");
    if line {
        line_box(n, s);
    } else if !shape_box(n, s) {
        return None;
    }
    if n.is(b"draw:ellipse") || n.is(b"draw:circle") {
        s.geometry = GEOM_ELLIPSE;
    } else if n.is(b"draw:rect")
        && n.attr(b"draw:corner-radius").is_some()
        && odp_length(n.attr(b"draw:corner-radius"), 0.0) > 0.0
    {
        s.geometry = GEOM_ROUND_RECT;
    } else if n.is(b"draw:polygon") || n.is(b"draw:polyline") || n.is(b"draw:path") {
        viewbox_path(n, s);
    } else if n.is(b"draw:custom-shape") {
        custom_geometry(n.child(b"draw:enhanced-geometry"), s);
    }
    let c = shape_cascade(r, n);
    apply_graphic(r, &c, s, false);
    if line || n.is(b"draw:polyline") || (n.is(b"draw:path") && !path_closed(s)) {
        s.fill = NO_COLOR;
        s.picture = None;
    }
    shape_text(r, n, &c, s, n);
    Some(shape)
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

const DRAWINGS: [&[u8]; 10] = [
    b"draw:rect",
    b"draw:ellipse",
    b"draw:circle",
    b"draw:line",
    b"draw:connector",
    b"draw:polygon",
    b"draw:polyline",
    b"draw:path",
    b"draw:custom-shape",
    b"draw:caption",
];

fn add_shape(r: &mut Reader, n: &OdpNode, depth: c_int) {
    if r.slide.shapes.len() >= MAX_SHAPES as usize || n.name.is_none() {
        return;
    }
    if n.is(b"draw:g") || n.is(b"draw:a") {
        if depth < MAX_GROUP_DEPTH {
            add_shapes(r, n, depth + 1);
        }
        return;
    }
    // Placeholders show nothing in a slide show; a master's fields only
    // when the page shows them
    if n.attr(b"presentation:placeholder") == Some(b"true") {
        return;
    }
    if r.in_master && field_hidden(r, shape_class(n)) {
        return;
    }
    let s = if n.is(b"draw:frame") {
        frame_shape(r, n)
    } else if DRAWINGS.iter().any(|d| n.is(d)) {
        drawing_shape(r, n)
    } else {
        None
    };
    if let Some(s) = s {
        r.slide.shapes.push(s);
    }
}

fn add_shapes(r: &mut Reader, parent: &OdpNode, depth: c_int) {
    for n in &parent.children {
        add_shape(r, n, depth);
    }
}

// ---- Pages ----

fn page_background(r: &mut Reader, page: &OdpNode) {
    let mut c = OdpCascade::new();
    odp_cascade_add(&mut c, r.styles, b"drawing-page", page.attr(b"draw:style-name"));
    let kind = odp_cascade_get(&c, b"draw:fill");
    if (kind.is_none() || kind == Some(b"none"))
        && odp_cascade_get(&c, b"presentation:background-visible") != Some(b"false")
    {
        c.n = 0;
        odp_cascade_add(&mut c, r.styles, b"drawing-page", r.master.and_then(|m| m.attr(b"draw:style-name")));
    }
    if let Some(fill) = read_fill(r, &c, true) {
        let slide = &mut r.slide;
        if fill.picture.is_some() {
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
fn page_shows(r: &Reader, page: &OdpNode, key: &[u8], fallback: bool) -> bool {
    let mut c = OdpCascade::new();
    odp_cascade_add(&mut c, r.styles, b"drawing-page", page.attr(b"draw:style-name"));
    odp_cascade_add(&mut c, r.styles, b"drawing-page", r.master.and_then(|m| m.attr(b"draw:style-name")));
    odp_cascade_get(&c, key).map_or(fallback, |v| v == b"true")
}

/// Today in the locale's date format (g_date_time_format() "%x")
fn today() -> Vec<u8> {
    ::glib::DateTime::now_local().and_then(|now| now.format("%x")).map(|t| t.as_bytes().to_vec()).unwrap_or_default()
}

fn read_decls(r: &mut Reader, presentation: &OdpNode) {
    for n in &presentation.children {
        let kind: &[u8] = if n.is(b"presentation:footer-decl") {
            b"footer"
        } else if n.is(b"presentation:header-decl") {
            b"header"
        } else if n.is(b"presentation:date-time-decl") {
            b"date-time"
        } else {
            continue;
        };
        let Some(name) = n.attr(b"presentation:name") else {
            continue;
        };
        let text = if kind == b"date-time" && n.attr(b"presentation:source") != Some(b"fixed") {
            today()
        } else {
            odp_node_text(Some(n))
        };
        r.decls.insert([kind, b"/", glib::until_nul(name)].concat(), glib::until_nul(&text).to_vec());
    }
}

fn decl(r: &Reader, kind: &[u8], name: Option<&[u8]>) -> Option<Vec<u8>> {
    name.and_then(|n| r.decls.get(&[kind, b"/", n].concat())).cloned()
}

/// Text of a frame's text box (empty: None)
fn box_text(n: &OdpNode) -> Option<Vec<u8>> {
    Some(odp_node_text(n.child(b"draw:text-box"))).filter(|t| !t.is_empty())
}

fn page_notes(page: &OdpNode) -> Option<Vec<u8>> {
    let notes = page.child(b"presentation:notes")?;
    let mut out = Vec::new();
    for n in &notes.children {
        if n.is(b"draw:frame") && shape_class(n).is_none_or(|c| c == b"notes") {
            if let Some(text) = box_text(n) {
                if !out.is_empty() {
                    out.push(b'\n');
                }
                out.extend_from_slice(&text);
            }
        }
    }
    (!out.is_empty()).then(|| glib::until_nul(&out).to_vec())
}

fn page_title(page: &OdpNode) -> Option<Vec<u8>> {
    for n in &page.children {
        if n.is(b"draw:frame") && shape_class(n) == Some(b"title") {
            if let Some(text) = box_text(n) {
                return Some(glib::until_nul(&text).to_vec());
            }
        }
    }
    None
}

fn read_page<'a>(r: &mut Reader<'a>, page: &'a OdpNode) -> Slide {
    r.slide = Slide::new();
    let styles = r.styles;
    r.master_name = page.attr(b"draw:master-page-name");
    if !r.master_name.is_some_and(|m| styles.masters.contains_key(m)) {
        r.master_name = styles.first_master.as_deref();
    }
    r.master = styles.master(r.master_name);
    page_background(r, page);
    r.show_footer = page_shows(r, page, b"presentation:display-footer", true);
    r.show_date_time = page_shows(r, page, b"presentation:display-date-time", true);
    r.show_header = page_shows(r, page, b"presentation:display-header", true);
    r.show_page_number = page_shows(r, page, b"presentation:display-page-number", false);
    r.footer = decl(r, b"footer", page.attr(b"presentation:use-footer-name"));
    r.date_time = decl(r, b"date-time", page.attr(b"presentation:use-date-time-name"));
    r.header = decl(r, b"header", page.attr(b"presentation:use-header-name"));
    if let Some(master) = r.master {
        if page_shows(r, page, b"presentation:background-objects-visible", true) {
            r.in_master = true;
            add_shapes(r, master, 0);
            r.in_master = false;
        }
    }
    add_shapes(r, page, 0);
    let mut slide = std::mem::take(&mut r.slide);
    slide.title = page_title(page);
    slide.notes = page_notes(page);
    slide
}

fn invalid(message: &[u8]) -> ::glib::Error {
    glib::io_error(::gio::IOErrorEnum::InvalidData, message)
}

fn read_deck(path: &[u8], picture_pages: c_uint) -> Result<SlideDeck, ::glib::Error> {
    let zip = ZipReader::open(path)?;
    if !zip.has(b"content.xml") {
        return Err(invalid(tr("not an OpenDocument file (no content.xml)").to_bytes()));
    }
    let content = odp_node_parse(&zip, b"content.xml", MAX_PART, false)?.expect("a part that is not optional");
    let Some(presentation) = content.child(b"office:body").and_then(|b| b.child(b"office:presentation")) else {
        return Err(invalid(tr("not an OpenDocument presentation").to_bytes()));
    };
    let styles_root = odp_node_parse(&zip, b"styles.xml", MAX_PART, true).ok().flatten();
    let mut styles = OdpStyles::new();
    styles.add(styles_root.as_ref());
    styles.add(Some(&content));
    let mut r = Reader {
        zip: &zip,
        styles: &styles,
        deck: SlideDeck::new(0.0, 0.0),
        pictures: HashMap::new(),
        decls: HashMap::new(),
        picture_pages,
        page_index: 0,
        master_name: None,
        master: None,
        in_master: false,
        show_footer: false,
        show_date_time: false,
        show_header: false,
        show_page_number: false,
        footer: None,
        date_time: None,
        header: None,
        slide: Slide::new(),
    };
    read_decls(&mut r, presentation);

    // Page size of the first page's master
    let master = presentation.child(b"draw:page").and_then(|first| first.attr(b"draw:master-page-name"));
    let (width, height) = odp_styles_page_size(&styles, master)
        .or_else(|| odp_styles_page_size(&styles, styles.first_master.as_deref()))
        .unwrap_or((28.0 * CM, 15.75 * CM));
    r.deck = SlideDeck::new(width, height);
    let mut defaults = OdpCascade::new();
    odp_cascade_add_default(&mut defaults, &styles, b"graphic");
    r.deck.font = match odp_styles_font(&styles, odp_cascade_get(&defaults, b"style:font-name")) {
        Some(family) => Some(family.to_vec()),
        None => odp_first_family(odp_cascade_get(&defaults, b"fo:font-family")),
    };

    for page in &presentation.children {
        if r.deck.slides.len() >= MAX_SLIDES as usize {
            break;
        }
        if !page.is(b"draw:page") {
            continue;
        }
        r.page_index = r.deck.slides.len() as c_uint;
        let slide = read_page(&mut r, page);
        r.deck.slides.push(slide);
    }
    Ok(r.deck)
}

/// The slides of a presentation file
pub fn odp_read_deck(path: &[u8]) -> Result<SlideDeck, ::glib::Error> {
    read_deck(path, c_uint::MAX)
}

/// The preview of a presentation file (size_text: the file's size, in the
/// subtitle; max_drawn: the slides drawn, the only ones whose pictures are
/// read), and its number of slides
pub fn odp_file_preview(
    path: &[u8],
    name: &[u8],
    size_text: Option<&[u8]>,
    zoom: f64,
    max_drawn: c_uint,
) -> Result<(OwnedDoc, c_uint), ::glib::Error> {
    let deck = read_deck(path, max_drawn)?;
    let n = deck.slides.len() as c_uint;
    let mut subtitle = tr("OpenDocument presentation").into_bytes();
    subtitle.extend_from_slice(" · ".as_bytes());
    subtitle.extend(glib::printf_u(&ntr("%u slide", "%u slides", n as u64), &[n]));
    if let Some(s) = size_text {
        subtitle.extend_from_slice(" · ".as_bytes());
        subtitle.extend_from_slice(s);
    }
    Ok((slide_deck_preview(&deck, name, Some(&subtitle), max_drawn, zoom), n))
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

//! OpenDocument drawings as a small element tree, and their styles
//! (office/odp_styles.rs): named, automatic and default styles with
//! their parents, list styles, font faces, gradients, fill images, page
//! layouts, master pages and table templates; lengths, colours and
//! percentages. odt_reader.rs, odp_text.rs and odp_reader.rs read them.

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::{xml_local, zip_xml_read};
use crate::glib::{self, MarkupFlow, MarkupHandler};
use std::collections::HashMap;
use std::f64::consts::PI;

const MAX_DEPTH: usize = 256;
const MAX_PARENTS: usize = 16;
pub const LIST_LEVELS: usize = 10; // ODP_LIST_LEVELS
pub const CASCADE_MAX: usize = 48; // ODP_CASCADE_MAX
const COLOR_NONE: u32 = 0xFFFF_FFFF;

/// An element, or a run of text (name None)
#[derive(Debug, Default)]
pub struct OdpNode {
    pub name: Option<Vec<u8>>,
    /// (qualified name, value)
    pub attrs: Vec<(Vec<u8>, Vec<u8>)>,
    pub text: Option<Vec<u8>>,
    pub children: Vec<OdpNode>,
}

/// A level of a list style
#[derive(Clone, Debug, Default)]
pub struct OdpListLevel {
    pub set: bool,
    pub numbered: bool,
    pub bullet: Option<Vec<u8>>,
    pub num_format: Option<Vec<u8>>,
    pub num_prefix: Option<Vec<u8>>,
    pub num_suffix: Option<Vec<u8>>,
    pub start: i32,
    pub space_before: f64,
    pub min_label_width: f64,
    pub label_alignment: bool,
    pub margin_left: f64,
    pub text_indent: f64,
    pub font: Option<Vec<u8>>,
    pub size_percent: f64,
    pub color: u32,
}

/// A list style
#[derive(Clone, Debug, Default)]
pub struct OdpList {
    pub levels: [OdpListLevel; LIST_LEVELS],
}

/// A gradient of draw:gradient
#[derive(Clone, Copy, Debug, Default)]
pub struct OdpGradient {
    pub start: u32,
    pub end: u32,
    pub angle: f64,
    pub axial: bool,
    pub radial: bool,
}

/// A style (named, automatic or default)
#[derive(Debug)]
pub struct OdpStyle {
    parent: Option<Vec<u8>>,
    /// qualified attribute -> value
    props: HashMap<Vec<u8>, Vec<u8>>,
    /// name of a list style inside the style
    list: Option<Vec<u8>>,
    is_default: bool,
}

impl OdpStyle {
    fn prop(&self, key: &[u8]) -> Option<&[u8]> {
        self.props.get(key).map(Vec::as_slice)
    }
}

/// The styles of the trees added (master pages are nodes of those trees)
#[derive(Debug, Default)]
pub struct OdpStyles<'t> {
    /// "family/name" -> style
    styles: HashMap<Vec<u8>, OdpStyle>,
    /// family -> default style
    defaults: HashMap<Vec<u8>, OdpStyle>,
    pub lists: HashMap<Vec<u8>, OdpList>,
    /// font face -> its first family
    pub fonts: HashMap<Vec<u8>, Vec<u8>>,
    pub gradients: HashMap<Vec<u8>, OdpGradient>,
    /// fill image -> href
    pub images: HashMap<Vec<u8>, Vec<u8>>,
    /// page layout -> width, height, then the margins: top, bottom, left,
    /// right
    pub layouts: HashMap<Vec<u8>, [f64; 6]>,
    pub masters: HashMap<Vec<u8>, &'t OdpNode>,
    /// template -> its parts (local name -> cell style)
    pub templates: HashMap<Vec<u8>, HashMap<Vec<u8>, Vec<u8>>>,
    pub first_master: Option<Vec<u8>>,
}

/// The styles that apply, most specific first (CASCADE_MAX at most)
#[derive(Clone, Copy, Debug)]
pub struct OdpCascade<'s> {
    chain: [Option<&'s OdpStyle>; CASCADE_MAX],
    pub n: u32,
}

impl Default for OdpCascade<'_> {
    fn default() -> Self {
        OdpCascade::new()
    }
}

impl<'s> OdpCascade<'s> {
    pub fn new() -> OdpCascade<'s> {
        OdpCascade { chain: [None; CASCADE_MAX], n: 0 }
    }

    fn styles(&self) -> impl Iterator<Item = &'s OdpStyle> + '_ {
        self.chain[..self.n as usize].iter().flatten().copied()
    }
}

// ---- Tree ----

impl OdpNode {
    /// Attribute value by qualified name
    pub fn attr(&self, name: &[u8]) -> Option<&[u8]> {
        self.attrs.iter().find(|(n, _)| n == name).map(|(_, v)| v.as_slice())
    }

    pub fn is(&self, name: &[u8]) -> bool {
        self.name.as_deref() == Some(name)
    }

    /// The first child of that name
    pub fn child(&self, name: &[u8]) -> Option<&OdpNode> {
        self.children.iter().find(|c| c.is(name))
    }

    /// The first descendant of that name, depth first
    pub fn find(&self, name: &[u8]) -> Option<&OdpNode> {
        for c in &self.children {
            if c.is(name) {
                return Some(c);
            }
            if let Some(found) = c.find(name) {
                return Some(found);
            }
        }
        None
    }

    fn append_text(&self, out: &mut Vec<u8>) {
        if self.name.is_none() {
            out.extend_from_slice(self.text.as_deref().unwrap_or_default());
            return;
        }
        let block = self.is(b"text:p") || self.is(b"text:h");
        if block && out.last().is_some_and(|&c| c != b'\n') {
            out.push(b'\n');
        }
        if self.is(b"text:s") {
            out.push(b' ');
        } else if self.is(b"text:tab") {
            out.push(b'\t');
        } else if self.is(b"text:line-break") {
            out.push(b'\n');
        }
        for c in &self.children {
            c.append_text(out);
        }
    }

    /// The text inside, paragraphs on their lines, stripped
    pub fn text(&self) -> Vec<u8> {
        let mut out = Vec::new();
        self.append_text(&mut out);
        glib::strip(&out).to_vec()
    }
}

/// odp_node_text() of an optional node ("" for none)
pub fn odp_node_text(node: Option<&OdpNode>) -> Vec<u8> {
    node.map_or_else(Vec::new, OdpNode::text)
}

struct TreeParse {
    /// The open elements, the root first
    stack: Vec<OdpNode>,
    too_deep: bool,
}

impl TreeParse {
    /// The root, the elements still open closed
    fn root(mut self) -> Option<OdpNode> {
        while self.stack.len() > 1 {
            let n = self.stack.pop().expect("an open element");
            self.stack.last_mut().expect("its parent").children.push(n);
        }
        self.stack.pop()
    }
}

impl MarkupHandler for TreeParse {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        if self.stack.len() >= MAX_DEPTH {
            self.too_deep = true;
            return MarkupFlow::Stop;
        }
        let n = OdpNode {
            name: Some(name.to_vec()),
            attrs: attrs.iter().map(|(n, v)| (n.to_vec(), v.to_vec())).collect(),
            text: None,
            children: Vec::new(),
        };
        self.stack.push(n);
        MarkupFlow::Go
    }

    fn end(&mut self, _name: &[u8]) -> MarkupFlow {
        // The root stays at the bottom of the stack
        if self.stack.len() > 1 {
            let n = self.stack.pop().expect("an open element");
            self.stack.last_mut().expect("its parent").children.push(n);
        }
        MarkupFlow::Go
    }

    fn text(&mut self, bytes: &[u8], _element: &[u8]) -> MarkupFlow {
        let Some(parent) = self.stack.last_mut() else { return MarkupFlow::Go };
        // Whitespace between elements only matters inside text
        let blank = bytes.iter().all(|&c| matches!(c, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r'));
        if blank && !parent.name.as_deref().unwrap_or_default().starts_with(b"text:") {
            return MarkupFlow::Go;
        }
        // %.*s and g_strndup() stop at a NUL
        let bytes = glib::until_nul(bytes);
        if let Some(last) = parent.children.last_mut().filter(|l| l.name.is_none()) {
            last.text.get_or_insert_with(Vec::new).extend_from_slice(bytes);
            return MarkupFlow::Go;
        }
        parent.children.push(OdpNode {
            name: None,
            attrs: Vec::new(),
            text: Some(bytes.to_vec()),
            children: Vec::new(),
        });
        MarkupFlow::Go
    }
}

fn too_deep() -> ::glib::Error {
    ::glib::Error::new(::glib::MarkupError::InvalidContent, "document nested too deeply")
}

/// The tree of an XML part (Ok(None): optional and missing)
pub fn odp_node_parse(
    zip: &ZipReader,
    part: &[u8],
    max_size: usize,
    optional: bool,
) -> Result<Option<OdpNode>, ::glib::Error> {
    if optional && !zip.has(part) {
        return Ok(None);
    }
    let mut t = TreeParse { stack: Vec::new(), too_deep: false };
    zip_xml_read(zip, part, max_size, optional, &mut t)?;
    if t.too_deep {
        return Err(too_deep());
    }
    match t.root() {
        Some(root) => Ok(Some(root)),
        None => Err(glib::io_error(::gio::IOErrorEnum::InvalidData, &[part, b" is empty"].concat())),
    }
}

/// The tree of an XML text
pub fn odp_node_parse_text(xml: &[u8]) -> Result<OdpNode, ::glib::Error> {
    let mut t = TreeParse { stack: Vec::new(), too_deep: false };
    glib::markup_parse(xml, 0, &mut t)?;
    if t.too_deep {
        return Err(too_deep());
    }
    t.root().ok_or_else(|| ::glib::Error::new(::glib::MarkupError::Empty, "empty document"))
}

// ---- Values ----

/// g_ascii_strtod(): the value, the bytes read and the rest
fn strtod(value: &[u8]) -> (f64, usize, &[u8]) {
    let value = glib::until_nul(value);
    let (v, used) = glib::ascii_strtod(value);
    (v, used, &value[used..])
}

/// A length in points (cm, mm, in, pt, pc, px or no unit), fallback when
/// missing or unreadable
pub fn odp_length(value: Option<&[u8]>, fallback: f64) -> f64 {
    let Some(value) = value else { return fallback };
    let (v, used, mut end) = strtod(value);
    if used == 0 || !v.is_finite() {
        return fallback;
    }
    while end.first() == Some(&b' ') {
        end = &end[1..];
    }
    if end.starts_with(b"cm") {
        v * 72.0 / 2.54
    } else if end.starts_with(b"mm") {
        v * 72.0 / 25.4
    } else if end.starts_with(b"in") {
        v * 72.0
    } else if end.starts_with(b"pt") {
        v
    } else if end.starts_with(b"pc") {
        v * 12.0
    } else if end.starts_with(b"px") {
        v * 0.75
    } else if end.is_empty() {
        v // no unit: points
    } else {
        fallback
    }
}

/// A "#rrggbb" colour, fallback otherwise
pub fn odp_color(value: Option<&[u8]>, fallback: u32) -> u32 {
    let Some(v) = value.map(glib::until_nul).filter(|v| v.first() == Some(&b'#') && v.len() == 7) else {
        return fallback;
    };
    let (n, used) = glib::ascii_strtoull(&v[1..], 16);
    if used == v.len() - 1 {
        n as u32
    } else {
        fallback
    }
}

/// A percentage as a fraction, -1 when it is none
pub fn odp_percent(value: Option<&[u8]>) -> f64 {
    let Some(value) = value else { return -1.0 };
    let (v, used, end) = strtod(value);
    if used != 0 && end.first() == Some(&b'%') {
        v / 100.0
    } else {
        -1.0
    }
}

/// The first family of a font-family list, unquoted
pub fn odp_first_family(families: Option<&[u8]>) -> Option<Vec<u8>> {
    let families = glib::until_nul(families?);
    let first = &families[..families.iter().position(|&c| c == b',').unwrap_or(families.len())];
    let mut first = glib::strip(first);
    let len = first.len();
    if len >= 2 && (first[0] == b'\'' || first[0] == b'"') && first[len - 1] == first[0] {
        first = &first[1..len - 1];
    }
    (!first.is_empty()).then(|| first.to_vec())
}

// ---- Styles ----

impl OdpStyles<'_> {
    fn add_list(&mut self, node: &OdpNode) {
        let Some(name) = node.attr(b"style:name") else { return };
        let mut list = OdpList::default();
        for lv in &node.children {
            let bullet = lv.is(b"text:list-level-style-bullet");
            let number = lv.is(b"text:list-level-style-number");
            let image = lv.is(b"text:list-level-style-image");
            if !bullet && !number && !image {
                continue;
            }
            let n = lv.attr(b"text:level").map_or(1, glib::atoi);
            if n < 1 || n > LIST_LEVELS as i32 {
                continue;
            }
            // A level given twice keeps what the second one does not set (C)
            let l: &mut OdpListLevel = &mut list.levels[(n - 1) as usize];
            l.set = true;
            l.color = COLOR_NONE;
            if bullet {
                l.bullet = lv.attr(b"text:bullet-char").filter(|c| !c.is_empty()).map(<[u8]>::to_vec);
            } else if image {
                l.bullet = Some("•".as_bytes().to_vec());
            } else {
                l.numbered = true;
                l.num_format = lv.attr(b"style:num-format").map(<[u8]>::to_vec);
                l.start = lv.attr(b"text:start-value").map_or(1, glib::atoi);
            }
            l.num_prefix = lv.attr(b"style:num-prefix").map(<[u8]>::to_vec);
            l.num_suffix = lv.attr(b"style:num-suffix").map(<[u8]>::to_vec);
            let props = lv.child(b"style:list-level-properties");
            let pattr = |k: &[u8]| props.and_then(|p| p.attr(k));
            l.space_before = odp_length(pattr(b"text:space-before"), 0.0);
            l.min_label_width = odp_length(pattr(b"text:min-label-width"), 0.0);
            if pattr(b"text:list-level-position-and-space-mode") == Some(b"label-alignment") {
                let align = props.and_then(|p| p.child(b"style:list-level-label-alignment"));
                let aattr = |k: &[u8]| align.and_then(|a| a.attr(k));
                l.label_alignment = true;
                l.margin_left = odp_length(aattr(b"fo:margin-left"), 0.0);
                l.text_indent = odp_length(aattr(b"fo:text-indent"), 0.0);
            }
            if let Some(text) = lv.child(b"style:text-properties") {
                let family = self.font(text.attr(b"style:font-name"));
                l.font = match family {
                    Some(f) => Some(f.to_vec()),
                    None => odp_first_family(text.attr(b"fo:font-family")),
                };
                let pct = odp_percent(text.attr(b"fo:font-size"));
                l.size_percent = if pct > 0.0 { pct } else { 0.0 };
                if text.attr(b"style:use-window-font-color") != Some(b"true") {
                    l.color = odp_color(text.attr(b"fo:color"), COLOR_NONE);
                }
            }
        }
        self.lists.insert(name.to_vec(), list);
    }

    fn add_props(&mut self, style: &mut OdpStyle, node: &OdpNode) {
        for p in &node.children {
            if !p.name.as_deref().is_some_and(|n| n.ends_with(b"-properties")) {
                continue;
            }
            for (key, value) in &p.attrs {
                style.props.insert(key.clone(), value.clone());
            }
            if let Some(list) = p.child(b"text:list-style") {
                if let Some(name) = list.attr(b"style:name") {
                    self.add_list(list);
                    style.list = Some(name.to_vec());
                }
            }
        }
    }

    fn add_style(&mut self, node: &OdpNode, is_default: bool) {
        let family = node.attr(b"style:family");
        let name = node.attr(b"style:name");
        let Some(family) = family else { return };
        if !is_default && name.is_none() {
            return;
        }
        let mut s = OdpStyle {
            parent: node.attr(b"style:parent-style-name").map(<[u8]>::to_vec),
            props: HashMap::new(),
            list: None,
            is_default,
        };
        self.add_props(&mut s, node);
        if is_default {
            self.defaults.insert(family.to_vec(), s);
        } else {
            self.styles.insert([family, b"/", name.unwrap_or_default()].concat(), s);
        }
    }

    fn add_gradient(&mut self, node: &OdpNode) {
        let Some(name) = node.attr(b"draw:name") else { return };
        let mut g = OdpGradient {
            start: odp_color(node.attr(b"draw:start-color"), 0x000000),
            end: odp_color(node.attr(b"draw:end-color"), 0xFFFFFF),
            ..OdpGradient::default()
        };
        if let Some(angle) = node.attr(b"draw:angle") {
            let (a, _, end) = strtod(angle);
            // No unit: tenths of a degree (ODF 1.2)
            g.angle = if end.starts_with(b"deg") {
                a
            } else if end.starts_with(b"rad") {
                a * 180.0 / PI
            } else if end.starts_with(b"grad") {
                a * 0.9
            } else {
                a / 10.0
            };
        }
        let style = node.attr(b"draw:style");
        g.axial = style == Some(b"axial");
        g.radial = style.is_some() && !g.axial && style != Some(b"linear");
        self.gradients.insert(name.to_vec(), g);
    }

    fn add_template(&mut self, node: &OdpNode) {
        let Some(name) = node.attr(b"table:name").or_else(|| node.attr(b"text:style-name")) else { return };
        let mut parts = HashMap::new();
        for p in &node.children {
            let style = p.attr(b"table:style-name").or_else(|| p.attr(b"text:style-name"));
            if let (Some(pname), Some(style)) = (&p.name, style) {
                parts.insert(xml_local(pname).to_vec(), style.to_vec());
            }
        }
        self.templates.insert(name.to_vec(), parts);
    }
}

impl<'t> OdpStyles<'t> {
    fn add_entry(&mut self, n: &'t OdpNode) {
        if n.is(b"style:style") {
            self.add_style(n, false);
        } else if n.is(b"style:default-style") {
            self.add_style(n, true);
        } else if n.is(b"text:list-style") {
            self.add_list(n);
        } else if n.is(b"style:font-face") {
            let name = n.attr(b"style:name");
            let family = odp_first_family(n.attr(b"svg:font-family"));
            if let (Some(name), Some(family)) = (name, family) {
                self.fonts.insert(name.to_vec(), family);
            }
        } else if n.is(b"draw:gradient") {
            self.add_gradient(n);
        } else if n.is(b"draw:fill-image") {
            if let (Some(name), Some(href)) = (n.attr(b"draw:name"), n.attr(b"xlink:href")) {
                self.images.insert(name.to_vec(), href.to_vec());
            }
        } else if n.is(b"style:page-layout") {
            let name = n.attr(b"style:name");
            let p = n.child(b"style:page-layout-properties");
            let pattr = |k: &[u8]| p.and_then(|p| p.attr(k));
            let w = odp_length(pattr(b"fo:page-width"), 0.0);
            let h = odp_length(pattr(b"fo:page-height"), 0.0);
            if let (Some(name), true) = (name, w > 0.0 && h > 0.0) {
                let values = [
                    w,
                    h,
                    odp_length(pattr(b"fo:margin-top"), 56.7),
                    odp_length(pattr(b"fo:margin-bottom"), 56.7),
                    odp_length(pattr(b"fo:margin-left"), 56.7),
                    odp_length(pattr(b"fo:margin-right"), 56.7),
                ];
                self.layouts.insert(name.to_vec(), values);
            }
        } else if n.is(b"style:master-page") {
            if let Some(name) = n.attr(b"style:name") {
                self.masters.insert(name.to_vec(), n);
                if self.first_master.is_none() {
                    self.first_master = Some(name.to_vec());
                }
            }
        } else if n.is(b"table:table-template") {
            self.add_template(n);
        }
    }

    pub fn new() -> OdpStyles<'t> {
        OdpStyles::default()
    }

    /// The styles of a tree (styles.xml or content.xml)
    pub fn add(&mut self, root: Option<&'t OdpNode>) {
        let Some(root) = root else { return };
        const SECTIONS: [&[u8]; 4] =
            [b"office:font-face-decls", b"office:styles", b"office:automatic-styles", b"office:master-styles"];
        for section in SECTIONS {
            if let Some(sec) = root.child(section) {
                for c in &sec.children {
                    self.add_entry(c);
                }
            }
        }
    }

    /// A master page by name
    pub fn master(&self, name: Option<&[u8]>) -> Option<&'t OdpNode> {
        self.masters.get(name?).copied()
    }
}

impl OdpStyles<'_> {
    /// The family of a font face
    pub fn font(&self, face: Option<&[u8]>) -> Option<&[u8]> {
        self.fonts.get(face?).map(Vec::as_slice)
    }

    /// A list style by name
    pub fn list_style(&self, name: Option<&[u8]>) -> Option<&OdpList> {
        self.lists.get(name?)
    }

    fn find_style(&self, family: &[u8], name: &[u8]) -> Option<&OdpStyle> {
        self.styles.get(&[family, b"/", name].concat())
    }

    /// The list style inside a style or its parents
    pub fn style_list(&self, family: &[u8], name: Option<&[u8]>) -> Option<&OdpList> {
        let mut name = name;
        let mut depth = 0;
        while let (Some(n), true) = (name, depth < MAX_PARENTS) {
            let Some(s) = self.find_style(family, n) else { break };
            if let Some(l) = s.list.as_ref().and_then(|list| self.lists.get(list)) {
                return Some(l);
            }
            name = s.parent.as_deref();
            depth += 1;
        }
        None
    }

    /// The layout sizes of a master page
    fn layout(&self, master: Option<&[u8]>) -> Option<&[f64; 6]> {
        let m = self.master(master)?;
        self.layouts.get(m.attr(b"style:page-layout-name")?)
    }

    /// The page size of a master page (width, height)
    pub fn page_size(&self, master: Option<&[u8]>) -> Option<(f64, f64)> {
        self.layout(master).map(|s| (s[0], s[1]))
    }

    /// The page margins of a master page: top, bottom, left, right
    pub fn page_margins(&self, master: Option<&[u8]>) -> Option<[f64; 4]> {
        self.layout(master).map(|s| [s[2], s[3], s[4], s[5]])
    }
}

fn to_roman(n: i32, upper: bool) -> Vec<u8> {
    const ROMAN: [(i32, &[u8]); 13] = [
        (1000, b"m"),
        (900, b"cm"),
        (500, b"d"),
        (400, b"cd"),
        (100, b"c"),
        (90, b"xc"),
        (50, b"l"),
        (40, b"xl"),
        (10, b"x"),
        (9, b"ix"),
        (5, b"v"),
        (4, b"iv"),
        (1, b"i"),
    ];
    let mut n = n.clamp(1, 3999);
    let mut s = Vec::new();
    for (value, digits) in ROMAN {
        while n >= value {
            s.extend_from_slice(digits);
            n -= value;
        }
    }
    if upper {
        s.make_ascii_uppercase();
    }
    s
}

impl OdpListLevel {
    /// The label of item n of a numbered level
    pub fn label(&self, n: i32) -> Vec<u8> {
        let f = self.num_format.as_deref().map(glib::until_nul).unwrap_or(b"1");
        let num = match f.first() {
            Some(&c @ (b'a' | b'A')) => {
                let mut s = Vec::new();
                let mut k = n;
                while k > 0 {
                    s.insert(0, c + ((k - 1) % 26) as u8);
                    k = (k - 1) / 26;
                }
                s
            }
            Some(&c @ (b'i' | b'I')) => to_roman(n, c == b'I'),
            None => Vec::new(),
            _ => n.to_string().into_bytes(),
        };
        let label =
            [self.num_prefix.as_deref().unwrap_or_default(), &num, self.num_suffix.as_deref().unwrap_or_default()]
                .concat();
        glib::until_nul(&label).to_vec()
    }
}

impl OdpStyles<'_> {
    /// The cell style of a part ("first-row"...) of a table template
    pub fn template_part(&self, name: Option<&[u8]>, part: &[u8]) -> Option<&[u8]> {
        self.templates.get(name?)?.get(part).map(Vec::as_slice)
    }
}

// ---- Cascades ----

impl<'s> OdpCascade<'s> {
    fn push(&mut self, s: &'s OdpStyle) {
        if (self.n as usize) < CASCADE_MAX {
            self.chain[self.n as usize] = Some(s);
            self.n += 1;
        }
    }

    /// A style of a family and its parents
    pub fn add(&mut self, styles: &'s OdpStyles, family: &[u8], name: Option<&[u8]>) {
        let mut name = name;
        let mut depth = 0;
        while let (Some(n), true) = (name, depth < MAX_PARENTS) {
            let Some(s) = styles.find_style(family, n) else { break };
            self.push(s);
            name = s.parent.as_deref();
            depth += 1;
        }
    }

    /// The default style of a family
    pub fn add_default(&mut self, styles: &'s OdpStyles, family: &[u8]) {
        if let Some(s) = styles.defaults.get(family) {
            self.push(s);
        }
    }

    /// The styles of another cascade, after those of c
    pub fn append(&mut self, other: &OdpCascade<'s>) {
        for s in other.styles() {
            self.push(s);
        }
    }

    /// The first value of a property
    pub fn get(&self, key: &[u8]) -> Option<&'s [u8]> {
        self.styles().find_map(|s| s.prop(key))
    }

    /// The first value of key or other, and whether it is other's
    pub fn get_either(&self, key: &[u8], other: &[u8]) -> (Option<&'s [u8]>, bool) {
        for s in self.styles() {
            if let Some(v) = s.prop(key) {
                return (Some(v), false);
            }
            if let Some(v) = s.prop(other) {
                return (Some(v), true);
            }
        }
        (None, false)
    }

    /// The first value of a property in a style that is no default one
    pub fn get_explicit(&self, key: &[u8]) -> Option<&'s [u8]> {
        self.styles().filter(|s| !s.is_default).find_map(|s| s.prop(key))
    }
}

impl OdpCascade<'_> {
    /// The font size, relative sizes multiplied
    pub fn font_size(&self, fallback: f64) -> f64 {
        let mut factor = 1.0;
        for s in self.styles() {
            let Some(v) = s.prop(b"fo:font-size") else { continue };
            let pct = odp_percent(Some(v));
            if pct > 0.0 {
                factor *= pct;
                continue;
            }
            let size = odp_length(Some(v), -1.0);
            if size > 0.0 {
                return size * factor;
            }
        }
        fallback * factor
    }
}

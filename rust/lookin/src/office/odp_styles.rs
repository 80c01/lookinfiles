//! OpenDocument drawings as a small element tree, and their styles
//! (src/office/odp_styles.h): named, automatic and default styles with
//! their parents, list styles, font faces, gradients, fill images, page
//! layouts, master pages and table templates; lengths, colours and
//! percentages. The structs (OdpNode, OdpStyles...) are those of
//! odt_reader.rs; their hash tables stay GLib ones, read by the readers.

use crate::formats::zip_reader::zip_reader_has;
use crate::formats::zip_xml::{zip_xml_local, zip_xml_parse};
use crate::glib::{self, cstr, GHashTable, GMarkupParser, GPtrArray, Gboolean};
use crate::office::odt_reader::{OdpCascade, OdpList, OdpListLevel, OdpNode, OdpStyles, CASCADE_MAX, LIST_LEVELS};
use std::collections::HashMap;
use std::f64::consts::PI;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
use std::ptr::{null, null_mut};

const MAX_DEPTH: usize = 256;
const MAX_PARENTS: usize = 16;
const IO_ERROR_INVALID_DATA: c_int = 35;
const MARKUP_ERROR_EMPTY: c_int = 1;
const MARKUP_ERROR_INVALID_CONTENT: c_int = 5;
const COLOR_NONE: u32 = 0xFFFF_FFFF;

extern "C" {
    fn g_strdupv(v: *const *mut c_char) -> *mut *mut c_char;
    fn g_ptr_array_free(array: *mut GPtrArray, free_segment: Gboolean) -> *mut *mut c_void;
    fn g_ascii_strtod(s: *const c_char, end: *mut *mut c_char) -> f64;
    fn g_ascii_strtoull(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> u64;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_markup_error_quark() -> u32;
    fn g_io_error_quark() -> u32;
}

/// OdpGradient (odp_styles.h)
#[repr(C)]
pub struct OdpGradient {
    pub(crate) start: u32,
    pub(crate) end: u32,
    pub(crate) angle: f64,
    pub(crate) axial: Gboolean,
    pub(crate) radial: Gboolean,
}

// ---- Tree ----

unsafe fn node_new(name: *const c_char) -> *mut OdpNode {
    let n = glib::g_malloc0(std::mem::size_of::<OdpNode>()).cast::<OdpNode>();
    (*n).name = glib::g_strdup(name);
    (*n).children = glib::g_ptr_array_new_with_free_func(Some(node_free_notify));
    n
}

unsafe extern "C" fn node_free_notify(p: *mut c_void) {
    odp_node_free(p.cast());
}

/// # Safety
/// `node` is NULL or a tree of odp_node_parse()
#[no_mangle]
pub unsafe extern "C" fn odp_node_free(node: *mut OdpNode) {
    let Some(n) = node.as_mut() else { return };
    glib::g_free(n.name.cast());
    glib::g_strfreev_notify(n.attr_names.cast());
    glib::g_strfreev_notify(n.attr_values.cast());
    glib::g_free(n.text.cast());
    g_ptr_array_free(n.children, 1);
    glib::g_free(node.cast());
}

unsafe fn children<'a>(n: &OdpNode) -> &'a [*mut OdpNode] {
    glib::ptr_array_items(n.children)
}

struct TreeParse {
    /// The root first
    stack: Vec<*mut OdpNode>,
}

unsafe extern "C" fn tree_start(_ctx: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, error: *mut *mut c_void) {
    let t = &mut *data.cast::<TreeParse>();
    if t.stack.len() >= MAX_DEPTH {
        g_set_error_literal(error, g_markup_error_quark(), MARKUP_ERROR_INVALID_CONTENT, c"document nested too deeply".as_ptr());
        return;
    }
    let n = node_new(name);
    (*n).attr_names = g_strdupv(names.cast_const().cast());
    (*n).attr_values = g_strdupv(values.cast_const().cast());
    if let Some(&parent) = t.stack.last() {
        glib::g_ptr_array_add((*parent).children, n.cast());
    }
    t.stack.push(n);
}

unsafe extern "C" fn tree_end(_ctx: *mut c_void, _name: *const c_char, data: *mut c_void, _error: *mut *mut c_void) {
    let t = &mut *data.cast::<TreeParse>();
    // The root stays at the bottom of the stack
    if t.stack.len() > 1 {
        t.stack.pop();
    }
}

unsafe extern "C" fn tree_text(_ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, _error: *mut *mut c_void) {
    let t = &mut *data.cast::<TreeParse>();
    let Some(&parent) = t.stack.last() else { return };
    let bytes: &[u8] = if len == 0 { &[] } else { std::slice::from_raw_parts(text.cast(), len) };
    // Whitespace between elements only matters inside text
    let blank = bytes.iter().all(|&c| matches!(c, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r'));
    if blank && !cstr((*parent).name).unwrap_or_default().starts_with(b"text:") {
        return;
    }
    // %.*s and g_strndup() stop at a NUL
    let bytes = glib::until_nul(bytes);
    if let Some(&last) = children(&*parent).last() {
        if (*last).name.is_null() {
            let mut joined = cstr((*last).text).unwrap_or_default().to_vec();
            joined.extend_from_slice(bytes);
            glib::g_free((*last).text.cast());
            (*last).text = glib::strdup(&joined);
            return;
        }
    }
    let n = node_new(null());
    (*n).text = glib::strdup(bytes);
    glib::g_ptr_array_add((*parent).children, n.cast());
}

static TREE_PARSER: GMarkupParser = GMarkupParser { start_element: Some(tree_start), end_element: Some(tree_end), text: Some(tree_text), ..GMarkupParser::NONE };

unsafe fn tree_result(t: TreeParse, ok: bool) -> *mut OdpNode {
    let root = t.stack.first().copied().unwrap_or(null_mut());
    if !ok {
        odp_node_free(root);
        return null_mut();
    }
    root
}

/// # Safety
/// `zip` is a ZipReader; `part` a C string; `error` NULL or a GError
/// location
#[no_mangle]
pub unsafe extern "C" fn odp_node_parse(zip: *mut c_void, part: *const c_char, max_size: usize, optional: Gboolean, error: *mut *mut c_void) -> *mut OdpNode {
    if optional != 0 && zip_reader_has(zip.cast(), part) == 0 {
        return null_mut();
    }
    let mut t = TreeParse { stack: Vec::new() };
    let mut ok = zip_xml_parse(zip, part, max_size, optional, &TREE_PARSER, (&mut t as *mut TreeParse).cast(), error) != 0;
    if ok && t.stack.is_empty() {
        let mut msg = cstr(part).unwrap_or_default().to_vec();
        msg.extend_from_slice(b" is empty");
        g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, glib::cstring(&msg).as_ptr());
        ok = false;
    }
    tree_result(t, ok)
}

/// # Safety
/// `xml` holds len bytes (or is a C string when len is -1); `error` NULL
/// or a GError location
#[no_mangle]
pub unsafe extern "C" fn odp_node_parse_text(xml: *const c_char, len: isize, error: *mut *mut c_void) -> *mut OdpNode {
    let mut t = TreeParse { stack: Vec::new() };
    let ctx = glib::g_markup_parse_context_new(&TREE_PARSER, 0, (&mut t as *mut TreeParse).cast(), null_mut());
    let mut ok = glib::g_markup_parse_context_parse(ctx, xml, len, error) != 0 && glib::g_markup_parse_context_end_parse(ctx, error) != 0;
    glib::g_markup_parse_context_free(ctx);
    if ok && t.stack.is_empty() {
        g_set_error_literal(error, g_markup_error_quark(), MARKUP_ERROR_EMPTY, c"empty document".as_ptr());
        ok = false;
    }
    tree_result(t, ok)
}

/// Attribute value by qualified name
unsafe fn attr(node: *const OdpNode, name: &[u8]) -> *const c_char {
    let Some(n) = node.as_ref() else { return null() };
    if n.attr_names.is_null() {
        return null();
    }
    let mut i = 0;
    while !(*n.attr_names.add(i)).is_null() {
        if CStr::from_ptr(*n.attr_names.add(i)).to_bytes() == name {
            return *n.attr_values.add(i);
        }
        i += 1;
    }
    null()
}

unsafe fn attr_b<'a>(node: *const OdpNode, name: &[u8]) -> Option<&'a [u8]> {
    cstr(attr(node, name))
}

/// # Safety
/// `node` is NULL or an OdpNode; `name` a C string
#[no_mangle]
pub unsafe extern "C" fn odp_node_attr(node: *const OdpNode, name: *const c_char) -> *const c_char {
    attr(node, CStr::from_ptr(name).to_bytes())
}

unsafe fn is(node: *const OdpNode, name: &[u8]) -> bool {
    node.as_ref().is_some_and(|n| cstr(n.name) == Some(name))
}

/// # Safety
/// `node` is NULL or an OdpNode; `name` a C string
#[no_mangle]
pub unsafe extern "C" fn odp_node_is(node: *const OdpNode, name: *const c_char) -> Gboolean {
    is(node, CStr::from_ptr(name).to_bytes()) as Gboolean
}

unsafe fn child(node: *const OdpNode, name: &[u8]) -> *mut OdpNode {
    match node.as_ref() {
        Some(n) => children(n).iter().copied().find(|&c| is(c, name)).unwrap_or(null_mut()),
        None => null_mut(),
    }
}

/// # Safety
/// `node` is NULL or an OdpNode; `name` a C string
#[no_mangle]
pub unsafe extern "C" fn odp_node_child(node: *const OdpNode, name: *const c_char) -> *mut OdpNode {
    child(node, CStr::from_ptr(name).to_bytes())
}

unsafe fn find(node: *const OdpNode, name: &[u8]) -> *mut OdpNode {
    let Some(n) = node.as_ref() else { return null_mut() };
    for &c in children(n) {
        if is(c, name) {
            return c;
        }
        let found = find(c, name);
        if !found.is_null() {
            return found;
        }
    }
    null_mut()
}

/// # Safety
/// `node` is NULL or an OdpNode; `name` a C string
#[no_mangle]
pub unsafe extern "C" fn odp_node_find(node: *const OdpNode, name: *const c_char) -> *mut OdpNode {
    find(node, CStr::from_ptr(name).to_bytes())
}

unsafe fn append_text(out: &mut Vec<u8>, node: *const OdpNode) {
    let n = &*node;
    if n.name.is_null() {
        out.extend_from_slice(cstr(n.text).unwrap_or_default());
        return;
    }
    let block = is(node, b"text:p") || is(node, b"text:h");
    if block && out.last().is_some_and(|&c| c != b'\n') {
        out.push(b'\n');
    }
    if is(node, b"text:s") {
        out.push(b' ');
    } else if is(node, b"text:tab") {
        out.push(b'\t');
    } else if is(node, b"text:line-break") {
        out.push(b'\n');
    }
    for &c in children(n) {
        append_text(out, c);
    }
}

/// # Safety
/// `node` is NULL or an OdpNode
#[no_mangle]
pub unsafe extern "C" fn odp_node_text(node: *const OdpNode) -> *mut c_char {
    let mut out = Vec::new();
    if !node.is_null() {
        append_text(&mut out, node);
    }
    glib::strdup(glib::strip(&out))
}

// ---- Values ----

/// g_ascii_strtod() of a C string: the value and the rest
unsafe fn strtod<'a>(value: *const c_char) -> (f64, usize, &'a [u8]) {
    let mut end: *mut c_char = null_mut();
    let v = g_ascii_strtod(value, &mut end);
    let used = end as usize - value as usize;
    (v, used, CStr::from_ptr(end).to_bytes())
}

/// # Safety
/// `value` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_length(value: *const c_char, fallback: f64) -> f64 {
    if value.is_null() {
        return fallback;
    }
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

/// # Safety
/// `value` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_color(value: *const c_char, fallback: u32) -> u32 {
    if !cstr(value).is_some_and(|v| v.first() == Some(&b'#') && v.len() == 7) {
        return fallback;
    }
    let mut end: *mut c_char = null_mut();
    let n = g_ascii_strtoull(value.add(1), &mut end, 16);
    if !end.is_null() && *end == 0 {
        n as u32
    } else {
        fallback
    }
}

/// # Safety
/// `value` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_percent(value: *const c_char) -> f64 {
    if value.is_null() {
        return -1.0;
    }
    let (v, used, end) = strtod(value);
    if used != 0 && end.first() == Some(&b'%') {
        v / 100.0
    } else {
        -1.0
    }
}

fn first_family(families: &[u8]) -> Option<Vec<u8>> {
    let first = &families[..families.iter().position(|&c| c == b',').unwrap_or(families.len())];
    let mut first = glib::strip(first);
    let len = first.len();
    if len >= 2 && (first[0] == b'\'' || first[0] == b'"') && first[len - 1] == first[0] {
        first = &first[1..len - 1];
    }
    (!first.is_empty()).then(|| first.to_vec())
}

/// # Safety
/// `families` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_first_family(families: *const c_char) -> *mut c_char {
    cstr(families).and_then(first_family).map_or(null_mut(), |f| glib::strdup(&f))
}

// ---- Styles ----

/// OdpStyle (opaque in C): boxed in the styles and defaults tables
struct OdpStyle {
    parent: Option<Vec<u8>>,
    /// qualified attribute -> value
    props: HashMap<Vec<u8>, CString>,
    /// name of a list style inside the style
    list: Option<Vec<u8>>,
    is_default: bool,
}

impl OdpStyle {
    fn prop(&self, key: &[u8]) -> *const c_char {
        self.props.get(key).map_or(null(), |v| v.as_ptr())
    }
}

unsafe extern "C" fn style_free(p: *mut c_void) {
    drop(Box::from_raw(p.cast::<OdpStyle>()));
}

unsafe extern "C" fn list_free(p: *mut c_void) {
    let l = &mut *p.cast::<OdpList>();
    for lv in &mut l.levels {
        for s in [lv.bullet, lv.num_format, lv.num_prefix, lv.num_suffix, lv.font] {
            glib::g_free(s.cast());
        }
    }
    glib::g_free(p);
}

unsafe extern "C" fn table_free(p: *mut c_void) {
    glib::g_hash_table_destroy(p.cast());
}

unsafe fn str_table(value_free: Option<glib::GDestroyNotify>) -> *mut GHashTable {
    glib::g_hash_table_new_full(glib::g_str_hash, glib::g_str_equal, Some(glib::g_free), value_free)
}

#[no_mangle]
pub extern "C" fn odp_styles_new() -> *mut OdpStyles {
    // SAFETY: a new zeroed OdpStyles with its tables
    unsafe {
        let s = glib::g_malloc0(std::mem::size_of::<OdpStyles>()).cast::<OdpStyles>();
        let st = &mut *s;
        st.styles = str_table(Some(style_free));
        st.defaults = str_table(Some(style_free));
        st.lists = str_table(Some(list_free));
        st.fonts = str_table(Some(glib::g_free));
        st.gradients = str_table(Some(glib::g_free));
        st.images = str_table(Some(glib::g_free));
        st.layouts = str_table(Some(glib::g_free));
        st.masters = str_table(None);
        st.templates = str_table(Some(table_free));
        s
    }
}

/// # Safety
/// `styles` is NULL or an OdpStyles of odp_styles_new()
#[no_mangle]
pub unsafe extern "C" fn odp_styles_free(styles: *mut OdpStyles) {
    let Some(s) = styles.as_mut() else { return };
    for t in [s.styles, s.defaults, s.lists, s.fonts, s.gradients, s.images, s.layouts, s.masters, s.templates] {
        glib::g_hash_table_destroy(t);
    }
    glib::g_free(s.first_master.cast());
    glib::g_free(styles.cast());
}

unsafe fn lookup(table: *mut GHashTable, key: &[u8]) -> *mut c_void {
    let k = glib::cstring(key);
    glib::g_hash_table_lookup(table, k.as_ptr().cast())
}

unsafe fn replace(table: *mut GHashTable, key: &[u8], value: *mut c_void) {
    glib::g_hash_table_replace(table, glib::strdup(key).cast(), value);
}

/// g_strdup() of an attribute (NULL stays NULL)
unsafe fn dup_attr(node: *const OdpNode, name: &[u8]) -> *mut c_char {
    glib::g_strdup(attr(node, name))
}

unsafe fn add_list(styles: &mut OdpStyles, node: *const OdpNode) {
    let Some(name) = attr_b(node, b"style:name") else { return };
    let list = &mut *glib::g_malloc0(std::mem::size_of::<OdpList>()).cast::<OdpList>();
    for &lv in children(&*node) {
        let bullet = is(lv, b"text:list-level-style-bullet");
        let number = is(lv, b"text:list-level-style-number");
        let image = is(lv, b"text:list-level-style-image");
        if !bullet && !number && !image {
            continue;
        }
        let n = attr_b(lv, b"text:level").map_or(1, glib::atoi);
        if n < 1 || n > LIST_LEVELS as c_int {
            continue;
        }
        // A level given twice keeps what the second one does not set (C)
        let l: &mut OdpListLevel = &mut list.levels[(n - 1) as usize];
        l.set = 1;
        l.color = COLOR_NONE;
        if bullet {
            glib::g_free(l.bullet.cast());
            l.bullet = match attr_b(lv, b"text:bullet-char") {
                Some(c) if !c.is_empty() => glib::strdup(c),
                _ => null_mut(),
            };
        } else if image {
            glib::g_free(l.bullet.cast());
            l.bullet = glib::strdup("•".as_bytes());
        } else {
            l.numbered = 1;
            glib::g_free(l.num_format.cast());
            l.num_format = dup_attr(lv, b"style:num-format");
            l.start = attr_b(lv, b"text:start-value").map_or(1, glib::atoi);
        }
        glib::g_free(l.num_prefix.cast());
        l.num_prefix = dup_attr(lv, b"style:num-prefix");
        glib::g_free(l.num_suffix.cast());
        l.num_suffix = dup_attr(lv, b"style:num-suffix");
        let props = child(lv, b"style:list-level-properties");
        l.space_before = odp_length(attr(props, b"text:space-before"), 0.0);
        l.min_label_width = odp_length(attr(props, b"text:min-label-width"), 0.0);
        if attr_b(props, b"text:list-level-position-and-space-mode") == Some(b"label-alignment") {
            let align = child(props, b"style:list-level-label-alignment");
            l.label_alignment = 1;
            l.margin_left = odp_length(attr(align, b"fo:margin-left"), 0.0);
            l.text_indent = odp_length(attr(align, b"fo:text-indent"), 0.0);
        }
        let text = child(lv, b"style:text-properties");
        if !text.is_null() {
            let face = attr(text, b"style:font-name");
            let family = if face.is_null() { null() } else { odp_styles_font(styles, face) };
            glib::g_free(l.font.cast());
            l.font = if family.is_null() { odp_first_family(attr(text, b"fo:font-family")) } else { glib::g_strdup(family) };
            let pct = odp_percent(attr(text, b"fo:font-size"));
            l.size_percent = if pct > 0.0 { pct } else { 0.0 };
            if attr_b(text, b"style:use-window-font-color") != Some(b"true") {
                l.color = odp_color(attr(text, b"fo:color"), COLOR_NONE);
            }
        }
    }
    replace(styles.lists, name, (list as *mut OdpList).cast());
}

unsafe fn add_props(styles: &mut OdpStyles, style: &mut OdpStyle, node: *const OdpNode) {
    for &p in children(&*node) {
        if !cstr((*p).name).is_some_and(|n| n.ends_with(b"-properties")) {
            continue;
        }
        let names = (*p).attr_names;
        let mut k = 0;
        while !names.is_null() && !(*names.add(k)).is_null() {
            let key = CStr::from_ptr(*names.add(k)).to_bytes().to_vec();
            let value = CStr::from_ptr(*(*p).attr_values.add(k)).to_owned();
            style.props.insert(key, value);
            k += 1;
        }
        let list = child(p, b"text:list-style");
        if let Some(name) = attr_b(list, b"style:name") {
            add_list(styles, list);
            style.list = Some(name.to_vec());
        }
    }
}

unsafe fn add_style(styles: &mut OdpStyles, node: *const OdpNode, is_default: bool) {
    let family = attr_b(node, b"style:family");
    let name = attr_b(node, b"style:name");
    let Some(family) = family else { return };
    if !is_default && name.is_none() {
        return;
    }
    let mut s = Box::new(OdpStyle { parent: attr_b(node, b"style:parent-style-name").map(|p| p.to_vec()), props: HashMap::new(), list: None, is_default });
    add_props(styles, &mut s, node);
    let s = Box::into_raw(s).cast();
    if is_default {
        replace(styles.defaults, family, s);
    } else {
        replace(styles.styles, &[family, b"/", name.unwrap_or_default()].concat(), s);
    }
}

unsafe fn add_gradient(styles: &mut OdpStyles, node: *const OdpNode) {
    let Some(name) = attr_b(node, b"draw:name") else { return };
    let g = &mut *glib::g_malloc0(std::mem::size_of::<OdpGradient>()).cast::<OdpGradient>();
    g.start = odp_color(attr(node, b"draw:start-color"), 0x000000);
    g.end = odp_color(attr(node, b"draw:end-color"), 0xFFFFFF);
    let angle = attr(node, b"draw:angle");
    if !angle.is_null() {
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
    let style = attr_b(node, b"draw:style");
    g.axial = (style == Some(b"axial")) as Gboolean;
    g.radial = (style.is_some() && g.axial == 0 && style != Some(b"linear")) as Gboolean;
    replace(styles.gradients, name, (g as *mut OdpGradient).cast());
}

unsafe fn add_template(styles: &mut OdpStyles, node: *const OdpNode) {
    let Some(name) = attr_b(node, b"table:name").or_else(|| attr_b(node, b"text:style-name")) else { return };
    let parts = str_table(Some(glib::g_free));
    for &p in children(&*node) {
        let style = attr_b(p, b"table:style-name").or_else(|| attr_b(p, b"text:style-name"));
        if let (false, Some(style)) = ((*p).name.is_null(), style) {
            glib::g_hash_table_replace(parts, glib::g_strdup(zip_xml_local((*p).name)).cast(), glib::strdup(style).cast());
        }
    }
    replace(styles.templates, name, parts.cast());
}

unsafe fn add_entry(styles: &mut OdpStyles, n: *const OdpNode) {
    if is(n, b"style:style") {
        add_style(styles, n, false);
    } else if is(n, b"style:default-style") {
        add_style(styles, n, true);
    } else if is(n, b"text:list-style") {
        add_list(styles, n);
    } else if is(n, b"style:font-face") {
        let name = attr_b(n, b"style:name");
        let family = attr_b(n, b"svg:font-family").and_then(first_family);
        if let (Some(name), Some(family)) = (name, family) {
            replace(styles.fonts, name, glib::strdup(&family).cast());
        }
    } else if is(n, b"draw:gradient") {
        add_gradient(styles, n);
    } else if is(n, b"draw:fill-image") {
        if let (Some(name), Some(href)) = (attr_b(n, b"draw:name"), attr_b(n, b"xlink:href")) {
            replace(styles.images, name, glib::strdup(href).cast());
        }
    } else if is(n, b"style:page-layout") {
        let name = attr_b(n, b"style:name");
        let p = child(n, b"style:page-layout-properties");
        let w = odp_length(attr(p, b"fo:page-width"), 0.0);
        let h = odp_length(attr(p, b"fo:page-height"), 0.0);
        if let (Some(name), true) = (name, w > 0.0 && h > 0.0) {
            // Width, height, then the margins: top, bottom, left, right
            let size = glib::g_malloc0(6 * std::mem::size_of::<f64>()).cast::<f64>();
            let values = [w, h, odp_length(attr(p, b"fo:margin-top"), 56.7), odp_length(attr(p, b"fo:margin-bottom"), 56.7), odp_length(attr(p, b"fo:margin-left"), 56.7), odp_length(attr(p, b"fo:margin-right"), 56.7)];
            std::ptr::copy_nonoverlapping(values.as_ptr(), size, 6);
            replace(styles.layouts, name, size.cast());
        }
    } else if is(n, b"style:master-page") {
        if let Some(name) = attr_b(n, b"style:name") {
            replace(styles.masters, name, n as *mut c_void);
            if styles.first_master.is_null() {
                styles.first_master = glib::strdup(name);
            }
        }
    } else if is(n, b"table:table-template") {
        add_template(styles, n);
    }
}

/// # Safety
/// `styles` is an OdpStyles; `root` NULL or a tree that outlives it
#[no_mangle]
pub unsafe extern "C" fn odp_styles_add(styles: *mut OdpStyles, root: *const OdpNode) {
    if root.is_null() {
        return;
    }
    const SECTIONS: [&[u8]; 4] = [b"office:font-face-decls", b"office:styles", b"office:automatic-styles", b"office:master-styles"];
    for section in SECTIONS {
        let sec = child(root, section);
        if let Some(sec) = sec.as_ref() {
            for &c in children(sec) {
                add_entry(&mut *styles, c);
            }
        }
    }
}

/// # Safety
/// `styles` is an OdpStyles; `face` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_styles_font(styles: *const OdpStyles, face: *const c_char) -> *const c_char {
    if face.is_null() {
        null()
    } else {
        glib::g_hash_table_lookup((*styles).fonts, face.cast()).cast()
    }
}

/// # Safety
/// `styles` is an OdpStyles; `name` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_styles_list(styles: *const OdpStyles, name: *const c_char) -> *const OdpList {
    if name.is_null() {
        null()
    } else {
        glib::g_hash_table_lookup((*styles).lists, name.cast()).cast()
    }
}

unsafe fn find_style<'a>(styles: &OdpStyles, family: &[u8], name: &[u8]) -> Option<&'a OdpStyle> {
    lookup(styles.styles, &[family, b"/", name].concat()).cast::<OdpStyle>().as_ref()
}

/// # Safety
/// `styles` is an OdpStyles; `family` a C string; `name` NULL or one
#[no_mangle]
pub unsafe extern "C" fn odp_styles_style_list(styles: *const OdpStyles, family: *const c_char, name: *const c_char) -> *const OdpList {
    let st = &*styles;
    let family = CStr::from_ptr(family).to_bytes();
    let mut name = cstr(name);
    let mut depth = 0;
    while let (Some(n), true) = (name, depth < MAX_PARENTS) {
        let Some(s) = find_style(st, family, n) else { break };
        if let Some(list) = &s.list {
            let l = lookup(st.lists, list);
            if !l.is_null() {
                return l.cast();
            }
        }
        name = s.parent.as_deref();
        depth += 1;
    }
    null()
}

/// The layout sizes of a master page
unsafe fn layout_of(styles: &OdpStyles, master: *const c_char) -> *const f64 {
    let m = if master.is_null() { null() } else { glib::g_hash_table_lookup(styles.masters, master.cast()).cast::<OdpNode>().cast_const() };
    match attr_b(m, b"style:page-layout-name") {
        Some(layout) => lookup(styles.layouts, layout).cast(),
        None => null(),
    }
}

/// # Safety
/// `styles` is an OdpStyles; `master` NULL or a C string; `width` and
/// `height` doubles
#[no_mangle]
pub unsafe extern "C" fn odp_styles_page_size(styles: *const OdpStyles, master: *const c_char, width: *mut f64, height: *mut f64) -> Gboolean {
    let size = layout_of(&*styles, master);
    if size.is_null() {
        return 0;
    }
    *width = *size;
    *height = *size.add(1);
    1
}

/// # Safety
/// `styles` is an OdpStyles; `master` NULL or a C string; `margins` four
/// doubles
#[no_mangle]
pub unsafe extern "C" fn odp_styles_page_margins(styles: *const OdpStyles, master: *const c_char, margins: *mut f64) -> Gboolean {
    let size = layout_of(&*styles, master);
    if size.is_null() {
        return 0;
    }
    std::ptr::copy_nonoverlapping(size.add(2), margins, 4);
    1
}

fn to_roman(n: c_int, upper: bool) -> Vec<u8> {
    const ROMAN: [(c_int, &[u8]); 13] = [(1000, b"m"), (900, b"cm"), (500, b"d"), (400, b"cd"), (100, b"c"), (90, b"xc"), (50, b"l"), (40, b"xl"), (10, b"x"), (9, b"ix"), (5, b"v"), (4, b"iv"), (1, b"i")];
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

/// # Safety
/// `l` is an OdpListLevel
#[no_mangle]
pub unsafe extern "C" fn odp_list_label(l: *const OdpListLevel, n: c_int) -> *mut c_char {
    let l = &*l;
    let f = cstr(l.num_format).unwrap_or(b"1");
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
    let label = [cstr(l.num_prefix).unwrap_or_default(), &num, cstr(l.num_suffix).unwrap_or_default()].concat();
    glib::strdup(&label)
}

/// # Safety
/// `styles` is an OdpStyles; `name` NULL or a C string; `part` a C string
#[no_mangle]
pub unsafe extern "C" fn odp_styles_template_part(styles: *const OdpStyles, name: *const c_char, part: *const c_char) -> *const c_char {
    let parts = if name.is_null() { null_mut() } else { glib::g_hash_table_lookup((*styles).templates, name.cast()).cast::<GHashTable>() };
    if parts.is_null() {
        null()
    } else {
        glib::g_hash_table_lookup(parts, part.cast()).cast()
    }
}

// ---- Cascades ----

fn push(c: &mut OdpCascade, s: *const c_void) {
    if (c.n as usize) < CASCADE_MAX {
        c.chain[c.n as usize] = s;
        c.n += 1;
    }
}

unsafe fn chain<'a>(c: &OdpCascade) -> impl Iterator<Item = &'a OdpStyle> + '_ {
    c.chain[..c.n as usize].iter().map(|&s| &*s.cast::<OdpStyle>())
}

/// # Safety
/// `c` is an OdpCascade; `styles` an OdpStyles; `family` a C string;
/// `name` NULL or one
#[no_mangle]
pub unsafe extern "C" fn odp_cascade_add(c: *mut OdpCascade, styles: *const OdpStyles, family: *const c_char, name: *const c_char) {
    let family = CStr::from_ptr(family).to_bytes();
    let mut name = cstr(name);
    let mut depth = 0;
    while let (Some(n), true) = (name, depth < MAX_PARENTS) {
        let Some(s) = find_style(&*styles, family, n) else { break };
        push(&mut *c, (s as *const OdpStyle).cast());
        name = s.parent.as_deref();
        depth += 1;
    }
}

/// # Safety
/// `c` is an OdpCascade; `styles` an OdpStyles; `family` a C string
#[no_mangle]
pub unsafe extern "C" fn odp_cascade_add_default(c: *mut OdpCascade, styles: *const OdpStyles, family: *const c_char) {
    let s = glib::g_hash_table_lookup((*styles).defaults, family.cast());
    if !s.is_null() {
        push(&mut *c, s);
    }
}

/// # Safety
/// `c` and `other` are OdpCascades
#[no_mangle]
pub unsafe extern "C" fn odp_cascade_append(c: *mut OdpCascade, other: *const OdpCascade) {
    let other = *other;
    for &s in &other.chain[..other.n as usize] {
        push(&mut *c, s);
    }
}

/// # Safety
/// `c` is an OdpCascade; `key` a C string
#[no_mangle]
pub unsafe extern "C" fn odp_cascade_get(c: *const OdpCascade, key: *const c_char) -> *const c_char {
    let key = CStr::from_ptr(key).to_bytes();
    chain(&*c).map(|s| s.prop(key)).find(|v| !v.is_null()).unwrap_or(null())
}

/// # Safety
/// `c` is an OdpCascade; `key` and `other` C strings; `second` a gboolean
#[no_mangle]
pub unsafe extern "C" fn odp_cascade_get_either(c: *const OdpCascade, key: *const c_char, other: *const c_char, second: *mut Gboolean) -> *const c_char {
    let key = CStr::from_ptr(key).to_bytes();
    let other = CStr::from_ptr(other).to_bytes();
    for s in chain(&*c) {
        let v = s.prop(key);
        if !v.is_null() {
            *second = 0;
            return v;
        }
        let v = s.prop(other);
        if !v.is_null() {
            *second = 1;
            return v;
        }
    }
    *second = 0;
    null()
}

/// # Safety
/// `c` is an OdpCascade; `key` a C string
#[no_mangle]
pub unsafe extern "C" fn odp_cascade_get_explicit(c: *const OdpCascade, key: *const c_char) -> *const c_char {
    let key = CStr::from_ptr(key).to_bytes();
    chain(&*c).filter(|s| !s.is_default).map(|s| s.prop(key)).find(|v| !v.is_null()).unwrap_or(null())
}

/// # Safety
/// `c` is an OdpCascade
#[no_mangle]
pub unsafe extern "C" fn odp_cascade_font_size(c: *const OdpCascade, fallback: f64) -> f64 {
    let mut factor = 1.0;
    for s in chain(&*c) {
        let v = s.prop(b"fo:font-size");
        if v.is_null() {
            continue;
        }
        let pct = odp_percent(v);
        if pct > 0.0 {
            factor *= pct;
            continue;
        }
        let size = odp_length(v, -1.0);
        if size > 0.0 {
            return size * factor;
        }
    }
    fallback * factor
}

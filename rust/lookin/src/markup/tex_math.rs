//! TeX math parsed into a tree of boxes (src/markup/tex_math.h)
//!
//! The parser builds a Rust tree, then hands C the TexNode structures of
//! the header (math_paintable.c reads their fields).

use crate::glib::{self, GPtrArray};
use std::ffi::{c_char, c_int, c_uint, c_void};
use std::ptr::{null, null_mut};

const MAX_DEPTH: i32 = 64;

// TexKind
const ROW: c_int = 0;
const ATOM: c_int = 1;
const FRAC: c_int = 2;
const SQRT: c_int = 3;
const SCRIPTS: c_int = 4;
const FENCED: c_int = 5;
const ACCENT: c_int = 6;
const TABLE: c_int = 7;
const SPACE: c_int = 8;
const BOX: c_int = 9;
// TexClass
const ORD: c_int = 0;
const OP: c_int = 1;
const BIN: c_int = 2;
const REL: c_int = 3;
const OPEN: c_int = 4;
const CLOSE: c_int = 5;
const PUNCT: c_int = 6;
const INNER: c_int = 7;
// TexFont
const FONT_ITALIC: c_uint = 1;
const FONT_BOLD: c_uint = 2;
const FONT_MONO: c_uint = 4;
// TexLimits
const LIMITS_SIDE: c_int = 0;
const LIMITS_DISPLAY: c_int = 1;
const LIMITS_ALWAYS: c_int = 2;
// TexFracStyle
const FRAC_AUTO: c_int = 0;
const FRAC_DISPLAY: c_int = 1;
const FRAC_TEXT: c_int = 2;
const FRAC_NO_BAR: c_int = 3;
// TexAccent
const ACCENT_GLYPH: c_int = 0;
const ACCENT_WIDE: c_int = 1;
const ACCENT_OVERLINE: c_int = 2;
const ACCENT_UNDERLINE: c_int = 3;
const ACCENT_VEC: c_int = 4;
const ACCENT_RIGHTARROW: c_int = 5;
const ACCENT_LEFTARROW: c_int = 6;
const ACCENT_OVERBRACE: c_int = 7;
const ACCENT_UNDERBRACE: c_int = 8;
// TexBoxStyle
const BOX_FRAME: c_int = 0;
const BOX_PHANTOM: c_int = 1;
// TexTableStyle
const TABLE_MATRIX: c_int = 0;
const TABLE_ALIGNED: c_int = 1;
const TABLE_CASES: c_int = 2;

/// TexNode (tex_math.h)
#[repr(C)]
pub struct TexNode {
    kind: c_int,
    cls: c_int,
    font: c_uint,
    text: *mut c_char,
    left: *mut c_char,
    right: *mut c_char,
    body: *mut TexNode,
    under: *mut TexNode,
    over: *mut TexNode,
    items: *mut GPtrArray,
    big: c_int,
    delim: c_int,
    limits: c_int,
    style: c_int,
    em: f64,
}

/// TexSymbol (tex_symbols.h)
#[repr(C)]
struct TexSymbol {
    name: *const c_char,
    text: *const c_char,
    cls: c_int,
    italic: glib::Gboolean,
}

extern "C" {
    fn tex_symbol_find(name: *const c_char) -> *const TexSymbol;
    fn tex_symbol_find_text(text: *const c_char) -> *const TexSymbol;
    fn tex_symbol_big_op(name: *const c_char, text: *mut *const c_char, limits: *mut c_int) -> glib::Gboolean;
    fn tex_symbol_function(name: *const c_char, text: *mut *const c_char, limits: *mut c_int) -> glib::Gboolean;
    fn tex_symbol_accent(name: *const c_char, kind: *mut c_int, glyph: *mut *const c_char) -> glib::Gboolean;
    fn tex_symbol_negated(rel: *const c_char) -> *const c_char;
    fn g_utf8_get_char_validated(p: *const c_char, max_len: isize) -> u32;
    fn g_unichar_to_utf8(c: u32, outbuf: *mut c_char) -> c_int;
    fn g_ascii_strtod(nptr: *const c_char, endptr: *mut *mut c_char) -> f64;
}

// --- The tree while parsing ---

/// A node as TexNode has it; items: ROW items, rows: TABLE rows
struct Node {
    kind: c_int,
    cls: c_int,
    font: c_uint,
    text: Option<Vec<u8>>,
    left: Option<Vec<u8>>,
    right: Option<Vec<u8>>,
    body: Option<Box<Node>>,
    under: Option<Box<Node>>,
    over: Option<Box<Node>>,
    items: Vec<Box<Node>>,
    rows: Vec<Vec<Box<Node>>>,
    big: c_int,
    delim: c_int,
    limits: c_int,
    style: c_int,
    em: f64,
}

fn node_new(kind: c_int) -> Box<Node> {
    Box::new(Node {
        kind,
        cls: ORD,
        font: 0,
        text: None,
        left: None,
        right: None,
        body: None,
        under: None,
        over: None,
        items: Vec::new(),
        rows: Vec::new(),
        big: 0,
        delim: 0,
        limits: 0,
        style: 0,
        em: 0.0,
    })
}

fn atom_new(text: &[u8], cls: c_int, font: c_uint) -> Box<Node> {
    let mut n = node_new(ATOM);
    n.text = Some(text.to_vec());
    n.cls = cls;
    n.font = font;
    n
}

fn space_new(em: f64) -> Box<Node> {
    let mut n = node_new(SPACE);
    n.em = em;
    n
}

fn row_of(items: Vec<Box<Node>>) -> Box<Node> {
    let mut row = node_new(ROW);
    row.items = items;
    row
}

/// The C string of bytes (cut at a NUL), from g_malloc()
fn c_string(b: &Option<Vec<u8>>) -> *mut c_char {
    b.as_ref().map_or(null_mut(), |b| glib::strdup(glib::until_nul(b)))
}

unsafe extern "C" fn free_node(p: *mut c_void) {
    tex_node_free(p.cast());
}

unsafe extern "C" fn free_row(p: *mut c_void) {
    glib::g_ptr_array_unref(p.cast());
}

fn node_array(items: Vec<Box<Node>>) -> *mut GPtrArray {
    // SAFETY: a new array of new nodes, freed with them
    unsafe {
        let a = glib::g_ptr_array_new_with_free_func(Some(free_node));
        for n in items {
            glib::g_ptr_array_add(a, to_c(n).cast());
        }
        a
    }
}

/// The TexNode of a node, with its children
fn to_c(n: Box<Node>) -> *mut TexNode {
    let n = *n;
    let items = match n.kind {
        ROW => node_array(n.items),
        TABLE => {
            // SAFETY: an array of arrays, each freed by the outer one
            unsafe {
                let rows = glib::g_ptr_array_new_with_free_func(Some(free_row));
                for row in n.rows {
                    glib::g_ptr_array_add(rows, node_array(row).cast());
                }
                rows
            }
        }
        _ => null_mut(),
    };
    let c = TexNode {
        kind: n.kind,
        cls: n.cls,
        font: n.font,
        text: c_string(&n.text),
        left: c_string(&n.left),
        right: c_string(&n.right),
        body: n.body.map_or(null_mut(), to_c),
        under: n.under.map_or(null_mut(), to_c),
        over: n.over.map_or(null_mut(), to_c),
        items,
        big: n.big,
        delim: n.delim,
        limits: n.limits,
        style: n.style,
        em: n.em,
    };
    // SAFETY: g_malloc never fails; the block is the size of a TexNode,
    // aligned as g_malloc aligns (enough for a double)
    unsafe {
        let p = glib::g_malloc0(std::mem::size_of::<TexNode>()) as *mut TexNode;
        p.write(c);
        p
    }
}

/// # Safety
/// `node` is NULL or a TexNode of tex_math_parse().
#[no_mangle]
pub unsafe extern "C" fn tex_node_free(node: *mut TexNode) {
    let Some(n) = node.as_mut() else {
        return;
    };
    glib::g_free(n.text.cast());
    glib::g_free(n.left.cast());
    glib::g_free(n.right.cast());
    tex_node_free(n.body);
    tex_node_free(n.under);
    tex_node_free(n.over);
    if !n.items.is_null() {
        glib::g_ptr_array_unref(n.items);
    }
    glib::g_free(node.cast());
}

/// # Safety
/// `node` is NULL or a TexNode.
#[no_mangle]
pub unsafe extern "C" fn tex_node_class(node: *const TexNode) -> c_int {
    let Some(n) = node.as_ref() else {
        return ORD;
    };
    match n.kind {
        ATOM | ROW => n.cls, // a row: ORD, or set by \mathrel{...}
        SCRIPTS => tex_node_class(n.body),
        FRAC | FENCED => INNER,
        ACCENT if n.style == ACCENT_OVERBRACE || n.style == ACCENT_UNDERBRACE => OP,
        _ => ORD,
    }
}

// --- Characters ---

/// Fonts of the letters (\mathbb...)
#[derive(Clone, Copy, PartialEq)]
enum Variant {
    /// Letters italic
    Normal,
    Roman,
    Bold,
    Italic,
    BoldItalic,
    Bb,
    Cal,
    Frak,
    Mono,
}

fn push_char(out: &mut Vec<u8>, c: u32) {
    if let Some(ch) = char::from_u32(c) {
        out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
    }
}

/// The ASCII letter or digit c in the variant (ℝ for R in \mathbb), into
/// out; its font
fn styled_char(c: u8, v: Variant, out: &mut Vec<u8>) -> c_uint {
    let upper = c.is_ascii_uppercase();
    let lower = c.is_ascii_lowercase();
    let digit = c.is_ascii_digit();
    let mut font = 0;
    let mut mapped = 0u32;
    let hole = |holes: &[u8], cps: &[u32]| holes.iter().position(|&h| h == c).map(|i| cps[i]);
    match v {
        Variant::Normal => {
            if upper || lower {
                font = FONT_ITALIC;
            }
        }
        Variant::Italic => font = FONT_ITALIC,
        Variant::Bold => font = FONT_BOLD,
        Variant::BoldItalic => font = FONT_BOLD | if upper || lower { FONT_ITALIC } else { 0 },
        Variant::Mono => font = FONT_MONO,
        Variant::Bb => {
            let h = if upper { hole(b"CHNPQRZ", &[0x2102, 0x210D, 0x2115, 0x2119, 0x211A, 0x211D, 0x2124]) } else { None };
            mapped = match h {
                Some(cp) => cp,
                None if upper => 0x1D538 + (c - b'A') as u32,
                None if lower => 0x1D552 + (c - b'a') as u32,
                None if digit => 0x1D7D8 + (c - b'0') as u32,
                None => 0,
            };
        }
        Variant::Cal => {
            let h = if upper || lower {
                hole(b"BEFHILMRego", &[0x212C, 0x2130, 0x2131, 0x210B, 0x2110, 0x2112, 0x2133, 0x211B, 0x212F, 0x210A, 0x2134])
            } else {
                None
            };
            mapped = match h {
                Some(cp) => cp,
                None if upper => 0x1D49C + (c - b'A') as u32,
                None if lower => 0x1D4B6 + (c - b'a') as u32,
                None => 0,
            };
        }
        Variant::Frak => {
            let h = if upper { hole(b"CHIRZ", &[0x212D, 0x210C, 0x2111, 0x211C, 0x2128]) } else { None };
            mapped = match h {
                Some(cp) => cp,
                None if upper => 0x1D504 + (c - b'A') as u32,
                None if lower => 0x1D51E + (c - b'a') as u32,
                None => 0,
            };
        }
        Variant::Roman => {}
    }
    push_char(out, if mapped != 0 { mapped } else { c as u32 });
    font
}

/// Class of a character typed as such
fn char_class(c: u32) -> c_int {
    match c {
        0x2B | 0x2D | 0x2A => return BIN,                         // + - *
        0x3D | 0x3C | 0x3E | 0x3A => return REL,                  // = < > :
        0x28 | 0x5B => return OPEN,                               // ( [
        0x29 | 0x5D | 0x21 | 0x3F => return CLOSE,                // ) ] ! ?
        0x2C | 0x3B => return PUNCT,                              // , ;
        _ => {}
    }
    // A Unicode symbol typed directly: its class as a command
    let mut buf = [0u8; 8];
    // SAFETY: room for any UTF-8 sequence and its NUL
    unsafe {
        g_unichar_to_utf8(c, buf.as_mut_ptr().cast());
        tex_symbol_find_text(buf.as_ptr().cast()).as_ref().map_or(ORD, |s| s.cls)
    }
}

// --- Parser ---

/// g_utf8_skip: the length a first byte announces
fn utf8_skip(b: u8) -> usize {
    match b {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        0xF8..=0xFB => 5,
        0xFC..=0xFD => 6,
        _ => 1,
    }
}

struct Parser {
    /// The text and a NUL
    s: Vec<u8>,
    p: usize,
    depth: i32,
    /// Inside a \sqrt[...] index: ']' ends the row
    brackets: i32,
    variant: Variant,
}

fn has_prefix(s: &[u8], prefix: &[u8]) -> bool {
    s.starts_with(prefix)
}

/// The bytes of a C string up to its NUL
fn c_bytes(p: *const c_char) -> Vec<u8> {
    // SAFETY: NULL or a C string of tex_symbols
    unsafe { glib::cstr(p).map(|b| b.to_vec()).unwrap_or_default() }
}

/// Text of \text{...}: escapes resolved, $ signs dropped, spaces kept
fn plain_text(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let at = |i: usize| raw.get(i).copied().unwrap_or(0);
    let mut i = 0;
    while i < raw.len() {
        let c = raw[i];
        if c == b'\\' && at(i + 1) != 0 && b"{}$%&#_ ".contains(&at(i + 1)) {
            out.push(at(i + 1));
            i += 1;
        } else if c == b'\\' && at(i + 1) == b'\\' {
            out.push(b' ');
            i += 1;
        } else if c == b'~' {
            out.extend_from_slice("\u{A0}".as_bytes());
        } else if c != b'$' && c != b'{' && c != b'}' && c != b'\n' {
            out.push(c);
        } else if c == b'\n' {
            out.push(b' ');
        }
        i += 1;
    }
    out
}

/// A dimension ("1em", "3mu", "-2pt") in em
fn dimension_em(text: &[u8]) -> f64 {
    let t = glib::cstring(text);
    let mut end: *mut c_char = null_mut();
    // SAFETY: a C string; end points into it
    let (v, consumed) = unsafe {
        let v = g_ascii_strtod(t.as_ptr(), &mut end);
        (v, end.offset_from(t.as_ptr()) as usize)
    };
    if consumed == 0 {
        return 0.5;
    }
    let mut rest = &t.as_bytes()[consumed..];
    while rest.first() == Some(&b' ') {
        rest = &rest[1..];
    }
    if has_prefix(rest, b"mu") {
        v / 18.0
    } else if has_prefix(rest, b"pt") {
        v / 10.0
    } else if has_prefix(rest, b"ex") {
        v * 0.43
    } else if has_prefix(rest, b"mm") {
        v / 3.5
    } else if has_prefix(rest, b"cm") {
        v / 0.35
    } else if has_prefix(rest, b"in") {
        v * 7.2
    } else {
        v // em
    }
}

impl Parser {
    fn at(&self, i: usize) -> u8 {
        self.s.get(i).copied().unwrap_or(0)
    }

    fn c(&self) -> u8 {
        self.at(self.p)
    }

    /// g_utf8_next_char(), stopped at the NUL (C stepped over it after an
    /// invalid first byte and read past the string)
    fn next_char(&self, i: usize) -> usize {
        for k in 1..utf8_skip(self.at(i)) {
            if self.at(i + k) == 0 {
                return i + k;
            }
        }
        i + utf8_skip(self.at(i))
    }

    /// The bytes from..to, cut at a NUL (g_strndup())
    fn bytes(&self, from: usize, to: usize) -> Vec<u8> {
        glib::until_nul(&self.s[from.min(self.s.len())..to.min(self.s.len())]).to_vec()
    }

    fn skip_space(&mut self) {
        while matches!(self.c(), b' ' | b'\t' | b'\n' | b'\r') {
            self.p += 1;
        }
    }

    /// At \name (not followed by a letter)
    fn at_command(&self, name: &[u8]) -> bool {
        let p = self.p;
        if self.at(p) != b'\\' {
            return false;
        }
        // strncmp(): stops at the first difference or NUL
        for (k, &b) in name.iter().enumerate() {
            if self.at(p + 1 + k) != b {
                return false;
            }
        }
        !self.at(p + 1 + name.len()).is_ascii_alphabetic()
    }

    /// The command at p (after its backslash): its letters, or one
    /// character; spaces after a word are skipped
    fn read_command(&mut self) -> Vec<u8> {
        self.p += 1; // backslash
        let start = self.p;
        if self.c().is_ascii_alphabetic() {
            while self.c().is_ascii_alphabetic() {
                self.p += 1;
            }
            let mut name = self.bytes(start, self.p);
            if self.c() == b'*' && (name == b"operatorname" || name == b"tag") {
                self.p += 1;
                name.push(b'*');
            }
            self.skip_space();
            return name;
        }
        if self.c() == 0 {
            return Vec::new();
        }
        let next = self.next_char(self.p);
        let name = self.bytes(start, next);
        self.p = next;
        name
    }

    /// The text of a {...} group as written (nested braces kept), or of
    /// the next character; None at the end
    fn read_raw_group(&mut self) -> Option<Vec<u8>> {
        self.skip_space();
        if self.c() == 0 {
            return None;
        }
        if self.c() != b'{' {
            let start = self.p;
            self.p = self.next_char(self.p);
            return Some(self.bytes(start, self.p));
        }
        self.p += 1;
        let start = self.p;
        let mut depth = 1;
        while self.c() != 0 {
            if self.c() == b'\\' && self.at(self.p + 1) != 0 {
                self.p += 2;
                continue;
            }
            if self.c() == b'{' {
                depth += 1;
            }
            if self.c() == b'}' {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            self.p += 1;
        }
        let text = self.bytes(start, self.p);
        if self.c() == b'}' {
            self.p += 1;
        }
        Some(text)
    }

    /// The dimension argument of \hspace, \kern: {1em} or 1em
    fn read_dimension(&mut self) -> f64 {
        self.skip_space();
        if self.c() == b'{' {
            let raw = self.read_raw_group().unwrap_or_default();
            return dimension_em(&raw);
        }
        let start = self.p;
        while matches!(self.c(), b'-' | b'.' | b' ') || self.c().is_ascii_digit() {
            self.p += 1;
        }
        while self.c().is_ascii_alphabetic() && self.p - start < 16 {
            self.p += 1;
        }
        dimension_em(&self.bytes(start, self.p))
    }

    /// The argument of a command: a group, or one token
    fn parse_arg(&mut self) -> Box<Node> {
        self.skip_space();
        if self.c() == b'{' {
            self.p += 1;
            let row = self.parse_row();
            if self.c() == b'}' {
                self.p += 1;
            }
            return row;
        }
        if matches!(self.c(), 0 | b'}' | b'&') {
            return node_new(ROW);
        }
        if self.c().is_ascii_digit() {
            let digit = self.c();
            self.p += 1;
            let mut s = Vec::new();
            let font = styled_char(digit, self.variant, &mut s);
            return atom_new(&s, ORD, font);
        }
        self.parse_item().unwrap_or_else(|| node_new(ROW))
    }

    /// The argument parsed in a variant (\mathbb{R})
    fn parse_arg_in(&mut self, v: Variant) -> Box<Node> {
        let saved = self.variant;
        self.variant = v;
        let n = self.parse_arg();
        self.variant = saved;
        n
    }

    /// A delimiter after \left, \right, \big: its text ("" for '.')
    fn read_delim(&mut self) -> Vec<u8> {
        self.skip_space();
        if self.c() == 0 {
            return Vec::new();
        }
        if self.c() == b'\\' {
            let name = self.read_command();
            return match name.as_slice() {
                b"{" => b"{".to_vec(),
                b"}" => b"}".to_vec(),
                b"|" => "‖".as_bytes().to_vec(),
                // SAFETY: a C string
                _ => unsafe { tex_symbol_find(glib::cstring(&name).as_ptr()).as_ref() }.map_or(Vec::new(), |s| c_bytes(s.text)),
            };
        }
        let start = self.p;
        self.p = self.next_char(self.p);
        match self.at(start) {
            b'.' => Vec::new(),
            b'<' => "⟨".as_bytes().to_vec(),
            b'>' => "⟩".as_bytes().to_vec(),
            _ => self.bytes(start, self.p),
        }
    }

    /// Column alignments of an environment, and its table style
    fn env_alignments(&mut self, env: &[u8]) -> (Vec<u8>, c_int) {
        if matches!(env, b"array" | b"alignat" | b"alignat*" | b"alignedat") {
            let spec = self.read_raw_group().unwrap_or_default();
            let mut cols: Vec<u8> = spec.iter().copied().filter(|c| matches!(c, b'l' | b'c' | b'r')).collect();
            let mut style = TABLE_MATRIX;
            if !env.starts_with(b"ar") {
                style = TABLE_ALIGNED;
                cols = b"rl".to_vec();
            }
            if cols.is_empty() {
                cols = b"c".to_vec();
            }
            return (cols, style);
        }
        if has_prefix(env, b"align") || has_prefix(env, b"split") || has_prefix(env, b"eqnarray") {
            return (if has_prefix(env, b"eqnarray") { b"rcl".to_vec() } else { b"rl".to_vec() }, TABLE_ALIGNED);
        }
        if has_prefix(env, b"gather") {
            return (b"c".to_vec(), TABLE_ALIGNED);
        }
        if env.windows(5).any(|w| w == b"cases") {
            return (b"l".to_vec(), TABLE_CASES);
        }
        (b"c".to_vec(), TABLE_MATRIX)
    }

    /// \begin{env} ... \end{env}, \begin read
    fn parse_environment(&mut self) -> Option<Box<Node>> {
        let env = self.read_raw_group()?;
        let env = glib::strip(&env).to_vec();
        let (aligns, style) = self.env_alignments(&env);
        let mut rows = self.parse_rows(false);
        if self.at_command(b"end") {
            self.read_command();
            self.read_raw_group();
        }
        let plain = has_prefix(&env, b"equation") || env == b"displaymath" || env == b"math";
        let mut result = if plain && rows.len() == 1 && rows[0].len() == 1 {
            rows.remove(0).remove(0)
        } else {
            let mut t = node_new(TABLE);
            t.rows = rows;
            t.text = Some(aligns);
            t.style = style;
            t.em = if style == TABLE_ALIGNED { 2.0 } else { 1.0 };
            t
        };
        let fence: Option<(&str, &str)> = match env.as_slice() {
            b"pmatrix" => Some(("(", ")")),
            b"bmatrix" => Some(("[", "]")),
            b"Bmatrix" => Some(("{", "}")),
            b"vmatrix" => Some(("|", "|")),
            b"Vmatrix" => Some(("‖", "‖")),
            b"cases" | b"dcases" => Some(("{", "")),
            b"rcases" => Some(("", "}")),
            _ => None,
        };
        if let Some((left, right)) = fence {
            let mut fenced = node_new(FENCED);
            fenced.left = Some(left.as_bytes().to_vec());
            fenced.right = Some(right.as_bytes().to_vec());
            fenced.body = Some(result);
            result = fenced;
        }
        Some(result)
    }

    /// The optional [...] of \sqrt and \xrightarrow
    fn bracket_row(&mut self) -> Option<Box<Node>> {
        self.skip_space();
        if self.c() != b'[' {
            return None;
        }
        self.p += 1;
        self.brackets += 1;
        let row = self.parse_row();
        self.brackets -= 1;
        if self.c() == b']' {
            self.p += 1;
        }
        Some(row)
    }

    /// \text{...} and the like: the plain text of a raw group
    fn group_text(&mut self) -> Vec<u8> {
        plain_text(&self.read_raw_group().unwrap_or_default())
    }

    /// The command whose name was read
    fn parse_command(&mut self, name: &[u8]) -> Option<Box<Node>> {
        // Spaces and escaped characters
        const SPACES: &[(&[u8], f64)] = &[
            (b",", 3.0 / 18.0),
            (b":", 4.0 / 18.0),
            (b">", 4.0 / 18.0),
            (b";", 5.0 / 18.0),
            (b"!", -3.0 / 18.0),
            (b" ", 1.0 / 3.0),
            (b"quad", 1.0),
            (b"qquad", 2.0),
            (b"enspace", 0.5),
            (b"thinspace", 3.0 / 18.0),
            (b"medspace", 4.0 / 18.0),
            (b"thickspace", 5.0 / 18.0),
            (b"negthinspace", -3.0 / 18.0),
            (b"negmedspace", -4.0 / 18.0),
            (b"negthickspace", -5.0 / 18.0),
            (b"space", 1.0 / 3.0),
            (b"nobreakspace", 1.0 / 3.0),
        ];
        if let Some(&(_, em)) = SPACES.iter().find(|(n, _)| *n == name) {
            return Some(space_new(em));
        }
        match name {
            b"{" => return Some(atom_new(b"{", OPEN, 0)),
            b"}" => return Some(atom_new(b"}", CLOSE, 0)),
            b"|" => return Some(atom_new("‖".as_bytes(), ORD, 0)),
            [c] if b"#$%&_".contains(c) => return Some(atom_new(name, ORD, 0)),
            _ => {}
        }
        let cname = glib::cstring(name);
        // SAFETY: tex_symbols reads a C string and returns static data
        unsafe {
            if let Some(sym) = tex_symbol_find(cname.as_ptr()).as_ref() {
                let mut font = 0;
                if sym.italic != 0 && self.variant != Variant::Roman && self.variant != Variant::Bold {
                    font |= FONT_ITALIC;
                }
                if self.variant == Variant::Bold || self.variant == Variant::BoldItalic {
                    font |= FONT_BOLD;
                }
                return Some(atom_new(&c_bytes(sym.text), sym.cls, font));
            }
            let mut text: *const c_char = null();
            let mut limits: c_int = 0;
            if tex_symbol_big_op(cname.as_ptr(), &mut text, &mut limits) != 0 {
                let mut n = atom_new(&c_bytes(text), OP, 0);
                n.big = 1;
                n.limits = limits;
                return Some(n);
            }
            if tex_symbol_function(cname.as_ptr(), &mut text, &mut limits) != 0 {
                let mut n = atom_new(&c_bytes(text), OP, 0);
                n.limits = limits;
                return Some(n);
            }
            let mut accent: c_int = 0;
            if tex_symbol_accent(cname.as_ptr(), &mut accent, &mut text) != 0 {
                let mut n = node_new(ACCENT);
                n.style = accent;
                n.text = (!text.is_null()).then(|| c_bytes(text));
                n.body = Some(self.parse_arg());
                if accent == ACCENT_OVERBRACE || accent == ACCENT_UNDERBRACE {
                    n.limits = LIMITS_ALWAYS;
                }
                return Some(n);
            }
        }

        // Fractions and roots
        if matches!(name, b"frac" | b"dfrac" | b"tfrac" | b"cfrac") {
            let mut n = node_new(FRAC);
            n.style = match name[0] {
                b'd' | b'c' => FRAC_DISPLAY,
                b't' => FRAC_TEXT,
                _ => FRAC_AUTO,
            };
            n.body = Some(self.parse_arg());
            n.under = Some(self.parse_arg());
            return Some(n);
        }
        if matches!(name, b"binom" | b"dbinom" | b"tbinom") {
            let mut frac = node_new(FRAC);
            frac.style = FRAC_NO_BAR;
            frac.body = Some(self.parse_arg());
            frac.under = Some(self.parse_arg());
            let mut n = node_new(FENCED);
            n.left = Some(b"(".to_vec());
            n.right = Some(b")".to_vec());
            n.body = Some(frac);
            return Some(n);
        }
        if name == b"sqrt" {
            let mut n = node_new(SQRT);
            n.under = self.bracket_row();
            n.body = Some(self.parse_arg());
            return Some(n);
        }

        // Delimiters
        if name == b"left" {
            let mut n = node_new(FENCED);
            n.left = Some(self.read_delim());
            n.body = Some(self.parse_row());
            if self.at_command(b"right") {
                self.read_command();
                n.right = Some(self.read_delim());
            } else {
                n.right = Some(Vec::new());
            }
            return Some(n);
        }
        if name == b"right" {
            // without \left
            self.read_delim();
            return None;
        }
        if name == b"middle" {
            let d = self.read_delim();
            let mut n = atom_new(&d, REL, 0);
            n.delim = 1;
            return Some(n);
        }
        if has_prefix(name, b"big") || has_prefix(name, b"Big") {
            let mut rest = &name[3..];
            let mut size = if name[0] == b'b' { 1 } else { 2 };
            if rest.first() == Some(&b'g') {
                size += 2;
                rest = &rest[1..];
            }
            if rest.is_empty() || (matches!(rest[0], b'l' | b'r' | b'm') && rest.len() == 1) {
                let cls = match rest.first() {
                    Some(b'l') => OPEN,
                    Some(b'r') => CLOSE,
                    Some(b'm') => REL,
                    _ => ORD,
                };
                let d = self.read_delim();
                let mut n = atom_new(&d, cls, 0);
                n.delim = 1;
                n.big = size;
                return Some(n);
            }
        }

        // Fonts and text
        const VARIANTS: &[(&[u8], Variant)] = &[
            (b"mathrm", Variant::Roman),
            (b"mathup", Variant::Roman),
            (b"mathsf", Variant::Roman),
            (b"mathbf", Variant::Bold),
            (b"mathit", Variant::Italic),
            (b"mathnormal", Variant::Normal),
            (b"boldsymbol", Variant::BoldItalic),
            (b"bm", Variant::BoldItalic),
            (b"mathbb", Variant::Bb),
            (b"mathcal", Variant::Cal),
            (b"mathscr", Variant::Cal),
            (b"mathfrak", Variant::Frak),
            (b"mathtt", Variant::Mono),
            (b"Bbb", Variant::Bb),
        ];
        if let Some(&(_, v)) = VARIANTS.iter().find(|(n, _)| *n == name) {
            return Some(self.parse_arg_in(v));
        }
        const TEXTS: &[(&[u8], c_uint)] = &[
            (b"text", 0),
            (b"textrm", 0),
            (b"textnormal", 0),
            (b"textup", 0),
            (b"textsf", 0),
            (b"mbox", 0),
            (b"hbox", 0),
            (b"textbf", FONT_BOLD),
            (b"textit", FONT_ITALIC),
            (b"emph", FONT_ITALIC),
            (b"texttt", FONT_MONO),
        ];
        if let Some(&(_, font)) = TEXTS.iter().find(|(n, _)| *n == name) {
            let text = self.group_text();
            return Some(atom_new(&text, ORD, font));
        }
        if name == b"operatorname" || name == b"operatorname*" {
            let text = self.group_text();
            let mut n = atom_new(&text, OP, 0);
            n.limits = if name.len() > 12 { LIMITS_DISPLAY } else { LIMITS_SIDE };
            return Some(n);
        }

        // Classes
        const CLASSES: &[(&[u8], c_int)] = &[
            (b"mathop", OP),
            (b"mathrel", REL),
            (b"mathbin", BIN),
            (b"mathord", ORD),
            (b"mathopen", OPEN),
            (b"mathclose", CLOSE),
            (b"mathpunct", PUNCT),
            (b"mathinner", INNER),
        ];
        if let Some(&(_, cls)) = CLASSES.iter().find(|(n, _)| *n == name) {
            let mut n = self.parse_arg();
            if n.kind == ATOM {
                n.cls = cls;
                if cls == OP {
                    n.limits = LIMITS_DISPLAY;
                }
            } else if n.kind == ROW {
                n.cls = cls;
                if n.items.len() == 1 && n.items[0].kind == ATOM {
                    let mut only = n.items.remove(0);
                    only.cls = cls;
                    if cls == OP {
                        only.limits = LIMITS_DISPLAY;
                    }
                    return Some(only);
                }
            }
            return Some(n);
        }

        // Stacking
        if matches!(name, b"overset" | b"stackrel" | b"underset") {
            let mut n = node_new(SCRIPTS);
            let script = self.parse_arg();
            n.body = Some(self.parse_arg());
            if name[0] == b'u' {
                n.under = Some(script);
            } else {
                n.over = Some(script);
            }
            n.limits = LIMITS_ALWAYS;
            return Some(n);
        }
        if name == b"xrightarrow" || name == b"xleftarrow" {
            let mut n = node_new(SCRIPTS);
            n.under = self.bracket_row();
            n.over = Some(self.parse_arg());
            n.body = Some(atom_new(if name[1] == b'r' { "⟶" } else { "⟵" }.as_bytes(), REL, 0));
            n.limits = LIMITS_ALWAYS;
            return Some(n);
        }
        if name == b"substack" {
            self.skip_space();
            if self.c() != b'{' {
                return Some(self.parse_arg());
            }
            self.p += 1;
            let mut n = node_new(TABLE);
            n.rows = self.parse_rows(false);
            if self.c() == b'}' {
                self.p += 1;
            }
            n.text = Some(b"c".to_vec());
            n.style = TABLE_MATRIX;
            n.em = 0.0;
            return Some(n);
        }
        if name == b"begin" {
            return self.parse_environment();
        }
        if name == b"end" {
            self.read_raw_group();
            return None;
        }

        // Modulo
        if name == b"bmod" {
            return Some(atom_new(b"mod", BIN, 0));
        }
        if name == b"pmod" || name == b"pod" {
            let arg = self.parse_arg();
            let mut items = vec![space_new(1.0), atom_new(b"(", OPEN, 0)];
            if name[1] == b'm' {
                items.push(atom_new(b"mod", ORD, 0));
                items.push(space_new(1.0 / 3.0));
            }
            items.push(arg);
            items.push(atom_new(b")", CLOSE, 0));
            return Some(row_of(items));
        }
        if name == b"mod" {
            return Some(row_of(vec![space_new(1.0), atom_new(b"mod", ORD, 0), space_new(1.0 / 3.0)]));
        }

        // Boxes
        if name == b"boxed" || name == b"fbox" {
            let mut n = node_new(BOX);
            n.style = BOX_FRAME;
            n.body = Some(if name[0] == b'f' { atom_new(&self.group_text(), ORD, 0) } else { self.parse_arg() });
            return Some(n);
        }
        if matches!(name, b"phantom" | b"hphantom" | b"vphantom") {
            let mut n = node_new(BOX);
            n.style = BOX_PHANTOM;
            n.body = Some(self.parse_arg());
            return Some(n);
        }

        // \not before a relation
        if name == b"not" {
            let Some(mut n) = self.parse_item() else {
                return Some(atom_new(b"/", REL, 0));
            };
            if n.kind != ATOM {
                return Some(n);
            }
            let text = n.text.take().unwrap_or_default();
            // SAFETY: a C string; tex_symbols returns static text or NULL
            let negated = unsafe { tex_symbol_negated(glib::cstring(&text).as_ptr()) };
            n.text = Some(if negated.is_null() {
                let mut t = glib::until_nul(&text).to_vec();
                t.extend_from_slice("\u{338}".as_bytes());
                t
            } else {
                c_bytes(negated)
            });
            return Some(n);
        }

        // Equation numbers
        if name == b"tag" || name == b"tag*" {
            let text = self.group_text();
            let shown = if name.len() > 3 {
                text
            } else {
                let mut s = b"(".to_vec();
                s.extend_from_slice(&text);
                s.push(b')');
                s
            };
            return Some(row_of(vec![space_new(2.0), atom_new(&shown, ORD, 0)]));
        }

        // Spacing with a length
        if matches!(name, b"hspace" | b"kern" | b"mkern" | b"mspace" | b"hskip" | b"mskip") {
            if self.c() == b'*' {
                self.p += 1;
            }
            return Some(space_new(self.read_dimension()));
        }

        // Ignored, with their argument
        if matches!(name, b"label" | b"color" | b"cline" | b"eqref" | b"ref" | b"hyperref" | b"href") {
            self.read_raw_group();
            return None;
        }
        if name == b"textcolor" || name == b"colorbox" {
            self.read_raw_group();
            return Some(self.parse_arg());
        }
        // Ignored
        const IGNORED: &[&[u8]] = &[
            b"displaystyle",
            b"textstyle",
            b"scriptstyle",
            b"scriptscriptstyle",
            b"nonumber",
            b"notag",
            b"hline",
            b"hdashline",
            b"limits",
            b"nolimits",
            b"mathstrut",
            b"strut",
            b"allowbreak",
            b"nobreak",
            b"relax",
            b"normalsize",
            b"small",
            b"large",
            b"Large",
        ];
        if IGNORED.contains(&name) {
            return None;
        }

        // Unknown: its name, upright
        let mut shown = b"\\".to_vec();
        shown.extend_from_slice(name);
        Some(atom_new(&shown, ORD, 0))
    }

    /// One item, without its scripts; None when it shows nothing (\label)
    fn parse_item(&mut self) -> Option<Box<Node>> {
        self.skip_space();
        let p = self.p;
        let c = self.c();
        if matches!(c, 0 | b'}' | b'&') {
            return None;
        }
        if self.depth >= MAX_DEPTH {
            // Too deep: the rest as text
            let rest = glib::until_nul(&self.s[p..]).to_vec();
            self.p += rest.len();
            return Some(atom_new(&rest, ORD, 0));
        }
        self.depth += 1;
        let result;
        if c == b'{' {
            self.p += 1;
            let row = self.parse_row();
            if self.c() == b'}' {
                self.p += 1;
            }
            result = Some(row);
        } else if c == b'\\' {
            let name = self.read_command();
            result = self.parse_command(&name);
        } else if c.is_ascii_digit() || (c == b'.' && self.at(p + 1).is_ascii_digit()) {
            let mut s = Vec::new();
            let mut font = 0;
            while self.c().is_ascii_digit() || (self.c() == b'.' && self.at(self.p + 1).is_ascii_digit()) {
                font = styled_char(self.c(), self.variant, &mut s);
                self.p += 1;
            }
            result = Some(atom_new(&s, ORD, font));
        } else if c.is_ascii_alphabetic() {
            let mut s = Vec::new();
            let font = styled_char(c, self.variant, &mut s);
            self.p += 1;
            result = Some(atom_new(&s, ORD, font));
        } else if c == b'~' {
            self.p += 1;
            result = Some(space_new(1.0 / 3.0));
        } else if c == b'\'' {
            self.p += 1;
            result = Some(atom_new("′".as_bytes(), ORD, 0));
        } else {
            // SAFETY: s ends with a NUL, p is before it
            let ch = unsafe { g_utf8_get_char_validated(self.s[p..].as_ptr().cast(), -1) };
            let invalid = ch == u32::MAX || ch == u32::MAX - 1;
            let next = if invalid { p + 1 } else { self.next_char(p) };
            self.p = next;
            result = Some(if invalid {
                atom_new("\u{FFFD}".as_bytes(), ORD, 0)
            } else {
                let text = self.bytes(p, next);
                let cls = char_class(ch);
                let shown: &[u8] = match ch {
                    0x2D => "−".as_bytes(),
                    0x2A => "∗".as_bytes(),
                    _ => &text,
                };
                atom_new(shown, cls, 0)
            });
        }
        self.depth -= 1;
        result
    }

    /// An item and its scripts (x_i^2, f'', \sum\limits_0)
    fn parse_scripted(&mut self) -> Option<Box<Node>> {
        self.skip_space();
        let mut base = None;
        if self.c() != b'^' && self.c() != b'_' {
            base = Some(self.parse_item()?);
        }
        let mut over: Option<Box<Node>> = None;
        let mut under: Option<Box<Node>> = None;
        let mut limits = -1;
        loop {
            self.skip_space();
            if self.c() == b'\'' {
                // Primes join the base: f′
                let mut primes = Vec::new();
                while self.c() == b'\'' {
                    primes.extend_from_slice("′".as_bytes());
                    self.p += 1;
                }
                let prime = atom_new(&primes, ORD, 0);
                let mut b = base.take().unwrap_or_else(|| node_new(ROW));
                if b.kind != ROW || b.cls != ORD {
                    b = row_of(vec![b]);
                }
                b.items.push(prime);
                base = Some(b);
            } else if self.c() == b'^' && over.is_none() {
                self.p += 1;
                over = Some(self.parse_arg());
            } else if self.c() == b'_' && under.is_none() {
                self.p += 1;
                under = Some(self.parse_arg());
            } else if self.at_command(b"limits") || self.at_command(b"nolimits") || self.at_command(b"displaylimits") {
                let name = self.read_command();
                limits = match name.as_slice() {
                    b"limits" => LIMITS_ALWAYS,
                    b"nolimits" => LIMITS_SIDE,
                    _ => LIMITS_DISPLAY,
                };
            } else {
                break;
            }
        }
        let mut base = base.unwrap_or_else(|| node_new(ROW));
        if limits >= 0 && base.kind == ATOM {
            base.limits = limits;
        }
        if over.is_none() && under.is_none() {
            return Some(base);
        }
        if base.kind == SCRIPTS
            && base.limits == LIMITS_ALWAYS
            && ((over.is_some() && base.over.is_none()) || (under.is_some() && base.under.is_none()))
        {
            // \underbrace's label after \overset...: fill the free place
            if base.over.is_none() {
                base.over = over;
            }
            if base.under.is_none() {
                base.under = under;
            }
            return Some(base);
        }
        let mut n = node_new(SCRIPTS);
        n.limits = if limits >= 0 {
            limits
        } else if (base.kind == ATOM && base.cls == OP) || base.kind == ACCENT {
            base.limits
        } else {
            LIMITS_SIDE
        };
        n.body = Some(base);
        n.over = over;
        n.under = under;
        Some(n)
    }

    /// At a token that ends a row (not consumed)
    fn at_row_end(&self) -> bool {
        let c = self.c();
        c == 0
            || c == b'}'
            || c == b'&'
            || (c == b'\\' && self.at(self.p + 1) == b'\\')
            || self.at_command(b"right")
            || self.at_command(b"end")
            || self.at_command(b"cr")
            || (c == b']' && self.brackets > 0)
    }

    fn parse_row(&mut self) -> Box<Node> {
        let mut row = node_new(ROW);
        loop {
            self.skip_space();
            if self.at_row_end() {
                break;
            }
            let before = self.p;
            if let Some(n) = self.parse_scripted() {
                row.items.push(n);
            }
            if self.p == before {
                self.p += 1; // never stuck
            }
        }
        row
    }

    /// Rows of cells separated by & and \\ up to \end (or '}', or the
    /// end); at the top, stray '}', \right and \end are skipped
    fn parse_rows(&mut self, top: bool) -> Vec<Vec<Box<Node>>> {
        let mut rows: Vec<Vec<Box<Node>>> = Vec::new();
        let mut row: Vec<Box<Node>> = Vec::new();
        let mut cell = node_new(ROW);
        loop {
            // Continue the cell after a skipped token
            let part = self.parse_row();
            cell.items.extend(part.items);
            if self.c() == b'&' {
                self.p += 1;
                row.push(std::mem::replace(&mut cell, node_new(ROW)));
            } else if (self.c() == b'\\' && self.at(self.p + 1) == b'\\') || self.at_command(b"cr") {
                self.p += if self.at(self.p + 1) == b'\\' { 2 } else { 3 };
                self.skip_space();
                if self.c() == b'[' {
                    // \\[2pt]
                    if let Some(close) = glib::until_nul(&self.s[self.p..]).iter().position(|&b| b == b']') {
                        self.p += close + 1;
                    }
                }
                row.push(std::mem::replace(&mut cell, node_new(ROW)));
                rows.push(std::mem::take(&mut row));
            } else if top && self.c() == b'}' {
                self.p += 1;
            } else if self.at_command(b"right") {
                self.read_command();
                self.read_delim();
            } else if top && self.at_command(b"end") {
                self.read_command();
                self.read_raw_group();
            } else {
                break;
            }
        }
        let last_empty = cell.items.is_empty() && row.is_empty();
        row.push(cell);
        rows.push(row);
        // A last \\ leaves an empty row
        if rows.len() > 1 && last_empty {
            rows.pop();
        }
        rows
    }
}

/// # Safety
/// `tex` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn tex_math_parse(tex: *const c_char) -> *mut TexNode {
    let mut s = glib::cstr(tex).unwrap_or_default().to_vec();
    s.push(0);
    let mut ps = Parser { s, p: 0, depth: 0, brackets: 0, variant: Variant::Normal };
    let mut rows = ps.parse_rows(true);
    if rows.len() == 1 && rows[0].len() == 1 {
        let mut only = rows.remove(0).remove(0);
        if only.kind == ROW && only.items.len() == 1 && only.cls == ORD {
            return to_c(only.items.remove(0));
        }
        return to_c(only);
    }
    // & or \\ outside an environment: aligned rows, as MathJax shows them
    let columns = rows.iter().any(|r| r.len() > 1);
    let mut n = node_new(TABLE);
    n.rows = rows;
    n.style = TABLE_ALIGNED;
    n.text = Some(if columns { b"rl".to_vec() } else { b"c".to_vec() });
    n.em = 2.0;
    to_c(n)
}

// --- Linear text ---

/// The characters of text, walked as g_utf8_strlen() does but stopped at
/// its end (C could step past the NUL after an invalid first byte)
fn utf8_len(text: &[u8]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < text.len() {
        i += utf8_skip(text[i]);
        n += 1;
    }
    n
}

/// True when the text of n needs parentheses as a fraction part or a script
fn needs_parens(n: Option<&TexNode>, text: &[u8]) -> bool {
    match n {
        None => false,
        Some(n) if n.kind == ATOM || n.kind == FENCED => false,
        Some(_) => utf8_len(text) > 1,
    }
}

unsafe fn append_cstr(out: &mut Vec<u8>, p: *const c_char) {
    if let Some(b) = glib::cstr(p) {
        out.extend_from_slice(b);
    }
}

unsafe fn append_part(out: &mut Vec<u8>, n: *const TexNode) {
    let mut part = Vec::new();
    append_text(&mut part, n);
    if needs_parens(n.as_ref(), &part) {
        out.push(b'(');
        out.extend_from_slice(&part);
        out.push(b')');
    } else {
        out.extend_from_slice(&part);
    }
}

unsafe fn append_text(out: &mut Vec<u8>, node: *const TexNode) {
    let Some(n) = node.as_ref() else {
        return;
    };
    match n.kind {
        ROW => {
            for &item in glib::ptr_array_items::<TexNode>(n.items) {
                append_text(out, item);
            }
        }
        ATOM => append_cstr(out, n.text),
        FRAC => {
            if n.style == FRAC_NO_BAR {
                append_text(out, n.body);
                out.push(b' ');
                append_text(out, n.under);
            } else {
                append_part(out, n.body);
                out.push(b'/');
                append_part(out, n.under);
            }
        }
        SQRT => {
            if !n.under.is_null() {
                out.push(b'[');
                append_text(out, n.under);
                out.push(b']');
            }
            out.extend_from_slice("√".as_bytes());
            append_part(out, n.body);
        }
        SCRIPTS => {
            append_text(out, n.body);
            if !n.under.is_null() {
                out.push(b'_');
                append_part(out, n.under);
            }
            if !n.over.is_null() {
                out.push(b'^');
                append_part(out, n.over);
            }
        }
        FENCED => {
            append_cstr(out, n.left);
            append_text(out, n.body);
            append_cstr(out, n.right);
        }
        ACCENT => {
            append_text(out, n.body);
            match n.style {
                ACCENT_GLYPH | ACCENT_WIDE => {
                    const COMBINING: &[(&str, &str)] = &[
                        ("ˆ", "\u{302}"),
                        ("ˇ", "\u{30C}"),
                        ("˜", "\u{303}"),
                        ("´", "\u{301}"),
                        ("`", "\u{300}"),
                        ("˙", "\u{307}"),
                        ("¨", "\u{308}"),
                        ("˘", "\u{306}"),
                        ("˚", "\u{30A}"),
                    ];
                    if let Some(glyph) = glib::cstr(n.text) {
                        for (g, combining) in COMBINING {
                            if glyph == g.as_bytes() {
                                out.extend_from_slice(combining.as_bytes());
                            }
                        }
                    }
                }
                ACCENT_OVERLINE => out.extend_from_slice("\u{305}".as_bytes()),
                ACCENT_UNDERLINE => out.extend_from_slice("\u{332}".as_bytes()),
                ACCENT_VEC | ACCENT_RIGHTARROW => out.extend_from_slice("\u{20D7}".as_bytes()),
                ACCENT_LEFTARROW => out.extend_from_slice("\u{20D6}".as_bytes()),
                _ => {}
            }
        }
        TABLE => {
            for (r, &row) in glib::ptr_array_items::<GPtrArray>(n.items).iter().enumerate() {
                if r > 0 {
                    out.extend_from_slice(b"; ");
                }
                for (c, &cell) in glib::ptr_array_items::<TexNode>(row).iter().enumerate() {
                    if c > 0 && n.style != TABLE_ALIGNED {
                        out.extend_from_slice(b", ");
                    }
                    append_text(out, cell);
                }
            }
        }
        SPACE => {
            if n.em >= 0.25 && out.last().is_some_and(|&b| b != b' ') {
                out.push(b' ');
            }
        }
        BOX => {
            if n.style == BOX_FRAME {
                append_text(out, n.body);
            }
        }
        _ => {}
    }
}

/// # Safety
/// `node` is NULL or a TexNode.
#[no_mangle]
pub unsafe extern "C" fn tex_math_to_text(node: *const TexNode) -> *mut c_char {
    let mut out = Vec::new();
    append_text(&mut out, node);
    glib::strdup(glib::until_nul(&out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain() {
        assert_eq!(plain_text(b"a\\_b ~$c$\n"), "a_b \u{A0}c ".as_bytes());
    }

    #[test]
    fn lengths() {
        assert_eq!(utf8_len("é√".as_bytes()), 2);
        assert_eq!(utf8_len(b"\xF0"), 1);
    }

    #[test]
    fn letters() {
        let mut out = Vec::new();
        assert_eq!(styled_char(b'R', Variant::Bb, &mut out), 0);
        assert_eq!(out, "ℝ".as_bytes());
    }
}

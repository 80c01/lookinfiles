//! TeX math parsed into a tree of boxes (markup/tex_math.rs)
//!
//! The parser builds a tree of TexNode that math_paintable lays out.

#![forbid(unsafe_code)]

use crate::glib;
use crate::markup::tex_symbols::Accent;
use crate::markup::tex_symbols::Limits;
use crate::markup::tex_symbols::MathClass;
use crate::markup::tex_symbols::{
    tex_symbol_accent, tex_symbol_big_op, tex_symbol_find, tex_symbol_find_text, tex_symbol_function,
    tex_symbol_negated,
};

const MAX_DEPTH: i32 = 64;

/// What a node of a formula is
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum NodeKind {
    Row,
    Atom,
    Frac,
    Sqrt,
    Scripts,
    Fenced,
    Accent,
    Table,
    Space,
    Box,
}

const FONT_ITALIC: u32 = 1;
const FONT_BOLD: u32 = 2;
const FONT_MONO: u32 = 4;
/// The look of a fraction
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum FracStyle {
    Auto,
    Display,
    Text,
    NoBar,
}

/// What a box shows
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BoxStyle {
    Frame,
    Phantom,
}

/// The alignment of a table
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum TableStyle {
    Matrix,
    Aligned,
    Cases,
}

// --- The tree while parsing ---

/// A box of the formula (its texts without a NUL byte)
#[derive(Debug)]
pub struct TexNode {
    pub kind: NodeKind,
    pub cls: MathClass,
    pub font: u32,
    pub text: Option<Vec<u8>>,
    pub left: Option<Vec<u8>>,
    pub right: Option<Vec<u8>>,
    pub body: Option<Box<TexNode>>,
    pub under: Option<Box<TexNode>>,
    pub over: Option<Box<TexNode>>,
    /// The items of a ROW
    pub items: Vec<Box<TexNode>>,
    /// The rows of a TABLE, cells in each
    pub rows: Vec<Vec<Box<TexNode>>>,
    pub big: i32,
    pub delim: i32,
    pub limits: Limits,
    /// What an accent draws
    pub accent: Accent,
    pub frac: FracStyle,
    pub table: TableStyle,
    pub boxed: BoxStyle,
    pub em: f64,
}

impl TexNode {
    fn new(kind: NodeKind) -> Box<TexNode> {
        Box::new(TexNode {
            kind,
            cls: MathClass::Ord,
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
            limits: Limits::Side,
            accent: Accent::Glyph,
            frac: FracStyle::Auto,
            table: TableStyle::Matrix,
            boxed: BoxStyle::Frame,
            em: 0.0,
        })
    }
}

fn atom_new(text: &[u8], cls: MathClass, font: u32) -> Box<TexNode> {
    let mut n = TexNode::new(NodeKind::Atom);
    n.text = Some(text.to_vec());
    n.cls = cls;
    n.font = font;
    n
}

fn space_new(em: f64) -> Box<TexNode> {
    let mut n = TexNode::new(NodeKind::Space);
    n.em = em;
    n
}

fn row_of(items: Vec<Box<TexNode>>) -> Box<TexNode> {
    let mut row = TexNode::new(NodeKind::Row);
    row.items = items;
    row
}

impl TexNode {
    /// The texts cut at a NUL byte, as C strings had them
    fn cut_texts(&mut self) {
        for t in [&mut self.text, &mut self.left, &mut self.right].into_iter().flatten() {
            let end = glib::until_nul(t).len();
            t.truncate(end);
        }
        for child in [&mut self.body, &mut self.under, &mut self.over].into_iter().flatten() {
            child.cut_texts();
        }
        for item in self.items.iter_mut().chain(self.rows.iter_mut().flatten()) {
            item.cut_texts();
        }
    }
}

/// The class of a node for spacing (ORD for none)
pub fn tex_node_class(node: Option<&TexNode>) -> MathClass {
    let Some(n) = node else {
        return MathClass::Ord;
    };
    match n.kind {
        NodeKind::Atom | NodeKind::Row => n.cls, // a row: ORD, or set by \mathrel{...}
        NodeKind::Scripts => tex_node_class(n.body.as_deref()),
        NodeKind::Frac | NodeKind::Fenced => MathClass::Inner,
        NodeKind::Accent if n.accent == Accent::Overbrace || n.accent == Accent::Underbrace => MathClass::Op,
        _ => MathClass::Ord,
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
fn styled_char(c: u8, v: Variant, out: &mut Vec<u8>) -> u32 {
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
            let h =
                if upper { hole(b"CHNPQRZ", &[0x2102, 0x210D, 0x2115, 0x2119, 0x211A, 0x211D, 0x2124]) } else { None };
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
                hole(
                    b"BEFHILMRego",
                    &[0x212C, 0x2130, 0x2131, 0x210B, 0x2110, 0x2112, 0x2133, 0x211B, 0x212F, 0x210A, 0x2134],
                )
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
fn char_class(c: u32) -> MathClass {
    match c {
        0x2B | 0x2D | 0x2A => return MathClass::Bin,          // + - *
        0x3D | 0x3C | 0x3E | 0x3A => return MathClass::Rel,   // = < > :
        0x28 | 0x5B => return MathClass::Open,                // ( [
        0x29 | 0x5D | 0x21 | 0x3F => return MathClass::Close, // ) ] ! ?
        0x2C | 0x3B => return MathClass::Punct,               // , ;
        _ => {}
    }
    // A Unicode symbol typed directly: its class as a command
    tex_symbol_find_text(&glib::unichar_to_utf8(c)).map_or(MathClass::Ord, |s| s.cls)
}

// --- Parser ---

/// g_utf8_get_char_validated() of the character at the start of s (a NUL
/// ends s): None when it is not a valid character
fn char_validated(s: &[u8]) -> Option<u32> {
    let n = utf8_skip(*s.first()?);
    let c = std::str::from_utf8(s.get(..n)?).ok()?.chars().next()?;
    Some(c as u32)
}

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
    let t = glib::until_nul(text);
    let (v, consumed) = glib::ascii_strtod(t);
    if consumed == 0 {
        return 0.5;
    }
    let mut rest = &t[consumed..];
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
    fn parse_arg(&mut self) -> Box<TexNode> {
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
            return TexNode::new(NodeKind::Row);
        }
        if self.c().is_ascii_digit() {
            let digit = self.c();
            self.p += 1;
            let mut s = Vec::new();
            let font = styled_char(digit, self.variant, &mut s);
            return atom_new(&s, MathClass::Ord, font);
        }
        self.parse_item().unwrap_or_else(|| TexNode::new(NodeKind::Row))
    }

    /// The argument parsed in a variant (\mathbb{R})
    fn parse_arg_in(&mut self, v: Variant) -> Box<TexNode> {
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
                _ => tex_symbol_find(&name).map_or(Vec::new(), |s| s.text.as_bytes().to_vec()),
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
    fn env_alignments(&mut self, env: &[u8]) -> (Vec<u8>, TableStyle) {
        if matches!(env, b"array" | b"alignat" | b"alignat*" | b"alignedat") {
            let spec = self.read_raw_group().unwrap_or_default();
            let mut cols: Vec<u8> = spec.iter().copied().filter(|c| matches!(c, b'l' | b'c' | b'r')).collect();
            let mut style = TableStyle::Matrix;
            if !env.starts_with(b"ar") {
                style = TableStyle::Aligned;
                cols = b"rl".to_vec();
            }
            if cols.is_empty() {
                cols = b"c".to_vec();
            }
            return (cols, style);
        }
        if has_prefix(env, b"align") || has_prefix(env, b"split") || has_prefix(env, b"eqnarray") {
            return (if has_prefix(env, b"eqnarray") { b"rcl".to_vec() } else { b"rl".to_vec() }, TableStyle::Aligned);
        }
        if has_prefix(env, b"gather") {
            return (b"c".to_vec(), TableStyle::Aligned);
        }
        if env.windows(5).any(|w| w == b"cases") {
            return (b"l".to_vec(), TableStyle::Cases);
        }
        (b"c".to_vec(), TableStyle::Matrix)
    }

    /// \begin{env} ... \end{env}, \begin read
    fn parse_environment(&mut self) -> Option<Box<TexNode>> {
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
            let mut t = TexNode::new(NodeKind::Table);
            t.rows = rows;
            t.text = Some(aligns);
            t.table = style;
            t.em = if style == TableStyle::Aligned { 2.0 } else { 1.0 };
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
            let mut fenced = TexNode::new(NodeKind::Fenced);
            fenced.left = Some(left.as_bytes().to_vec());
            fenced.right = Some(right.as_bytes().to_vec());
            fenced.body = Some(result);
            result = fenced;
        }
        Some(result)
    }

    /// The optional [...] of \sqrt and \xrightarrow
    fn bracket_row(&mut self) -> Option<Box<TexNode>> {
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

    /// A space, an escaped character, a symbol, a function or an accent
    fn symbol(&mut self, name: &[u8]) -> Option<Box<TexNode>> {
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
            b"{" => return Some(atom_new(b"{", MathClass::Open, 0)),
            b"}" => return Some(atom_new(b"}", MathClass::Close, 0)),
            b"|" => return Some(atom_new("‖".as_bytes(), MathClass::Ord, 0)),
            [c] if b"#$%&_".contains(c) => return Some(atom_new(name, MathClass::Ord, 0)),
            _ => {}
        }
        {
            if let Some(sym) = tex_symbol_find(name) {
                let mut font = 0;
                if sym.italic && self.variant != Variant::Roman && self.variant != Variant::Bold {
                    font |= FONT_ITALIC;
                }
                if self.variant == Variant::Bold || self.variant == Variant::BoldItalic {
                    font |= FONT_BOLD;
                }
                return Some(atom_new(sym.text.as_bytes(), sym.cls, font));
            }
            if let Some((text, limits)) = tex_symbol_big_op(name) {
                let mut n = atom_new(text.as_bytes(), MathClass::Op, 0);
                n.big = 1;
                n.limits = limits;
                return Some(n);
            }
            if let Some((text, limits)) = tex_symbol_function(name) {
                let mut n = atom_new(text.as_bytes(), MathClass::Op, 0);
                n.limits = limits;
                return Some(n);
            }
            if let Some((accent, text)) = tex_symbol_accent(name) {
                let mut n = TexNode::new(NodeKind::Accent);
                n.accent = accent;
                n.text = text.map(|t| t.as_bytes().to_vec());
                n.body = Some(self.parse_arg());
                if accent == Accent::Overbrace || accent == Accent::Underbrace {
                    n.limits = Limits::Always;
                }
                return Some(n);
            }
        }
        None
    }

    /// A fraction or a root
    fn fraction(&mut self, name: &[u8]) -> Option<Box<TexNode>> {
        // Fractions and roots
        if matches!(name, b"frac" | b"dfrac" | b"tfrac" | b"cfrac") {
            let mut n = TexNode::new(NodeKind::Frac);
            n.frac = match name[0] {
                b'd' | b'c' => FracStyle::Display,
                b't' => FracStyle::Text,
                _ => FracStyle::Auto,
            };
            n.body = Some(self.parse_arg());
            n.under = Some(self.parse_arg());
            return Some(n);
        }
        if matches!(name, b"binom" | b"dbinom" | b"tbinom") {
            let mut frac = TexNode::new(NodeKind::Frac);
            frac.frac = FracStyle::NoBar;
            frac.body = Some(self.parse_arg());
            frac.under = Some(self.parse_arg());
            let mut n = TexNode::new(NodeKind::Fenced);
            n.left = Some(b"(".to_vec());
            n.right = Some(b")".to_vec());
            n.body = Some(frac);
            return Some(n);
        }
        if name == b"sqrt" {
            let mut n = TexNode::new(NodeKind::Sqrt);
            n.under = self.bracket_row();
            n.body = Some(self.parse_arg());
            return Some(n);
        }
        None
    }

    /// What changes the font or the class of its argument
    fn styled(&mut self, name: &[u8]) -> Option<Box<TexNode>> {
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
        const TEXTS: &[(&[u8], u32)] = &[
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
            return Some(atom_new(&text, MathClass::Ord, font));
        }
        if name == b"operatorname" || name == b"operatorname*" {
            let text = self.group_text();
            let mut n = atom_new(&text, MathClass::Op, 0);
            n.limits = if name.len() > 12 { Limits::Display } else { Limits::Side };
            return Some(n);
        }

        // Classes
        const CLASSES: &[(&[u8], MathClass)] = &[
            (b"mathop", MathClass::Op),
            (b"mathrel", MathClass::Rel),
            (b"mathbin", MathClass::Bin),
            (b"mathord", MathClass::Ord),
            (b"mathopen", MathClass::Open),
            (b"mathclose", MathClass::Close),
            (b"mathpunct", MathClass::Punct),
            (b"mathinner", MathClass::Inner),
        ];
        if let Some(&(_, cls)) = CLASSES.iter().find(|(n, _)| *n == name) {
            let mut n = self.parse_arg();
            if n.kind == NodeKind::Atom {
                n.cls = cls;
                if cls == MathClass::Op {
                    n.limits = Limits::Display;
                }
            } else if n.kind == NodeKind::Row {
                n.cls = cls;
                if n.items.len() == 1 && n.items[0].kind == NodeKind::Atom {
                    let mut only = n.items.remove(0);
                    only.cls = cls;
                    if cls == MathClass::Op {
                        only.limits = Limits::Display;
                    }
                    return Some(only);
                }
            }
            return Some(n);
        }
        None
    }

    /// What sets one thing over or under another
    fn stacked(&mut self, name: &[u8]) -> Option<Box<TexNode>> {
        // Stacking
        if matches!(name, b"overset" | b"stackrel" | b"underset") {
            let mut n = TexNode::new(NodeKind::Scripts);
            let script = self.parse_arg();
            n.body = Some(self.parse_arg());
            if name[0] == b'u' {
                n.under = Some(script);
            } else {
                n.over = Some(script);
            }
            n.limits = Limits::Always;
            return Some(n);
        }
        if name == b"xrightarrow" || name == b"xleftarrow" {
            let mut n = TexNode::new(NodeKind::Scripts);
            n.under = self.bracket_row();
            n.over = Some(self.parse_arg());
            n.body = Some(atom_new(if name[1] == b'r' { "⟶" } else { "⟵" }.as_bytes(), MathClass::Rel, 0));
            n.limits = Limits::Always;
            return Some(n);
        }
        if name == b"substack" {
            self.skip_space();
            if self.c() != b'{' {
                return Some(self.parse_arg());
            }
            self.p += 1;
            let mut n = TexNode::new(NodeKind::Table);
            n.rows = self.parse_rows(false);
            if self.c() == b'}' {
                self.p += 1;
            }
            n.text = Some(b"c".to_vec());
            n.table = TableStyle::Matrix;
            n.em = 0.0;
            return Some(n);
        }
        None
    }

    /// A modulo or a box
    fn modulo_or_box(&mut self, name: &[u8]) -> Option<Box<TexNode>> {
        // Modulo
        if name == b"bmod" {
            return Some(atom_new(b"mod", MathClass::Bin, 0));
        }
        if name == b"pmod" || name == b"pod" {
            let arg = self.parse_arg();
            let mut items = vec![space_new(1.0), atom_new(b"(", MathClass::Open, 0)];
            if name[1] == b'm' {
                items.push(atom_new(b"mod", MathClass::Ord, 0));
                items.push(space_new(1.0 / 3.0));
            }
            items.push(arg);
            items.push(atom_new(b")", MathClass::Close, 0));
            return Some(row_of(items));
        }
        if name == b"mod" {
            return Some(row_of(vec![space_new(1.0), atom_new(b"mod", MathClass::Ord, 0), space_new(1.0 / 3.0)]));
        }

        // Boxes
        if name == b"boxed" || name == b"fbox" {
            let mut n = TexNode::new(NodeKind::Box);
            n.boxed = BoxStyle::Frame;
            n.body =
                Some(if name[0] == b'f' { atom_new(&self.group_text(), MathClass::Ord, 0) } else { self.parse_arg() });
            return Some(n);
        }
        if matches!(name, b"phantom" | b"hphantom" | b"vphantom") {
            let mut n = TexNode::new(NodeKind::Box);
            n.boxed = BoxStyle::Phantom;
            n.body = Some(self.parse_arg());
            return Some(n);
        }
        None
    }

    /// What follows a \not, struck through
    fn negated(&mut self) -> Option<Box<TexNode>> {
        let Some(mut n) = self.parse_item() else {
            return Some(atom_new(b"/", MathClass::Rel, 0));
        };
        if n.kind != NodeKind::Atom {
            return Some(n);
        }
        let text = n.text.take().unwrap_or_default();
        n.text = Some(match tex_symbol_negated(&text) {
            None => {
                let mut t = glib::until_nul(&text).to_vec();
                t.extend_from_slice("\u{338}".as_bytes());
                t
            }
            Some(negated) => negated.as_bytes().to_vec(),
        });
        Some(n)
    }

    /// The command whose name was read
    fn parse_command(&mut self, name: &[u8]) -> Option<Box<TexNode>> {
        if let Some(n) = self.symbol(name) {
            return Some(n);
        }

        if let Some(n) = self.fraction(name) {
            return Some(n);
        }

        // Delimiters
        if name == b"left" {
            let mut n = TexNode::new(NodeKind::Fenced);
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
            let mut n = atom_new(&d, MathClass::Rel, 0);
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
                    Some(b'l') => MathClass::Open,
                    Some(b'r') => MathClass::Close,
                    Some(b'm') => MathClass::Rel,
                    _ => MathClass::Ord,
                };
                let d = self.read_delim();
                let mut n = atom_new(&d, cls, 0);
                n.delim = 1;
                n.big = size;
                return Some(n);
            }
        }

        if let Some(n) = self.styled(name) {
            return Some(n);
        }

        if let Some(n) = self.stacked(name) {
            return Some(n);
        }

        if name == b"begin" {
            return self.parse_environment();
        }
        if name == b"end" {
            self.read_raw_group();
            return None;
        }

        if let Some(n) = self.modulo_or_box(name) {
            return Some(n);
        }

        // \not before a relation
        if name == b"not" {
            return self.negated();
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
            return Some(row_of(vec![space_new(2.0), atom_new(&shown, MathClass::Ord, 0)]));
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
        Some(atom_new(&shown, MathClass::Ord, 0))
    }

    /// One item, without its scripts; None when it shows nothing (\label)
    fn parse_item(&mut self) -> Option<Box<TexNode>> {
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
            return Some(atom_new(&rest, MathClass::Ord, 0));
        }
        self.depth += 1;

        let result = if c == b'{' {
            self.p += 1;
            let row = self.parse_row();
            if self.c() == b'}' {
                self.p += 1;
            }
            Some(row)
        } else if c == b'\\' {
            let name = self.read_command();
            self.parse_command(&name)
        } else if c.is_ascii_digit() || (c == b'.' && self.at(p + 1).is_ascii_digit()) {
            let mut s = Vec::new();
            let mut font = 0;
            while self.c().is_ascii_digit() || (self.c() == b'.' && self.at(self.p + 1).is_ascii_digit()) {
                font = styled_char(self.c(), self.variant, &mut s);
                self.p += 1;
            }
            Some(atom_new(&s, MathClass::Ord, font))
        } else if c.is_ascii_alphabetic() {
            let mut s = Vec::new();
            let font = styled_char(c, self.variant, &mut s);
            self.p += 1;
            Some(atom_new(&s, MathClass::Ord, font))
        } else if c == b'~' {
            self.p += 1;
            Some(space_new(1.0 / 3.0))
        } else if c == b'\'' {
            self.p += 1;
            Some(atom_new("′".as_bytes(), MathClass::Ord, 0))
        } else {
            let ch = char_validated(&self.s[p..]);
            let invalid = ch.is_none();
            let ch = ch.unwrap_or(0);
            let next = if invalid { p + 1 } else { self.next_char(p) };
            self.p = next;
            Some(if invalid {
                atom_new("\u{FFFD}".as_bytes(), MathClass::Ord, 0)
            } else {
                let text = self.bytes(p, next);
                let cls = char_class(ch);
                let shown: &[u8] = match ch {
                    0x2D => "−".as_bytes(),
                    0x2A => "∗".as_bytes(),
                    _ => &text,
                };
                atom_new(shown, cls, 0)
            })
        };
        self.depth -= 1;
        result
    }

    /// An item and its scripts (x_i^2, f'', \sum\limits_0)
    fn parse_scripted(&mut self) -> Option<Box<TexNode>> {
        self.skip_space();
        let mut base = None;
        if self.c() != b'^' && self.c() != b'_' {
            base = Some(self.parse_item()?);
        }
        let mut over: Option<Box<TexNode>> = None;
        let mut under: Option<Box<TexNode>> = None;
        let mut limits = None;
        loop {
            self.skip_space();
            if self.c() == b'\'' {
                // Primes join the base: f′
                let mut primes = Vec::new();
                while self.c() == b'\'' {
                    primes.extend_from_slice("′".as_bytes());
                    self.p += 1;
                }
                let prime = atom_new(&primes, MathClass::Ord, 0);
                let mut b = base.take().unwrap_or_else(|| TexNode::new(NodeKind::Row));
                if b.kind != NodeKind::Row || b.cls != MathClass::Ord {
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
                limits = Some(match name.as_slice() {
                    b"limits" => Limits::Always,
                    b"nolimits" => Limits::Side,
                    _ => Limits::Display,
                });
            } else {
                break;
            }
        }
        let mut base = base.unwrap_or_else(|| TexNode::new(NodeKind::Row));
        if let Some(limits) = limits.filter(|_| base.kind == NodeKind::Atom) {
            base.limits = limits;
        }
        if over.is_none() && under.is_none() {
            return Some(base);
        }
        if base.kind == NodeKind::Scripts
            && base.limits == Limits::Always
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
        let mut n = TexNode::new(NodeKind::Scripts);
        n.limits = if let Some(limits) = limits {
            limits
        } else if (base.kind == NodeKind::Atom && base.cls == MathClass::Op) || base.kind == NodeKind::Accent {
            base.limits
        } else {
            Limits::Side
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

    fn parse_row(&mut self) -> Box<TexNode> {
        let mut row = TexNode::new(NodeKind::Row);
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
    fn parse_rows(&mut self, top: bool) -> Vec<Vec<Box<TexNode>>> {
        let mut rows: Vec<Vec<Box<TexNode>>> = Vec::new();
        let mut row: Vec<Box<TexNode>> = Vec::new();
        let mut cell = TexNode::new(NodeKind::Row);
        loop {
            // Continue the cell after a skipped token
            let part = self.parse_row();
            cell.items.extend(part.items);
            if self.c() == b'&' {
                self.p += 1;
                row.push(std::mem::replace(&mut cell, TexNode::new(NodeKind::Row)));
            } else if (self.c() == b'\\' && self.at(self.p + 1) == b'\\') || self.at_command(b"cr") {
                self.p += if self.at(self.p + 1) == b'\\' { 2 } else { 3 };
                self.skip_space();
                if self.c() == b'[' {
                    // \\[2pt]
                    if let Some(close) = glib::until_nul(&self.s[self.p..]).iter().position(|&b| b == b']') {
                        self.p += close + 1;
                    }
                }
                row.push(std::mem::replace(&mut cell, TexNode::new(NodeKind::Row)));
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

/// The tree of a formula (up to a NUL byte)
pub fn tex_math_parse(tex: &[u8]) -> Box<TexNode> {
    let mut n = parse(tex);
    n.cut_texts();
    n
}

fn parse(tex: &[u8]) -> Box<TexNode> {
    let mut s = glib::until_nul(tex).to_vec();
    s.push(0);
    let mut ps = Parser { s, p: 0, depth: 0, brackets: 0, variant: Variant::Normal };
    let mut rows = ps.parse_rows(true);
    if rows.len() == 1 && rows[0].len() == 1 {
        let mut only = rows.remove(0).remove(0);
        if only.kind == NodeKind::Row && only.items.len() == 1 && only.cls == MathClass::Ord {
            return only.items.remove(0);
        }
        return only;
    }
    // & or \\ outside an environment: aligned rows, as MathJax shows them
    let columns = rows.iter().any(|r| r.len() > 1);
    let mut n = TexNode::new(NodeKind::Table);
    n.rows = rows;
    n.table = TableStyle::Aligned;
    n.text = Some(if columns { b"rl".to_vec() } else { b"c".to_vec() });
    n.em = 2.0;
    n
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
        Some(n) if n.kind == NodeKind::Atom || n.kind == NodeKind::Fenced => false,
        Some(_) => utf8_len(text) > 1,
    }
}

fn append_cstr(out: &mut Vec<u8>, p: &Option<Vec<u8>>) {
    if let Some(b) = p {
        out.extend_from_slice(b);
    }
}

fn append_part(out: &mut Vec<u8>, n: Option<&TexNode>) {
    let mut part = Vec::new();
    append_text(&mut part, n);
    if needs_parens(n, &part) {
        out.push(b'(');
        out.extend_from_slice(&part);
        out.push(b')');
    } else {
        out.extend_from_slice(&part);
    }
}

fn append_text(out: &mut Vec<u8>, node: Option<&TexNode>) {
    let Some(n) = node else {
        return;
    };
    match n.kind {
        NodeKind::Row => {
            for item in &n.items {
                append_text(out, Some(item));
            }
        }
        NodeKind::Atom => append_cstr(out, &n.text),
        NodeKind::Frac => {
            if n.frac == FracStyle::NoBar {
                append_text(out, n.body.as_deref());
                out.push(b' ');
                append_text(out, n.under.as_deref());
            } else {
                append_part(out, n.body.as_deref());
                out.push(b'/');
                append_part(out, n.under.as_deref());
            }
        }
        NodeKind::Sqrt => {
            if n.under.is_some() {
                out.push(b'[');
                append_text(out, n.under.as_deref());
                out.push(b']');
            }
            out.extend_from_slice("√".as_bytes());
            append_part(out, n.body.as_deref());
        }
        NodeKind::Scripts => {
            append_text(out, n.body.as_deref());
            if n.under.is_some() {
                out.push(b'_');
                append_part(out, n.under.as_deref());
            }
            if n.over.is_some() {
                out.push(b'^');
                append_part(out, n.over.as_deref());
            }
        }
        NodeKind::Fenced => {
            append_cstr(out, &n.left);
            append_text(out, n.body.as_deref());
            append_cstr(out, &n.right);
        }
        NodeKind::Accent => {
            append_text(out, n.body.as_deref());
            match n.accent {
                Accent::Glyph | Accent::Wide => {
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
                    if let Some(glyph) = n.text.as_deref() {
                        for (g, combining) in COMBINING {
                            if glyph == g.as_bytes() {
                                out.extend_from_slice(combining.as_bytes());
                            }
                        }
                    }
                }
                Accent::Overline => out.extend_from_slice("\u{305}".as_bytes()),
                Accent::Underline => out.extend_from_slice("\u{332}".as_bytes()),
                Accent::Vec | Accent::Rightarrow => out.extend_from_slice("\u{20D7}".as_bytes()),
                Accent::Leftarrow => out.extend_from_slice("\u{20D6}".as_bytes()),
                _ => {}
            }
        }
        NodeKind::Table => {
            for (r, row) in n.rows.iter().enumerate() {
                if r > 0 {
                    out.extend_from_slice(b"; ");
                }
                for (c, cell) in row.iter().enumerate() {
                    if c > 0 && n.table != TableStyle::Aligned {
                        out.extend_from_slice(b", ");
                    }
                    append_text(out, Some(cell));
                }
            }
        }
        NodeKind::Space => {
            if n.em >= 0.25 && out.last().is_some_and(|&b| b != b' ') {
                out.push(b' ');
            }
        }
        NodeKind::Box => {
            if n.boxed == BoxStyle::Frame {
                append_text(out, n.body.as_deref());
            }
        }
    }
}

/// The formula as linear text ("x²" as "x^2", "(a+b)/2")
pub fn tex_math_to_text(node: Option<&TexNode>) -> Vec<u8> {
    let mut out = Vec::new();
    append_text(&mut out, node);
    glib::until_nul(&out).to_vec()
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

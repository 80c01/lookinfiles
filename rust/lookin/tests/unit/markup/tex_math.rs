//! tex_math: TeX math parsed into boxes.

use crate::support::{owned, Suite};
use lookin::glib::ptr_array_items;
use lookin::markup::tex_math::{tex_math_parse, tex_math_to_text, tex_node_class, tex_node_free, TexNode};
use std::ffi::{c_char, c_int, c_uint, CString};

pub const SUITE: Suite = Suite {
    name: "tex_math",
    display: false,
    cases: &[
        ("symbols", symbols),
        ("structures", structures),
        ("tables", tables),
        ("tree", tree),
        ("broken", broken),
    ],
    ..Suite::BASE
};

// TexKind, TexClass, TexFont, TexLimits, TexTableStyle (src/markup/tex_math.h)
const TEX_ROW: c_int = 0;
const TEX_SCRIPTS: c_int = 4;
const TEX_TABLE: c_int = 7;
const TEX_OP: c_int = 1;
const TEX_OPEN: c_int = 4;
const TEX_FONT_ITALIC: c_uint = 1 << 0;
const TEX_FONT_BOLD: c_uint = 1 << 1;
const TEX_LIMITS_DISPLAY: c_int = 1;
const TEX_LIMITS_ALWAYS: c_int = 2;
const TEX_TABLE_ALIGNED: c_int = 1;

/// The fields of TexNode (src/markup/tex_math.h; the Rust struct keeps
/// them private)
#[repr(C)]
struct Node {
    kind: c_int,
    cls: c_int,
    font: c_uint,
    text: *mut c_char,
    left: *mut c_char,
    right: *mut c_char,
    body: *mut Node,
    under: *mut Node,
    over: *mut Node,
    items: *mut glib::ffi::GPtrArray,
    big: c_int,
    delim: c_int,
    limits: c_int,
    style: c_int,
    em: f64,
}

/// A parsed formula, freed when dropped
struct Tree(*mut TexNode);

impl Drop for Tree {
    fn drop(&mut self) {
        // SAFETY: a tree of tex_math_parse()
        unsafe { tex_node_free(self.0) };
    }
}

impl Tree {
    fn root(&self) -> &Node {
        assert!(!self.0.is_null());
        // SAFETY: a live TexNode, of the layout of Node
        unsafe { &*self.0.cast::<Node>() }
    }
}

fn parse_bytes(tex: &[u8]) -> Tree {
    let c = CString::new(tex).unwrap();
    // SAFETY: a C string
    Tree(unsafe { tex_math_parse(c.as_ptr()) })
}

fn parse(tex: &str) -> Tree {
    parse_bytes(tex.as_bytes())
}

fn to_text(n: &Tree) -> String {
    // SAFETY: a live tree; the text is g_malloc'd
    unsafe { owned(tex_math_to_text(n.0)) }.unwrap()
}

/// Item i of a row or a table
fn item(n: &Node, i: usize) -> &Node {
    // SAFETY: the GPtrArray of TexNode of a live node
    unsafe { &*ptr_array_items::<Node>(n.items.cast())[i] }
}

fn class(n: &Node) -> c_int {
    // SAFETY: a live node
    unsafe { tex_node_class((n as *const Node).cast()) }
}

/// tex parsed, as linear text
fn check_text(tex: &str, expected: &str) {
    assert_eq!(to_text(&parse(tex)), expected, "{tex}");
}

fn symbols() {
    check_text("\\alpha + \\beta = \\Gamma", "α+β=Γ");
    check_text("a \\leq b \\to \\infty", "a≤b→∞");
    check_text("x - y * z", "x−y∗z");
    check_text("\\mathbb{R}^n \\times \\mathcal{L} \\mathfrak{g}", "ℝ^n×ℒ𝔤");
    check_text("\\mathbb{Q} \\mathbb{x}", "ℚ𝕩");
    check_text("\\not= \\not\\in \\neq", "≠∉≠");
    check_text("\\{ x \\mid x > 0 \\}", "{x∣x>0}");
    check_text("\\% \\$ \\#", "%$#");
    check_text("\\foo", "\\foo"); // unknown: kept
}

fn structures() {
    check_text("\\frac{a+b}{c}", "(a+b)/c");
    check_text("\\frac12", "1/2");
    check_text("\\sqrt{x+1}", "√(x+1)");
    check_text("\\sqrt[3]{x}", "[3]√x");
    check_text("x_i^2", "x_i^2");
    check_text("x^{n+1}", "x^(n+1)");
    check_text("f'(x)", "f′(x)");
    check_text("e^{i\\pi} + 1 = 0", "e^(iπ)+1=0");
    check_text("\\binom{n}{k}", "(n k)");
    check_text("\\left( \\frac{1}{2} \\right]", "(1/2]");
    check_text("\\left. x \\right|", "x|");
    check_text("\\hat{x} \\bar{y}", "x\u{302}y\u{305}");
    check_text("\\text{if } x", "if x");
    check_text("\\sin x \\quad \\lim_{n \\to \\infty}", "sinx lim_(n→∞)");
}

fn tables() {
    check_text("\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}", "(a, b; c, d)");
    check_text("\\begin{cases} 1 & x > 0 \\\\ 0 & \\text{else} \\end{cases}", "{1, x>0; 0, else");
    check_text("\\begin{aligned} a &= b \\\\ &= c \\end{aligned}", "a=b; =c");
    check_text("\\begin{equation} E = mc^2 \\end{equation}", "E=mc^2");
    // & and \\ outside an environment: aligned rows
    let t = parse("a &= b \\\\ c &= d");
    let n = t.root();
    assert_eq!(n.kind, TEX_TABLE);
    assert_eq!(n.style, TEX_TABLE_ALIGNED);
    // SAFETY: the items of a live table
    assert_eq!(unsafe { (*n.items).len }, 2);
}

fn tree() {
    let t = parse("\\sum_{i=1}^n i");
    let n = t.root();
    assert_eq!(n.kind, TEX_ROW);
    let sum = item(n, 0);
    assert_eq!(sum.kind, TEX_SCRIPTS);
    assert_eq!(sum.limits, TEX_LIMITS_DISPLAY);
    // SAFETY: the body of a live scripts node
    assert_eq!(unsafe { (*sum.body).big }, 1);
    assert_eq!(class(sum), TEX_OP);
    drop(t);

    let t = parse("\\int\\limits_0^1");
    assert_eq!(t.root().kind, TEX_SCRIPTS);
    assert_eq!(t.root().limits, TEX_LIMITS_ALWAYS);
    drop(t);

    // Letters italic, digits and functions upright
    let t = parse("x2\\sin");
    let n = t.root();
    assert_eq!(item(n, 0).font, TEX_FONT_ITALIC);
    assert_eq!(item(n, 1).font, 0);
    assert_eq!(item(n, 2).cls, TEX_OP);
    drop(t);

    let t = parse("\\mathbf{v}");
    let n = t.root();
    assert_eq!(if n.kind == TEX_ROW { item(n, 0).font } else { n.font }, TEX_FONT_BOLD);
    drop(t);

    let t = parse("\\bigl( x \\bigr)");
    let open = item(t.root(), 0);
    assert!(open.delim != 0);
    assert_eq!(open.big, 1);
    assert_eq!(open.cls, TEX_OPEN);
}

fn broken() {
    // Never NULL, never stuck
    const BROKEN: &[&[u8]] = &[
        b"", b"{", b"}", b"\\frac", b"\\frac{a", b"x^", b"_", b"\\left(", b"\\right)", b"\\begin{matrix} a &",
        b"\\end{matrix}", b"\\sqrt[", b"\\\\", b"&&", b"\\", b"{{{{", b"\\not", b"a'''", b"\xff\xfe",
        b"\\text{", b"\\operatorname", b"x^^2", b"\\big",
    ];
    for b in BROKEN {
        let t = parse_bytes(b);
        assert!(!t.0.is_null());
        // SAFETY: a live tree; the text is g_malloc'd (g_free(...to_text()))
        drop(unsafe { owned(tex_math_to_text(t.0)) });
    }
    // Deep nesting stops
    let deep = "{x^".repeat(2000);
    let t = parse(&deep);
    assert!(!t.0.is_null());
}

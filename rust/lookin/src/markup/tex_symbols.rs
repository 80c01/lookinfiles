//! The commands of TeX math that stand for one symbol, for tex_math
//! (src/markup/tex_symbols.h): Greek letters, operators, relations,
//! arrows, delimiters (\alpha: α), big operators, function names, accents
//! and the negated relations of \not.

use crate::glib::Gboolean;
use std::ffi::{c_char, c_int, CStr};
use std::ptr::null;

// TexClass (tex_math.h)
const ORD: c_int = 0;
const BIN: c_int = 2;
const REL: c_int = 3;
const OPEN: c_int = 4;
const CLOSE: c_int = 5;
const PUNCT: c_int = 6;
const INNER: c_int = 7;

// TexLimits
const SIDE: c_int = 0;
const DISPLAY: c_int = 1;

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

/// TexSymbol (tex_symbols.h)
#[repr(C)]
pub struct TexSymbol {
    name: *const c_char, // without its backslash
    pub(crate) text: *const c_char,
    pub(crate) cls: c_int,
    pub(crate) italic: Gboolean, // lowercase Greek: italic, as TeX sets it
}

// SAFETY: the pointers are to static strings, never written
unsafe impl Sync for TexSymbol {}

const fn sym(name: &'static CStr, text: &'static CStr, cls: c_int, italic: bool) -> TexSymbol {
    TexSymbol { name: name.as_ptr(), text: text.as_ptr(), cls, italic: italic as Gboolean }
}

/// Commands that stand for one character
static SYMBOLS: [TexSymbol; 282] = [
    sym(c"alpha", c"α", ORD, true), sym(c"beta", c"β", ORD, true),
    sym(c"gamma", c"γ", ORD, true), sym(c"delta", c"δ", ORD, true),
    sym(c"epsilon", c"ϵ", ORD, true), sym(c"varepsilon", c"ε", ORD, true),
    sym(c"zeta", c"ζ", ORD, true), sym(c"eta", c"η", ORD, true),
    sym(c"theta", c"θ", ORD, true), sym(c"vartheta", c"ϑ", ORD, true),
    sym(c"iota", c"ι", ORD, true), sym(c"kappa", c"κ", ORD, true),
    sym(c"varkappa", c"ϰ", ORD, true), sym(c"lambda", c"λ", ORD, true),
    sym(c"mu", c"μ", ORD, true), sym(c"nu", c"ν", ORD, true),
    sym(c"xi", c"ξ", ORD, true), sym(c"omicron", c"ο", ORD, true),
    sym(c"pi", c"π", ORD, true), sym(c"varpi", c"ϖ", ORD, true),
    sym(c"rho", c"ρ", ORD, true), sym(c"varrho", c"ϱ", ORD, true),
    sym(c"sigma", c"σ", ORD, true), sym(c"varsigma", c"ς", ORD, true),
    sym(c"tau", c"τ", ORD, true), sym(c"upsilon", c"υ", ORD, true),
    sym(c"phi", c"ϕ", ORD, true), sym(c"varphi", c"φ", ORD, true),
    sym(c"chi", c"χ", ORD, true), sym(c"psi", c"ψ", ORD, true),
    sym(c"omega", c"ω", ORD, true), sym(c"digamma", c"ϝ", ORD, true),
    sym(c"Gamma", c"Γ", ORD, false), sym(c"Delta", c"Δ", ORD, false),
    sym(c"Theta", c"Θ", ORD, false), sym(c"Lambda", c"Λ", ORD, false),
    sym(c"Xi", c"Ξ", ORD, false), sym(c"Pi", c"Π", ORD, false),
    sym(c"Sigma", c"Σ", ORD, false), sym(c"Upsilon", c"Υ", ORD, false),
    sym(c"Phi", c"Φ", ORD, false), sym(c"Psi", c"Ψ", ORD, false),
    sym(c"Omega", c"Ω", ORD, false), sym(c"varGamma", c"Γ", ORD, true),
    sym(c"varDelta", c"Δ", ORD, true), sym(c"varTheta", c"Θ", ORD, true),
    sym(c"varLambda", c"Λ", ORD, true), sym(c"varPi", c"Π", ORD, true),
    sym(c"varSigma", c"Σ", ORD, true), sym(c"varPhi", c"Φ", ORD, true),
    sym(c"varPsi", c"Ψ", ORD, true), sym(c"varOmega", c"Ω", ORD, true),
    sym(c"infty", c"∞", ORD, false), sym(c"partial", c"∂", ORD, false),
    sym(c"nabla", c"∇", ORD, false), sym(c"forall", c"∀", ORD, false),
    sym(c"exists", c"∃", ORD, false), sym(c"nexists", c"∄", ORD, false),
    sym(c"emptyset", c"∅", ORD, false), sym(c"varnothing", c"∅", ORD, false),
    sym(c"neg", c"¬", ORD, false), sym(c"lnot", c"¬", ORD, false),
    sym(c"hbar", c"ℏ", ORD, false), sym(c"hslash", c"ℏ", ORD, false),
    sym(c"ell", c"ℓ", ORD, false), sym(c"Re", c"ℜ", ORD, false),
    sym(c"Im", c"ℑ", ORD, false), sym(c"aleph", c"ℵ", ORD, false),
    sym(c"beth", c"ℶ", ORD, false), sym(c"wp", c"℘", ORD, false),
    sym(c"angle", c"∠", ORD, false), sym(c"measuredangle", c"∡", ORD, false),
    sym(c"triangle", c"△", ORD, false), sym(c"triangledown", c"▽", ORD, false),
    sym(c"square", c"□", ORD, false), sym(c"Box", c"□", ORD, false),
    sym(c"blacksquare", c"■", ORD, false), sym(c"Diamond", c"◇", ORD, false),
    sym(c"lozenge", c"◊", ORD, false), sym(c"prime", c"′", ORD, false),
    sym(c"backprime", c"‵", ORD, false), sym(c"degree", c"°", ORD, false),
    sym(c"top", c"⊤", ORD, false), sym(c"bot", c"⊥", ORD, false),
    sym(c"flat", c"♭", ORD, false), sym(c"natural", c"♮", ORD, false),
    sym(c"sharp", c"♯", ORD, false), sym(c"clubsuit", c"♣", ORD, false),
    sym(c"diamondsuit", c"♢", ORD, false), sym(c"heartsuit", c"♡", ORD, false),
    sym(c"spadesuit", c"♠", ORD, false), sym(c"checkmark", c"✓", ORD, false),
    sym(c"S", c"§", ORD, false), sym(c"P", c"¶", ORD, false),
    sym(c"copyright", c"©", ORD, false), sym(c"imath", c"ı", ORD, true),
    sym(c"jmath", c"ȷ", ORD, true), sym(c"eth", c"ð", ORD, false),
    sym(c"mho", c"℧", ORD, false), sym(c"complement", c"∁", ORD, false),
    sym(c"surd", c"√", ORD, false), sym(c"backslash", c"\\", ORD, false),
    sym(c"vert", c"|", ORD, false), sym(c"Vert", c"‖", ORD, false),
    sym(c"ldots", c"…", INNER, false), sym(c"dots", c"…", INNER, false),
    sym(c"dotsc", c"…", INNER, false), sym(c"dotso", c"…", INNER, false),
    sym(c"cdots", c"⋯", INNER, false), sym(c"dotsb", c"⋯", INNER, false),
    sym(c"dotsm", c"⋯", INNER, false), sym(c"dotsi", c"⋯", INNER, false),
    sym(c"vdots", c"⋮", ORD, false), sym(c"ddots", c"⋱", INNER, false),
    sym(c"colon", c":", PUNCT, false), sym(c"cdotp", c"⋅", PUNCT, false),
    sym(c"ldotp", c".", PUNCT, false), sym(c"pm", c"±", BIN, false),
    sym(c"mp", c"∓", BIN, false), sym(c"times", c"×", BIN, false),
    sym(c"div", c"÷", BIN, false), sym(c"cdot", c"⋅", BIN, false),
    sym(c"centerdot", c"⋅", BIN, false), sym(c"ast", c"∗", BIN, false),
    sym(c"star", c"⋆", BIN, false), sym(c"circ", c"∘", BIN, false),
    sym(c"bullet", c"∙", BIN, false), sym(c"cap", c"∩", BIN, false),
    sym(c"cup", c"∪", BIN, false), sym(c"wedge", c"∧", BIN, false),
    sym(c"land", c"∧", BIN, false), sym(c"vee", c"∨", BIN, false),
    sym(c"lor", c"∨", BIN, false), sym(c"setminus", c"∖", BIN, false),
    sym(c"smallsetminus", c"∖", BIN, false), sym(c"oplus", c"⊕", BIN, false),
    sym(c"ominus", c"⊖", BIN, false), sym(c"otimes", c"⊗", BIN, false),
    sym(c"oslash", c"⊘", BIN, false), sym(c"odot", c"⊙", BIN, false),
    sym(c"uplus", c"⊎", BIN, false), sym(c"sqcap", c"⊓", BIN, false),
    sym(c"sqcup", c"⊔", BIN, false), sym(c"triangleleft", c"◃", BIN, false),
    sym(c"triangleright", c"▹", BIN, false), sym(c"wr", c"≀", BIN, false),
    sym(c"amalg", c"⨿", BIN, false), sym(c"bigcirc", c"◯", BIN, false),
    sym(c"diamond", c"⋄", BIN, false), sym(c"dagger", c"†", BIN, false),
    sym(c"ddagger", c"‡", BIN, false), sym(c"ltimes", c"⋉", BIN, false),
    sym(c"rtimes", c"⋊", BIN, false), sym(c"intercal", c"⊺", BIN, false),
    sym(c"dotplus", c"∔", BIN, false), sym(c"barwedge", c"⊼", BIN, false),
    sym(c"leq", c"≤", REL, false), sym(c"le", c"≤", REL, false),
    sym(c"geq", c"≥", REL, false), sym(c"ge", c"≥", REL, false),
    sym(c"neq", c"≠", REL, false), sym(c"ne", c"≠", REL, false),
    sym(c"equiv", c"≡", REL, false), sym(c"approx", c"≈", REL, false),
    sym(c"approxeq", c"≊", REL, false), sym(c"sim", c"∼", REL, false),
    sym(c"simeq", c"≃", REL, false), sym(c"cong", c"≅", REL, false),
    sym(c"propto", c"∝", REL, false), sym(c"varpropto", c"∝", REL, false),
    sym(c"ll", c"≪", REL, false), sym(c"gg", c"≫", REL, false),
    sym(c"lll", c"⋘", REL, false), sym(c"ggg", c"⋙", REL, false),
    sym(c"subset", c"⊂", REL, false), sym(c"supset", c"⊃", REL, false),
    sym(c"subseteq", c"⊆", REL, false), sym(c"supseteq", c"⊇", REL, false),
    sym(c"subsetneq", c"⊊", REL, false), sym(c"supsetneq", c"⊋", REL, false),
    sym(c"sqsubset", c"⊏", REL, false), sym(c"sqsupset", c"⊐", REL, false),
    sym(c"sqsubseteq", c"⊑", REL, false), sym(c"sqsupseteq", c"⊒", REL, false),
    sym(c"in", c"∈", REL, false), sym(c"notin", c"∉", REL, false),
    sym(c"ni", c"∋", REL, false), sym(c"owns", c"∋", REL, false),
    sym(c"mid", c"∣", REL, false), sym(c"nmid", c"∤", REL, false),
    sym(c"parallel", c"∥", REL, false), sym(c"nparallel", c"∦", REL, false),
    sym(c"perp", c"⊥", REL, false), sym(c"to", c"→", REL, false),
    sym(c"rightarrow", c"→", REL, false), sym(c"leftarrow", c"←", REL, false),
    sym(c"gets", c"←", REL, false), sym(c"leftrightarrow", c"↔", REL, false),
    sym(c"Rightarrow", c"⇒", REL, false), sym(c"Leftarrow", c"⇐", REL, false),
    sym(c"Leftrightarrow", c"⇔", REL, false), sym(c"iff", c"⟺", REL, false),
    sym(c"implies", c"⟹", REL, false), sym(c"impliedby", c"⟸", REL, false),
    sym(c"mapsto", c"↦", REL, false), sym(c"longmapsto", c"⟼", REL, false),
    sym(c"longrightarrow", c"⟶", REL, false), sym(c"longleftarrow", c"⟵", REL, false),
    sym(c"longleftrightarrow", c"⟷", REL, false), sym(c"Longrightarrow", c"⟹", REL, false),
    sym(c"Longleftarrow", c"⟸", REL, false), sym(c"Longleftrightarrow", c"⟺", REL, false),
    sym(c"uparrow", c"↑", REL, false), sym(c"downarrow", c"↓", REL, false),
    sym(c"updownarrow", c"↕", REL, false), sym(c"Uparrow", c"⇑", REL, false),
    sym(c"Downarrow", c"⇓", REL, false), sym(c"nearrow", c"↗", REL, false),
    sym(c"searrow", c"↘", REL, false), sym(c"swarrow", c"↙", REL, false),
    sym(c"nwarrow", c"↖", REL, false), sym(c"hookrightarrow", c"↪", REL, false),
    sym(c"hookleftarrow", c"↩", REL, false), sym(c"rightharpoonup", c"⇀", REL, false),
    sym(c"leftharpoonup", c"↼", REL, false), sym(c"rightleftharpoons", c"⇌", REL, false),
    sym(c"leftrightarrows", c"⇆", REL, false), sym(c"rightrightarrows", c"⇉", REL, false),
    sym(c"leadsto", c"⇝", REL, false), sym(c"dashrightarrow", c"⇢", REL, false),
    sym(c"multimap", c"⊸", REL, false), sym(c"prec", c"≺", REL, false),
    sym(c"succ", c"≻", REL, false), sym(c"preceq", c"⪯", REL, false),
    sym(c"succeq", c"⪰", REL, false), sym(c"models", c"⊨", REL, false),
    sym(c"vdash", c"⊢", REL, false), sym(c"dashv", c"⊣", REL, false),
    sym(c"vDash", c"⊨", REL, false), sym(c"asymp", c"≍", REL, false),
    sym(c"doteq", c"≐", REL, false), sym(c"bowtie", c"⋈", REL, false),
    sym(c"Join", c"⋈", REL, false), sym(c"smile", c"⌣", REL, false),
    sym(c"frown", c"⌢", REL, false), sym(c"leqslant", c"⩽", REL, false),
    sym(c"geqslant", c"⩾", REL, false), sym(c"lesssim", c"≲", REL, false),
    sym(c"gtrsim", c"≳", REL, false), sym(c"lessgtr", c"≶", REL, false),
    sym(c"coloneqq", c"≔", REL, false), sym(c"eqqcolon", c"≕", REL, false),
    sym(c"triangleq", c"≜", REL, false), sym(c"circeq", c"≗", REL, false),
    sym(c"nleq", c"≰", REL, false), sym(c"ngeq", c"≱", REL, false),
    sym(c"nless", c"≮", REL, false), sym(c"ngtr", c"≯", REL, false),
    sym(c"nsim", c"≁", REL, false), sym(c"ncong", c"≇", REL, false),
    sym(c"nsubseteq", c"⊈", REL, false), sym(c"nsupseteq", c"⊉", REL, false),
    sym(c"therefore", c"∴", REL, false), sym(c"because", c"∵", REL, false),
    sym(c"langle", c"⟨", OPEN, false), sym(c"rangle", c"⟩", CLOSE, false),
    sym(c"lbrace", c"{", OPEN, false), sym(c"rbrace", c"}", CLOSE, false),
    sym(c"lbrack", c"[", OPEN, false), sym(c"rbrack", c"]", CLOSE, false),
    sym(c"lfloor", c"⌊", OPEN, false), sym(c"rfloor", c"⌋", CLOSE, false),
    sym(c"lceil", c"⌈", OPEN, false), sym(c"rceil", c"⌉", CLOSE, false),
    sym(c"lvert", c"|", OPEN, false), sym(c"rvert", c"|", CLOSE, false),
    sym(c"lVert", c"‖", OPEN, false), sym(c"rVert", c"‖", CLOSE, false),
    sym(c"ulcorner", c"⌜", OPEN, false), sym(c"urcorner", c"⌝", CLOSE, false),
    sym(c"llcorner", c"⌞", OPEN, false), sym(c"lrcorner", c"⌟", CLOSE, false),
];

/// Big operators
static BIG_OPS: [(&CStr, &CStr, c_int); 18] = [
    (c"sum", c"∑", DISPLAY), (c"prod", c"∏", DISPLAY),
    (c"coprod", c"∐", DISPLAY), (c"int", c"∫", SIDE),
    (c"iint", c"∬", SIDE), (c"iiint", c"∭", SIDE),
    (c"oint", c"∮", SIDE), (c"oiint", c"∯", SIDE),
    (c"intop", c"∫", DISPLAY), (c"bigcup", c"⋃", DISPLAY),
    (c"bigcap", c"⋂", DISPLAY), (c"bigvee", c"⋁", DISPLAY),
    (c"bigwedge", c"⋀", DISPLAY), (c"bigoplus", c"⨁", DISPLAY),
    (c"bigotimes", c"⨂", DISPLAY), (c"bigodot", c"⨀", DISPLAY),
    (c"biguplus", c"⨄", DISPLAY), (c"bigsqcup", c"⨆", DISPLAY),
];

/// Function names, written upright
static FUNCTIONS: [(&CStr, &CStr, c_int); 38] = [
    (c"lim", c"lim", DISPLAY), (c"liminf", c"lim inf", DISPLAY),
    (c"limsup", c"lim sup", DISPLAY), (c"max", c"max", DISPLAY),
    (c"min", c"min", DISPLAY), (c"sup", c"sup", DISPLAY),
    (c"inf", c"inf", DISPLAY), (c"det", c"det", DISPLAY),
    (c"gcd", c"gcd", DISPLAY), (c"Pr", c"Pr", DISPLAY),
    (c"argmax", c"arg max", DISPLAY), (c"argmin", c"arg min", DISPLAY),
    (c"injlim", c"inj lim", DISPLAY), (c"projlim", c"proj lim", DISPLAY),
    (c"sin", c"sin", SIDE), (c"cos", c"cos", SIDE),
    (c"tan", c"tan", SIDE), (c"cot", c"cot", SIDE),
    (c"sec", c"sec", SIDE), (c"csc", c"csc", SIDE),
    (c"arcsin", c"arcsin", SIDE), (c"arccos", c"arccos", SIDE),
    (c"arctan", c"arctan", SIDE), (c"sinh", c"sinh", SIDE),
    (c"cosh", c"cosh", SIDE), (c"tanh", c"tanh", SIDE),
    (c"coth", c"coth", SIDE), (c"sech", c"sech", SIDE),
    (c"csch", c"csch", SIDE), (c"log", c"log", SIDE),
    (c"ln", c"ln", SIDE), (c"lg", c"lg", SIDE),
    (c"exp", c"exp", SIDE), (c"dim", c"dim", SIDE),
    (c"ker", c"ker", SIDE), (c"deg", c"deg", SIDE),
    (c"hom", c"hom", SIDE), (c"arg", c"arg", SIDE),
];

static ACCENTS: [(&CStr, c_int, Option<&CStr>); 21] = [
    (c"hat", ACCENT_GLYPH, Some(c"ˆ")), (c"widehat", ACCENT_WIDE, Some(c"ˆ")),
    (c"check", ACCENT_GLYPH, Some(c"ˇ")), (c"widecheck", ACCENT_WIDE, Some(c"ˇ")),
    (c"tilde", ACCENT_GLYPH, Some(c"˜")), (c"widetilde", ACCENT_WIDE, Some(c"˜")),
    (c"acute", ACCENT_GLYPH, Some(c"´")), (c"grave", ACCENT_GLYPH, Some(c"`")),
    (c"dot", ACCENT_GLYPH, Some(c"˙")), (c"ddot", ACCENT_GLYPH, Some(c"¨")),
    (c"breve", ACCENT_GLYPH, Some(c"˘")), (c"mathring", ACCENT_GLYPH, Some(c"˚")),
    (c"bar", ACCENT_OVERLINE, None), (c"overline", ACCENT_OVERLINE, None),
    (c"underline", ACCENT_UNDERLINE, None), (c"vec", ACCENT_VEC, None),
    (c"overrightarrow", ACCENT_RIGHTARROW, None), (c"overleftarrow", ACCENT_LEFTARROW, None),
    (c"overleftrightarrow", ACCENT_RIGHTARROW, None), (c"overbrace", ACCENT_OVERBRACE, None),
    (c"underbrace", ACCENT_UNDERBRACE, None),
];

/// Negated relations for \not
static NEGATED: [(&CStr, &CStr); 20] = [
    (c"=", c"≠"), (c"∈", c"∉"), (c"≡", c"≢"), (c"<", c"≮"),
    (c">", c"≯"), (c"≤", c"≰"), (c"≥", c"≱"), (c"⊂", c"⊄"),
    (c"⊃", c"⊅"), (c"⊆", c"⊈"), (c"⊇", c"⊉"), (c"∼", c"≁"),
    (c"≈", c"≉"), (c"≅", c"≇"), (c"∣", c"∤"), (c"∥", c"∦"),
    (c"∃", c"∄"), (c"≃", c"≄"), (c"≺", c"⊀"), (c"≻", c"⊁"),
];

unsafe fn bytes<'a>(p: *const c_char) -> Option<&'a [u8]> {
    if p.is_null() {
        None
    } else {
        Some(CStr::from_ptr(p).to_bytes())
    }
}

/// The symbol \name, or NULL
///
/// # Safety
/// `name` a C string.
#[no_mangle]
pub unsafe extern "C" fn tex_symbol_find(name: *const c_char) -> *const TexSymbol {
    let Some(name) = bytes(name) else { return null() };
    SYMBOLS.iter().find(|s| CStr::from_ptr(s.name).to_bytes() == name).map_or(null(), |s| s as *const TexSymbol)
}

/// The symbol written text ("≤" typed as such), or NULL
///
/// # Safety
/// `text` a C string.
#[no_mangle]
pub unsafe extern "C" fn tex_symbol_find_text(text: *const c_char) -> *const TexSymbol {
    let Some(text) = bytes(text) else { return null() };
    SYMBOLS.iter().find(|s| CStr::from_ptr(s.text).to_bytes() == text).map_or(null(), |s| s as *const TexSymbol)
}

/// \sum, \int...: its glyph and where its scripts go
///
/// # Safety
/// `name` a C string; `text`, `limits` valid.
#[no_mangle]
pub unsafe extern "C" fn tex_symbol_big_op(name: *const c_char, text: *mut *const c_char, limits: *mut c_int) -> Gboolean {
    lookup(&BIG_OPS, name, text, limits)
}

/// \sin, \lim...: its upright text and where its scripts go
///
/// # Safety
/// `name` a C string; `text`, `limits` valid.
#[no_mangle]
pub unsafe extern "C" fn tex_symbol_function(name: *const c_char, text: *mut *const c_char, limits: *mut c_int) -> Gboolean {
    lookup(&FUNCTIONS, name, text, limits)
}

unsafe fn lookup(table: &[(&CStr, &CStr, c_int)], name: *const c_char, text: *mut *const c_char, limits: *mut c_int) -> Gboolean {
    let Some(name) = bytes(name) else { return 0 };
    let Some((_, t, l)) = table.iter().find(|e| e.0.to_bytes() == name) else { return 0 };
    *text = t.as_ptr();
    *limits = *l;
    1
}

/// \hat, \vec...: its kind and glyph (NULL for drawn accents)
///
/// # Safety
/// `name` a C string; `kind`, `glyph` valid.
#[no_mangle]
pub unsafe extern "C" fn tex_symbol_accent(name: *const c_char, kind: *mut c_int, glyph: *mut *const c_char) -> Gboolean {
    let Some(name) = bytes(name) else { return 0 };
    let Some((_, k, g)) = ACCENTS.iter().find(|e| e.0.to_bytes() == name) else { return 0 };
    *kind = *k;
    *glyph = g.map_or(null(), |g| g.as_ptr());
    1
}

/// "≠" for "=", or NULL
///
/// # Safety
/// `rel` a C string.
#[no_mangle]
pub unsafe extern "C" fn tex_symbol_negated(rel: *const c_char) -> *const c_char {
    let Some(rel) = bytes(rel) else { return null() };
    NEGATED.iter().find(|e| e.0.to_bytes() == rel).map_or(null(), |e| e.1.as_ptr())
}

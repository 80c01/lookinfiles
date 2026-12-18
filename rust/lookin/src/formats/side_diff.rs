//! Side-by-side line diff with UTF-8 intra-line spans
//! (src/formats/side_diff.h)

use crate::glib::{self, strdup, GArray, GPtrArray, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void};

/// SideDiffKind
pub const SIDE_DIFF_EQUAL: c_int = 0;
pub const SIDE_DIFF_ADDED: c_int = 1;
pub const SIDE_DIFF_REMOVED: c_int = 2;
pub const SIDE_DIFF_MODIFIED: c_int = 3;

/// SIDE_DIFF_MAX_LINES
const MAX_LINES: usize = 50000;
const MAX_EDITS: i32 = 2000;

const EQUAL: c_int = 0;
const ADDED: c_int = 1;
const REMOVED: c_int = 2;
const MODIFIED: c_int = 3;

/// SideDiffSpan: byte offsets on UTF-8 boundaries
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SideDiffSpan {
    pub start: c_uint,
    pub end: c_uint,
}

/// SideDiffRow: allocated with g_malloc0, freed by row_free()
#[repr(C)]
pub struct SideDiffRow {
    pub kind: c_int,
    pub left_line: c_int,
    pub right_line: c_int,
    pub left_text: *mut c_char,
    pub right_text: *mut c_char,
    pub left_spans: *mut GArray,
    pub right_spans: *mut GArray,
}

/// SideDiffDoc
#[repr(C)]
pub struct SideDiffDoc {
    pub rows: *mut GPtrArray,
    pub hunks: *mut GArray,
    pub added: c_uint,
    pub removed: c_uint,
    pub modified: c_uint,
    pub truncated: Gboolean,
}

unsafe extern "C" fn row_free(data: *mut c_void) {
    let r = data as *mut SideDiffRow;
    if r.is_null() {
        return;
    }
    glib::g_free((*r).left_text.cast());
    glib::g_free((*r).right_text.cast());
    if !(*r).left_spans.is_null() {
        glib::g_array_unref((*r).left_spans);
    }
    if !(*r).right_spans.is_null() {
        glib::g_array_unref((*r).right_spans);
    }
    glib::g_free(r.cast());
}

/// # Safety
/// `doc` is NULL or from side_diff_compute().
pub unsafe extern "C" fn side_diff_free(doc: *mut SideDiffDoc) {
    if doc.is_null() {
        return;
    }
    if !(*doc).rows.is_null() {
        glib::g_ptr_array_unref((*doc).rows);
    }
    if !(*doc).hunks.is_null() {
        glib::g_array_unref((*doc).hunks);
    }
    glib::g_free(doc.cast());
}

#[derive(Clone, Copy)]
struct Line<'a> {
    s: &'a [u8],
    hash: u32,
}

fn split_lines<'a>(text: &'a [u8], truncated: &mut bool) -> Vec<Line<'a>> {
    let mut lines = Vec::new();
    let len = text.len();
    if len == 0 {
        return lines;
    }
    let mut start = 0;
    for i in 0..=len {
        if i == len || text[i] == b'\n' {
            // A trailing newline ends the last line without adding an empty one
            if i == len && start == len {
                break;
            }
            if lines.len() >= MAX_LINES {
                *truncated = true;
                break;
            }
            let mut s = &text[start..i];
            if s.last() == Some(&b'\r') {
                s = &s[..s.len() - 1];
            }
            let hash = s.iter().fold(5381u32, |h, &c| h.wrapping_mul(33).wrapping_add(c as u32));
            lines.push(Line { s, hash });
            start = i + 1;
        }
    }
    lines
}

fn line_eq(a: &Line, b: &Line) -> bool {
    a.hash == b.hash && a.s == b.s
}

fn dup_valid_utf8(s: &[u8]) -> Vec<u8> {
    if s.is_empty() {
        Vec::new()
    } else if glib::utf8_valid(s) {
        s.to_vec()
    } else {
        glib::make_valid(s)
    }
}

/// The length of the character a byte starts (g_utf8_next_char)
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

/// The differing middle of two modified lines when they share a common
/// prefix or suffix (none on lines with nothing in common)
fn inline_spans(a: &[u8], b: &[u8]) -> (Option<SideDiffSpan>, Option<SideDiffSpan>) {
    let (la, lb) = (a.len(), b.len());
    if la == 0 && lb == 0 {
        return (None, None);
    }
    // Common UTF-8 prefix
    let (mut pa, mut pb) = (0, 0);
    while pa < la && pb < lb {
        let (ca, cb) = (utf8_skip(a[pa]).min(la - pa), utf8_skip(b[pb]).min(lb - pb));
        if ca != cb || a[pa..pa + ca] != b[pb..pb + cb] {
            break;
        }
        pa += ca;
        pb += cb;
    }
    let pre = pa;
    // Common UTF-8 suffix (not overlapping the prefix)
    let (mut ea, mut eb) = (la, lb);
    let prev = |s: &[u8], mut e: usize| {
        e -= 1;
        while e > 0 && s[e] & 0xC0 == 0x80 {
            e -= 1;
        }
        e
    };
    while ea > pre && eb > pre {
        let (qa, qb) = (prev(a, ea), prev(b, eb));
        if ea - qa != eb - qb || a[qa..ea] != b[qb..eb] {
            break;
        }
        ea = qa;
        eb = qb;
    }
    let suf = la - ea;
    if pre == 0 && suf == 0 {
        return (None, None); // whole line changed: background highlight alone is cleaner
    }
    let span = |l: usize| (pre + suf < l).then(|| SideDiffSpan { start: pre as c_uint, end: (l - suf) as c_uint });
    (span(la), span(lb))
}

/// A row as computed
struct Row {
    kind: c_int,
    left_line: i32,
    right_line: i32,
    left: Vec<u8>,
    right: Vec<u8>,
    spans: (Option<SideDiffSpan>, Option<SideDiffSpan>),
}

#[derive(Default)]
struct Doc {
    rows: Vec<Row>,
    hunks: Vec<u32>,
    added: u32,
    removed: u32,
    modified: u32,
    truncated: bool,
}

impl Doc {
    fn row(&mut self, kind: c_int, left_line: i32, left: Option<&Line>, right_line: i32, right: Option<&Line>) {
        let left = left.map_or(Vec::new(), |l| dup_valid_utf8(l.s));
        let right = right.map_or(Vec::new(), |l| dup_valid_utf8(l.s));
        // The C strings end at a NUL that make_valid() may leave
        let (left, right) = (glib::until_nul(&left).to_vec(), glib::until_nul(&right).to_vec());
        let spans = if kind == MODIFIED { inline_spans(&left, &right) } else { (None, None) };
        self.rows.push(Row { kind, left_line, right_line, left, right, spans });
    }

    /// A change: dels lines of a from ai against adds lines of b from bi
    #[allow(clippy::too_many_arguments)]
    fn hunk(&mut self, a: &[Line], ai: usize, dels: usize, base_a: usize, b: &[Line], bi: usize, adds: usize, base_b: usize) {
        if dels == 0 && adds == 0 {
            return;
        }
        self.hunks.push(self.rows.len() as u32);
        let pairs = dels.min(adds);
        for i in 0..pairs {
            self.row(MODIFIED, (base_a + ai + i + 1) as i32, Some(&a[ai + i]), (base_b + bi + i + 1) as i32, Some(&b[bi + i]));
        }
        for i in pairs..dels {
            self.row(REMOVED, (base_a + ai + i + 1) as i32, Some(&a[ai + i]), 0, None);
        }
        for i in pairs..adds {
            self.row(ADDED, 0, None, (base_b + bi + i + 1) as i32, Some(&b[bi + i]));
        }
        self.modified += pairs as u32;
        self.removed += dels as u32;
        self.added += adds as u32;
    }
}

/// Myers O(ND) diff of a against b: ins[j] (b[j] inserted) and del_at[j]
/// (lines of a deleted before b[j]); false past the edit budget
fn myers(a: &[Line], b: &[Line], ins: &mut [u8], del_at: &mut [u32]) -> bool {
    let (n, m) = (a.len() as i32, b.len() as i32);
    let max = n + m;
    let dmax = max.min(MAX_EDITS);
    let mut v = vec![0i32; 2 * max as usize + 3];
    let off = max + 1;
    let at = |k: i32| (off + k) as usize;
    let mut trace: Vec<Vec<i32>> = Vec::new();
    let mut found = -1;
    let mut d = 0;
    while d <= dmax && found < 0 {
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && v[at(k - 1)] < v[at(k + 1)]) { v[at(k + 1)] } else { v[at(k - 1)] + 1 };
            let mut y = x - k;
            while x < n && y < m && line_eq(&a[x as usize], &b[y as usize]) {
                x += 1;
                y += 1;
            }
            v[at(k)] = x;
            if x >= n && y >= m {
                found = d;
                break;
            }
            k += 2;
        }
        trace.push(v[at(-d)..=at(d)].to_vec());
        d += 1;
    }
    if found >= 0 {
        let (mut x, mut y) = (n, m);
        for d in (1..=found).rev() {
            let pv = &trace[(d - 1) as usize];
            let idx = |k: i32| (k + d - 1) as usize;
            let k = x - y;
            let down = k == -d || (k != d && pv[idx(k - 1)] < pv[idx(k + 1)]);
            let pk = if down { k + 1 } else { k - 1 };
            let px = pv[idx(pk)];
            let py = px - pk;
            if down {
                ins[py as usize] = 1;
            } else {
                del_at[py as usize] += 1;
            }
            x = px;
            y = py;
        }
    }
    found >= 0
}

fn compute(left: &[u8], right: &[u8]) -> Doc {
    let mut doc = Doc::default();
    let a = split_lines(left, &mut doc.truncated);
    let b = split_lines(right, &mut doc.truncated);
    let (n, m) = (a.len(), b.len());
    // Common prefix & suffix trimmed before running Myers
    let mut pre = 0;
    while pre < n && pre < m && line_eq(&a[pre], &b[pre]) {
        pre += 1;
    }
    let mut suf = 0;
    while suf < n - pre && suf < m - pre && line_eq(&a[n - 1 - suf], &b[m - 1 - suf]) {
        suf += 1;
    }
    for i in 0..pre {
        doc.row(EQUAL, (i + 1) as i32, Some(&a[i]), (i + 1) as i32, Some(&b[i]));
    }
    let (mn, mm) = (n - pre - suf, m - pre - suf);
    if mn > 0 || mm > 0 {
        let ma = &a[pre..pre + mn];
        let mb = &b[pre..pre + mm];
        let mut ins = vec![0u8; mm + 1];
        let mut del_at = vec![0u32; mm + 1];
        if !myers(ma, mb, &mut ins, &mut del_at) {
            doc.hunk(ma, 0, mn, pre, mb, 0, mm, pre);
        } else {
            let (mut ai, mut j) = (0usize, 0usize);
            while j <= mm {
                if del_at[j] > 0 || (j < mm && ins[j] != 0) {
                    let (hunk_ai, hunk_bi) = (ai, j);
                    let (mut dels, mut adds) = (0usize, 0usize);
                    loop {
                        dels += del_at[j] as usize;
                        ai += del_at[j] as usize;
                        if j < mm && ins[j] != 0 {
                            adds += 1;
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    doc.hunk(ma, hunk_ai, dels, pre, mb, hunk_bi, adds, pre);
                }
                if j < mm {
                    doc.row(EQUAL, (pre + ai + 1) as i32, Some(&ma[ai]), (pre + j + 1) as i32, Some(&mb[j]));
                    ai += 1;
                }
                j += 1;
            }
        }
    }
    for i in 0..suf {
        let (la, lb) = (n - suf + i, m - suf + i);
        doc.row(EQUAL, (la + 1) as i32, Some(&a[la]), (lb + 1) as i32, Some(&b[lb]));
    }
    doc
}

fn spans(s: Option<SideDiffSpan>) -> *mut GArray {
    s.map_or(std::ptr::null_mut(), |s| glib::array_from(&[s]))
}

/// # Safety
/// `left` and `right` are NULL or hold their length in bytes.
pub unsafe extern "C" fn side_diff_compute(left: *const c_char, left_len: usize, right: *const c_char, right_len: usize) -> *mut SideDiffDoc {
    let bytes = |p: *const c_char, n: usize| -> &[u8] {
        if p.is_null() || n == 0 {
            &[]
        } else {
            std::slice::from_raw_parts(p.cast(), n)
        }
    };
    let d = compute(bytes(left, left_len), bytes(right, right_len));
    let rows: Vec<*mut SideDiffRow> = d
        .rows
        .iter()
        .map(|r| {
            let p = glib::g_malloc0(std::mem::size_of::<SideDiffRow>()) as *mut SideDiffRow;
            *p = SideDiffRow {
                kind: r.kind,
                left_line: r.left_line,
                right_line: r.right_line,
                left_text: strdup(&r.left),
                right_text: strdup(&r.right),
                left_spans: spans(r.spans.0),
                right_spans: spans(r.spans.1),
            };
            p
        })
        .collect();
    let doc = glib::g_malloc0(std::mem::size_of::<SideDiffDoc>()) as *mut SideDiffDoc;
    *doc = SideDiffDoc {
        rows: glib::ptr_array_from(&rows, row_free),
        hunks: glib::array_from(&d.hunks),
        added: d.added,
        removed: d.removed,
        modified: d.modified,
        truncated: d.truncated as Gboolean,
    };
    doc
}

//! Line diff of two texts (Myers' O(ND) algorithm) reduced to per-line marks,
//! as shown in an editor gutter (src/core/line_diff.h)

use crate::glib;

pub const ADDED: u8 = 1 << 0;
pub const MODIFIED: u8 = 1 << 1;
pub const DELETED_ABOVE: u8 = 1 << 2;
pub const DELETED_BELOW: u8 = 1 << 3;

/// Edit distance budget: beyond it the changed region is marked as a whole
/// (keeps the trace memory, O(D^2), small)
const MAX_EDITS: usize = 1500;

#[derive(Clone, Copy)]
struct Line<'a> {
    s: &'a [u8],
    hash: u32,
}

impl PartialEq for Line<'_> {
    fn eq(&self, o: &Self) -> bool {
        self.hash == o.hash && self.s == o.s
    }
}

/// Number of lines of text ("" has 0, "a" and "a\n" have 1, "a\nb" has 2)
pub fn count_lines(text: &[u8]) -> usize {
    if text.is_empty() {
        return 0;
    }
    let n = text.iter().filter(|&&c| c == b'\n').count();
    if text[text.len() - 1] == b'\n' {
        n
    } else {
        n + 1
    }
}

fn split_lines(text: &[u8]) -> Vec<Line<'_>> {
    let count = count_lines(text);
    let mut lines = Vec::with_capacity(count);
    let mut start = 0;
    for i in 0..=text.len() {
        if lines.len() >= count {
            break;
        }
        if i == text.len() || text[i] == b'\n' {
            let s = &text[start..i];
            let hash = s.iter().fold(5381u32, |h, &c| h.wrapping_mul(33).wrapping_add(c as u32));
            lines.push(Line { s, hash });
            start = i + 1;
        }
    }
    lines
}

/// Mark one change: adds new lines at new index pos, replacing dels old lines
fn mark_hunk(marks: &mut [u8], pos: usize, adds: usize, dels: usize) {
    let n_new = marks.len();
    if adds > 0 {
        let m = if dels > 0 { MODIFIED } else { ADDED };
        for mark in marks.iter_mut().take((pos + adds).min(n_new)).skip(pos) {
            *mark |= m;
        }
    } else if dels > 0 {
        if pos < n_new {
            marks[pos] |= DELETED_ABOVE;
        } else if n_new > 0 {
            marks[n_new - 1] |= DELETED_BELOW;
        }
    }
}

/// Myers diff of a against b: ins[j] (new line j inserted) and del_at[j] (old
/// lines deleted just before new line j, j <= m). false over the edit budget.
fn myers(a: &[Line], b: &[Line], ins: &mut [bool], del_at: &mut [usize]) -> bool {
    let (n, m) = (a.len() as i64, b.len() as i64);
    let max = n + m;
    let dmax = max.min(MAX_EDITS as i64);
    let off = max + 1;
    let mut v = vec![0i64; (2 * max + 3) as usize];
    let mut trace: Vec<Vec<i64>> = Vec::new();
    let mut found = -1i64;
    let mut d = 0;
    while d <= dmax && found < 0 {
        let mut k = -d;
        while k <= d {
            let mut x = if k == -d || (k != d && v[(off + k - 1) as usize] < v[(off + k + 1) as usize]) {
                v[(off + k + 1) as usize]
            } else {
                v[(off + k - 1) as usize] + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[(off + k) as usize] = x;
            if x >= n && y >= m {
                found = d;
                break;
            }
            k += 2;
        }
        // Snapshot of v[-d..d] after step d
        trace.push(v[(off - d) as usize..(off + d + 1) as usize].to_vec());
        d += 1;
    }
    if found < 0 {
        return false;
    }
    let (mut x, mut y) = (n, m);
    for d in (1..=found).rev() {
        let pv = &trace[(d - 1) as usize]; // index k -> pv[k + d - 1]
        let at = |k: i64| pv[(k + d - 1) as usize];
        let k = x - y;
        let down = k == -d || (k != d && at(k - 1) < at(k + 1));
        let pk = if down { k + 1 } else { k - 1 };
        let px = at(pk);
        let py = px - pk;
        if down {
            ins[py as usize] = true; // new line py inserted
        } else {
            del_at[py as usize] += 1; // old line px deleted before new line py
        }
        x = px;
        y = py;
    }
    true
}

/// One LineDiffMark set per line of new_text
pub fn marks(old_text: &[u8], new_text: &[u8]) -> Vec<u8> {
    let a = split_lines(old_text);
    let b = split_lines(new_text);
    let (n_old, n_new) = (a.len(), b.len());
    let mut marks = vec![0u8; n_new];
    if n_new == 0 {
        return marks;
    }
    // Common prefix and suffix are unchanged
    let mut pre = 0;
    while pre < n_old && pre < n_new && a[pre] == b[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < n_old - pre && suf < n_new - pre && a[n_old - 1 - suf] == b[n_new - 1 - suf] {
        suf += 1;
    }
    let (n, m) = (n_old - pre - suf, n_new - pre - suf);
    if n > 0 || m > 0 {
        let mut ins = vec![false; m.max(1)];
        let mut del_at = vec![0usize; m + 1];
        if !myers(&a[pre..pre + n], &b[pre..pre + m], &mut ins, &mut del_at) {
            mark_hunk(&mut marks, pre, m, n); // too different: one block
        } else {
            // Group adjacent insertions and deletions into hunks
            let mut j = 0;
            while j <= m {
                let start = j;
                let mut dels = del_at[j];
                while j < m && ins[j] {
                    j += 1;
                    dels += del_at[j];
                }
                mark_hunk(&mut marks, pre + start, j - start, dels);
                j += 1;
            }
        }
    }
    marks
}

/// # Safety
/// `text` is NULL or holds `len` bytes.
unsafe fn bytes<'a>(text: *const std::ffi::c_char, len: usize) -> &'a [u8] {
    if text.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(text as *const u8, len)
    }
}

/// # Safety
/// `text` is NULL or holds `len` bytes.
#[no_mangle]
pub unsafe extern "C" fn line_diff_count_lines(text: *const std::ffi::c_char, len: usize) -> u32 {
    count_lines(bytes(text, len)) as u32
}

/// # Safety
/// The texts are NULL or hold their length in bytes; `n_lines` is valid.
#[no_mangle]
pub unsafe extern "C" fn line_diff_marks(
    old_text: *const std::ffi::c_char,
    old_len: usize,
    new_text: *const std::ffi::c_char,
    new_len: usize,
    n_lines: *mut u32,
) -> *mut u8 {
    let marks = marks(bytes(old_text, old_len), bytes(new_text, new_len));
    *n_lines = marks.len() as u32;
    if marks.is_empty() {
        return std::ptr::null_mut();
    }
    let p = glib::g_malloc(marks.len()) as *mut u8;
    std::ptr::copy_nonoverlapping(marks.as_ptr(), p, marks.len());
    p
}

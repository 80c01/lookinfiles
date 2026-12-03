//! Fuzzy matching of file paths for quick open, a small dynamic programming
//! alignment in the spirit of fzy (src/search/fuzzy_match.h)

use crate::glib::{cstr, g_malloc};
use std::ffi::{c_char, c_int};

const MAX_QUERY: usize = 64;
const MAX_PATH: i32 = 1024;
const NEG: i32 = i32::MIN / 4;
const SCORE_MATCH: i32 = 16;
const BONUS_SLASH: i32 = 40; // first character of a path component
const BONUS_WORD: i32 = 30; // after _ - . or a space
const BONUS_CAMEL: i32 = 25; // lower-to-upper case change
const BONUS_BASENAME: i32 = 20; // inside the file name
const BONUS_CONSECUTIVE: i32 = 40;
const GAP_PENALTY: i32 = 1;

struct Fuzzy<'a> {
    q: Vec<u8>,
    exact_case: bool,
    p: &'a [u8],
    base: usize,      // offset of the file name in p
    matched: Vec<i32>, // n * m: best score with q[i] matched at p[j]
    best: Vec<i32>,    // n * m: best score with q[0..i] matched in p[0..j]
}

impl Fuzzy<'_> {
    fn same_char(&self, a: u8, b: u8) -> bool {
        if self.exact_case {
            a == b
        } else {
            a.eq_ignore_ascii_case(&b)
        }
    }

    fn bonus_at(&self, j: usize) -> i32 {
        let bonus = if j >= self.base { BONUS_BASENAME } else { 0 };
        if j == 0 {
            return bonus + BONUS_SLASH;
        }
        let (prev, c) = (self.p[j - 1], self.p[j]);
        match prev {
            b'/' => bonus + BONUS_SLASH,
            b'_' | b'-' | b'.' | b' ' => bonus + BONUS_WORD,
            _ if prev.is_ascii_lowercase() && c.is_ascii_uppercase() => bonus + BONUS_CAMEL,
            _ => bonus,
        }
    }

    fn is_subsequence(&self) -> bool {
        let mut i = 0;
        for &c in self.p {
            if i < self.q.len() && self.same_char(self.q[i], c) {
                i += 1;
            }
        }
        i == self.q.len()
    }

    fn m(&self) -> usize {
        self.p.len()
    }
}

/// The filled tables, or None when the path does not match
fn align<'a>(query: &[u8], path: &'a [u8]) -> Option<Fuzzy<'a>> {
    // Query without spaces; exact case when it has a capital letter
    let q: Vec<u8> = query.iter().copied().filter(|&c| c != b' ').collect();
    if q.len() > MAX_QUERY || path.len() > MAX_PATH as usize {
        return None;
    }
    let exact_case = q.iter().any(|c| c.is_ascii_uppercase());
    let base = path.iter().rposition(|&c| c == b'/').map_or(0, |s| s + 1);
    let mut f = Fuzzy { q, exact_case, p: path, base, matched: Vec::new(), best: Vec::new() };
    let (n, m) = (f.q.len(), f.m());
    if n == 0 {
        return Some(f);
    }
    if n > m || !f.is_subsequence() {
        return None;
    }
    let mut matched = vec![0; n * m];
    let mut best = vec![0; n * m];
    for i in 0..n {
        for j in 0..m {
            let mut score = NEG;
            if f.same_char(f.q[i], f.p[j]) {
                if i == 0 {
                    score = SCORE_MATCH + f.bonus_at(j);
                } else if j > 0 {
                    let (mp, bp) = (matched[(i - 1) * m + j - 1], best[(i - 1) * m + j - 1]);
                    let from = bp.max(if mp > NEG { mp + BONUS_CONSECUTIVE } else { NEG });
                    if from > NEG {
                        score = from + SCORE_MATCH + f.bonus_at(j);
                    }
                }
            }
            matched[i * m + j] = score;
            // No penalty before the first match: only gaps between matches count
            let carried = if j > 0 && best[i * m + j - 1] > NEG {
                best[i * m + j - 1] - if i == 0 { 0 } else { GAP_PENALTY }
            } else {
                NEG
            };
            best[i * m + j] = score.max(carried);
        }
    }
    f.matched = matched;
    f.best = best;
    Some(f)
}

/// Score of path for query (higher is better), or -1 when it does not match
pub fn score(query: &[u8], path: &[u8]) -> i32 {
    let Some(f) = align(query, path) else { return -1 };
    let m = f.m() as i32;
    if f.q.is_empty() {
        return MAX_PATH - m;
    }
    // Shorter paths first among equal matches
    let last = f.best[f.q.len() * f.m() - 1];
    (last - m / 4 + MAX_PATH).max(0)
}

/// Byte offsets in path of the query's characters in the best match found
pub fn positions(query: &[u8], path: &[u8]) -> Option<Vec<usize>> {
    let f = align(query, path)?;
    let (n, m) = (f.q.len(), f.m());
    if n == 0 {
        return None;
    }
    let mut pos = vec![0usize; n];
    let mut limit = m as i64 - 1;
    let mut consecutive = false;
    for i in (0..n).rev() {
        let row = &f.matched[i * m..(i + 1) * m];
        let mut chosen: i64 = -1;
        if consecutive && limit >= 0 && row[limit as usize] > NEG {
            chosen = limit;
        } else {
            let mut top = NEG;
            for j in 0..=limit {
                let v = row[j as usize];
                if v <= NEG {
                    continue;
                }
                let v = v - GAP_PENALTY * (limit - j) as i32;
                if v >= top {
                    top = v;
                    chosen = j;
                }
            }
        }
        if chosen < 0 {
            return None;
        }
        pos[i] = chosen as usize;
        // Did this match come from the previous character matched just before?
        consecutive = false;
        if i > 0 && chosen > 0 {
            let k = (i - 1) * m + chosen as usize - 1;
            consecutive = f.matched[k] > NEG && f.matched[k] + BONUS_CONSECUTIVE >= f.best[k];
        }
        limit = chosen - 1;
    }
    Some(pos)
}

/// # Safety
/// `query` and `path` are NULL or NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn fuzzy_match_score(query: *const c_char, path: *const c_char) -> c_int {
    match (cstr(query), cstr(path)) {
        (Some(q), Some(p)) => score(q, p),
        _ => -1,
    }
}

/// # Safety
/// `query` and `path` are NULL or NUL-terminated strings.
#[no_mangle]
pub unsafe extern "C" fn fuzzy_match_positions(query: *const c_char, path: *const c_char) -> *mut usize {
    let (Some(q), Some(p)) = (cstr(query), cstr(path)) else { return std::ptr::null_mut() };
    let Some(pos) = positions(q, p) else { return std::ptr::null_mut() };
    let out = g_malloc((pos.len() + 1) * std::mem::size_of::<usize>()) as *mut usize;
    std::ptr::copy_nonoverlapping(pos.as_ptr(), out, pos.len());
    *out.add(pos.len()) = usize::MAX;
    out
}

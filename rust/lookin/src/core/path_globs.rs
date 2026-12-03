//! Path patterns separated by commas, as in .gitignore (src/core/path_globs.h)

use crate::glib::{cstr, Gboolean};
use std::ffi::c_char;

struct Glob {
    pattern: Vec<char>,
    anchored: bool, // from the root: the path and its folders
    dir_only: bool, // folders only (trailing slash)
}

/// PathGlobs (opaque to C)
pub struct PathGlobs {
    globs: Vec<Glob>,
}

/// GPatternSpec's match: `*` any string (slashes included), `?` one character
fn wildcard(p: &[char], s: &[char]) -> bool {
    let (mut pi, mut si) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, si));
            pi += 1;
        } else if let Some((sp, ss)) = star {
            pi = sp + 1;
            si = ss + 1;
            star = Some((sp, ss + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|&c| c == '*')
}

impl PathGlobs {
    /// None when the list has no pattern
    pub fn new(list: &str) -> Option<PathGlobs> {
        let mut globs = Vec::new();
        for part in list.split(',') {
            let mut pat = part.trim_matches(|c: char| c.is_ascii() && crate::glib::is_space(c as u8));
            let mut g = Glob { pattern: Vec::new(), anchored: false, dir_only: false };
            while let Some(p) = pat.strip_suffix('/') {
                pat = p;
                g.dir_only = true;
            }
            while let Some(p) = pat.strip_prefix('/') {
                pat = p;
                g.anchored = true;
            }
            if pat.is_empty() {
                continue;
            }
            g.anchored |= pat.contains('/');
            g.pattern = pat.chars().collect();
            globs.push(g);
        }
        (!globs.is_empty()).then_some(PathGlobs { globs })
    }

    /// rel ("dir/file.c") matches one of the patterns
    pub fn matches(&self, rel: &str) -> bool {
        let rel: Vec<char> = rel.chars().collect();
        self.globs.iter().any(|g| glob_match(g, &rel))
    }
}

/// The candidates of rel, at each end of a name: from the root (anchored) or
/// the name alone; the file name itself unless dir_only
fn glob_match(g: &Glob, rel: &[char]) -> bool {
    let mut name = 0;
    for c in 0..=rel.len() {
        let is_file = c == rel.len();
        if !is_file && rel[c] != '/' {
            continue;
        }
        if !(is_file && g.dir_only) && c > name {
            let part = if g.anchored { &rel[..c] } else { &rel[name..c] };
            if wildcard(&g.pattern, part) {
                return true;
            }
        }
        name = c + 1;
    }
    false
}

/// # Safety
/// `list` is NULL or a NUL-terminated string.
#[no_mangle]
pub unsafe extern "C" fn path_globs_new(list: *const c_char) -> *mut PathGlobs {
    match cstr(list).and_then(|l| PathGlobs::new(&String::from_utf8_lossy(l))) {
        Some(g) => Box::into_raw(Box::new(g)),
        None => std::ptr::null_mut(),
    }
}

/// # Safety
/// `globs` is NULL or from path_globs_new().
#[no_mangle]
pub unsafe extern "C" fn path_globs_free(globs: *mut PathGlobs) {
    if !globs.is_null() {
        drop(Box::from_raw(globs));
    }
}

/// # Safety
/// `globs` is NULL or from path_globs_new(); `rel` NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn path_globs_match(globs: *const PathGlobs, rel: *const c_char) -> Gboolean {
    match (globs.as_ref(), cstr(rel)) {
        (Some(g), Some(r)) => g.matches(&String::from_utf8_lossy(r)) as Gboolean,
        _ => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wildcards() {
        let w = |p: &str, s: &str| wildcard(&p.chars().collect::<Vec<_>>(), &s.chars().collect::<Vec<_>>());
        assert!(w("*.c", "a/b.c"));
        assert!(w("a?c", "abc"));
        assert!(!w("a?c", "ac"));
        assert!(w("*", ""));
        assert!(w("**x*", "yxz"));
        assert!(!w("*.c", "a.h"));
    }
}

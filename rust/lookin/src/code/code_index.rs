//! Built-in code index (code/code_index.rs): the files of a project, the
//! definitions of a name, its whole-word references and a symbol search,
//! from the open buffers, ctags or the built-in scanners.

#![forbid(unsafe_code)]

use crate::code::code_scan::code_scan_text;
use crate::code::code_symbol::CodeLang;
use crate::code::code_symbol::SymbolKind;
use crate::code::code_symbol::{code_lang_from_name, code_text_has_word, CodeSymbol};
use crate::code::code_tags::CodeTagsIndex;
use crate::git::git_utils::{find_git_root, list_files_by_kind};
use crate::glib::{build_filename, canonicalize_filename, dirname, make_valid, path_from_bytes, until_nul, utf8_valid};
use gtk4::gio::prelude::*;
use gtk4::gio::Cancellable;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

pub const CODE_INDEX_MAX_FILES: u32 = 20000;

const MAX_FILES: u32 = 20000;
const MAX_BYTES: usize = 96 * 1024 * 1024;
const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024;
const MAX_REFERENCES: u32 = 5000;

/// The texts of the open buffers: canonical path -> text
pub type CodeTexts = HashMap<Vec<u8>, Vec<u8>>;

/// Files listed, and whether the list stopped at the limit
pub type CodeFiles = (Vec<Vec<u8>>, bool);

/// A definition found: its file and symbol
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CodeMatch {
    pub path: Vec<u8>,
    pub symbol: CodeSymbol,
}

/// What CodeQuery::find() looks for
#[derive(Clone, Copy, Default)]
pub struct CodeQuery<'a> {
    pub name: &'a [u8],
    pub lang: CodeLang,
    pub declaration: bool,
    /// The file asked from, canonical
    pub origin_path: Option<&'a [u8]>,
    pub texts: Option<&'a CodeTexts>,
    pub tags: Option<&'a CodeTagsIndex>,
}

/// An occurrence of a name: its file, line, byte column, length (0: the
/// name's) and line text (valid UTF-8)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CodeReference {
    pub path: Vec<u8>,
    pub line: i32,
    pub column: i32,
    pub length: i32,
    pub text: String,
}

fn cancelled(cancellable: Option<&Cancellable>) -> bool {
    cancellable.is_some_and(|c| c.is_cancelled())
}

fn is_dir(path: &[u8]) -> bool {
    std::fs::metadata(path_from_bytes(path)).is_ok_and(|m| m.is_dir())
}

/// The project folder of path: its git work tree, else its folder; None
/// for an empty path
pub fn code_index_project_root(path: &[u8]) -> Option<Vec<u8>> {
    let path = until_nul(path);
    if path.is_empty() {
        return None;
    }
    let canon = canonicalize_filename(path, None);
    let dir = if is_dir(&canon) { canon } else { dirname(&canon) };
    Some(find_git_root(&dir).unwrap_or(dir))
}

/// Which files are listed
struct Listing<'a> {
    /// CodeLang::None: every file
    family: CodeLang,
    /// Also the files git ignores, hidden and build folders
    ignored: bool,
    keep: Option<&'a dyn Fn(&[u8]) -> bool>,
    max_files: u32,
}

impl Listing<'_> {
    fn kept(&self, rel: &[u8]) -> bool {
        if self.family != CodeLang::None {
            let lang = code_lang_from_name(rel);
            if lang == CodeLang::None || lang.family() != self.family {
                return false;
            }
        }
        self.keep.is_none_or(|keep| keep(rel))
    }
}

/// What a listing collects
struct Out<'a> {
    files: Vec<Vec<u8>>,
    truncated: bool,
    cancellable: Option<&'a Cancellable>,
}

/// Add root/rel when it is kept; false when the file limit is hit
fn on_git_file(root: &[u8], l: &Listing, out: &mut Out, rel: &[u8]) -> bool {
    if cancelled(out.cancellable) {
        return false;
    }
    if l.kept(rel) {
        if out.files.len() >= l.max_files as usize {
            out.truncated = true;
            return false;
        }
        out.files.push(build_filename(root, rel));
    }
    true
}

fn skipped_dir(name: &[u8], ignored: bool) -> bool {
    const SKIP: [&[u8]; 9] =
        [b"node_modules", b"build", b"target", b"dist", b"out", b"__pycache__", b"venv", b"vendor", b"_build"];
    if name == b".git" {
        return true;
    }
    if ignored {
        return false;
    }
    name.first() == Some(&b'.') || SKIP.contains(&name)
}

/// Directory walk under root; false when the file limit is hit
fn walk(root: &[u8], dir: &[u8], depth: i32, l: &Listing, out: &mut Out) -> bool {
    if depth > 12 || cancelled(out.cancellable) {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(path_from_bytes(dir)) else {
        return true;
    };
    for entry in entries {
        let Ok(entry) = entry else { break };
        let name = crate::glib::path_bytes(std::path::Path::new(&entry.file_name())).into_owned();
        let full = build_filename(dir, &name);
        let path = path_from_bytes(&full);
        if std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink()) {
            // Symbolic links are not followed (loops)
        } else if std::fs::metadata(&path).is_ok_and(|m| m.is_dir()) {
            if !skipped_dir(&name, l.ignored) && !walk(root, &full, depth + 1, l, out) {
                return false;
            }
        } else {
            // full relative to root, without the separators after it
            let mut rel = &full[root.len().min(full.len())..];
            while let [b'/' | b'\\', rest @ ..] = rel {
                rel = rest;
            }
            if l.kept(rel) {
                if out.files.len() >= l.max_files as usize {
                    out.truncated = true;
                    return false;
                }
                out.files.push(full.clone());
            }
        }
    }
    true
}

/// Files of l.family (CodeLang::None: all) under root
fn list_files(root: &[u8], l: &Listing, cancellable: Option<&Cancellable>) -> CodeFiles {
    let mut out = Out { files: Vec::new(), truncated: false, cancellable };
    let root = until_nul(root);
    let in_git = find_git_root(root).as_deref() == Some(root);
    let mut listed = false;
    if in_git {
        listed = list_files_by_kind(root, l.ignored, &mut |rel, _kind| on_git_file(root, l, &mut out, rel));
    }
    if !listed {
        out.files.clear();
        walk(root, root, 0, l, &mut out);
    }
    (out.files, out.truncated)
}

/// The source files of a language family under root (none for
/// CodeLang::None)
pub fn code_index_project_files(root: Option<&[u8]>, family: CodeLang, cancellable: Option<&Cancellable>) -> CodeFiles {
    match root {
        Some(root) if family != CodeLang::None => {
            let l = Listing { family, ignored: false, keep: None, max_files: MAX_FILES };
            list_files(root, &l, cancellable)
        }
        _ => (Vec::new(), false),
    }
}

/// Every file under root
pub fn code_index_all_files(root: Option<&[u8]>, cancellable: Option<&Cancellable>) -> CodeFiles {
    code_index_some_files(root, false, None, MAX_FILES, cancellable)
}

/// The files under root that keep (relative path) keeps, at most max_files;
/// ignored: also those git ignores, hidden and build folders
pub fn code_index_some_files(
    root: Option<&[u8]>,
    ignored: bool,
    keep: Option<&dyn Fn(&[u8]) -> bool>,
    max_files: u32,
    cancellable: Option<&Cancellable>,
) -> CodeFiles {
    let Some(root) = root else { return (Vec::new(), false) };
    let l = Listing { family: CodeLang::None, ignored, keep, max_files };
    list_files(root, &l, cancellable)
}

struct Ranked {
    m: CodeMatch,
    /// 0: the kind wanted, 1: the other one
    tier: i32,
    /// 0: origin file, 1: its directory, 2: elsewhere
    locality: i32,
}

impl Ranked {
    fn compare(&self, y: &Ranked) -> Ordering {
        self.tier
            .cmp(&y.tier)
            .then(self.locality.cmp(&y.locality))
            .then_with(|| self.m.path.cmp(&y.m.path))
            .then_with(|| self.m.symbol.line.cmp(&y.m.symbol.line))
    }
}

/// The text of a file: an open buffer (texts), else the file when it is
/// regular and not too large (None: skipped). Err(()) when it is larger
/// than the budget.
fn read_text<'a>(
    texts: Option<&'a CodeTexts>,
    path: &[u8],
    budget: usize,
) -> Result<Option<std::borrow::Cow<'a, [u8]>>, ()> {
    if let Some(text) = texts.and_then(|t| t.get(path)) {
        return Ok(Some(until_nul(text).into()));
    }
    let Ok(meta) = std::fs::metadata(path_from_bytes(path)) else {
        return Ok(None);
    };
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return Ok(None);
    }
    if meta.len() as usize > budget {
        return Err(());
    }
    Ok(std::fs::read(path_from_bytes(path)).ok().map(Into::into))
}

impl CodeQuery<'_> {
    fn locality_of(&self, path: &[u8], origin_dir: Option<&[u8]>) -> i32 {
        if self.origin_path == Some(path) {
            return 0;
        }
        if origin_dir == Some(&dirname(path)[..]) {
            1
        } else {
            2
        }
    }

    fn add_ranked(&self, ranked: &mut Vec<Ranked>, path: &[u8], symbol: CodeSymbol, locality: i32) {
        let tier = if symbol.declaration == self.declaration { 0 } else { 1 };
        ranked.push(Ranked { m: CodeMatch { path: path.to_vec(), symbol }, tier, locality });
    }

    /// Scan one file (or its open buffer) for the name; false when the byte
    /// budget is spent
    fn scan_file(&self, path: &[u8], ranked: &mut Vec<Ranked>, origin_dir: Option<&[u8]>, budget: &mut usize) -> bool {
        let Ok(text) = read_text(self.texts, path, *budget) else {
            return false;
        };
        let Some(text) = text else {
            return true;
        };
        *budget -= (*budget).min(text.len());
        let mut lang = code_lang_from_name(path);
        if lang == CodeLang::None {
            lang = self.lang;
        }
        let locality = self.locality_of(path, origin_dir);
        for sym in code_scan_text(&text, lang, Some(self.name)) {
            self.add_ranked(ranked, path, sym, locality);
        }
        true
    }

    /// The definitions (or declarations) of q.name: the origin file first,
    /// then its folder, then files (None: only the origin file); and whether
    /// the scan stopped at the byte budget
    pub fn find(&self, files: Option<&[Vec<u8>]>, cancellable: Option<&Cancellable>) -> (Vec<CodeMatch>, bool) {
        let mut truncated = false;
        if self.name.is_empty() {
            return (Vec::new(), false);
        }
        let mut files = files;
        let mut ranked = Vec::new();
        let origin_dir = self.origin_path.map(dirname);
        let origin_dir = origin_dir.as_deref();
        let mut budget = MAX_BYTES;
        let in_texts = |path: &[u8]| self.texts.is_some_and(|t| t.contains_key(path));
        if let (Some(tags), Some(list)) = (self.tags, files) {
            let paths: Vec<&[u8]> = list.iter().map(|f| until_nul(f)).collect();
            if tags.update(&paths, cancellable) {
                // ctags: indexed files from the index, open buffers and the rest scanned
                let listed: HashSet<&[u8]> = paths.iter().copied().collect();
                for h in tags.lookup(self.name) {
                    let path = &h.path;
                    if in_texts(path) {
                        continue;
                    }
                    let locality = self.locality_of(path, origin_dir);
                    self.add_ranked(&mut ranked, path, h.symbol, locality);
                }
                if let Some(texts) = self.texts {
                    for key in texts.keys() {
                        if self.origin_path == Some(&key[..]) || listed.contains(&key[..]) {
                            self.scan_file(key, &mut ranked, origin_dir, &mut budget);
                        }
                    }
                }
                if let Some(o) = self.origin_path {
                    if !listed.contains(o) && !in_texts(o) {
                        self.scan_file(o, &mut ranked, origin_dir, &mut budget);
                    }
                }
                files = None; // nothing more to scan
            } else if let Some(o) = self.origin_path {
                self.scan_file(o, &mut ranked, origin_dir, &mut budget);
            }
        } else if let Some(o) = self.origin_path {
            self.scan_file(o, &mut ranked, origin_dir, &mut budget);
        }
        for path in files.unwrap_or_default() {
            if cancelled(cancellable) {
                break;
            }
            if self.origin_path == Some(until_nul(path)) {
                continue;
            }
            if !self.scan_file(until_nul(path), &mut ranked, origin_dir, &mut budget) {
                truncated = true;
                break;
            }
        }
        ranked.sort_by(Ranked::compare);
        (ranked.into_iter().map(|r| r.m).collect(), truncated)
    }
}

// --- References ---

fn word_byte(lang: CodeLang, b: u8) -> bool {
    b >= 0x80 || lang.is_word_char(b as u32)
}

/// The line text of a reference: up to a NUL (g_strndup()), tabs and CR
/// as spaces, valid UTF-8
fn reference_text(line: &[u8]) -> String {
    let raw: Vec<u8> = until_nul(line).iter().map(|&c| if c == b'\t' || c == b'\r' { b' ' } else { c }).collect();
    crate::glib::lossy(&if utf8_valid(&raw) { raw } else { make_valid(&raw) })
}

/// Occurrences of name in one text; false when the limit is reached
fn references_in(path: &[u8], text: &[u8], name: &[u8], lang: CodeLang, out: &mut Vec<CodeReference>) -> bool {
    let n = name.len();
    let end = text.len();
    let mut line: i32 = 0;
    let mut line_start = 0;
    let mut p = 0;
    while p + n <= end {
        let mut hit = None;
        let mut q = p;
        while q + n <= end {
            if text[q] == b'\n' {
                line += 1;
                line_start = q + 1;
            } else if text[q] == name[0]
                && &text[q..q + n] == name
                && (q == 0 || !word_byte(lang, text[q - 1]))
                && (q + n == end || !word_byte(lang, text[q + n]))
            {
                hit = Some(q);
                break;
            }
            q += 1;
        }
        let Some(hit) = hit else {
            break;
        };
        if out.len() >= MAX_REFERENCES as usize {
            return false;
        }
        let ll = text[line_start..].iter().position(|&c| c == b'\n').unwrap_or(end - line_start);
        out.push(CodeReference {
            path: path.to_vec(),
            line,
            column: (hit - line_start) as i32,
            length: 0,
            // Untrimmed text (columns must stay right)
            text: reference_text(&text[line_start..line_start + ll]),
        });
        p = hit + n;
    }
    true
}

impl CodeReference {
    fn compare(&self, y: &CodeReference, origin: Option<&[u8]>) -> Ordering {
        let (xp, yp) = (&self.path, &y.path);
        let xo = origin == Some(xp);
        let yo = origin == Some(yp);
        yo.cmp(&xo).then(xp.cmp(yp)).then(self.line.cmp(&y.line)).then(self.column.cmp(&y.column))
    }
}

/// The whole-word occurrences of name in the origin file then files (the
/// open buffers' texts first), the origin file first then by path, line
/// and column; and whether the search stopped at a limit
pub fn code_index_references(
    name: &[u8],
    lang: CodeLang,
    origin_path: Option<&[u8]>,
    texts: Option<&CodeTexts>,
    files: &[Vec<u8>],
    cancellable: Option<&Cancellable>,
) -> (Vec<CodeReference>, bool) {
    let mut truncated = false;
    let name = until_nul(name);
    if name.is_empty() {
        return (Vec::new(), false);
    }
    let origin = origin_path.map(until_nul);
    let mut all: Vec<&[u8]> = Vec::new();
    all.extend(origin);
    all.extend(files.iter().map(|f| until_nul(f)).filter(|&f| origin != Some(f)));
    let mut refs = Vec::new();
    let mut budget = MAX_BYTES;
    for path in all {
        if cancelled(cancellable) {
            break;
        }
        let Ok(text) = read_text(texts, path, budget) else {
            truncated = true;
            break;
        };
        let Some(text) = text else {
            continue;
        };
        budget -= budget.min(text.len());
        let file_lang = code_lang_from_name(path);
        let l = if file_lang != CodeLang::None { file_lang } else { lang };
        let go_on = !code_text_has_word(&text, name, l) || references_in(path, &text, name, l, &mut refs);
        if !go_on {
            truncated = true;
            break;
        }
    }
    refs.sort_by(|a, b| a.compare(b, origin));
    (refs, truncated)
}

// --- Workspace symbol search ---

struct SearchRanked {
    m: CodeMatch,
    /// 0 = exact, 1 = prefix, 2 = substring
    rank: i32,
}

fn match_query_rank(name: Option<&[u8]>, q_low: &[u8]) -> Option<i32> {
    let name = name.filter(|n| !n.is_empty())?;
    if q_low.is_empty() {
        return Some(1);
    }
    let low = name.to_ascii_lowercase();
    if low == q_low {
        Some(0)
    } else if low.starts_with(q_low) {
        Some(1)
    } else if low.windows(q_low.len()).any(|w| w == q_low) {
        Some(2)
    } else {
        None
    }
}

impl SearchRanked {
    fn compare(&self, y: &SearchRanked) -> Ordering {
        let (xs, ys) = (&self.m.symbol, &y.m.symbol);
        self.rank
            .cmp(&y.rank)
            .then_with(|| {
                if xs.declaration != ys.declaration {
                    if xs.declaration {
                        Ordering::Greater
                    } else {
                        Ordering::Less
                    }
                } else {
                    Ordering::Equal
                }
            })
            .then_with(|| xs.name.cmp(&ys.name))
            .then_with(|| self.m.path.cmp(&y.m.path))
            .then(xs.line.cmp(&ys.line))
    }
}

fn add_search_hit(
    ranked: &mut Vec<SearchRanked>,
    path: &[u8],
    sym: CodeSymbol,
    q_low: &[u8],
    kinds: u32,
    counts: Option<&mut [u32; SymbolKind::COUNT]>,
) {
    let Some(rank) = match_query_rank(Some(sym.name.as_bytes()), q_low) else { return };
    let kind = sym.kind;
    if let Some(counts) = counts {
        counts[kind as usize] += 1;
    }
    if !kind.is_in(kinds) {
        return;
    }
    ranked.push(SearchRanked { m: CodeMatch { path: path.to_vec(), symbol: sym }, rank });
}

/// The symbols whose name holds query (case ignored), exact matches first,
/// then prefixes, then the others, at most limit; and whether the scan
/// stopped at the byte budget. kind_counts (when given) gets the matches
/// of each kind, whatever kinds keeps.
#[allow(clippy::too_many_arguments)]
pub fn code_index_search_symbols(
    query: &[u8],
    kinds: u32,
    lang: CodeLang,
    tags: Option<&CodeTagsIndex>,
    texts: Option<&CodeTexts>,
    files: Option<&[Vec<u8>]>,
    limit: u32,
    cancellable: Option<&Cancellable>,
    mut kind_counts: Option<&mut [u32; SymbolKind::COUNT]>,
) -> (Vec<CodeMatch>, bool) {
    let mut truncated = false;
    if let Some(k) = kind_counts.as_deref_mut() {
        *k = [0; SymbolKind::COUNT];
    }
    if limit == 0 {
        return (Vec::new(), false);
    }
    let prefix = until_nul(query);
    let q_low = prefix.to_ascii_lowercase();
    let mut ranked = Vec::new();
    let mut budget = MAX_BYTES;
    let in_texts = |path: &[u8]| texts.is_some_and(|t| t.contains_key(path));

    let mut used_tags = false;
    if let (Some(tags), Some(list)) = (tags, files) {
        let paths: Vec<&[u8]> = list.iter().map(|f| until_nul(f)).collect();
        if tags.update(&paths, cancellable) {
            // ctags search by prefix (an empty prefix retrieves all up to the
            // cap); the counts cover every match, the hits only the cap
            let mut tag_counts = [0 as u32; SymbolKind::COUNT];
            let skip = |path: &[u8]| in_texts(path);
            let matching = tags.count(prefix, &skip, &mut tag_counts);
            let hits = tags.search(prefix, kinds, limit.wrapping_mul(4));
            if matching > 0 || q_low.is_empty() {
                used_tags = true;
                if let Some(k) = kind_counts.as_deref_mut() {
                    for (c, n) in k.iter_mut().zip(tag_counts) {
                        *c += n;
                    }
                }
                for h in hits {
                    if in_texts(&h.path) {
                        continue;
                    }
                    add_search_hit(&mut ranked, &h.path, h.symbol, &q_low, kinds, None);
                }
            }
        }
    }

    let mut scan = |path: &[u8], text: &[u8], ranked: &mut Vec<SearchRanked>| {
        let mut fl = code_lang_from_name(path);
        if fl == CodeLang::None {
            fl = lang;
        }
        for sym in code_scan_text(text, fl, None) {
            add_search_hit(ranked, path, sym, &q_low, kinds, kind_counts.as_deref_mut());
        }
    };
    if used_tags {
        // Also scan open buffers for unsaved symbols
        for (key, value) in texts.into_iter().flatten() {
            if cancelled(cancellable) {
                break;
            }
            scan(key, until_nul(value), &mut ranked);
        }
    } else {
        for path in files.unwrap_or_default() {
            let path = until_nul(path);
            if cancelled(cancellable) {
                break;
            }
            let Ok(text) = read_text(texts, path, budget) else {
                truncated = true;
                break;
            };
            let Some(text) = text else {
                continue;
            };
            budget -= budget.min(text.len());
            scan(path, &text, &mut ranked);
        }
    }

    ranked.sort_by(SearchRanked::compare);
    ranked.truncate(limit as usize);
    (ranked.into_iter().map(|r| r.m).collect(), truncated)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks() {
        assert_eq!(match_query_rank(Some(b"FooBar"), b"foobar"), Some(0));
        assert_eq!(match_query_rank(Some(b"FooBar"), b"foo"), Some(1));
        assert_eq!(match_query_rank(Some(b"FooBar"), b"bar"), Some(2));
        assert_eq!(match_query_rank(Some(b"FooBar"), b"baz"), None);
        assert_eq!(match_query_rank(Some(b""), b""), None);
        assert_eq!(match_query_rank(Some(b"x"), b""), Some(1));
    }

    #[test]
    fn skipped() {
        assert!(skipped_dir(b".git", true));
        assert!(skipped_dir(b".hidden", false));
        assert!(!skipped_dir(b".hidden", true));
        assert!(skipped_dir(b"node_modules", false));
        assert!(!skipped_dir(b"src", false));
    }
}

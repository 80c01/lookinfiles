//! Org-mode document structure and editing commands on an array of lines
//! (org/org_doc.rs). org_list.rs (lists, checkboxes, statistics) works
//! on the same lines through the helpers exported here.

#![forbid(unsafe_code)]

use crate::glib;
use crate::org::org_time::{
    org_timestamp_apply_repeater, org_timestamp_format, org_timestamp_from_datetime, org_timestamp_minutes_between,
    org_timestamp_parse, Now, OrgTimestamp,
};
use std::collections::{BTreeSet, HashSet};
use std::ffi::c_int;

/// What an Org document shows of its headings
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OrgVisibility {
    #[default]
    ShowAll,
    Overview,
    Contents,
}

impl OrgVisibility {
    /// The next one of the cycle
    pub fn next(self) -> OrgVisibility {
        match self {
            OrgVisibility::ShowAll => OrgVisibility::Overview,
            OrgVisibility::Overview => OrgVisibility::Contents,
            OrgVisibility::Contents => OrgVisibility::ShowAll,
        }
    }
}

/// What folds at a line
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum OrgFold {
    None,
    Heading,
    Drawer,
    Block,
}

const TAGS_COLUMN: c_int = 77;
const PLANNING_KW: [&[u8]; 3] = [b"CLOSED:", b"DEADLINE:", b"SCHEDULED:"];
// OrgFoldKind

use crate::org::org_list::{org_item_parse, org_update_statistics};

/// The lines of an Org document (no NUL in them; at least one line when
/// made by org_lines_new())
pub type Lines = Vec<Vec<u8>>;

/// A position in the lines: line and column in characters
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct OrgPos {
    pub line: c_int,
    pub col: c_int,
}

/// The blocks a subtree move swapped: [start, mid) and [mid, end)
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct OrgSwap {
    pub start: c_int,
    pub mid: c_int,
    pub end: c_int,
}

/// The TODO keywords of a document (#+TODO lines) and its logging options
#[derive(Clone, Debug, Default)]
pub struct OrgTodoConfig {
    /// keyword sequences, each in cycle order
    sequences: Vec<Vec<Vec<u8>>>,
    done: HashSet<Vec<u8>>,
    log_enter: HashSet<Vec<u8>>,
    log_leave: HashSet<Vec<u8>>,
    log_done: bool,
    log_into_drawer: bool,
}

/// A parsed heading line
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OrgHeading {
    pub level: c_int,
    pub keyword: Option<Vec<u8>>,
    /// the priority letter, 0 for none
    pub priority: u8,
    pub title: Option<Vec<u8>>,
    pub tags: Option<Vec<u8>>,
}

// --- Lines ---

fn n_lines(lines: &[Vec<u8>]) -> c_int {
    lines.len() as c_int
}

/// Line i, "" out of range
fn ln(lines: &[Vec<u8>], i: c_int) -> &[u8] {
    if i < 0 {
        return b"";
    }
    lines.get(i as usize).map_or(b"", |l| l.as_slice())
}

/// Lines that hold content: a final empty line never belongs to a subtree
fn limit(lines: &[Vec<u8>]) -> c_int {
    let n = n_lines(lines);
    if n > 1 && ln(lines, n - 1).is_empty() {
        n - 1
    } else {
        n
    }
}

fn set_line(lines: &mut Lines, i: c_int, text: &[u8]) {
    lines[i as usize] = text.to_vec();
}

fn insert_line(lines: &mut Lines, i: c_int, text: &[u8]) {
    lines.insert(i as usize, text.to_vec());
}

fn remove_line(lines: &mut Lines, i: c_int) {
    lines.remove(i as usize);
}

fn swap_blocks(lines: &mut Lines, start: c_int, mid: c_int, end: c_int) {
    lines[start as usize..end as usize].rotate_left((mid - start) as usize);
}

fn is_blank(s: &[u8]) -> bool {
    s.iter().all(|&c| c == b' ' || c == b'\t')
}

fn indent_bytes(s: &[u8]) -> usize {
    s.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(s.len())
}

fn has_prefix_ci(s: &[u8], prefix: &[u8]) -> bool {
    s.len() >= prefix.len() && s[..prefix.len()].eq_ignore_ascii_case(prefix)
}

fn find(s: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    s.windows(needle.len()).position(|w| w == needle)
}

/// g_strchug() / g_strchomp() / g_strstrip()
fn chug(s: &[u8]) -> &[u8] {
    &s[s.iter().position(|&c| !glib::is_space(c)).unwrap_or(s.len())..]
}

fn chomp(s: &[u8]) -> &[u8] {
    &s[..s.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |e| e + 1)]
}

fn set_msg(msg: &mut Option<Vec<u8>>, text: &[u8]) {
    *msg = Some(text.to_vec());
}

// --- UTF-8 (g_utf8_next_char() steps, kept inside the string) ---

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

/// Width of s in characters (g_utf8_next_char() steps)
pub fn width(s: &[u8]) -> c_int {
    let (mut p, mut n) = (0, 0);
    while p < s.len() {
        p += utf8_skip(s[p]);
        n += 1;
    }
    n
}

/// Byte offset of column col of s (at most its length)
pub fn col_to_byte(s: &[u8], col: c_int) -> usize {
    let mut p = 0;
    let mut i = 0;
    while i < col && p < s.len() {
        p += utf8_skip(s[p]);
        i += 1;
    }
    p.min(s.len())
}

/// Column of byte offset byte of s
pub fn byte_to_col(s: &[u8], byte: c_int) -> c_int {
    if byte <= 0 {
        return 0;
    }
    let end = (byte as usize).min(s.len());
    let (mut p, mut n) = (0, 0);
    while p < end {
        p += utf8_skip(s[p]);
        n += 1;
    }
    n
}

fn clamp_pos(lines: &[Vec<u8>], pos: &mut OrgPos) {
    if pos.line < 0 {
        pos.line = 0;
    }
    if pos.line >= n_lines(lines) {
        pos.line = n_lines(lines) - 1;
    }
    let w = width(ln(lines, pos.line));
    if pos.col < 0 {
        pos.col = 0;
    }
    if pos.col > w {
        pos.col = w;
    }
}

/// The lines of text (up to a NUL): one empty line for an empty text
pub fn org_lines_new(text: &[u8]) -> Lines {
    let text = glib::until_nul(text);
    if text.is_empty() {
        return vec![Vec::new()];
    }
    text.split(|&c| c == b'\n').map(<[u8]>::to_vec).collect()
}

/// The lines joined with newlines
pub fn org_lines_join(lines: &[Vec<u8>]) -> Vec<u8> {
    lines.join(&b'\n')
}

/// Line i, "" out of range
pub fn org_line(lines: &[Vec<u8>], i: c_int) -> &[u8] {
    ln(lines, i)
}

/// Words of s split at any of the delimiters (g_strsplit_set())
fn split_set<'a>(s: &'a [u8], delims: &'a [u8]) -> impl Iterator<Item = &'a [u8]> {
    s.split(move |c| delims.contains(c))
}

/// The visibility #+STARTUP asks for
pub fn org_startup_visibility(lines: &[Vec<u8>]) -> OrgVisibility {
    let mut vis = OrgVisibility::Overview;
    for i in 0..n_lines(lines) {
        let l = ln(lines, i);
        if l.first() != Some(&b'#') || !has_prefix_ci(l, b"#+STARTUP:") {
            continue;
        }
        for w in split_set(&l[10..], b" \t") {
            let w = w.to_ascii_lowercase();
            match &w[..] {
                b"overview" | b"fold" => vis = OrgVisibility::Overview,
                b"content" => vis = OrgVisibility::Contents,
                b"showall" | b"nofold" | b"showeverything" => vis = OrgVisibility::ShowAll,
                _ => {}
            }
        }
    }
    vis
}

// --- TODO configuration ---

fn cfg_add_sequence(cfg: &mut OrgTodoConfig, spec: &[u8]) {
    let mut seq: Vec<Vec<u8>> = Vec::new();
    let mut bar: Option<usize> = None;
    for w in split_set(spec, b" \t") {
        if w.is_empty() {
            continue;
        }
        if w == b"|" {
            bar = Some(seq.len());
            continue;
        }
        // "TODO(t)" or "WAIT(w@/!)": keep the keyword, note its log flags
        let (kw, enter, leave) = match w.iter().position(|&c| c == b'(') {
            None => (w, false, false),
            Some(paren) => {
                let after = &w[paren + 1..];
                let slash = after.iter().position(|&c| c == b'/');
                let flags = |s: &[u8]| s.iter().any(|&c| c == b'!' || c == b'@');
                let enter = flags(&after[..slash.unwrap_or(after.len())]);
                let leave = slash.is_some_and(|s| flags(&after[s + 1..]));
                (&w[..paren], enter, leave)
            }
        };
        if kw.is_empty() {
            continue;
        }
        if enter {
            cfg.log_enter.insert(kw.to_vec());
        }
        if leave {
            cfg.log_leave.insert(kw.to_vec());
        }
        seq.push(kw.to_vec());
    }
    if seq.is_empty() {
        return;
    }
    let bar = bar.unwrap_or(seq.len() - 1); // the last keyword means done
    for kw in &seq[bar..] {
        cfg.done.insert(kw.clone());
    }
    cfg.sequences.push(seq);
}

/// The TODO configuration of a document (TODO | DONE when it has none)
pub fn org_todo_config_new(lines: &[Vec<u8>]) -> OrgTodoConfig {
    let mut cfg = OrgTodoConfig::default();
    let c = &mut cfg;
    for i in 0..n_lines(lines) {
        let l = ln(lines, i);
        if !l.starts_with(b"#+") {
            continue;
        }
        let rest = if has_prefix_ci(l, b"#+TODO:") {
            Some(&l[7..])
        } else if has_prefix_ci(l, b"#+SEQ_TODO:") || has_prefix_ci(l, b"#+TYP_TODO:") {
            Some(&l[11..])
        } else {
            None
        };
        if let Some(rest) = rest {
            cfg_add_sequence(c, rest);
        } else if has_prefix_ci(l, b"#+STARTUP:") {
            let low = l[10..].to_ascii_lowercase();
            let has = |w: &[u8]| find(&low, w).is_some();
            if has(b"nologdone") {
                c.log_done = false;
            } else if has(b"logdone") || has(b"lognotedone") {
                c.log_done = true;
            }
            if has(b"nologdrawer") {
                c.log_into_drawer = false;
            } else if has(b"logdrawer") {
                c.log_into_drawer = true;
            }
        }
    }
    if c.sequences.is_empty() {
        cfg_add_sequence(c, b"TODO | DONE");
    }
    cfg
}

/// Sequence index and keyword index of word
fn cfg_find(cfg: Option<&OrgTodoConfig>, word: Option<&[u8]>) -> Option<(usize, usize)> {
    let word = word?;
    cfg?.sequences.iter().enumerate().find_map(|(i, seq)| seq.iter().position(|w| w == word).map(|k| (i, k)))
}

fn is_done(cfg: Option<&OrgTodoConfig>, word: Option<&[u8]>) -> bool {
    match (cfg, word) {
        (Some(c), Some(w)) => c.done.contains(w),
        _ => false,
    }
}

fn first_todo(cfg: &OrgTodoConfig) -> &[u8] {
    &cfg.sequences[0][0]
}

/// word is a TODO keyword of cfg
pub fn org_todo_is_keyword(cfg: Option<&OrgTodoConfig>, word: &[u8]) -> bool {
    cfg_find(cfg, Some(word)).is_some()
}

/// word is a done keyword of cfg
pub fn org_todo_is_done(cfg: Option<&OrgTodoConfig>, word: &[u8]) -> bool {
    is_done(cfg, Some(word))
}

// --- Headings ---

pub fn heading_level(line: &[u8]) -> c_int {
    if line.first() != Some(&b'*') {
        return 0;
    }
    let level = line.iter().position(|&c| c != b'*').unwrap_or(line.len());
    if line.get(level) == Some(&b' ') {
        level as c_int
    } else {
        0
    }
}

/// A tag string ":a:b:" (no empty tag, no spaces)
fn is_tag_token(s: &[u8]) -> bool {
    let len = s.len();
    if len < 3 || s[0] != b':' || s[len - 1] != b':' {
        return false;
    }
    (1..len).all(|i| !(s[i] == b':' && s[i - 1] == b':') && s[i] != b' ' && s[i] != b'\t')
}

fn heading_parse(line: &[u8], cfg: Option<&OrgTodoConfig>) -> Option<OrgHeading> {
    let level = heading_level(line);
    if level == 0 {
        return None;
    }
    let mut h = OrgHeading { level, ..Default::default() };
    let at = |i: usize| line.get(i).copied().unwrap_or(0);
    let skip_spaces = |mut p: usize| {
        while at(p) == b' ' {
            p += 1;
        }
        p
    };
    let mut p = skip_spaces(level as usize);
    // Keyword
    let mut w = p;
    while w < line.len() && line[w] != b' ' {
        w += 1;
    }
    if w > p && cfg_find(cfg, Some(&line[p..w])).is_some() {
        h.keyword = Some(line[p..w].to_vec());
        p = skip_spaces(w);
    }
    // Priority cookie
    if at(p) == b'['
        && at(p + 1) == b'#'
        && at(p + 2).is_ascii_alphanumeric()
        && at(p + 3) == b']'
        && (at(p + 4) == b' ' || at(p + 4) == 0)
    {
        h.priority = at(p + 2);
        p = skip_spaces(p + 4);
    }
    // Tags: last word when it is ":a:b:"
    let rest = chomp(&line[p.min(line.len())..]);
    let tok = rest.iter().rposition(|&c| c == b' ').map_or(0, |s| s + 1);
    if is_tag_token(&rest[tok..]) {
        h.tags = Some(rest[tok..].to_vec());
        h.title = Some(chomp(&rest[..tok]).to_vec());
    } else {
        h.title = Some(rest.to_vec());
    }
    Some(h)
}

/// The parts of a heading line, None if not a heading
pub fn org_heading_parse(line: &[u8], cfg: Option<&OrgTodoConfig>) -> Option<OrgHeading> {
    heading_parse(line, cfg)
}

fn heading_build(h: &OrgHeading) -> Vec<u8> {
    let mut out = vec![b'*'; h.level.max(0) as usize];
    if let Some(k) = &h.keyword {
        out.push(b' ');
        out.extend_from_slice(k);
    }
    if h.priority != 0 {
        out.extend_from_slice(b" [#");
        out.push(h.priority);
        out.push(b']');
    }
    if let Some(t) = h.title.as_ref().filter(|t| !t.is_empty()) {
        out.push(b' ');
        out.extend_from_slice(t);
    }
    if out.len() == h.level as usize {
        out.push(b' '); // "* " stays a heading
    }
    if let Some(tags) = h.tags.as_ref().filter(|t| !t.is_empty()) {
        let w = width(&out);
        let target = TAGS_COLUMN - width(tags);
        let mut pad = if target - w > 1 { target - w } else { 1 };
        if out.last() == Some(&b' ') {
            pad = (pad - 1).max(0);
        }
        out.extend(std::iter::repeat_n(b' ', pad as usize));
        out.extend_from_slice(tags);
    }
    out
}

/// The heading line of h, tags aligned at column 77
pub fn org_heading_build(h: &OrgHeading) -> Vec<u8> {
    heading_build(h)
}

/// Column where the title starts in the line heading_build() makes
fn heading_title_col(h: &OrgHeading) -> c_int {
    let mut col = h.level + 1;
    if let Some(k) = &h.keyword {
        col += width(k) + 1;
    }
    if h.priority != 0 {
        col += 5;
    }
    col
}

/// Replace heading line h by the rebuilt heading; keep the cursor on the
/// same text when it is on that line
fn heading_store(lines: &mut Lines, pos: Option<&mut OrgPos>, h: c_int, old_title_col: c_int, parsed: &OrgHeading) {
    set_line(lines, h, &heading_build(parsed));
    if let Some(pos) = pos.filter(|p| p.line == h) {
        let new_col = heading_title_col(parsed);
        if pos.col >= old_title_col {
            pos.col += new_col - old_title_col;
        } else if pos.col > parsed.level {
            pos.col = pos.col.min(new_col);
        }
        clamp_pos(lines, pos);
    }
}

fn heading_at(lines: &[Vec<u8>], line: c_int) -> c_int {
    let line = line.min(n_lines(lines) - 1);
    (0..=line).rev().find(|&i| heading_level(ln(lines, i)) > 0).unwrap_or(-1)
}

fn heading_parent(lines: &[Vec<u8>], h: c_int) -> c_int {
    let level = heading_level(ln(lines, h));
    if level <= 1 {
        return -1;
    }
    (0..h)
        .rev()
        .find(|&i| {
            let l = heading_level(ln(lines, i));
            l > 0 && l < level
        })
        .unwrap_or(-1)
}

fn subtree_end(lines: &[Vec<u8>], h: c_int) -> c_int {
    let limit = limit(lines);
    let level = heading_level(ln(lines, h));
    if level == 0 {
        return (h + 1).min(limit);
    }
    let mut i = h + 1;
    while i < limit {
        let l = heading_level(ln(lines, i));
        if l > 0 && l <= level {
            break;
        }
        i += 1;
    }
    i
}

fn entry_end(lines: &[Vec<u8>], h: c_int) -> c_int {
    let limit = limit(lines);
    let mut i = h + 1;
    while i < limit && heading_level(ln(lines, i)) == 0 {
        i += 1;
    }
    i
}

fn heading_next(lines: &[Vec<u8>], line: c_int, dir: c_int, same_level: bool) -> c_int {
    let limit = limit(lines);
    if !same_level {
        let mut i = line + dir;
        while i >= 0 && i < limit {
            if heading_level(ln(lines, i)) > 0 {
                return i;
            }
            i += dir;
        }
        return -1;
    }
    let h = heading_at(lines, line);
    if h < 0 {
        return -1;
    }
    let level = heading_level(ln(lines, h));
    if dir > 0 {
        let e = subtree_end(lines, h);
        return if e < limit && heading_level(ln(lines, e)) == level { e } else { -1 };
    }
    for i in (0..h).rev() {
        let l = heading_level(ln(lines, i));
        if l > 0 && l <= level {
            return if l == level { i } else { -1 };
        }
    }
    -1
}

fn heading_find_title(lines: &[Vec<u8>], cfg: Option<&OrgTodoConfig>, title: Option<&[u8]>) -> c_int {
    let mut fallback = -1;
    for i in 0..n_lines(lines) {
        let Some(h) = heading_parse(ln(lines, i), cfg) else {
            continue;
        };
        let t = h.title.unwrap_or_default();
        let exact = title == Some(&t[..]);
        // g_ascii_strcasecmp() with a NULL title fails as equal
        let loose = !exact && title.is_none_or(|s| s.eq_ignore_ascii_case(&t));
        if exact {
            return i;
        }
        if loose && fallback < 0 {
            fallback = i;
        }
    }
    fallback
}

/// The heading line at or above line, -1 if none
pub fn org_heading_at(lines: &[Vec<u8>], line: c_int) -> c_int {
    heading_at(lines, line)
}

/// The parent heading of heading h, -1 if none
pub fn org_heading_parent(lines: &[Vec<u8>], h: c_int) -> c_int {
    heading_parent(lines, h)
}

/// The line after the subtree of heading h
pub fn org_subtree_end(lines: &[Vec<u8>], h: c_int) -> c_int {
    subtree_end(lines, h)
}

/// The line after the entry of heading h (up to the next heading)
pub fn org_entry_end(lines: &[Vec<u8>], h: c_int) -> c_int {
    entry_end(lines, h)
}

/// The next heading from line in direction dir (same_level: a sibling),
/// -1 if none
pub fn org_heading_next(lines: &[Vec<u8>], line: c_int, dir: c_int, same_level: bool) -> c_int {
    heading_next(lines, line, dir, same_level)
}

/// The heading whose title is title (else one equal but for case), -1 if
/// none
pub fn org_heading_find_title(lines: &[Vec<u8>], cfg: Option<&OrgTodoConfig>, title: &[u8]) -> c_int {
    heading_find_title(lines, cfg, Some(title))
}

/// heading_parent() of the lines of the safe modules
pub fn lines_heading_parent(lines: &[Vec<u8>], h: c_int) -> c_int {
    heading_parent(lines, h)
}

/// subtree_end() of the lines of the safe modules
pub fn lines_subtree_end(lines: &[Vec<u8>], h: c_int) -> c_int {
    subtree_end(lines, h)
}

/// entry_end() of the lines of the safe modules
pub fn lines_entry_end(lines: &[Vec<u8>], h: c_int) -> c_int {
    entry_end(lines, h)
}

/// The TODO keyword of a heading line and whether it means done (None:
/// no heading or no keyword)
pub fn heading_todo_state(line: &[u8], cfg: Option<&OrgTodoConfig>) -> Option<bool> {
    let kw = heading_parse(line, cfg)?.keyword?;
    Some(is_done(cfg, Some(&kw)))
}

/// A heading line rebuilt (tags aligned) when it has tags, else None
pub fn heading_rebuilt_with_tags(line: &[u8], cfg: Option<&OrgTodoConfig>) -> Option<Vec<u8>> {
    let h = heading_parse(glib::until_nul(line), cfg)?;
    h.tags.is_some().then(|| heading_build(&h))
}

/// ":NAME:" drawer start (not ":END:")
fn is_drawer_start(line: &[u8]) -> bool {
    let p = &line[indent_bytes(line)..];
    if p.first() != Some(&b':') {
        return false;
    }
    let q =
        1 + p[1..].iter().position(|&c| !(c.is_ascii_alphanumeric() || c == b'_' || c == b'-')).unwrap_or(p.len() - 1);
    if q == 1 || p.get(q) != Some(&b':') || !is_blank(&p[q + 1..]) {
        return false;
    }
    !has_prefix_ci(p, b":END:")
}

fn is_drawer_end(line: &[u8]) -> bool {
    let p = &line[indent_bytes(line)..];
    has_prefix_ci(p, b":END:") && is_blank(&p[5..])
}

/// What a fold at line hides (OrgFoldKind); *last: its last line
pub fn org_fold_kind(lines: &[Vec<u8>], line: c_int, last: &mut c_int) -> OrgFold {
    let l = ln(lines, line);
    let limit = limit(lines);
    let mut set_last = |v: c_int| *last = v;
    if heading_level(l) > 0 {
        set_last(subtree_end(lines, line) - 1);
        return OrgFold::Heading;
    }
    if is_drawer_start(l) {
        for i in line + 1..limit {
            let t = ln(lines, i);
            if heading_level(t) > 0 {
                break;
            }
            if is_drawer_end(t) {
                set_last(i);
                return OrgFold::Drawer;
            }
        }
        return OrgFold::None;
    }
    let p = &l[indent_bytes(l)..];
    if has_prefix_ci(p, b"#+begin_") {
        let name = &p[8..];
        let nlen = name.iter().position(|&c| c == b' ' || c == b'\t').unwrap_or(name.len());
        if nlen == 0 {
            return OrgFold::None;
        }
        let end_kw = [&b"#+end_"[..], &name[..nlen]].concat();
        for i in line + 1..limit {
            let t = ln(lines, i);
            if heading_level(t) > 0 {
                break;
            }
            if has_prefix_ci(&t[indent_bytes(t)..], &end_kw) {
                set_last(i);
                return OrgFold::Block;
            }
        }
    }
    OrgFold::None
}

// --- Structure editing ---

/// Promote (dir < 0) or demote the heading at pos (subtree: with its
/// subtree)
pub fn org_promote(lines: &mut Lines, pos: &mut OrgPos, dir: c_int, subtree: bool, msg: &mut Option<Vec<u8>>) -> bool {
    let h = pos.line;
    let level = heading_level(ln(lines, h));
    if level == 0 {
        return false;
    }
    if dir < 0 && level == 1 {
        set_msg(msg, b"Cannot promote to level 0");
        return false;
    }
    let end = if subtree { subtree_end(lines, h) } else { h + 1 };
    for i in h..end {
        let l = ln(lines, i);
        if heading_level(l) == 0 {
            continue;
        }
        let new = if dir > 0 { [&b"*"[..], l].concat() } else { l[1..].to_vec() };
        set_line(lines, i, &new);
    }
    if pos.col >= level {
        pos.col += if dir > 0 { 1 } else { -1 };
    }
    clamp_pos(lines, pos);
    true
}

/// Move the subtree at pos past its previous (dir < 0) or next sibling;
/// *swap: the blocks swapped
pub fn org_move_subtree(
    lines: &mut Lines,
    pos: &mut OrgPos,
    dir: c_int,
    swap: &mut OrgSwap,
    msg: &mut Option<Vec<u8>>,
) -> bool {
    let h = heading_at(lines, pos.line);
    if h < 0 {
        return false;
    }
    let level = heading_level(ln(lines, h));
    let e = subtree_end(lines, h);
    let sw;
    if dir < 0 {
        let p = heading_next(lines, h, -1, true);
        if p < 0 {
            set_msg(msg, b"Cannot move past superior level or buffer limit");
            return false;
        }
        sw = OrgSwap { start: p, mid: h, end: e };
        pos.line -= h - p;
    } else {
        if e >= limit(lines) || heading_level(ln(lines, e)) != level {
            set_msg(msg, b"Cannot move past superior level or buffer limit");
            return false;
        }
        let e2 = subtree_end(lines, e);
        sw = OrgSwap { start: h, mid: e, end: e2 };
        pos.line += e2 - e;
    }
    swap_blocks(lines, sw.start, sw.mid, sw.end);
    *swap = sw;
    true
}

/// Insert a heading at pos (respect_content: after the subtree; todo:
/// with the first TODO keyword)
pub fn org_insert_heading(
    lines: &mut Lines,
    pos: &mut OrgPos,
    cfg: Option<&OrgTodoConfig>,
    respect_content: bool,
    todo: bool,
) -> bool {
    let line = pos.line;
    let cur = ln(lines, line).to_vec();
    let h = heading_at(lines, line);
    let level = if h >= 0 { heading_level(ln(lines, h)) } else { 1 };
    let mut prefix = vec![b'*'; level as usize];
    prefix.push(b' ');
    if let Some(cfg) = cfg.filter(|_| todo) {
        prefix.extend_from_slice(first_todo(cfg));
        prefix.push(b' ');
    }
    let mut title = Vec::new();
    let at;
    if !respect_content && h == line && pos.col == 0 {
        at = line; // at the start of a heading: insert above
    } else if respect_content || h == line {
        if h < 0 {
            at = limit(lines);
        } else {
            let mut a = subtree_end(lines, h);
            while a - 1 > h && is_blank(ln(lines, a - 1)) {
                a -= 1;
            }
            at = a;
        }
    } else if is_blank(&cur) {
        // An empty line becomes the heading
        set_line(lines, line, &prefix);
        pos.col = width(&prefix);
        return true;
    } else if pos.col == 0 {
        at = line;
    } else {
        // Split the line: the text after the cursor becomes the title
        let b = col_to_byte(&cur, pos.col);
        title = chug(&cur[b..]).to_vec();
        set_line(lines, line, chomp(&cur[..b]));
        at = line + 1;
    }
    insert_line(lines, at, &[&prefix[..], &title].concat());
    pos.line = at;
    pos.col = width(&prefix);
    true
}

/// Turn the line at pos into a heading (an item's checkbox into a TODO
/// keyword), or a heading back into text
pub fn org_toggle_heading(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    let l = ln(lines, pos.line).to_vec();
    let level = heading_level(&l);
    if level > 0 {
        set_line(lines, pos.line, &l[level as usize + 1..]);
        pos.col = (pos.col - level - 1).max(0);
        return true;
    }
    if is_blank(&l) {
        return false;
    }
    let h = heading_at(lines, pos.line);
    let new_level = if h >= 0 { heading_level(ln(lines, h)) + 1 } else { 1 };
    let mut text = vec![b'*'; new_level as usize];
    text.push(b' ');
    if let Some(it) = org_item_parse(&l) {
        text.extend_from_slice(match it.checkbox {
            b'X' => b"DONE ".as_slice(),
            0 => b"",
            _ => b"TODO ",
        });
        text.extend_from_slice(&l[it.content as usize..]);
    } else {
        text.extend_from_slice(&l[indent_bytes(&l)..]);
    }
    set_line(lines, pos.line, &text);
    pos.col = width(&text);
    true
}

// --- Planning lines (SCHEDULED / DEADLINE / CLOSED) ---

fn is_planning_line(line: &[u8]) -> bool {
    let p = &line[indent_bytes(line)..];
    PLANNING_KW.iter().any(|k| p.starts_with(k))
}

/// Timestamp text after keyword kw ("SCHEDULED:") on a planning line
fn planning_get(line: &[u8], kw: &[u8]) -> Option<Vec<u8>> {
    let mut p = find(line, kw)? + kw.len();
    while line.get(p) == Some(&b' ') {
        p += 1;
    }
    let close = match line.get(p) {
        Some(b'<') => b'>',
        Some(b'[') => b']',
        _ => return None,
    };
    let e = p + line[p..].iter().position(|&c| c == close)?;
    Some(line[p..=e].to_vec())
}

fn set_planning(lines: &mut Lines, pos: &mut OrgPos, h: c_int, keyword: &[u8], ts_text: Option<&[u8]>) -> bool {
    if heading_level(ln(lines, h)) == 0 {
        return false;
    }
    let kw = [keyword, b":"].concat();
    let pl = h + 1;
    let exists = pl < limit(lines) && is_planning_line(ln(lines, pl));
    let mut values: [Option<Vec<u8>>; 3] = [None, None, None];
    let mut indent: &[u8] = b"";
    if exists {
        let l = ln(lines, pl);
        indent = &l[..indent_bytes(l)];
        for (i, k) in PLANNING_KW.iter().enumerate() {
            values[i] = planning_get(l, k);
        }
    }
    let indent = indent.to_vec();
    for (i, k) in PLANNING_KW.iter().enumerate() {
        if *k == &kw[..] {
            values[i] = ts_text.map(|t| t.to_vec());
        }
    }
    let mut out = indent.clone();
    for (i, v) in values.iter().enumerate() {
        let Some(v) = v else {
            continue;
        };
        if out.len() > indent.len() {
            out.push(b' ');
        }
        out.extend_from_slice(PLANNING_KW[i]);
        out.push(b' ');
        out.extend_from_slice(v);
    }
    let empty = out.len() == indent.len();
    if exists && empty {
        remove_line(lines, pl);
        if pos.line > pl {
            pos.line -= 1;
        } else if pos.line == pl {
            pos.line = h;
            pos.col = width(ln(lines, h));
        }
    } else if exists {
        set_line(lines, pl, &out);
        if pos.line == pl {
            clamp_pos(lines, pos);
        }
    } else if !empty {
        insert_line(lines, pl, &out);
        if pos.line >= pl {
            pos.line += 1;
        }
    }
    true
}

/// Set (None: remove) the timestamp of keyword ("SCHEDULED") on the
/// planning line of heading h
pub fn org_set_planning(lines: &mut Lines, pos: &mut OrgPos, h: c_int, keyword: &[u8], ts_text: Option<&[u8]>) -> bool {
    set_planning(lines, pos, h, keyword, ts_text)
}

fn ts_format(ts: &OrgTimestamp) -> Vec<u8> {
    org_timestamp_format(ts)
}

fn ts_now(now: &Now) -> OrgTimestamp {
    let mut ts = OrgTimestamp::default();
    org_timestamp_from_datetime(&mut ts, now, false, true);
    ts
}

fn ts_parse(text: &[u8]) -> Option<OrgTimestamp> {
    let mut ts = OrgTimestamp::default();
    org_timestamp_parse(text, &mut ts).then_some(ts)
}

/// Shift the repeating SCHEDULED / DEADLINE timestamps of heading h; the
/// new text of the first one shifted (for the message)
fn apply_repeaters(lines: &mut Lines, h: c_int, now: &Now) -> Option<Vec<u8>> {
    let pl = h + 1;
    if pl >= limit(lines) || !is_planning_line(ln(lines, pl)) {
        return None;
    }
    let mut first = None;
    let mut l = ln(lines, pl).to_vec();
    for kw in &PLANNING_KW[1..] {
        let Some(ts_text) = planning_get(&l, kw) else {
            continue;
        };
        let Some(mut ts) = ts_parse(&ts_text) else {
            continue;
        };
        if !org_timestamp_apply_repeater(&mut ts, now) {
            continue;
        }
        let nt = ts_format(&ts);
        let off = find(&l, &ts_text).unwrap_or(0);
        l.splice(off..off + ts_text.len(), nt.iter().copied());
        if first.is_none() {
            first = Some([kw, &b" "[..], &nt].concat());
        }
    }
    set_line(lines, pl, &l);
    first
}

/// Where log lines of heading h go: after its planning line and property
/// drawer
fn log_position(lines: &[Vec<u8>], h: c_int) -> c_int {
    let limit = limit(lines);
    let mut at = h + 1;
    if at < limit && is_planning_line(ln(lines, at)) {
        at += 1;
    }
    let l = ln(lines, at);
    if at < limit && has_prefix_ci(&l[indent_bytes(l)..], b":PROPERTIES:") {
        let mut i = at + 1;
        while i < limit && !is_drawer_end(ln(lines, i)) && heading_level(ln(lines, i)) == 0 {
            i += 1;
        }
        if i < limit && is_drawer_end(ln(lines, i)) {
            at = i + 1;
        }
    }
    at
}

/// Add text as the newest log line of heading h, in its :LOGBOOK: drawer
/// (created if needed) when into_drawer
fn log_insert(lines: &mut Lines, pos: &mut OrgPos, h: c_int, text: &[u8], into_drawer: bool) {
    let mut at = log_position(lines, h);
    let mut added = 1;
    let l = if at < limit(lines) { ln(lines, at) } else { b"" };
    if into_drawer && has_prefix_ci(&l[indent_bytes(l)..], b":LOGBOOK:") {
        insert_line(lines, at + 1, text);
        at += 1;
    } else if into_drawer {
        insert_line(lines, at, b":END:");
        insert_line(lines, at, text);
        insert_line(lines, at, b":LOGBOOK:");
        added = 3;
    } else {
        insert_line(lines, at, text);
    }
    if pos.line >= at {
        pos.line += added;
    }
}

/// printf "%-12s": padded with spaces to 12 bytes
fn pad12(s: &[u8]) -> Vec<u8> {
    let mut v = s.to_vec();
    while v.len() < 12 {
        v.push(b' ');
    }
    v
}

fn in_table(table: &HashSet<Vec<u8>>, word: Option<&[u8]>) -> bool {
    word.is_some_and(|w| table.contains(w))
}

/// "- State "RUNNING"    from "TODO"       [2026-10-29 Thu 19:48]" when the
/// keywords ask for it
fn log_state_change(
    lines: &mut Lines,
    pos: &mut OrgPos,
    h: c_int,
    cfg: &OrgTodoConfig,
    from: Option<&[u8]>,
    to: Option<&[u8]>,
    now: Option<&Now>,
) {
    let Some(now) = now.filter(|_| from != to) else { return };
    if !in_table(&cfg.log_enter, to) && !in_table(&cfg.log_leave, from) {
        return;
    }
    let t = ts_format(&ts_now(now));
    let quote = |s: Option<&[u8]>| s.map_or(Vec::new(), |s| [&b"\""[..], s, b"\""].concat());
    let text = [&b"- State "[..], &pad12(&quote(to)), b" from ", &pad12(&quote(from)), b" ", &t].concat();
    log_insert(lines, pos, h, &text, cfg.log_into_drawer);
}

// --- TODO, priority, tags ---

fn todo_set(
    lines: &mut Lines,
    pos: &mut OrgPos,
    h: c_int,
    cfg: &OrgTodoConfig,
    keyword: Option<&[u8]>,
    now: Option<&Now>,
    msg: &mut Option<Vec<u8>>,
) -> bool {
    let Some(mut hd) = heading_parse(ln(lines, h), Some(cfg)) else {
        return false;
    };
    let old_tc = heading_title_col(&hd);
    let old = hd.keyword.take();
    let was_done = is_done(Some(cfg), old.as_deref());
    let now_done = is_done(Some(cfg), keyword);
    hd.keyword = keyword.map(|k| k.to_vec());
    'store: {
        if let Some(now) = now.filter(|_| now_done && !was_done) {
            if let Some(repeated) = apply_repeaters(lines, h, now) {
                // A repeating entry goes back to its previous state
                hd.keyword = Some(old.clone().unwrap_or_else(|| first_todo(cfg).to_vec()));
                set_msg(msg, &[&b"Entry repeats: "[..], &repeated].concat());
            } else if cfg.log_done {
                let t = ts_format(&ts_now(now));
                heading_store(lines, Some(&mut *pos), h, old_tc, &hd);
                set_planning(lines, pos, h, b"CLOSED", Some(&t));
                break 'store;
            }
        } else if was_done && !now_done {
            heading_store(lines, Some(&mut *pos), h, old_tc, &hd);
            let pl = h + 1;
            if pl < limit(lines) && is_planning_line(ln(lines, pl)) && find(ln(lines, pl), b"CLOSED:").is_some() {
                set_planning(lines, pos, h, b"CLOSED", None);
            }
            break 'store;
        }
        heading_store(lines, Some(&mut *pos), h, old_tc, &hd);
    }
    log_state_change(lines, pos, h, cfg, old.as_deref(), keyword, now);
    org_update_statistics(lines, Some(cfg));
    true
}

/// Set the TODO keyword of heading h (None: none); now: when to log or
/// close (None: no logging)
pub fn org_todo_set(
    lines: &mut Lines,
    pos: &mut OrgPos,
    h: c_int,
    cfg: &OrgTodoConfig,
    keyword: Option<&[u8]>,
    now: Option<&Now>,
    msg: &mut Option<Vec<u8>>,
) -> bool {
    todo_set(lines, pos, h, cfg, keyword, now, msg)
}

/// The next (dir > 0) or previous TODO keyword on heading h, as
/// org_todo_set()
pub fn org_todo_cycle(
    lines: &mut Lines,
    pos: &mut OrgPos,
    h: c_int,
    cfg: &OrgTodoConfig,
    dir: c_int,
    now: Option<&Now>,
    msg: &mut Option<Vec<u8>>,
) -> bool {
    let Some(hd) = heading_parse(ln(lines, h), Some(cfg)) else {
        return false;
    };
    let seqs = &cfg.sequences;
    let next = match cfg_find(Some(cfg), hd.keyword.as_deref()) {
        None => {
            let seq = &seqs[0];
            Some(if dir > 0 { &seq[0] } else { &seq[seq.len() - 1] })
        }
        Some((s, k)) => {
            let nk = k as isize + if dir > 0 { 1 } else { -1 };
            usize::try_from(nk).ok().and_then(|nk| seqs[s].get(nk))
        }
    };
    let next = next.cloned();
    todo_set(lines, pos, h, cfg, next.as_deref(), now, msg)
}

/// Raise (dir > 0) or lower the priority of heading h, or set it (set: a
/// letter, ' ' for none, 0 to step)
pub fn org_priority(
    lines: &mut Lines,
    pos: &mut OrgPos,
    h: c_int,
    cfg: Option<&OrgTodoConfig>,
    dir: c_int,
    set: u8,
) -> bool {
    let Some(mut hd) = heading_parse(ln(lines, h), cfg) else {
        return false;
    };
    let old_tc = heading_title_col(&hd);
    let p = hd.priority;
    let a = b'A';
    let c = b'C';
    hd.priority = if set == b' ' {
        0
    } else if set != 0 {
        set.to_ascii_uppercase()
    } else if dir > 0 {
        if p == 0 {
            a
        } else if p <= a {
            0
        } else {
            p - 1
        }
    } else if p == 0 {
        c
    } else if p >= c {
        0
    } else {
        p + 1
    };
    heading_store(lines, Some(&mut *pos), h, old_tc, &hd);
    true
}

/// The tags of heading h (":a:b:"), None if none
pub fn org_get_tags(lines: &[Vec<u8>], h: c_int, cfg: Option<&OrgTodoConfig>) -> Option<Vec<u8>> {
    heading_parse(ln(lines, h), cfg)?.tags
}

/// Set the tags of heading h from words split at ':', ' ', ',' or tabs
pub fn org_set_tags(lines: &mut Lines, pos: &mut OrgPos, h: c_int, cfg: Option<&OrgTodoConfig>, tags: &[u8]) -> bool {
    let Some(mut hd) = heading_parse(ln(lines, h), cfg) else {
        return false;
    };
    let old_tc = heading_title_col(&hd);
    let mut t = Vec::new();
    for part in split_set(tags, b": ,\t").filter(|p| !p.is_empty()) {
        t.push(b':');
        t.extend_from_slice(part);
    }
    if !t.is_empty() {
        t.push(b':');
    }
    hd.tags = (!t.is_empty()).then_some(t);
    heading_store(lines, Some(&mut *pos), h, old_tc, &hd);
    true
}

fn add_tag_words(set: &mut BTreeSet<Vec<u8>>, text: &[u8]) {
    for w in split_set(text, b": \t") {
        // "#+TAGS: { a b }" groups and "work(w)" fast keys
        let w = &w[..w.iter().position(|&c| c == b'(').unwrap_or(w.len())];
        if !w.is_empty() && !b"{}[]".contains(&w[0]) {
            set.insert(w.to_vec());
        }
    }
}

/// Every tag of the document (#+TAGS and headings), sorted
pub fn org_collect_tags(lines: &[Vec<u8>], cfg: Option<&OrgTodoConfig>) -> Vec<Vec<u8>> {
    let mut set = BTreeSet::new();
    for i in 0..n_lines(lines) {
        let l = ln(lines, i);
        if has_prefix_ci(l, b"#+TAGS:") {
            add_tag_words(&mut set, &l[7..]);
            continue;
        }
        if let Some(tags) = heading_parse(l, cfg).and_then(|h| h.tags) {
            add_tag_words(&mut set, &tags);
        }
    }
    set.into_iter().collect()
}

// --- Clock ---

/// "CLOCK: [2026-10-29 Thu 10:00]" with no end yet: its start timestamp
fn open_clock(line: &[u8]) -> Option<Vec<u8>> {
    let p = &line[indent_bytes(line)..];
    if !p.starts_with(b"CLOCK: [") {
        return None;
    }
    let p = &p[7..];
    let e = p.iter().position(|&c| c == b']')?;
    is_blank(&p[e + 1..]).then(|| p[..=e].to_vec())
}

fn clock_running(lines: &[Vec<u8>]) -> c_int {
    (0..n_lines(lines)).find(|&i| open_clock(ln(lines, i)).is_some()).unwrap_or(-1)
}

/// The line of the running clock, -1 if none
pub fn org_clock_running(lines: &[Vec<u8>]) -> c_int {
    clock_running(lines)
}

/// Stop the running clock at now
pub fn org_clock_out(lines: &mut Lines, _pos: &mut OrgPos, now: &Now, msg: &mut Option<Vec<u8>>) -> bool {
    let r = clock_running(lines);
    let Some(start_text) = (r >= 0).then(|| open_clock(ln(lines, r))).flatten() else {
        set_msg(msg, b"No running clock");
        return false;
    };
    let Some(start) = ts_parse(&start_text).filter(|s| s.has_time) else {
        set_msg(msg, b"Invalid clock line");
        return false;
    };
    let end = ts_now(now);
    let minutes = org_timestamp_minutes_between(&start, &end).max(0);
    let end_text = ts_format(&end);
    let l = ln(lines, r);
    let (hours, mins) = ((minutes / 60) as c_int, (minutes % 60) as c_int);
    let text = [
        &l[..indent_bytes(l)],
        b"CLOCK: ",
        &start_text,
        b"--",
        &end_text,
        format!(" => {hours:2}:{mins:02}").as_bytes(),
    ]
    .concat();
    set_line(lines, r, &text);
    set_msg(msg, &[&b"Clock stopped at "[..], &end_text, format!(" after {hours}:{mins:02}").as_bytes()].concat());
    true
}

/// Start a clock on heading h at now (the running one stopped first)
pub fn org_clock_in(lines: &mut Lines, pos: &mut OrgPos, h: c_int, now: &Now, msg: &mut Option<Vec<u8>>) -> bool {
    if heading_level(ln(lines, h)) == 0 {
        return false;
    }
    if clock_running(lines) >= 0 {
        org_clock_out(lines, pos, now, msg);
    }
    let limit = limit(lines);
    let at = log_position(lines, h);
    let t = ts_format(&ts_now(now));
    let clock = [&b"CLOCK: "[..], &t].concat();
    let l = ln(lines, at);
    let added = if at < limit && has_prefix_ci(&l[indent_bytes(l)..], b":LOGBOOK:") {
        insert_line(lines, at + 1, &clock);
        1
    } else {
        insert_line(lines, at, b":END:");
        insert_line(lines, at, &clock);
        insert_line(lines, at, b":LOGBOOK:");
        3
    };
    if pos.line >= at {
        pos.line += added;
    }
    let m = match msg.as_deref() {
        Some(p) => [p, b"; clock started at ", &t].concat(),
        None => [&b"Clock started at "[..], &t].concat(),
    };
    set_msg(msg, &m);
    true
}

// --- Links ---

fn link_at(line: &[u8], col: c_int) -> Option<Vec<u8>> {
    let col = col as i64;
    let mut from = 0;
    while let Some(p) = find(&line[from..], b"[[").map(|i| from + i) {
        let Some(e) = find(&line[p + 2..], b"]]").map(|i| p + 2 + i) else {
            break;
        };
        if col >= p as i64 && col <= e as i64 + 2 {
            let inner = &line[p + 2..e];
            let te = find(inner, b"][").unwrap_or(inner.len());
            return Some(inner[..te].to_vec());
        }
        from = p + 2;
    }
    for scheme in [&b"https://"[..], b"http://", b"file:", b"mailto:"] {
        let mut from = 0;
        while let Some(p) = find(&line[from..], scheme).map(|i| from + i) {
            let e = p + line[p..].iter().position(|c| b" \t>])\"".contains(c)).unwrap_or(line.len() - p);
            if col >= p as i64 && col <= e as i64 {
                return Some(line[p..e].to_vec());
            }
            from = p + 1;
        }
    }
    None
}

/// The target of the link at byte col of line, None if none
pub fn org_link_at(line: &[u8], col: c_int) -> Option<Vec<u8>> {
    link_at(line, col)
}

/// "[[target][desc]]", or "[[target]]" without a description (or the same)
pub fn org_link_format(target: &[u8], desc: Option<&[u8]>) -> Vec<u8> {
    match desc {
        Some(d) if !d.is_empty() && d != target => [&b"[["[..], target, b"][", d, b"]]"].concat(),
        _ => [&b"[["[..], target, b"]]"].concat(),
    }
}

/// The line an internal link target leads to ("*Title", "#custom-id",
/// "<<target>>" or #+NAME), -1 if none
pub fn org_link_find_internal(lines: &[Vec<u8>], cfg: Option<&OrgTodoConfig>, target: &[u8]) -> c_int {
    if target.is_empty() {
        return -1;
    }
    if target[0] == b'*' {
        return heading_find_title(lines, cfg, Some(&target[1..]));
    }
    if target[0] == b'#' {
        for i in 0..n_lines(lines) {
            let l = ln(lines, i);
            let p = &l[indent_bytes(l)..];
            if has_prefix_ci(p, b":CUSTOM_ID:") && glib::strip(&p[11..]) == &target[1..] {
                let h = heading_at(lines, i);
                return if h >= 0 { h } else { i };
            }
        }
        return -1;
    }
    let dedicated = [&b"<<"[..], target, b">>"].concat();
    for i in 0..n_lines(lines) {
        let l = ln(lines, i);
        let p = &l[indent_bytes(l)..];
        if find(l, &dedicated).is_some() || (has_prefix_ci(p, b"#+NAME:") && glib::strip(&p[7..]) == target) {
            return i;
        }
    }
    heading_find_title(lines, cfg, Some(target))
}

// --- Templates ---

/// Expand "<s" (and the other block templates) before the cursor at the end
/// of the line
pub fn org_expand_template(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    const TEMPLATES: [(u8, &[u8]); 10] = [
        (b's', b"src"),
        (b'e', b"example"),
        (b'q', b"quote"),
        (b'c', b"center"),
        (b'v', b"verse"),
        (b'x', b"export"),
        (b'C', b"comment"),
        (b'l', b"export latex"),
        (b'h', b"export html"),
        (b'a', b"export ascii"),
    ];
    let l = ln(lines, pos.line).to_vec();
    if pos.col != width(&l) {
        return false;
    }
    let b = indent_bytes(&l);
    let p = &l[b..];
    let at = |i: usize| p.get(i).copied().unwrap_or(0);
    if at(0) != b'<' || !at(1).is_ascii_alphabetic() || (at(2) != 0 && at(2) != b' ') {
        return false;
    }
    let Some(&(_, block)) = TEMPLATES.iter().rev().find(|t| t.0 == at(1)) else {
        return false;
    };
    let args = glib::strip(if at(2) != 0 { &p[3..] } else { b"" });
    let indent = &l[..b];
    let name = &block[..block.iter().position(|&c| c == b' ').unwrap_or(block.len())];
    let want_lang = block == b"src" && args.is_empty();
    let mut begin = [indent, b"#+begin_", block].concat();
    if !args.is_empty() {
        begin.push(b' ');
        begin.extend_from_slice(args);
    } else if want_lang {
        begin.push(b' ');
    }
    set_line(lines, pos.line, &begin);
    insert_line(lines, pos.line + 1, &[indent, b"#+end_", name].concat());
    insert_line(lines, pos.line + 1, indent);
    if want_lang {
        pos.col = width(&begin);
    } else {
        pos.line += 1;
        pos.col = width(indent);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths() {
        assert_eq!(width("héé".as_bytes()), 3);
        assert_eq!(col_to_byte("héé".as_bytes(), 2), 3);
        assert_eq!(byte_to_col("héé".as_bytes(), 2), 2);
        assert_eq!(byte_to_col("héé".as_bytes(), 99), 3);
    }

    #[test]
    fn tags() {
        assert!(is_tag_token(b":a:b:"));
        assert!(!is_tag_token(b":a::b:"));
        assert!(!is_tag_token(b"::"));
    }

    #[test]
    fn links() {
        assert_eq!(link_at(b"see [[x][y]] now", 5).unwrap(), b"x");
        assert_eq!(link_at(b"go https://a.b/c) x", 4).unwrap(), b"https://a.b/c");
        assert!(link_at(b"plain", 2).is_none());
    }
}

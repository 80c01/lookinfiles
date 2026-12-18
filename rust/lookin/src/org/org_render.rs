//! Org document parsed for the preview into text, tags of
//! ensure_orgmode_tags() and objects (md_out.rs), with the Org line of each
//! interactive preview line (org/org_render.rs). No widgets: runs in a
//! worker thread (pictures are read there too).
//!
//! The parser walks each line by byte offsets where the C walked pointers
//! up to the NUL: a byte past the end reads as 0. A planning line ending
//! in a truncated UTF-8 lead byte made the C step past the NUL
//! (g_utf8_next_char()): here the step stops at the end.

use crate::core::file_types::file_extension;
use crate::glib::{self as g, c_isspace, cstring, strip};
use crate::markup::md_out::*;
use crate::media::image_utils::{image_file_local, pixbuf_from_file, FIT_IMAGE_MAX_WIDTH};
use crate::org::org_doc::heading_level;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr::null_mut;

pub const ORG_GLOBAL_SHOW_ALL: c_int = 0;

extern "C" {
    fn g_path_is_absolute(file_name: *const c_char) -> c_int;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

/// ORG_GLOBAL_OVERVIEW, ORG_GLOBAL_CONTENTS of org_render.rs
const ORG_GLOBAL_OVERVIEW: c_int = 1;
const ORG_GLOBAL_CONTENTS: c_int = 2;

/// A line of the rendered preview (OrgLineInfo of org_render.rs)
#[repr(C)]
pub struct OrgLineInfo {
    pub buffer_line: c_int,
    pub file_line: c_int,
    pub heading_level: c_int,
    pub todo_state: *mut c_char,
    pub is_checkbox: c_int,
    pub checkbox_done: c_int,
    pub link_target: *mut c_char,
}

/// # Safety
/// `data` is NULL or an OrgLineInfo of org_render_parse().
pub unsafe extern "C" fn org_line_info_free(data: *mut c_void) {
    let info = data as *mut OrgLineInfo;
    if info.is_null() {
        return;
    }
    g::g_free((*info).todo_state.cast());
    g::g_free((*info).link_target.cast());
    g::g_free(info.cast());
}

/// The byte at i (0 past the end, as the C's NUL)
fn at(t: &[u8], i: usize) -> u8 {
    t.get(i).copied().unwrap_or(0)
}

/// strchr() from i: the offset of c, None at the end
fn chr(t: &[u8], i: usize, c: u8) -> Option<usize> {
    t.get(i..)?.iter().position(|&b| b == c).map(|n| i + n)
}

/// strstr() from i
fn find(t: &[u8], i: usize, needle: &[u8]) -> Option<usize> {
    t.get(i..)?.windows(needle.len()).position(|w| w == needle).map(|n| i + n)
}

fn contains(t: &[u8], needle: &[u8]) -> bool {
    find(t, 0, needle).is_some()
}

/// Index past the spaces from i
fn skip_spaces(t: &[u8], mut i: usize) -> usize {
    while at(t, i) == b' ' {
        i += 1;
    }
    i
}

/// g_utf8_skip[]: the length of the sequence a byte starts
fn utf8_skip(c: u8) -> usize {
    match c {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        _ => 1,
    }
}

struct Render {
    out: std::cell::RefCell<Box<MdOut>>,
    doc_dir: Option<CString>,
}

impl Render {
    fn offset(&self) -> c_int {
        md_out_offset(&self.out.borrow())
    }

    fn append(&self, text: &[u8]) {
        md_out_append(&mut self.out.borrow_mut(), text)
    }

    fn tag_from(&self, start: c_int, tag: &CStr) {
        md_out_tag_from(&mut self.out.borrow_mut(), start, Some(tag.to_bytes()))
    }

    /// text with tag over it (append_tagged_len())
    fn tagged(&self, text: &[u8], tag: Option<&CStr>) {
        let start = self.offset();
        self.append(text);
        if let Some(tag) = tag {
            self.tag_from(start, tag);
        }
    }

    /// New line info for the next preview line
    unsafe fn line_info_new(&self, line_maps: *mut gffi::GPtrArray, file_line: usize) -> *mut OrgLineInfo {
        let info = g::g_malloc0(std::mem::size_of::<OrgLineInfo>()) as *mut OrgLineInfo;
        (*info).buffer_line = md_out_line(&self.out.borrow());
        (*info).file_line = file_line as c_int;
        gffi::g_ptr_array_add(line_maps, info.cast());
        info
    }

    /// [[target][label]] whose target is a picture: the picture (read now),
    /// else its label with a glyph
    unsafe fn image_link(&self, target: &[u8], label: &[u8]) {
        let ctarget = cstring(target);
        let img_path = if g_path_is_absolute(ctarget.as_ptr()) != 0 {
            Some(ctarget)
        } else {
            self.doc_dir.as_ref().map(|dir| {
                let p = g_build_filename(dir.as_ptr(), ctarget.as_ptr(), std::ptr::null::<c_char>());
                cstring(&g::take(p).unwrap_or_default())
            })
        };
        // a copy for a remote machine's file
        let local = image_file_local(img_path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()));
        // Natural size, shrunk to the view width
        let pix = if local.is_null() { null_mut() } else { pixbuf_from_file(local, FIT_IMAGE_MAX_WIDTH) };
        g::g_free(local.cast());
        if !pix.is_null() {
            let image: gtk4::glib::Object = gtk4::glib::translate::from_glib_none(pix.cast::<gtk4::glib::gobject_ffi::GObject>());
            md_out_add_image(&mut self.out.borrow_mut(), &image);
            gobject::g_object_unref(pix.cast());
            return;
        }
        let start = self.offset();
        md_out_add_glyph(&mut self.out.borrow_mut(), Some(b"image"), None);
        let mut ph = b"[".to_vec();
        ph.extend_from_slice(label);
        ph.push(b']');
        self.append(&ph);
        self.tag_from(start, c"org_link");
    }

    /// Inline markup: *bold*, /italic/, _underline_, =verbatim=, ~code~,
    /// +strike+, [[link][desc]], timestamps. dim_done: the text of a done
    /// item.
    unsafe fn inline(&self, t: &[u8], dim_done: bool, info: *mut OrgLineInfo) {
        let mut p = 0;
        while p < t.len() {
            let c = t[p];
            // Org links: [[url][label]] or [[url]]
            if c == b'[' && at(t, p + 1) == b'[' {
                if let Some(link_end) = find(t, p + 2, b"]]") {
                    let inner = &t[p + 2..link_end];
                    let (target, label) = match find(inner, 0, b"][") {
                        Some(sep) => (&inner[..sep], &inner[sep + 2..]),
                        None => (inner, inner),
                    };
                    let clean = target.strip_prefix(b"file:").unwrap_or(target);
                    if is_image_path(clean) {
                        self.image_link(clean, label);
                    } else {
                        // Regular link: styled text, as in Markdown
                        self.tagged(if label.is_empty() { target } else { label }, Some(c"org_link"));
                        if !info.is_null() && (*info).link_target.is_null() {
                            (*info).link_target = g::strdup(clean);
                        }
                    }
                    p = link_end + 2;
                    continue;
                }
            }

            // Active timestamp <2026-10-28 Wed>, inactive [2026-10-28 Wed]
            if (c == b'<' || c == b'[') && at(t, p + 1).is_ascii_digit() {
                if let Some(ts_end) = chr(t, p, if c == b'<' { b'>' } else { b']' }) {
                    if ts_end - p < 40 {
                        let tag = if c == b'<' { c"org_timestamp" } else { c"org_inactive_ts" };
                        self.tagged(&t[p..=ts_end], Some(tag));
                        p = ts_end + 1;
                        continue;
                    }
                }
            }

            // Emphasis after a space or an opening bracket
            if b"*/_=~+".contains(&c)
                && p > 0
                && (c_isspace(t[p - 1]) || t[p - 1] == b'(' || t[p - 1] == b'{')
                && at(t, p + 1) != 0
                && !c_isspace(at(t, p + 1))
            {
                if let Some(end) = chr(t, p + 1, c) {
                    let after = at(t, end + 1);
                    if end > p + 1 && (after == 0 || c_isspace(after) || after.is_ascii_punctuation()) {
                        let tag = match c {
                            b'*' => c"org_bold",
                            b'/' => c"org_italic",
                            b'_' => c"org_underline",
                            b'+' => c"org_strike",
                            _ => c"org_code",
                        };
                        let start = self.offset();
                        self.append(&t[p + 1..end]);
                        self.tag_from(start, tag);
                        if dim_done {
                            self.tag_from(start, c"org_done_text");
                        }
                        p = end + 1;
                        continue;
                    }
                }
            }

            // Plain text, up to the next character that may start markup
            let mut next = p + 1;
            while next < t.len() && !b"[<*/_=~+".contains(&t[next]) {
                next += 1;
            }
            self.tagged(&t[p..next], dim_done.then_some(c"org_done_text"));
            p = next;
        }
    }

    /// Heading line: fold arrow, TODO badge, priority, title, tags, fold cookie
    unsafe fn heading(&self, info: *mut OrgLineInfo, raw: &[u8], hlevel: c_int, is_folded: bool) {
        (*info).heading_level = hlevel;
        let start = self.offset();
        self.append(if is_folded { "▶ " } else { "▼ " }.as_bytes());

        // [TODO/DONE] [#A] Title [:tag1:tag2:]
        let mut rest = skip_spaces(raw, hlevel as usize + 1);
        let mut todo_kw: Option<&[u8]> = None;
        for (kw, tag) in TODO_KEYWORDS {
            let kw = kw.as_bytes();
            let n = kw.len();
            if raw.get(rest..rest + n) == Some(kw) && (at(raw, rest + n) == b' ' || at(raw, rest + n) == 0) {
                todo_kw = Some(kw);
                (*info).todo_state = g::strdup(kw);
                let mut badge = b" ".to_vec();
                badge.extend_from_slice(kw);
                badge.push(b' ');
                self.tagged(&badge, Some(tag));
                self.append(b" ");
                rest = skip_spaces(raw, rest + n);
                break;
            }
        }

        // Priority cookie [#A], [#B], [#C]
        if at(raw, rest) == b'[' && at(raw, rest + 1) == b'#' && at(raw, rest + 2) != 0 && at(raw, rest + 3) == b']' {
            let prio = raw[rest + 2];
            let tag = match prio {
                b'A' => c"org_prio_a",
                b'B' => c"org_prio_b",
                _ => c"org_prio_c",
            };
            self.tagged(&[b'[', b'#', prio, b']', b' '], Some(tag));
            rest = skip_spaces(raw, rest + 4);
        }

        // Tags at the end of the heading: :work:urgent:
        let mut title: &[u8] = raw.get(rest..).unwrap_or_default();
        let mut tag_part: Option<&[u8]> = None;
        if let Some(colon) = title.iter().rposition(|&c| c == b':') {
            if colon > 0 && colon + 1 == title.len() {
                let mut s = colon - 1;
                while s > 0 && title[s] != b' ' && title[s] != b'\t' {
                    if title[s] == b':' {
                        tag_part = Some(&title[s..]);
                        title = strip(&title[..s]);
                        break;
                    }
                    s -= 1;
                }
            }
        }

        let dim_done = matches!(todo_kw, Some(b"DONE") | Some(b"CANCELLED"));
        self.inline(title, dim_done, info);
        if let Some(tags) = tag_part {
            self.append(b"  ");
            self.tagged(tags, Some(c"org_tag"));
        }
        if is_folded {
            self.tagged(b" ...", Some(c"org_fold_cookie"));
        }

        const HEADING_TAGS: [&CStr; 6] = [c"org_h1", c"org_h2", c"org_h3", c"org_h4", c"org_h5", c"org_h6"];
        self.tag_from(start, HEADING_TAGS[hlevel.clamp(1, 6) as usize - 1]);
        if dim_done {
            self.tag_from(start, c"org_done_text");
        }
        self.append(b"\n");
    }

    /// Planning line: SCHEDULED:, DEADLINE:, CLOSED: and their timestamps
    fn planning(&self, t: &[u8]) {
        const LABELS: [(&[u8], &CStr); 3] = [
            (b"DEADLINE:", c"org_deadline_label"),
            (b"SCHEDULED:", c"org_scheduled_label"),
            (b"CLOSED:", c"org_closed_label"),
        ];
        self.append(b"    ");
        let mut p = 0;
        'walk: while p < t.len() {
            for (label, tag) in LABELS {
                if t[p..].starts_with(label) {
                    let mut l = label.to_vec();
                    l.push(b' ');
                    self.tagged(&l, Some(tag));
                    p = skip_spaces(t, p + label.len());
                    continue 'walk;
                }
            }
            let c = t[p];
            if c == b'<' || c == b'[' {
                if let Some(end) = chr(t, p, if c == b'<' { b'>' } else { b']' }) {
                    let tag = if c == b'<' { c"org_timestamp" } else { c"org_inactive_ts" };
                    self.tagged(&t[p..=end], Some(tag));
                    p = skip_spaces(t, end + 1);
                    if p < t.len() {
                        self.append(b"  ");
                    }
                    continue;
                }
            }
            let next = (p + utf8_skip(c)).min(t.len());
            self.append(&t[p..next]);
            p = next;
        }
        self.append(b"\n");
    }

    /// List item from lead (after the indentation): bullet or checkbox, text
    unsafe fn list_item(&self, info: *mut OrgLineInfo, raw: &[u8], lead: usize) {
        self.append(&vec![b' '; lead + 2]);
        let mut l = lead;
        // Past the bullet
        let c = at(raw, l);
        if c == b'-' || c == b'+' || c == b'*' {
            l = skip_spaces(raw, l + 1);
        } else if c.is_ascii_digit() {
            while at(raw, l).is_ascii_digit() || at(raw, l) == b'.' || at(raw, l) == b')' {
                l += 1;
            }
            l = skip_spaces(raw, l);
        }
        // Checkbox: [ ], [X], [-]
        let mark = at(raw, l + 1);
        if at(raw, l) == b'[' && matches!(mark, b' ' | b'X' | b'x' | b'-') && at(raw, l + 2) == b']' {
            let done = mark == b'X' || mark == b'x';
            (*info).is_checkbox = 1;
            (*info).checkbox_done = done as c_int;
            let (glyph, tag) = if done {
                ("☑ ", c"org_checkbox_checked")
            } else if mark == b'-' {
                ("⊟ ", c"org_checkbox_partial")
            } else {
                ("☐ ", c"org_checkbox_unchecked")
            };
            self.tagged(glyph.as_bytes(), Some(tag));
            l = skip_spaces(raw, l + 3);
        } else {
            self.append("• ".as_bytes());
        }
        self.inline(raw.get(l..).unwrap_or_default(), (*info).checkbox_done != 0, info);
        self.append(b"\n");
    }

    /// Title, author and date lines (#+TITLE...) of the first lines, shown first
    fn title(&self, lines: &[&[u8]]) {
        let mut title: Option<&[u8]> = None;
        let mut author: Option<&[u8]> = None;
        let mut date: Option<&[u8]> = None;
        for l in lines.iter().take(40) {
            if l.starts_with(b"#+TITLE:") || l.starts_with(b"#+title:") {
                title = Some(strip(&l[8..]));
            } else if l.starts_with(b"#+AUTHOR:") || l.starts_with(b"#+author:") {
                author = Some(strip(&l[9..]));
            } else if l.starts_with(b"#+DATE:") || l.starts_with(b"#+date:") {
                date = Some(strip(&l[7..]));
            }
        }
        let Some(title) = title.filter(|t| !t.is_empty()) else { return };
        let start = self.offset();
        self.append(title);
        self.append(b"\n");
        self.tag_from(start, c"org_title");
        if author.is_some() || date.is_some() {
            let mut meta = b"By ".to_vec();
            if let Some(a) = author {
                meta.extend_from_slice(a);
            }
            if author.is_some() && date.is_some() {
                meta.extend_from_slice("  •  ".as_bytes());
            }
            if let Some(d) = date {
                meta.extend_from_slice(d);
            }
            meta.extend_from_slice(b"\n\n");
            self.tagged(&meta, Some(c"org_meta"));
        } else {
            self.append(b"\n");
        }
    }

    /// "  line\n" with tag
    fn block_line(&self, line: &[u8], tag: &CStr) {
        let start = self.offset();
        self.append(b"  ");
        self.append(line);
        self.append(b"\n");
        self.tag_from(start, tag);
    }

    /// line + "\n" with tag
    fn tagged_line(&self, line: &[u8], tag: &CStr) {
        let start = self.offset();
        self.append(line);
        self.append(b"\n");
        self.tag_from(start, tag);
    }
}

const TODO_KEYWORDS: [(&str, &CStr); 6] = [
    ("TODO", c"org_todo"),
    ("DONE", c"org_done"),
    ("NEXT", c"org_next"),
    ("RUNNING", c"org_running"),
    ("WAITING", c"org_waiting"),
    ("CANCELLED", c"org_cancelled"),
];

fn is_image_path(path: &[u8]) -> bool {
    let cpath = cstring(path);
    // SAFETY: a C string; the extension points into it
    let ext = unsafe { CStr::from_ptr(file_extension(cpath.as_ptr())) }.to_bytes();
    ["png", "jpg", "jpeg", "gif", "svg", "webp", "bmp"].iter().any(|e| ext.eq_ignore_ascii_case(e.as_bytes()))
}

/// Parse org_text (doc_path: the file, for relative pictures; is_preview:
/// cut before the end, a banner says so with file_name and total_size).
/// folded_lines: file lines of the headings folded by hand (set of
/// GINT_TO_POINTER), or NULL; global_fold: ORG_GLOBAL_*. *line_maps gets a
/// GPtrArray of OrgLineInfo (free with g_ptr_array_unref()).
///
/// # Safety
/// `org_text`, `doc_path`, `file_name` are NULL or C strings;
/// `folded_lines` NULL or a GHashTable; `line_maps_out` a pointer to fill.
pub unsafe extern "C" fn org_render_parse(
    org_text: *const c_char,
    doc_path: *const c_char,
    is_preview: c_int,
    file_name: *const c_char,
    total_size: i64,
    folded_lines: *mut gffi::GHashTable,
    global_fold: c_int,
    line_maps_out: *mut *mut gffi::GPtrArray,
) -> Box<MdOut> {
    let out = md_out_new();
    let line_maps = gffi::g_ptr_array_new_with_free_func(Some(org_line_info_free));
    *line_maps_out = line_maps;
    let Some(text) = g::cstr(org_text) else { return out };
    let r = Render { out: std::cell::RefCell::new(out), doc_dir: g::cstr(doc_path).map(|p| cstring(&g::dirname(p))) };
    // g_strsplit(): no line in an empty text
    let lines: Vec<&[u8]> = if text.is_empty() { Vec::new() } else { text.split(|&c| c == b'\n').collect() };

    if is_preview != 0 {
        if let Some(name) = g::cstr(file_name) {
            let mut banner = b"  [ PREVIEW ] ".to_vec();
            banner.extend_from_slice(name);
            banner.extend_from_slice(format!(" ({total_size} bytes total)  •  Org-mode\n\n").as_bytes());
            r.tagged(&banner, Some(c"org_banner"));
        }
    }
    r.title(&lines);

    let mut skip_until_heading_level = 0;
    let mut in_src_block = false;
    let mut in_drawer = false;

    for (i, &raw) in lines.iter().enumerate() {
        let hlevel = heading_level(raw);
        if hlevel > 0 {
            in_src_block = false;
            in_drawer = false;
            // A heading at the folded one's level or above ends the skip
            if skip_until_heading_level > 0 {
                if hlevel <= skip_until_heading_level {
                    skip_until_heading_level = 0;
                } else {
                    continue;
                }
            }
            let is_folded = global_fold == ORG_GLOBAL_OVERVIEW
                || global_fold == ORG_GLOBAL_CONTENTS
                || (!folded_lines.is_null()
                    && gffi::g_hash_table_contains(folded_lines, i as c_int as isize as *const c_void) != 0);
            md_out_mark_source(&mut r.out.borrow_mut(), i as c_int);
            r.heading(r.line_info_new(line_maps, i), raw, hlevel, is_folded);
            if is_folded {
                skip_until_heading_level = hlevel;
            }
            continue;
        }
        if skip_until_heading_level > 0 {
            continue; // inside a folded subtree
        }
        md_out_mark_source(&mut r.out.borrow_mut(), i as c_int);

        let trimmed = strip(raw);
        // Drawer lines: :PROPERTIES: ... :END:
        if trimmed.starts_with(b":PROPERTIES:") || trimmed.starts_with(b":LOGBOOK:") {
            in_drawer = true;
        }
        if in_drawer {
            if trimmed.starts_with(b":END:") {
                in_drawer = false;
            }
            r.block_line(trimmed, c"org_drawer");
        } else if trimmed.starts_with(b"#+BEGIN_SRC") || trimmed.starts_with(b"#+begin_src") {
            in_src_block = true;
            r.block_line(trimmed, c"org_src_header");
        } else if in_src_block {
            if trimmed.starts_with(b"#+END_SRC") || trimmed.starts_with(b"#+end_src") {
                in_src_block = false;
                r.tagged(b"  #+END_SRC\n\n", Some(c"org_src_header"));
            } else {
                r.tagged_line(raw, c"org_src_block");
            }
        } else if contains(trimmed, b"SCHEDULED:") || contains(trimmed, b"DEADLINE:") || contains(trimmed, b"CLOSED:") {
            r.planning(trimmed);
        } else if trimmed.starts_with(b"#+") {
            // Directives (#+TITLE... shown above too)
            r.tagged_line(trimmed, c"org_meta");
        } else {
            let lead = raw.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(raw.len());
            let c = at(raw, lead);
            let is_list = c == b'-' || c == b'+' || (c == b'*' && lead > 0) || c.is_ascii_digit();
            if is_list {
                r.list_item(r.line_info_new(line_maps, i), raw, lead);
            } else if trimmed.first() == Some(&b'|') {
                let rule = contains(trimmed, b"|-") || contains(trimmed, b"|=");
                r.block_line(trimmed, if rule { c"org_drawer" } else { c"org_table" });
            } else {
                let info = r.line_info_new(line_maps, i);
                r.append(b"  ");
                r.inline(raw, false, info);
                r.append(b"\n");
            }
        }
    }
    r.out.into_inner()
}

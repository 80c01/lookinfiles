//! HTML parsed into text, tags of ensure_html_tags() and objects (md_out.rs)
//! (markup/html.rs): no widgets, runs in a worker thread (pictures are
//! read there too); then shown in a text buffer (md_show).
//!
//! The parser walks the text by byte offsets where the C walked pointers
//! up to the NUL: a byte past the end reads as 0. A text ending in
//! "</table" (no '>') set the C's table limit one byte past the NUL, and
//! its main loop read past the string: here the parse stops at the end.

use crate::gettext::tr;
use crate::glib::{self as g, c_isspace, cstring, is_space};
use crate::markup::html_text::{attr, code_lang, entity, find_case, meta, strip};
use crate::markup::md_out::*;
use crate::markup::md_show::md_out_show;
use crate::media::image_utils::{image_file_local, pixbuf_from_data_uri, pixbuf_from_file, FIT_IMAGE_MAX_WIDTH};
use gtk4::ffi as gtk;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, CStr, CString};
use std::ptr::null_mut;

use crate::core::app_types::PREVIEW_BYTES;

const HR_LINE: &[u8] = "────────────────────────────────────────────────────────────────────────\n".as_bytes();

extern "C" {
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_path_is_absolute(file_name: *const c_char) -> c_int;
    fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
}

/// The byte at i (0 past the end, as the C's NUL)
fn at(t: &[u8], i: usize) -> u8 {
    t.get(i).copied().unwrap_or(0)
}

/// strchr() from i: the offset of c, None at the end
fn chr(t: &[u8], i: usize, c: u8) -> Option<usize> {
    t.get(i..)?.iter().position(|&b| b == c).map(|n| i + n)
}

/// html_text_find_case() from i, up to limit (an offset; None: the end)
fn fc(t: &[u8], i: usize, needle: &[u8], limit: Option<usize>) -> Option<usize> {
    let from = i.min(t.len());
    find_case(&t[from..], needle, limit.map(|l| l as isize - from as isize)).map(|n| from + n)
}

/// g_ascii_strncasecmp(t + i, s, strlen(s)) == 0
fn ncase(t: &[u8], i: usize, s: &[u8]) -> bool {
    t.get(i..i + s.len()).is_some_and(|b| b.eq_ignore_ascii_case(s))
}

/// g_utf8_strlen(s, -1)
fn utf8_len(s: &[u8]) -> c_int {
    let c = cstring(s);
    // SAFETY: a C string
    unsafe { g::g_utf8_strlen(c.as_ptr(), -1) as c_int }
}

/// atoi()
fn atoi(s: &[u8]) -> c_int {
    g::ascii_strtoll(s).0 as c_int
}

/// A tag applied to the text inserted: a name, or the tag of the current
/// list item (the C kept a pointer to its buffer: whatever it holds now)
#[derive(Clone, Copy)]
enum Active {
    Name(&'static CStr),
    Li,
}

#[derive(Clone, Copy, Default)]
struct ListLevel {
    is_ordered: bool,
    count: c_int,
    ty: u8, // '1', 'a', 'A', 'i', 'I'
}

/// Renderer context
struct Ctx<'a> {
    out: Box<MdOut>,
    doc_dir: Option<CString>,
    text: &'a [u8],
    p_cur: usize,

    // Parser state
    in_pre: bool,
    in_pre_code: bool,
    pre_lang: Option<Vec<u8>>,
    quote_depth: c_int,
    line_needs_quote_bar: bool,

    // Lists: depth, ordered flag, count, type
    list_stack: [ListLevel; 16],
    list_depth: c_int,

    // List item (li) state
    in_li: bool,
    current_li_tag: CString, // "" when none
    current_li_depth: c_int,
    current_li_ordered: bool,
    li_has_text: bool,
    li_paragraph_count: c_int,

    // Active styling tags
    active_tags: Vec<Active>,

    // Link & Abbr tracking
    current_link_url: Option<Vec<u8>>,
    current_abbr_title: Option<Vec<u8>>,
    current_link_text: Option<Vec<u8>>,
    in_link: bool,

    // Spacing state
    last_was_ws: bool,
    trailing_newlines: c_int,
}

impl Ctx<'_> {
    unsafe fn append(&mut self, b: &[u8]) {
        md_out_append(&mut self.out, b);
    }

    fn tag_name(&self, tag: Active) -> &CStr {
        match tag {
            Active::Name(n) => n,
            Active::Li => self.current_li_tag.as_c_str(),
        }
    }

    unsafe fn tag_from(&mut self, start: c_int, tag: Active) {
        let name = match tag {
            Active::Name(n) => n.to_bytes(),
            Active::Li => self.current_li_tag.as_bytes(),
        };
        md_out_tag_from(&mut self.out, start, Some(name));
    }

    unsafe fn ensure_newlines(&mut self, count: c_int) {
        while self.trailing_newlines < count {
            self.append(b"\n");
            self.trailing_newlines += 1;
            self.last_was_ws = true;
            self.line_needs_quote_bar = true;
        }
    }

    fn push_tag(&mut self, tag: Active) {
        self.active_tags.push(tag);
    }

    fn pop_tag(&mut self, tag: Active) {
        let name = self.tag_name(tag).to_owned();
        if let Some(i) = (0..self.active_tags.len()).rev().find(|&i| self.tag_name(self.active_tags[i]) == name.as_c_str())
        {
            self.active_tags.remove(i);
        }
    }

    fn pop(&mut self, name: &'static CStr) {
        self.pop_tag(Active::Name(name));
    }

    fn push(&mut self, name: &'static CStr) {
        self.push_tag(Active::Name(name));
    }

    fn close_current_li(&mut self) {
        if self.in_li {
            if !self.current_li_tag.as_bytes().is_empty() {
                self.pop_tag(Active::Li);
                self.current_li_tag = CString::default();
            }
            self.in_li = false;
            self.li_has_text = false;
            self.li_paragraph_count = 0;
        }
    }

    /// g_snprintf() into current_li_tag (32 bytes: the names are shorter)
    fn set_li_tag(&mut self, name: String) {
        self.current_li_tag = CString::new(name).unwrap_or_default();
    }

    fn count_newlines(&mut self, text: &[u8]) {
        let mut end = text.len();
        while end > 0 && text[end - 1] == b'\n' {
            self.trailing_newlines += 1;
            self.line_needs_quote_bar = true;
            end -= 1;
        }
        if end > 0 {
            self.trailing_newlines = 0;
        }
    }

    unsafe fn insert_tag_text(&mut self, text: &[u8], tag_name: &CStr) {
        if text.is_empty() {
            return;
        }
        let start = md_out_offset(&self.out);
        self.append(text);
        md_out_tag_from(&mut self.out, start, Some(tag_name.to_bytes()));
        if self.in_li && !self.current_li_tag.as_bytes().is_empty() {
            self.tag_from(start, Active::Li);
        }
        self.count_newlines(text);
    }

    /// Theme glyph (icons.rs) at the insertion point, then a space
    unsafe fn insert_glyph(&mut self, glyph: &CStr, tag_name: &CStr) {
        md_out_add_glyph(&mut self.out, Some(glyph.to_bytes()), Some(tag_name.to_bytes()));
        self.trailing_newlines = 0;
    }

    unsafe fn insert_styled_text(&mut self, text: &[u8]) {
        if text.is_empty() || text[0] == 0 {
            return;
        }
        if self.in_link {
            if let Some(t) = self.current_link_text.as_mut() {
                t.extend_from_slice(text);
            }
        }
        if self.in_li && text.iter().any(|&c| !is_space(c)) {
            self.li_has_text = true;
        }
        if self.line_needs_quote_bar && self.quote_depth > 0 {
            md_out_append_tagged(&mut self.out, "  │ ".as_bytes(), Some(b"html_quote_bar"));
            self.line_needs_quote_bar = false;
        }
        let start = md_out_offset(&self.out);
        self.append(text);
        for i in 0..self.active_tags.len() {
            self.tag_from(start, self.active_tags[i]);
        }
        self.count_newlines(text);
    }

    /// The code language header of a pre block
    unsafe fn code_header(&mut self) {
        if let Some(lang) = self.pre_lang.clone().filter(|l| !l.is_empty()) {
            let mut hdr = b"  \xe2\x94\x80\xe2\x94\x80  ".to_vec(); // "  ──  "
            hdr.extend_from_slice(&lang);
            hdr.extend_from_slice("  ──\n".as_bytes());
            self.insert_tag_text(&hdr, c"html_code_header");
        }
    }

    /// The tag of a paragraph inside the current list item
    fn li_paragraph_tag(&mut self) {
        if !self.current_li_tag.as_bytes().is_empty() {
            self.pop_tag(Active::Li);
        }
        let kind = if self.current_li_ordered { "ol" } else { "ul" };
        self.set_li_tag(format!("html_li_p_{kind}_d{}", self.current_li_depth));
        self.push_tag(Active::Li);
    }
}

struct TableCell {
    text: Vec<u8>,
    is_num: bool,
}

/// A table drawn with box characters; returns where parsing goes on
unsafe fn render_html_table(ctx: &mut Ctx, p: usize) -> usize {
    let t = ctx.text;
    let table_end = fc(t, p, b"</table", None);
    let search_limit = table_end.map_or(t.len(), |e| e + 8);
    let sl = Some(search_limit);

    // Extract and render table caption if present
    if let Some(cap_start) = fc(t, p, b"<caption", sl).filter(|&c| c < search_limit) {
        if let Some(cap_gt) = chr(t, cap_start, b'>').filter(|&c| c < search_limit) {
            if let Some(cap_end) = fc(t, cap_gt, b"</caption", sl).filter(|&c| c < search_limit) {
                let clean_cap = strip(&t[cap_gt + 1..cap_end]);
                if !clean_cap.is_empty() {
                    ctx.ensure_newlines(2);
                    let mut cap = b"  ".to_vec();
                    cap.extend_from_slice(&clean_cap);
                    cap.push(b'\n');
                    ctx.insert_tag_text(&cap, c"html_table_caption");
                }
            }
        }
    }

    let mut rows: Vec<(Vec<TableCell>, bool)> = Vec::new();
    let mut cur = p;
    while cur < search_limit {
        let Some(tr_start) = fc(t, cur, b"<tr", sl).filter(|&s| s < search_limit) else { break };
        let Some(tr_close_tag) = chr(t, tr_start, b'>').filter(|&c| c < search_limit) else { break };
        let tr_end = match fc(t, tr_close_tag, b"</tr", sl).filter(|&e| e <= search_limit) {
            Some(e) => e,
            None => fc(t, tr_close_tag + 1, b"<tr", sl).unwrap_or(search_limit),
        };
        let tl = Some(tr_end);

        let mut row_cells = Vec::new();
        let mut row_has_th = false;
        let mut cell_cur = tr_close_tag + 1;
        while cell_cur < tr_end {
            let th_start = fc(t, cell_cur, b"<th", tl);
            let td_start = fc(t, cell_cur, b"<td", tl);
            let (cell_start, is_th) = match (th_start, td_start) {
                (Some(th), Some(td)) => {
                    if th < td {
                        (th, true)
                    } else {
                        (td, false)
                    }
                }
                (Some(th), None) => (th, true),
                (None, Some(td)) => (td, false),
                (None, None) => break,
            };
            if is_th {
                row_has_th = true;
            }
            let Some(cell_close_tag) = chr(t, cell_start, b'>').filter(|&c| c < tr_end) else { break };
            let close: &[u8] = if is_th { b"</th" } else { b"</td" };
            let cell_end = match fc(t, cell_close_tag, close, tl).filter(|&e| e <= tr_end) {
                Some(e) => e,
                None => fc(t, cell_close_tag + 1, b"<t", tl).unwrap_or(tr_end),
            };
            let clean = strip(&t[cell_close_tag + 1..cell_end.min(t.len()).max(cell_close_tag + 1)]);

            // Detect if cell is numeric for right alignment
            let mut is_num = false;
            if !clean.is_empty() {
                let s = clean.iter().position(|&c| !matches!(c, b' ' | b'$' | b'+' | b'-' | 0xC2)).unwrap_or(clean.len());
                is_num = clean.get(s).is_some_and(u8::is_ascii_digit);
            }
            row_cells.push(TableCell { text: clean, is_num });

            cell_cur = cell_end;
            if at(t, cell_cur) == b'<' {
                match chr(t, cell_cur, b'>') {
                    Some(gt) if gt < tr_end => cell_cur = gt + 1,
                    _ => cell_cur += 1,
                }
            }
        }
        if !row_cells.is_empty() {
            rows.push((row_cells, row_has_th));
        }

        cur = tr_end;
        if at(t, cur) == b'<' {
            match chr(t, cur, b'>') {
                Some(gt) if gt < search_limit => cur = gt + 1,
                _ => cur += 1,
            }
        }
    }

    let num_rows = rows.len();
    let max_cols = rows.iter().map(|(r, _)| r.len()).max().unwrap_or(0);
    if num_rows > 0 && max_cols > 0 {
        let mut col_widths = vec![3; max_cols];
        for (rc, _) in &rows {
            for (c, tc) in rc.iter().enumerate() {
                col_widths[c] = col_widths[c].max(utf8_len(&tc.text).min(40));
            }
        }

        ctx.ensure_newlines(2);

        let mut border_top = "  ┌".as_bytes().to_vec();
        let mut border_mid = "  ├".as_bytes().to_vec();
        let mut border_bot = "  └".as_bytes().to_vec();
        for c in 0..max_cols {
            for _ in 0..col_widths[c] + 2 {
                border_top.extend_from_slice("─".as_bytes());
                border_mid.extend_from_slice("─".as_bytes());
                border_bot.extend_from_slice("─".as_bytes());
            }
            let (a, b, d) = if c + 1 < max_cols { ("┬", "┼", "┴") } else { ("┐\n", "┤\n", "┘\n") };
            border_top.extend_from_slice(a.as_bytes());
            border_mid.extend_from_slice(b.as_bytes());
            border_bot.extend_from_slice(d.as_bytes());
        }

        ctx.insert_tag_text(&border_top, c"html_table_border");

        for (r, (rc, has_th)) in rows.iter().enumerate() {
            let is_hdr = *has_th || (r == 0 && num_rows > 1);
            let mut row_str = "  │".as_bytes().to_vec();
            for c in 0..max_cols {
                let tc = rc.get(c);
                let cell_text: &[u8] = tc.map_or(b"", |tc| &tc.text);
                let mut clen = utf8_len(cell_text);
                let display_text = if clen > col_widths[c] {
                    // g_strndup(): bytes, then the ellipsis
                    let n = ((col_widths[c] - 1) as usize).min(cell_text.len());
                    let mut d = cell_text[..n].to_vec();
                    d.extend_from_slice("…".as_bytes());
                    clen = col_widths[c];
                    d
                } else {
                    cell_text.to_vec()
                };
                let pad = (col_widths[c] - clen).max(0) as usize;
                if tc.is_some_and(|tc| tc.is_num) && !is_hdr {
                    row_str.push(b' ');
                    row_str.extend(std::iter::repeat(b' ').take(pad));
                    row_str.extend_from_slice(&display_text);
                    row_str.extend_from_slice(" │".as_bytes());
                } else {
                    row_str.push(b' ');
                    row_str.extend_from_slice(&display_text);
                    row_str.extend(std::iter::repeat(b' ').take(pad));
                    row_str.extend_from_slice(" │".as_bytes());
                }
            }
            row_str.push(b'\n');
            ctx.insert_tag_text(&row_str, if is_hdr { c"html_table_header" } else { c"html_table" });
            if is_hdr && r + 1 < num_rows {
                ctx.insert_tag_text(&border_mid, c"html_table_border");
            }
        }

        ctx.insert_tag_text(&border_bot, c"html_table_border");
        ctx.ensure_newlines(2);
    }
    search_limit
}

/// The text before the first NUL (a %s of C)
fn upto_nul(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]
}

unsafe fn handle_closing(ctx: &mut Ctx, tag: &[u8]) {
    match tag {
        b"b" | b"strong" => ctx.pop(c"html_bold"),
        b"i" | b"em" | b"cite" | b"var" | b"dfn" | b"address" => ctx.pop(c"html_italic"),
        b"u" | b"ins" => ctx.pop(c"html_underline"),
        b"s" | b"del" | b"strike" => ctx.pop(c"html_strike"),
        b"code" | b"samp" | b"tt" => {
            if ctx.in_pre && ctx.in_pre_code {
                ctx.in_pre_code = false;
            } else {
                ctx.pop(c"html_code");
            }
        }
        b"kbd" => ctx.pop(c"html_kbd"),
        b"mark" => ctx.pop(c"html_mark"),
        b"small" => ctx.pop(c"html_small"),
        b"sub" => ctx.pop(c"html_sub"),
        b"sup" => ctx.pop(c"html_sup"),
        b"abbr" => {
            ctx.pop(c"html_underline");
            if let Some(title) = ctx.current_abbr_title.take() {
                if !title.is_empty() {
                    let mut info = b" (".to_vec();
                    info.extend_from_slice(&title);
                    info.push(b')');
                    ctx.insert_tag_text(&info, c"html_tag");
                } else {
                    ctx.current_abbr_title = Some(title); // kept, as the C did
                }
            }
        }
        b"a" => {
            ctx.pop(c"html_link");
            ctx.in_link = false;
            if let Some(url) = ctx.current_link_url.take() {
                if !url.is_empty() {
                    let link_text = ctx.current_link_text.as_ref().map(|t| upto_nul(t).to_vec());
                    let trimmed = link_text.as_ref().map(|t| g::strip(t));
                    let is_anchor = url[0] == b'#';
                    let same_as_text = trimmed == Some(url.as_slice());
                    if !same_as_text && !is_anchor {
                        let mut info = " ↗ [".as_bytes().to_vec();
                        info.extend_from_slice(&url);
                        info.push(b']');
                        ctx.insert_tag_text(&info, c"html_tag");
                    } else if is_anchor && url.len() > 1 && !same_as_text {
                        let mut info = b" [".to_vec();
                        info.extend_from_slice(&url);
                        info.push(b']');
                        ctx.insert_tag_text(&info, c"html_tag");
                    }
                } else {
                    ctx.current_link_url = Some(url); // kept, as the C did
                }
            }
            ctx.current_link_text = None;
        }
        b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
            ctx.pop(heading_tag(tag));
            ctx.ensure_newlines(2);
        }
        b"p" => ctx.ensure_newlines(if ctx.in_li { 1 } else { 2 }),
        b"blockquote" => {
            ctx.pop(c"html_quote");
            if ctx.quote_depth > 0 {
                ctx.quote_depth -= 1;
            }
            ctx.ensure_newlines(2);
        }
        b"pre" => {
            ctx.pop(c"html_pre");
            ctx.in_pre = false;
            ctx.in_pre_code = false;
            ctx.pre_lang = None;
            ctx.ensure_newlines(2);
        }
        b"ul" | b"ol" => {
            ctx.close_current_li();
            if ctx.list_depth > 0 {
                ctx.list_depth -= 1;
            }
            ctx.ensure_newlines(1);
        }
        b"li" => {
            ctx.close_current_li();
            ctx.ensure_newlines(1);
        }
        b"dl" | b"details" | b"figure" => ctx.ensure_newlines(1),
        b"dt" => {
            ctx.pop(c"html_dt");
            ctx.ensure_newlines(1);
        }
        b"dd" => {
            ctx.pop(c"html_dd");
            ctx.ensure_newlines(1);
        }
        b"summary" => {
            ctx.pop(c"html_summary");
            ctx.ensure_newlines(1);
        }
        b"figcaption" => {
            ctx.pop(c"html_figcaption");
            ctx.ensure_newlines(1);
        }
        b"div" | b"section" | b"article" | b"header" | b"footer" | b"nav" | b"aside" | b"main" => {
            ctx.ensure_newlines(1)
        }
        _ => {}
    }
}

fn heading_tag(tag: &[u8]) -> &'static CStr {
    match tag {
        b"h1" => c"html_h1",
        b"h2" => c"html_h2",
        b"h3" => c"html_h3",
        b"h4" => c"html_h4",
        b"h5" => c"html_h5",
        _ => c"html_h6",
    }
}

const ROMANS: [&str; 13] = ["", "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii"];
const ROMANS_UPPER: [&str; 13] = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII"];

/// Whether the li starting here is a task item: "task" in its tag, or an
/// <input type="checkbox"> first in it
fn is_task_item(ctx: &Ctx, full_tag: &[u8]) -> bool {
    if find_case(full_tag, b"task", None).is_some() {
        return true;
    }
    let t = ctx.text;
    let mut peek = ctx.p_cur;
    while matches!(at(t, peek), b' ' | b'\t' | b'\r' | b'\n') {
        peek += 1;
    }
    if at(t, peek) == b'<' && matches!(at(t, peek + 1), b'i' | b'I') && ncase(t, peek + 1, b"input") {
        if let Some(gt) = chr(t, peek, b'>') {
            return attr(&t[peek..=gt], b"type").is_some_and(|ty| ty.eq_ignore_ascii_case(b"checkbox"));
        }
    }
    false
}

unsafe fn open_li(ctx: &mut Ctx, full_tag: &[u8]) {
    ctx.close_current_li();
    ctx.ensure_newlines(1);
    let depth = if ctx.list_depth > 0 { ctx.list_depth - 1 } else { 0 }.min(7);
    let ordered = ctx.list_depth > 0 && ctx.list_stack[depth as usize].is_ordered;

    ctx.current_li_depth = depth;
    ctx.current_li_ordered = ordered;
    ctx.in_li = true;
    ctx.li_has_text = false;
    ctx.li_paragraph_count = 1;

    if is_task_item(ctx, full_tag) {
        ctx.set_li_tag(format!("html_li_task_d{depth}"));
        ctx.push_tag(Active::Li);
        // Do not insert bullet; the <input type="checkbox"> will be the bullet
    } else if ordered {
        ctx.set_li_tag(format!("html_li_ol_d{depth}"));
        ctx.push_tag(Active::Li);

        let level = &mut ctx.list_stack[depth as usize];
        level.count = level.count.wrapping_add(1);
        let (num, ltype) = (level.count, level.ty);
        let num_str = if ltype == b'a' && (1..=26).contains(&num) {
            format!("{}. ", (b'a' + (num - 1) as u8) as char)
        } else if ltype == b'A' && (1..=26).contains(&num) {
            format!("{}. ", (b'A' + (num - 1) as u8) as char)
        } else if (ltype == b'i' || ltype == b'I') && (1..=12).contains(&num) {
            format!("{}. ", if ltype == b'i' { ROMANS[num as usize] } else { ROMANS_UPPER[num as usize] })
        } else {
            format!("{num}. ")
        };
        ctx.insert_tag_text(num_str.as_bytes(), c"html_num");
    } else {
        ctx.set_li_tag(format!("html_li_ul_d{depth}"));
        ctx.push_tag(Active::Li);
        let bullet = match depth % 3 {
            0 => "• ",
            1 => "◦ ",
            _ => "▪ ",
        };
        ctx.insert_tag_text(bullet.as_bytes(), c"html_bullet");
    }
    ctx.trailing_newlines = 0;
    ctx.last_was_ws = true;
}

/// A picture: inline when it can be read, else a placeholder with its alt
unsafe fn open_img(ctx: &mut Ctx, full_tag: &[u8]) {
    let Some(src) = attr(full_tag, b"src").filter(|s| !s.is_empty()) else { return };
    let alt = attr(full_tag, b"alt");
    // Natural size or width="N" pixels, shrunk to the view width (CSS
    // "max-width: 100%", as in VS Code)
    let mut max_width = FIT_IMAGE_MAX_WIDTH;
    if let Some(width_attr) = attr(full_tag, b"width") {
        let (w, n) = g::ascii_strtoll(&width_attr);
        if w > 0 && n != 0 && at(&width_attr, n) != b'%' {
            max_width = w.min(FIT_IMAGE_MAX_WIDTH as i64) as c_int;
        }
    }
    let csrc = cstring(&src);
    let pix = if src.starts_with(b"data:image/") {
        pixbuf_from_data_uri(csrc.as_ptr(), max_width)
    } else {
        let img_path = if g_path_is_absolute(csrc.as_ptr()) != 0 {
            Some(csrc.clone())
        } else {
            ctx.doc_dir.as_ref().map(|dir| {
                let p = g_build_filename(dir.as_ptr(), csrc.as_ptr(), std::ptr::null::<c_char>());
                cstring(&g::take(p).unwrap_or_default())
            })
        };
        // a copy for a remote machine's file
        let local = image_file_local(img_path.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()));
        let pix = if local.is_null() { null_mut() } else { pixbuf_from_file(local, max_width) };
        g::g_free(local.cast());
        pix
    };
    if !pix.is_null() {
        ctx.ensure_newlines(1);
        let image: gtk4::glib::Object = gtk4::glib::translate::from_glib_none(pix.cast::<gtk4::glib::gobject_ffi::GObject>());
        md_out_add_image(&mut ctx.out, &image);
        gobject::g_object_unref(pix.cast());
        ctx.trailing_newlines = 0; // the image is on the line: end it
        ctx.ensure_newlines(1);
    } else {
        ctx.insert_glyph(c"image", c"html_tag");
        let mut placeholder = b"[".to_vec();
        placeholder.extend_from_slice(alt.as_ref().filter(|a| !a.is_empty()).unwrap_or(&src));
        placeholder.push(b']');
        ctx.insert_tag_text(&placeholder, c"html_tag");
    }
}

unsafe fn handle_opening(ctx: &mut Ctx, tag: &[u8], full_tag: &[u8]) {
    match tag {
        b"b" | b"strong" => ctx.push(c"html_bold"),
        b"i" | b"em" | b"cite" | b"var" | b"dfn" | b"address" => ctx.push(c"html_italic"),
        b"u" | b"ins" => ctx.push(c"html_underline"),
        b"s" | b"del" | b"strike" => ctx.push(c"html_strike"),
        b"code" | b"samp" | b"tt" => {
            if ctx.in_pre {
                ctx.in_pre_code = true;
                if ctx.pre_lang.is_none() {
                    ctx.pre_lang = code_lang(full_tag);
                    ctx.code_header();
                }
            } else {
                ctx.push(c"html_code");
            }
        }
        b"kbd" => ctx.push(c"html_kbd"),
        b"mark" => ctx.push(c"html_mark"),
        b"small" => ctx.push(c"html_small"),
        b"sub" => ctx.push(c"html_sub"),
        b"sup" => ctx.push(c"html_sup"),
        b"abbr" => {
            ctx.current_abbr_title = attr(full_tag, b"title");
            ctx.push(c"html_underline");
        }
        b"a" => {
            ctx.current_link_url = attr(full_tag, b"href");
            ctx.current_link_text = Some(Vec::new());
            ctx.in_link = true;
            ctx.push(c"html_link");
        }
        b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
            ctx.close_current_li();
            ctx.ensure_newlines(2);
            ctx.push(heading_tag(tag));
        }
        b"p" => {
            if ctx.in_li {
                if ctx.li_has_text {
                    ctx.li_paragraph_tag();
                    ctx.li_paragraph_count += 1;
                    ctx.li_has_text = false;
                    ctx.ensure_newlines(1);
                }
            } else {
                ctx.ensure_newlines(2);
            }
        }
        b"br" => {
            ctx.append(b"\n");
            ctx.trailing_newlines += 1;
            ctx.last_was_ws = true;
            ctx.line_needs_quote_bar = true;
            if ctx.in_li && ctx.li_paragraph_count == 1 {
                ctx.li_paragraph_tag();
                ctx.li_paragraph_count += 1;
                ctx.li_has_text = false;
            }
        }
        b"hr" => {
            ctx.close_current_li();
            ctx.ensure_newlines(1);
            ctx.insert_tag_text(HR_LINE, c"html_hr");
            ctx.ensure_newlines(1);
        }
        b"blockquote" => {
            ctx.close_current_li();
            ctx.ensure_newlines(2);
            ctx.quote_depth += 1;
            ctx.line_needs_quote_bar = true;
            ctx.push(c"html_quote");
        }
        b"pre" => {
            ctx.close_current_li();
            ctx.ensure_newlines(2);
            ctx.in_pre = true;
            ctx.in_pre_code = false;
            ctx.pre_lang = code_lang(full_tag);
            ctx.code_header();
            ctx.push(c"html_pre");
        }
        b"ul" | b"ol" => {
            ctx.close_current_li();
            ctx.ensure_newlines(1);
            if ctx.list_depth < 16 {
                let ty = attr(full_tag, b"type");
                let start = attr(full_tag, b"start");
                let ltype = ty.as_ref().and_then(|t| t.first().copied()).unwrap_or(b'1');
                let start_num = start.as_ref().filter(|s| !s.is_empty()).map_or(1, |s| atoi(s));
                ctx.list_stack[ctx.list_depth as usize] =
                    ListLevel { is_ordered: tag == b"ol", count: start_num.wrapping_sub(1), ty: ltype };
                ctx.list_depth += 1;
            }
        }
        b"li" => open_li(ctx, full_tag),
        b"dl" => {
            ctx.close_current_li();
            ctx.ensure_newlines(1);
        }
        b"dt" => {
            ctx.close_current_li();
            ctx.ensure_newlines(1);
            ctx.push(c"html_dt");
        }
        b"dd" => {
            ctx.close_current_li();
            ctx.ensure_newlines(1);
            ctx.push(c"html_dd");
        }
        b"details" | b"figure" => ctx.ensure_newlines(1),
        b"summary" => {
            ctx.ensure_newlines(1);
            ctx.insert_tag_text("▾ ".as_bytes(), c"html_summary");
            ctx.push(c"html_summary");
        }
        b"figcaption" => {
            ctx.ensure_newlines(1);
            ctx.push(c"html_figcaption");
        }
        b"input" => {
            if attr(full_tag, b"type").is_some_and(|t| t.eq_ignore_ascii_case(b"checkbox")) {
                let checked = attr(full_tag, b"checked").is_some() || find_case(full_tag, b"checked", None).is_some();
                if checked {
                    ctx.insert_tag_text("☑ ".as_bytes(), c"html_task_done");
                } else {
                    ctx.insert_tag_text("☐ ".as_bytes(), c"html_task_todo");
                }
            }
        }
        b"img" => open_img(ctx, full_tag),
        b"div" | b"section" | b"article" | b"header" | b"footer" | b"nav" | b"aside" | b"main" => {
            ctx.ensure_newlines(1)
        }
        _ => {}
    }
}

/// The title, author and description of the head, then a rule
unsafe fn render_head(ctx: &mut Ctx) {
    let t = ctx.text;
    let mut title_rendered = false;
    if let Some(t_open) = fc(t, 0, b"<title", None) {
        if let Some(t_gt) = chr(t, t_open, b'>') {
            if let Some(t_close) = fc(t, t_gt, b"</title", None).filter(|&c| c > t_gt) {
                let clean_title = strip(&t[t_gt + 1..t_close]);
                if !clean_title.is_empty() {
                    ctx.insert_glyph(c"link", c"html_title");
                    ctx.insert_tag_text(&clean_title, c"html_title");
                    ctx.ensure_newlines(1);
                    title_rendered = true;
                }
            }
        }
    }

    // Metadata subtitle: author / description
    let clean_author = meta(t, b"author").map(|a| strip(&a)).unwrap_or_default();
    let mut clean_desc = meta(t, b"description").map(|d| strip(&d)).unwrap_or_default();
    if utf8_len(&clean_desc) > 120 {
        // g_strndup(): 120 bytes
        clean_desc.truncate(120);
        clean_desc.extend_from_slice("…".as_bytes());
    }
    if !clean_author.is_empty() || !clean_desc.is_empty() {
        let author = !clean_author.is_empty();
        ctx.insert_tag_text(b"  ", c"html_meta_sub");
        if author {
            ctx.insert_glyph(c"author", c"html_meta_sub");
            ctx.insert_tag_text(&clean_author, c"html_meta_sub");
        }
        if !clean_desc.is_empty() {
            if author {
                ctx.insert_tag_text("  •  ".as_bytes(), c"html_meta_sub");
            }
            ctx.insert_glyph(c"description", c"html_meta_sub");
            ctx.insert_tag_text(&clean_desc, c"html_meta_sub");
        }
        ctx.insert_tag_text(b"\n", c"html_meta_sub");
        title_rendered = true;
    }

    if title_rendered {
        let mut hr = HR_LINE.to_vec();
        hr.push(b'\n');
        ctx.insert_tag_text(&hr, c"html_hr");
        ctx.trailing_newlines = 2;
    }
}

/// The element skipped whole at p (script, style, svg, noscript): its closing tag
fn skipped_element(t: &[u8], p: usize) -> Option<&'static [u8]> {
    if at(t, p) != b'<' {
        return None;
    }
    if ncase(t, p + 1, b"script") {
        Some(b"</script")
    } else if ncase(t, p + 1, b"style") {
        Some(b"</style")
    } else if ncase(t, p + 1, b"svg") {
        Some(b"</svg")
    } else if ncase(t, p + 1, b"noscript") {
        Some(b"</noscript")
    } else {
        None
    }
}

/// Parse HTML into text, tags and objects (no widgets: any thread)
///
/// # Safety
/// `html_text` is a C string; `doc_path` and `file_name` NULL or C strings.
pub unsafe extern "C" fn html_parse(html_text: *const c_char, doc_path: *const c_char, is_preview: c_int,
                                    file_name: *const c_char, total_size: i64) -> Box<MdOut> {
    let t = g::cstr(html_text).unwrap_or_default();
    let mut ctx = Ctx {
        out: md_out_new(),
        doc_dir: g::cstr(doc_path).map(|_| cstring(&g::take(g::g_path_get_dirname(doc_path)).unwrap_or_default())),
        text: t,
        p_cur: 0,
        in_pre: false,
        in_pre_code: false,
        pre_lang: None,
        quote_depth: 0,
        line_needs_quote_bar: false,
        list_stack: [ListLevel::default(); 16],
        list_depth: 0,
        in_li: false,
        current_li_tag: CString::default(),
        current_li_depth: 0,
        current_li_ordered: false,
        li_has_text: false,
        li_paragraph_count: 0,
        active_tags: Vec::new(),
        current_link_url: None,
        current_abbr_title: None,
        current_link_text: None,
        in_link: false,
        last_was_ws: true,
        trailing_newlines: 2,
    };

    if is_preview != 0 {
        let total = g_format_size(total_size.max(0) as u64);
        let hdr = g::g_strdup_printf(
            tr("[ PREVIEW ] %1$s (%2$s in all)\nShowing the first %3$d KB of this large file.\n\n").as_ptr(),
            file_name, total, (PREVIEW_BYTES as c_int) / 1024);
        g::g_free(total.cast());
        let hdr = g::take(hdr).unwrap_or_default();
        ctx.insert_tag_text(&hdr, c"html_preview_header");
        let mut hr = HR_LINE.to_vec();
        hr.push(b'\n');
        ctx.insert_tag_text(&hr, c"html_hr");
        ctx.trailing_newlines = 2;
    }

    // Extract and display document title & metadata if present
    render_head(&mut ctx);

    let mut p = 0;
    while at(t, p) != 0 {
        // Comments: <!-- ... -->
        if t[p..].starts_with(b"<!--") {
            match t.get(p + 4..).and_then(|s| s.windows(3).position(|w| w == b"-->")) {
                Some(n) => p = p + 4 + n + 3,
                None => break,
            }
            continue;
        }
        // Declarations: <! ... >
        if t[p..].starts_with(b"<!") {
            match chr(t, p + 2, b'>') {
                Some(e) => p = e + 1,
                None => break,
            }
            continue;
        }
        // Processing instructions: <? ... ?>
        if t[p..].starts_with(b"<?") {
            match t.get(p + 2..).and_then(|s| s.windows(2).position(|w| w == b"?>")) {
                Some(n) => p = p + 2 + n + 2,
                None => break,
            }
            continue;
        }
        // Skip scripts, styles, svg, noscript
        if let Some(end_tag) = skipped_element(t, p) {
            match fc(t, p, end_tag, None).and_then(|close| chr(t, close, b'>')) {
                Some(gt) => {
                    p = gt + 1;
                    continue;
                }
                None => break,
            }
        }
        // Skip <head> block contents (title/meta extracted at top)
        if at(t, p) == b'<' && ncase(t, p + 1, b"head") && (at(t, p + 5) == b'>' || c_isspace(at(t, p + 5))) {
            if let Some(gt) = fc(t, p, b"</head", None).and_then(|close| chr(t, close, b'>')) {
                p = gt + 1;
                continue;
            }
        }
        // Table
        if at(t, p) == b'<' && ncase(t, p + 1, b"table") && (at(t, p + 6) == b'>' || c_isspace(at(t, p + 6))) {
            ctx.close_current_li();
            p = render_html_table(&mut ctx, p);
            continue;
        }
        // HTML tag
        if at(t, p) == b'<' {
            let Some(tag_end) = chr(t, p, b'>') else {
                p += 1;
                continue;
            };
            let is_closing = at(t, p + 1) == b'/';
            let mut name_start = if is_closing { p + 2 } else { p + 1 };
            while matches!(at(t, name_start), b' ' | b'\t') {
                name_start += 1;
            }
            let mut name_end = name_start;
            while at(t, name_end) != 0 && !c_isspace(at(t, name_end)) && at(t, name_end) != b'>' && at(t, name_end) != b'/'
            {
                name_end += 1;
            }
            let tag_name = t[name_start..name_end].to_ascii_lowercase();
            let full_tag = &t[p..=tag_end];
            ctx.p_cur = tag_end + 1;
            if is_closing {
                handle_closing(&mut ctx, &tag_name);
            } else {
                handle_opening(&mut ctx, &tag_name, full_tag);
            }
            p = tag_end + 1;
            continue;
        }
        // Preformatted text
        if ctx.in_pre {
            if t[p] == b'&' {
                let (text, n) = entity(&t[p..]);
                ctx.insert_styled_text(&text);
                p += n;
            } else {
                let n = t[p..].iter().position(|&c| c == b'<' || c == b'&').unwrap_or(t.len() - p);
                ctx.insert_styled_text(&t[p..p + n]);
                p += n;
            }
            continue;
        }
        // Normal text: whitespace collapsing & entity decoding
        if c_isspace(t[p]) {
            if !ctx.last_was_ws && ctx.trailing_newlines == 0 {
                ctx.insert_styled_text(b" ");
                ctx.last_was_ws = true;
            }
            p += 1;
            continue;
        }
        if t[p] == b'&' {
            let (text, n) = entity(&t[p..]);
            ctx.insert_styled_text(&text);
            ctx.last_was_ws = text.last() == Some(&b' ');
            p += n;
            continue;
        }
        // Regular text run
        let n = t[p..].iter().position(|&c| c == b'<' || c == b'&' || c_isspace(c)).unwrap_or(t.len() - p);
        ctx.insert_styled_text(&t[p..p + n]);
        ctx.last_was_ws = false;
        p += n;
    }

    ctx.close_current_li();
    ctx.ensure_newlines(1);
    ctx.out
}

/// Parse and show HTML in buffer (view: NULL or its view)
///
/// # Safety
/// `buffer` is a GtkTextBuffer, `view` NULL or its view; `html_text` a C
/// string; `doc_path` and `file_name` NULL or C strings.
pub unsafe extern "C" fn render_html_to_buffer(buffer: *mut gtk::GtkTextBuffer, view: *mut gtk::GtkTextView,
                                               html_text: *const c_char, doc_path: *const c_char, is_preview: c_int,
                                               file_name: *const c_char, total_size: i64) {
    let out = html_parse(html_text, doc_path, is_preview, file_name, total_size);
    md_out_show(&gtk4::glib::translate::from_glib_none(buffer),
                    Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>(view)), &out);
}

//! HTML parsed into text, tags of ensure_html_tags() and objects (md_out.rs)
//! (markup/html.rs): no widgets, runs in a worker thread (pictures are
//! read there too); then shown in a text buffer (md_show).
//!
//! The parser walks the text by byte offsets: a byte past the end
//! reads as 0, and the parse stops at the end (of a text ending in
//! "</table" without its '>' too).

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib::{self as g, c_isspace, cstring, is_space};
use crate::markup::html_text::{attr, code_lang, entity, find_case, meta, strip};
use crate::markup::md_out::*;
use crate::markup::md_show::md_out_show;
use crate::media::image_utils::{image_from_data_uri, image_from_file, image_local_file, FIT_IMAGE_MAX_WIDTH};
use gtk4::prelude::*;
use std::ffi::CString;

use crate::core::app_types::PREVIEW_BYTES;

const HR_LINE: &[u8] = "────────────────────────────────────────────────────────────────────────\n".as_bytes();

/// The byte at i (0 past the end)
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
fn utf8_len(s: &[u8]) -> i32 {
    g::utf8_strlen(g::until_nul(s)) as i32
}

/// atoi()
fn atoi(s: &[u8]) -> i32 {
    g::ascii_strtoll(s).0 as i32
}

/// A tag applied to the text inserted: a name, or the tag of the current
/// list item (whatever it is now)
#[derive(Clone, Copy)]
enum Active {
    Name(&'static str),
    Li,
}

#[derive(Clone, Copy, Default)]
struct ListLevel {
    is_ordered: bool,
    count: i32,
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
    quote_depth: i32,
    line_needs_quote_bar: bool,

    // Lists: depth, ordered flag, count, type
    list_stack: [ListLevel; 16],
    list_depth: i32,

    // List item (li) state
    in_li: bool,
    current_li_tag: String, // "" when none
    current_li_depth: i32,
    current_li_ordered: bool,
    li_has_text: bool,
    li_paragraph_count: i32,

    // Active styling tags
    active_tags: Vec<Active>,

    // Link & Abbr tracking
    current_link_url: Option<Vec<u8>>,
    current_abbr_title: Option<Vec<u8>>,
    current_link_text: Option<Vec<u8>>,
    in_link: bool,

    // Spacing state
    last_was_ws: bool,
    trailing_newlines: i32,
}

impl Ctx<'_> {
    fn append(&mut self, b: &[u8]) {
        self.out.append(b);
    }

    fn tag_name(&self, tag: Active) -> &str {
        match tag {
            Active::Name(n) => n,
            Active::Li => self.current_li_tag.as_str(),
        }
    }

    fn tag_from(&mut self, start: i32, tag: Active) {
        let name = match tag {
            Active::Name(n) => n.as_bytes(),
            Active::Li => self.current_li_tag.as_bytes(),
        };
        self.out.tag_from(start, Some(name));
    }

    fn ensure_newlines(&mut self, count: i32) {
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
        if let Some(i) =
            (0..self.active_tags.len()).rev().find(|&i| self.tag_name(self.active_tags[i]) == name.as_str())
        {
            self.active_tags.remove(i);
        }
    }

    fn pop(&mut self, name: &'static str) {
        self.pop_tag(Active::Name(name));
    }

    fn push(&mut self, name: &'static str) {
        self.push_tag(Active::Name(name));
    }

    fn close_current_li(&mut self) {
        if self.in_li {
            if !self.current_li_tag.is_empty() {
                self.pop_tag(Active::Li);
                self.current_li_tag = String::default();
            }
            self.in_li = false;
            self.li_has_text = false;
            self.li_paragraph_count = 0;
        }
    }

    /// g_snprintf() into current_li_tag (32 bytes: the names are shorter)
    fn set_li_tag(&mut self, name: String) {
        self.current_li_tag = name;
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

    fn insert_tag_text(&mut self, text: &[u8], tag_name: &str) {
        if text.is_empty() {
            return;
        }
        let start = self.out.offset();
        self.append(text);
        self.out.tag_from(start, Some(tag_name.as_bytes()));
        if self.in_li && !self.current_li_tag.is_empty() {
            self.tag_from(start, Active::Li);
        }
        self.count_newlines(text);
    }

    /// Theme glyph (icons.rs) at the insertion point, then a space
    fn insert_glyph(&mut self, glyph: &str, tag_name: &str) {
        self.out.add_glyph(Some(glyph.as_bytes()), Some(tag_name.as_bytes()));
        self.trailing_newlines = 0;
    }

    fn insert_styled_text(&mut self, text: &[u8]) {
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
            self.out.append_tagged("  │ ".as_bytes(), Some(b"html_quote_bar"));
            self.line_needs_quote_bar = false;
        }
        let start = self.out.offset();
        self.append(text);
        for i in 0..self.active_tags.len() {
            self.tag_from(start, self.active_tags[i]);
        }
        self.count_newlines(text);
    }

    /// The code language header of a pre block
    fn code_header(&mut self) {
        if let Some(lang) = self.pre_lang.clone().filter(|l| !l.is_empty()) {
            let mut hdr = b"  \xe2\x94\x80\xe2\x94\x80  ".to_vec(); // "  ──  "
            hdr.extend_from_slice(&lang);
            hdr.extend_from_slice("  ──\n".as_bytes());
            self.insert_tag_text(&hdr, "html_code_header");
        }
    }

    /// The tag of a paragraph inside the current list item
    fn li_paragraph_tag(&mut self) {
        if !self.current_li_tag.is_empty() {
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

impl Ctx<'_> {
    /// The caption of the table at p, which ends before limit
    fn render_caption(&mut self, p: usize, search_limit: usize) {
        let t = self.text;
        let sl = Some(search_limit);
        if let Some(cap_start) = fc(t, p, b"<caption", sl).filter(|&c| c < search_limit) {
            if let Some(cap_gt) = chr(t, cap_start, b'>').filter(|&c| c < search_limit) {
                if let Some(cap_end) = fc(t, cap_gt, b"</caption", sl).filter(|&c| c < search_limit) {
                    let clean_cap = strip(&t[cap_gt + 1..cap_end]);
                    if !clean_cap.is_empty() {
                        self.ensure_newlines(2);
                        let mut cap = b"  ".to_vec();
                        cap.extend_from_slice(&clean_cap);
                        cap.push(b'\n');
                        self.insert_tag_text(&cap, "html_table_caption");
                    }
                }
            }
        }
    }

    /// A table drawn with box characters; returns where parsing goes on
    fn render_table(&mut self, p: usize) -> usize {
        let t = self.text;
        let table_end = fc(t, p, b"</table", None);
        let search_limit = table_end.map_or(t.len(), |e| e + 8);
        let sl = Some(search_limit);

        self.render_caption(p, search_limit);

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
                    let s = clean
                        .iter()
                        .position(|&c| !matches!(c, b' ' | b'$' | b'+' | b'-' | 0xC2))
                        .unwrap_or(clean.len());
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

            self.ensure_newlines(2);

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

            self.insert_tag_text(&border_top, "html_table_border");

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
                        row_str.extend(std::iter::repeat_n(b' ', pad));
                        row_str.extend_from_slice(&display_text);
                        row_str.extend_from_slice(" │".as_bytes());
                    } else {
                        row_str.push(b' ');
                        row_str.extend_from_slice(&display_text);
                        row_str.extend(std::iter::repeat_n(b' ', pad));
                        row_str.extend_from_slice(" │".as_bytes());
                    }
                }
                row_str.push(b'\n');
                self.insert_tag_text(&row_str, if is_hdr { "html_table_header" } else { "html_table" });
                if is_hdr && r + 1 < num_rows {
                    self.insert_tag_text(&border_mid, "html_table_border");
                }
            }

            self.insert_tag_text(&border_bot, "html_table_border");
            self.ensure_newlines(2);
        }
        search_limit
    }
}

/// The text before the first NUL (a %s of C)
fn upto_nul(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]
}

impl Ctx<'_> {
    fn handle_closing(&mut self, tag: &[u8]) {
        match tag {
            b"b" | b"strong" => self.pop("html_bold"),
            b"i" | b"em" | b"cite" | b"var" | b"dfn" | b"address" => self.pop("html_italic"),
            b"u" | b"ins" => self.pop("html_underline"),
            b"s" | b"del" | b"strike" => self.pop("html_strike"),
            b"code" | b"samp" | b"tt" => {
                if self.in_pre && self.in_pre_code {
                    self.in_pre_code = false;
                } else {
                    self.pop("html_code");
                }
            }
            b"kbd" => self.pop("html_kbd"),
            b"mark" => self.pop("html_mark"),
            b"small" => self.pop("html_small"),
            b"sub" => self.pop("html_sub"),
            b"sup" => self.pop("html_sup"),
            b"abbr" => {
                self.pop("html_underline");
                if let Some(title) = self.current_abbr_title.take() {
                    if !title.is_empty() {
                        let mut info = b" (".to_vec();
                        info.extend_from_slice(&title);
                        info.push(b')');
                        self.insert_tag_text(&info, "html_tag");
                    } else {
                        self.current_abbr_title = Some(title); // kept
                    }
                }
            }
            b"a" => {
                self.pop("html_link");
                self.in_link = false;
                if let Some(url) = self.current_link_url.take() {
                    if !url.is_empty() {
                        let link_text = self.current_link_text.as_ref().map(|t| upto_nul(t).to_vec());
                        let trimmed = link_text.as_ref().map(|t| g::strip(t));
                        let is_anchor = url[0] == b'#';
                        let same_as_text = trimmed == Some(url.as_slice());
                        if !same_as_text && !is_anchor {
                            let mut info = " ↗ [".as_bytes().to_vec();
                            info.extend_from_slice(&url);
                            info.push(b']');
                            self.insert_tag_text(&info, "html_tag");
                        } else if is_anchor && url.len() > 1 && !same_as_text {
                            let mut info = b" [".to_vec();
                            info.extend_from_slice(&url);
                            info.push(b']');
                            self.insert_tag_text(&info, "html_tag");
                        }
                    } else {
                        self.current_link_url = Some(url); // kept
                    }
                }
                self.current_link_text = None;
            }
            b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                self.pop(heading_tag(tag));
                self.ensure_newlines(2);
            }
            b"p" => self.ensure_newlines(if self.in_li { 1 } else { 2 }),
            b"blockquote" => {
                self.pop("html_quote");
                if self.quote_depth > 0 {
                    self.quote_depth -= 1;
                }
                self.ensure_newlines(2);
            }
            b"pre" => {
                self.pop("html_pre");
                self.in_pre = false;
                self.in_pre_code = false;
                self.pre_lang = None;
                self.ensure_newlines(2);
            }
            b"ul" | b"ol" => {
                self.close_current_li();
                if self.list_depth > 0 {
                    self.list_depth -= 1;
                }
                self.ensure_newlines(1);
            }
            b"li" => {
                self.close_current_li();
                self.ensure_newlines(1);
            }
            b"dl" | b"details" | b"figure" => self.ensure_newlines(1),
            b"dt" => {
                self.pop("html_dt");
                self.ensure_newlines(1);
            }
            b"dd" => {
                self.pop("html_dd");
                self.ensure_newlines(1);
            }
            b"summary" => {
                self.pop("html_summary");
                self.ensure_newlines(1);
            }
            b"figcaption" => {
                self.pop("html_figcaption");
                self.ensure_newlines(1);
            }
            b"div" | b"section" | b"article" | b"header" | b"footer" | b"nav" | b"aside" | b"main" => {
                self.ensure_newlines(1)
            }
            _ => {}
        }
    }
}

fn heading_tag(tag: &[u8]) -> &'static str {
    match tag {
        b"h1" => "html_h1",
        b"h2" => "html_h2",
        b"h3" => "html_h3",
        b"h4" => "html_h4",
        b"h5" => "html_h5",
        _ => "html_h6",
    }
}

const ROMANS: [&str; 13] = ["", "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x", "xi", "xii"];
const ROMANS_UPPER: [&str; 13] = ["", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X", "XI", "XII"];

impl Ctx<'_> {
    /// Whether the li starting here is a task item: "task" in its tag, or an
    /// <input type="checkbox"> first in it
    fn is_task_item(&self, full_tag: &[u8]) -> bool {
        if find_case(full_tag, b"task", None).is_some() {
            return true;
        }
        let t = self.text;
        let mut peek = self.p_cur;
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

    fn open_li(&mut self, full_tag: &[u8]) {
        self.close_current_li();
        self.ensure_newlines(1);
        let depth = if self.list_depth > 0 { self.list_depth - 1 } else { 0 }.min(7);
        let ordered = self.list_depth > 0 && self.list_stack[depth as usize].is_ordered;

        self.current_li_depth = depth;
        self.current_li_ordered = ordered;
        self.in_li = true;
        self.li_has_text = false;
        self.li_paragraph_count = 1;

        if self.is_task_item(full_tag) {
            self.set_li_tag(format!("html_li_task_d{depth}"));
            self.push_tag(Active::Li);
            // Do not insert bullet; the <input type="checkbox"> will be the bullet
        } else if ordered {
            self.set_li_tag(format!("html_li_ol_d{depth}"));
            self.push_tag(Active::Li);

            let level = &mut self.list_stack[depth as usize];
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
            self.insert_tag_text(num_str.as_bytes(), "html_num");
        } else {
            self.set_li_tag(format!("html_li_ul_d{depth}"));
            self.push_tag(Active::Li);
            let bullet = match depth % 3 {
                0 => "• ",
                1 => "◦ ",
                _ => "▪ ",
            };
            self.insert_tag_text(bullet.as_bytes(), "html_bullet");
        }
        self.trailing_newlines = 0;
        self.last_was_ws = true;
    }

    /// A picture: inline when it can be read, else a placeholder with its alt
    fn open_img(&mut self, full_tag: &[u8]) {
        let Some(src) = attr(full_tag, b"src").filter(|s| !s.is_empty()) else { return };
        let alt = attr(full_tag, b"alt");
        // Natural size or width="N" pixels, shrunk to the view width (CSS
        // "max-width: 100%", as in VS Code)
        let mut max_width = FIT_IMAGE_MAX_WIDTH;
        if let Some(width_attr) = attr(full_tag, b"width") {
            let (w, n) = g::ascii_strtoll(&width_attr);
            if w > 0 && n != 0 && at(&width_attr, n) != b'%' {
                max_width = w.min(FIT_IMAGE_MAX_WIDTH as i64) as i32;
            }
        }
        let pix = if src.starts_with(b"data:image/") {
            image_from_data_uri(&src, max_width)
        } else {
            let img_path = if crate::core::untrusted_names::names_server(&src) {
                None
            } else if g::path_is_absolute(&src) {
                Some(g::until_nul(&src).to_vec())
            } else {
                self.doc_dir.as_ref().map(|dir| g::build_filename(dir.as_bytes(), &src))
            };
            // a copy for a remote machine's file
            img_path.and_then(|p| image_local_file(&p)).and_then(|local| image_from_file(&local, max_width))
        };
        if let Some(pix) = pix {
            self.ensure_newlines(1);
            self.out.add_image(pix.upcast_ref());
            self.trailing_newlines = 0; // the image is on the line: end it
            self.ensure_newlines(1);
        } else {
            self.insert_glyph("image", "html_tag");
            let mut placeholder = b"[".to_vec();
            placeholder.extend_from_slice(alt.as_ref().filter(|a| !a.is_empty()).unwrap_or(&src));
            placeholder.push(b']');
            self.insert_tag_text(&placeholder, "html_tag");
        }
    }

    fn handle_opening(&mut self, tag: &[u8], full_tag: &[u8]) {
        match tag {
            b"b" | b"strong" => self.push("html_bold"),
            b"i" | b"em" | b"cite" | b"var" | b"dfn" | b"address" => self.push("html_italic"),
            b"u" | b"ins" => self.push("html_underline"),
            b"s" | b"del" | b"strike" => self.push("html_strike"),
            b"code" | b"samp" | b"tt" => {
                if self.in_pre {
                    self.in_pre_code = true;
                    if self.pre_lang.is_none() {
                        self.pre_lang = code_lang(full_tag);
                        self.code_header();
                    }
                } else {
                    self.push("html_code");
                }
            }
            b"kbd" => self.push("html_kbd"),
            b"mark" => self.push("html_mark"),
            b"small" => self.push("html_small"),
            b"sub" => self.push("html_sub"),
            b"sup" => self.push("html_sup"),
            b"abbr" => {
                self.current_abbr_title = attr(full_tag, b"title");
                self.push("html_underline");
            }
            b"a" => {
                self.current_link_url = attr(full_tag, b"href");
                self.current_link_text = Some(Vec::new());
                self.in_link = true;
                self.push("html_link");
            }
            b"h1" | b"h2" | b"h3" | b"h4" | b"h5" | b"h6" => {
                self.close_current_li();
                self.ensure_newlines(2);
                self.push(heading_tag(tag));
            }
            b"p" => {
                if self.in_li {
                    if self.li_has_text {
                        self.li_paragraph_tag();
                        self.li_paragraph_count += 1;
                        self.li_has_text = false;
                        self.ensure_newlines(1);
                    }
                } else {
                    self.ensure_newlines(2);
                }
            }
            b"br" => {
                self.append(b"\n");
                self.trailing_newlines += 1;
                self.last_was_ws = true;
                self.line_needs_quote_bar = true;
                if self.in_li && self.li_paragraph_count == 1 {
                    self.li_paragraph_tag();
                    self.li_paragraph_count += 1;
                    self.li_has_text = false;
                }
            }
            b"hr" => {
                self.close_current_li();
                self.ensure_newlines(1);
                self.insert_tag_text(HR_LINE, "html_hr");
                self.ensure_newlines(1);
            }
            b"blockquote" => {
                self.close_current_li();
                self.ensure_newlines(2);
                self.quote_depth += 1;
                self.line_needs_quote_bar = true;
                self.push("html_quote");
            }
            b"pre" => {
                self.close_current_li();
                self.ensure_newlines(2);
                self.in_pre = true;
                self.in_pre_code = false;
                self.pre_lang = code_lang(full_tag);
                self.code_header();
                self.push("html_pre");
            }
            b"ul" | b"ol" => {
                self.close_current_li();
                self.ensure_newlines(1);
                if self.list_depth < 16 {
                    let ty = attr(full_tag, b"type");
                    let start = attr(full_tag, b"start");
                    let ltype = ty.as_ref().and_then(|t| t.first().copied()).unwrap_or(b'1');
                    let start_num = start.as_ref().filter(|s| !s.is_empty()).map_or(1, |s| atoi(s));
                    self.list_stack[self.list_depth as usize] =
                        ListLevel { is_ordered: tag == b"ol", count: start_num.wrapping_sub(1), ty: ltype };
                    self.list_depth += 1;
                }
            }
            b"li" => self.open_li(full_tag),
            b"dl" => {
                self.close_current_li();
                self.ensure_newlines(1);
            }
            b"dt" => {
                self.close_current_li();
                self.ensure_newlines(1);
                self.push("html_dt");
            }
            b"dd" => {
                self.close_current_li();
                self.ensure_newlines(1);
                self.push("html_dd");
            }
            b"details" | b"figure" => self.ensure_newlines(1),
            b"summary" => {
                self.ensure_newlines(1);
                self.insert_tag_text("▾ ".as_bytes(), "html_summary");
                self.push("html_summary");
            }
            b"figcaption" => {
                self.ensure_newlines(1);
                self.push("html_figcaption");
            }
            b"input" => {
                if attr(full_tag, b"type").is_some_and(|t| t.eq_ignore_ascii_case(b"checkbox")) {
                    let checked =
                        attr(full_tag, b"checked").is_some() || find_case(full_tag, b"checked", None).is_some();
                    if checked {
                        self.insert_tag_text("☑ ".as_bytes(), "html_task_done");
                    } else {
                        self.insert_tag_text("☐ ".as_bytes(), "html_task_todo");
                    }
                }
            }
            b"img" => self.open_img(full_tag),
            b"div" | b"section" | b"article" | b"header" | b"footer" | b"nav" | b"aside" | b"main" => {
                self.ensure_newlines(1)
            }
            _ => {}
        }
    }

    /// The title, author and description of the head, then a rule
    fn render_head(&mut self) {
        let t = self.text;
        let mut title_rendered = false;
        if let Some(t_open) = fc(t, 0, b"<title", None) {
            if let Some(t_gt) = chr(t, t_open, b'>') {
                if let Some(t_close) = fc(t, t_gt, b"</title", None).filter(|&c| c > t_gt) {
                    let clean_title = strip(&t[t_gt + 1..t_close]);
                    if !clean_title.is_empty() {
                        self.insert_glyph("link", "html_title");
                        self.insert_tag_text(&clean_title, "html_title");
                        self.ensure_newlines(1);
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
            self.insert_tag_text(b"  ", "html_meta_sub");
            if author {
                self.insert_glyph("author", "html_meta_sub");
                self.insert_tag_text(&clean_author, "html_meta_sub");
            }
            if !clean_desc.is_empty() {
                if author {
                    self.insert_tag_text("  •  ".as_bytes(), "html_meta_sub");
                }
                self.insert_glyph("description", "html_meta_sub");
                self.insert_tag_text(&clean_desc, "html_meta_sub");
            }
            self.insert_tag_text(b"\n", "html_meta_sub");
            title_rendered = true;
        }

        if title_rendered {
            let mut hr = HR_LINE.to_vec();
            hr.push(b'\n');
            self.insert_tag_text(&hr, "html_hr");
            self.trailing_newlines = 2;
        }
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

impl<'a> Ctx<'a> {
    /// Before the first tag of a text
    fn new(t: &'a [u8], doc_path: Option<&[u8]>) -> Self {
        Ctx {
            out: md_out_new(),
            doc_dir: doc_path.map(|p| cstring(&g::dirname(g::until_nul(p)))),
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
            current_li_tag: String::default(),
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
        }
    }

    /// The note above the start of a large file
    fn preview_header(&mut self, file_name: Option<&[u8]>, total_size: i64) {
        let total = g::format_size(total_size.max(0) as u64);
        let hdr = g::printf(
            &tr("[ PREVIEW ] %1$s (%2$s in all)\nShowing the first %3$d KB of this large file.\n\n"),
            &[g::Arg::S(file_name.unwrap_or(b"(null)")), g::Arg::S(&total), g::Arg::D((PREVIEW_BYTES as i32) / 1024)],
        );
        self.insert_tag_text(&hdr, "html_preview_header");
        let mut hr = HR_LINE.to_vec();
        hr.push(b'\n');
        self.insert_tag_text(&hr, "html_hr");
        self.trailing_newlines = 2;
    }
}

/// Parse HTML into text, tags and objects (no widgets: any thread). Each
/// string is read up to a NUL.
pub fn html_parse(
    html_text: &[u8],
    doc_path: Option<&[u8]>,
    is_preview: bool,
    file_name: Option<&[u8]>,
    total_size: i64,
) -> Box<MdOut> {
    let t = g::until_nul(html_text);
    let mut ctx = Ctx::new(t, doc_path);

    if is_preview {
        ctx.preview_header(file_name, total_size);
    }

    // Extract and display document title & metadata if present
    ctx.render_head();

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
            p = ctx.render_table(p);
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
            while at(t, name_end) != 0
                && !c_isspace(at(t, name_end))
                && at(t, name_end) != b'>'
                && at(t, name_end) != b'/'
            {
                name_end += 1;
            }
            let tag_name = t[name_start..name_end].to_ascii_lowercase();
            let full_tag = &t[p..=tag_end];
            ctx.p_cur = tag_end + 1;
            if is_closing {
                ctx.handle_closing(&tag_name);
            } else {
                ctx.handle_opening(&tag_name, full_tag);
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

/// Parse and show HTML in buffer (view: None or its view)
pub fn render_html_to_buffer(
    buffer: &gtk4::TextBuffer,
    view: Option<&gtk4::TextView>,
    html_text: &[u8],
    doc_path: Option<&[u8]>,
    is_preview: bool,
    file_name: Option<&[u8]>,
    total_size: i64,
) {
    let out = html_parse(html_text, doc_path, is_preview, file_name, total_size);
    md_out_show(buffer, view, &out);
}

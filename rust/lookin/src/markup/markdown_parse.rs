//! Markdown parser (markup/markdown_parse.rs): the text, tags and
//! objects markdown_show() puts in a text view (md_out.rs). No widgets: runs
//! in a worker thread (pictures are read there too).
//!
//! A string is a byte slice and a position in it, a byte past its end reading as the NUL.
//! A backslash before a lead byte at the end of the text (invalid UTF-8)
//! ends the parse. The callers hand it valid UTF-8.

#![forbid(unsafe_code)]

use crate::core::untrusted_names::names_server;
use crate::gettext::tr;
use crate::markup::graphviz::graphviz_svg;
use crate::markup::markdown_table::markdown_table_split_row;
use crate::markup::md_out::*;
use crate::media::image_utils::{
    image_from_data_uri, image_from_file, image_local_file, pixbuf_from_bytes, FIT_IMAGE_MAX_WIDTH,
};
use gtk4::prelude::*;
use std::cell::RefCell;

/// The byte at i, 0 past the end
fn at(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

fn find(s: &[u8], from: usize, needle: &[u8]) -> Option<usize> {
    if from > s.len() {
        return None;
    }
    if needle.is_empty() {
        return Some(from);
    }
    s[from..].windows(needle.len()).position(|w| w == needle).map(|k| from + k)
}

fn find_byte(s: &[u8], from: usize, c: u8) -> Option<usize> {
    if from > s.len() {
        return None;
    }
    s[from..].iter().position(|&b| b == c).map(|k| from + k)
}

fn has_prefix(s: &[u8], i: usize, prefix: &[u8]) -> bool {
    i <= s.len() && s[i..].starts_with(prefix)
}

fn ascii_ncase_eq(s: &[u8], i: usize, prefix: &[u8]) -> bool {
    // g_ascii_strncasecmp(s + i, prefix, n) == 0
    (0..prefix.len()).all(|k| at(s, i + k).eq_ignore_ascii_case(&prefix[k]))
}

/// The character at i, whole (a multi-byte character is not cut), within s
fn char_len(s: &[u8], i: usize) -> usize {
    let n = match at(s, i) {
        0xC0..=0xDF => 2,
        0xE0..=0xEF => 3,
        0xF0..=0xF7 => 4,
        0xF8..=0xFB => 5,
        0xFC..=0xFD => 6,
        _ => 1,
    };
    n.min(s.len().saturating_sub(i)).max(1)
}

/// The output being built (one borrow at a time: the parser is
/// single-threaded)
#[derive(Clone, Copy)]
struct Out<'a>(&'a RefCell<Box<MdOut>>);

impl Out<'_> {
    fn with<R>(self, f: impl FnOnce(&mut MdOut) -> R) -> R {
        f(&mut self.0.borrow_mut())
    }

    fn offset(self) -> i32 {
        self.0.borrow().offset()
    }

    fn append(self, b: &[u8]) {
        self.with(|m| m.append(b));
    }

    fn tag_from(self, start: i32, tag: &str) {
        self.with(|m| m.tag_from(start, Some(tag.as_bytes())));
    }

    fn tagged(self, b: &[u8], tag: &str) {
        let start = self.offset();
        self.append(b);
        self.tag_from(start, tag);
    }

    fn link_from(self, start: i32, url: &[u8]) {
        self.with(|m| m.link_from(start, url));
    }

    fn display_math(self, tex: &[u8]) {
        self.with(|m| m.add_display_math(Some(tex)));
    }

    /// The last byte of the text
    fn last_byte(self) -> Option<u8> {
        self.0.borrow().text.last().copied()
    }

    /// A link's text, recorded with its url
    fn append_link(self, text: &[u8], url: &[u8]) {
        let start = self.offset();
        self.append(text);
        self.tag_from(start, "md_link");
        self.link_from(start, url);
    }
}

/// The file a picture's url names: a path (absolute or from doc_dir) or a
/// file: URI. %-escapes and a ?query or #fragment (GitHub's "?raw=true")
/// are dropped when the url as written names no file. NULL if none.
fn image_path(url: &[u8], doc_dir: Option<&[u8]>) -> Option<Vec<u8>> {
    if url.starts_with(b"data:") {
        return None;
    }
    if url.starts_with(b"file:") {
        return crate::glib::filename_from_uri(url).filter(|path| !names_server(path));
    }
    if find(url, 0, b"://").is_some() {
        return None; // remote pictures are never fetched
    }
    let mut plain: Vec<u8> = crate::glib::until_nul(url).to_vec();
    for _attempt in 0..2 {
        if names_server(&plain) {
            return None;
        }
        let path = if crate::glib::path_is_absolute(&plain) {
            Some(plain.clone())
        } else {
            doc_dir.map(|dir| crate::glib::build_filename(dir, &plain))
        };
        // A copy for a remote machine's file
        if let Some(local) = path.and_then(|p| image_local_file(&p)) {
            return Some(local);
        }
        let cut = plain.iter().position(|&c| c == b'?' || c == b'#').unwrap_or(plain.len());
        plain.truncate(cut);
        match crate::glib::uri_unescape(&plain) {
            Some(u) => plain = u,
            None => break,
        }
    }
    None
}

impl Out<'_> {
    /// ![alt](url) or <img>: the picture (read now), at most max_width pixels
    /// wide, else its alt text with a glyph
    fn append_image(self, alt: &[u8], url: &[u8], doc_dir: Option<&[u8]>, max_width: i32) {
        // Natural size, shrunk to the view width (VS Code)
        let pix = image_from_data_uri(url, max_width)
            .or_else(|| image_path(url, doc_dir).and_then(|path| image_from_file(&path, max_width)));
        if let Some(pix) = pix {
            self.with(|m| m.add_image(pix.upcast_ref()));
            return;
        }
        let start = self.offset();
        self.with(|m| m.add_glyph(Some(b"image"), None));
        let mut placeholder = Vec::with_capacity(alt.len() + 2);
        placeholder.push(b'[');
        placeholder.extend_from_slice(alt);
        placeholder.push(b']');
        self.append(&placeholder);
        self.tag_from(start, "md_image");
    }
}

/// The ']' closing a link label starting at p (after its '['), brackets
/// inside it balanced ("[![badge](b.svg)](url)"), or None
fn find_label_end(s: &[u8], mut p: usize) -> Option<usize> {
    let mut depth = 0;
    while at(s, p) != 0 {
        let c = s[p];
        if c == b'\\' && at(s, p + 1) != 0 {
            p += 1;
        } else if c == b'[' {
            depth += 1;
        } else if c == b']' {
            if depth == 0 {
                return Some(p);
            }
            depth -= 1;
        }
        p += 1;
    }
    None
}

/// The ')' closing a link destination starting at p (after its '('):
/// parentheses inside it balanced, a <url> or a "title" may hold any, or None
fn find_dest_end(s: &[u8], mut p: usize) -> Option<usize> {
    if at(s, p) == b'<' {
        p = find_byte(s, p, b'>')?;
    }
    let mut depth = 0;
    let mut quote = 0u8;
    while at(s, p) != 0 {
        let c = s[p];
        if quote != 0 {
            if c == quote {
                quote = 0;
            }
        } else if c == b'\\' && at(s, p + 1) != 0 {
            p += 1;
        } else if (c == b'"' || c == b'\'') && p > 0 && crate::glib::is_space(s[p - 1]) {
            quote = c;
        } else if c == b'(' {
            depth += 1;
        } else if c == b')' {
            if depth == 0 {
                return Some(p);
            }
            depth -= 1;
        }
        p += 1;
    }
    None
}

/// The url of a link destination: without <> and without its title
fn dest_url(dest: &[u8]) -> Vec<u8> {
    let s = crate::glib::strip(dest);
    if at(s, 0) == b'<' {
        let rest = &s[1..];
        return match find_byte(s, 0, b'>') {
            Some(gt) => s[1..gt].to_vec(),
            None => rest.to_vec(),
        };
    }
    let cut = s.iter().position(|&c| c == b' ' || c == b'\t' || c == b'\n').unwrap_or(s.len());
    s[..cut].to_vec()
}

/// The value of attribute name in the HTML tag s[tag..tag + len], or None
fn html_attr(s: &[u8], tag: usize, len: usize, name: &[u8]) -> Option<Vec<u8>> {
    let n = name.len();
    let end_tag = tag + len;
    let mut p = tag;
    while p + n < end_tag {
        if !crate::glib::is_space(at(s, p)) || !ascii_ncase_eq(s, p + 1, name) {
            p += 1;
            continue;
        }
        let mut v = p + 1 + n;
        while at(s, v) == b' ' {
            v += 1;
        }
        if at(s, v) != b'=' {
            p += 1;
            continue;
        }
        v += 1;
        while at(s, v) == b' ' {
            v += 1;
        }
        let q = at(s, v);
        let end;
        if q == b'"' || q == b'\'' {
            let limit = end_tag.min(s.len());
            end = if v < limit { s[v + 1..limit].iter().position(|&c| c == q).map(|k| v + 1 + k) } else { None };
            v += 1;
        } else {
            let mut e = v;
            while e < end_tag && !crate::glib::is_space(at(s, e)) && at(s, e) != b'>' && at(s, e) != b'/' {
                e += 1;
            }
            end = Some(e);
        }
        return end.map(|e| s[v..e].to_vec());
    }
    None
}

impl Out<'_> {
    /// <img src="..." alt="..." width="..."> of len bytes at tag
    fn append_html_image(self, s: &[u8], tag: usize, len: usize, doc_dir: Option<&[u8]>) {
        let Some(src) = html_attr(s, tag, len, b"src") else { return };
        let alt = html_attr(s, tag, len, b"alt");
        let width = html_attr(s, tag, len, b"width");
        let mut max_width = FIT_IMAGE_MAX_WIDTH;
        if let Some(width) = width.as_ref() {
            if !width.contains(&b'%') {
                let (w, _) = crate::glib::ascii_strtoll(width);
                if w > 0 {
                    max_width = w.min(FIT_IMAGE_MAX_WIDTH as i64) as i32;
                }
            }
        }
        let url = crate::glib::strip(&src);
        self.append_image(alt.as_deref().unwrap_or(url), url, doc_dir, max_width);
    }

    /// inner rendered with tag over it
    fn append_inline_tagged(self, inner: &[u8], tag: &str, doc_dir: Option<&[u8]>) {
        let start = self.offset();
        self.append_inline(inner, doc_dir);
        self.tag_from(start, tag);
    }
}

const ENTITIES: [(&[u8], &[u8]); 6] =
    [(b"&quot;", b"\""), (b"&amp;", b"&"), (b"&lt;", b"<"), (b"&gt;", b">"), (b"&nbsp;", b" "), (b"&#39;", b"'")];

/// Math environments that may stand outside $$ (as MathJax takes them)
const MATH_ENVS: [&[u8]; 23] = [
    b"equation",
    b"equation*",
    b"align",
    b"align*",
    b"aligned",
    b"gather",
    b"gather*",
    b"gathered",
    b"multline",
    b"multline*",
    b"eqnarray",
    b"eqnarray*",
    b"split",
    b"alignat",
    b"alignat*",
    b"cases",
    b"matrix",
    b"pmatrix",
    b"bmatrix",
    b"Bmatrix",
    b"vmatrix",
    b"Vmatrix",
    b"displaymath",
];

/// The math environment \begin{...} at p, or None
fn math_env_at(s: &[u8], p: usize) -> Option<&'static [u8]> {
    if !has_prefix(s, p, b"\\begin{") {
        return None;
    }
    MATH_ENVS.iter().copied().find(|env| has_prefix(s, p + 7, env) && at(s, p + 7 + env.len()) == b'}')
}

fn is_blank(s: &[u8]) -> bool {
    s.iter().all(|&c| crate::glib::is_space(c))
}

/// The first close at or after p that is not escaped (\$), or None
fn find_close(s: &[u8], p: usize, close: &[u8]) -> Option<usize> {
    let mut q = find(s, p, close);
    while let Some(qi) = q {
        let mut backslashes = 0;
        let mut b = qi;
        while b > p && s[b - 1] == b'\\' {
            backslashes += 1;
            b -= 1;
        }
        if backslashes % 2 == 0 || close[0] == b'\\' {
            return Some(qi);
        }
        q = find(s, qi + 1, close);
    }
    None
}

/// A formula at p: $...$, $$...$$, \(...\), \[...\] or a math environment:
/// its TeX, where it ends, whether it is a display form. $ needs a
/// non-space after it, its closing $ a non-space before and no digit after
/// ("from $5 to $10" is text).
fn find_math(s: &[u8], p: usize) -> Option<(Vec<u8>, usize, bool)> {
    let start;
    let close;
    let close_len;
    let display;
    let env = math_env_at(s, p);
    if at(s, p) == b'$' && at(s, p + 1) == b'$' {
        start = p + 2;
        close = find_close(s, start, b"$$");
        close_len = 2;
        display = true;
    } else if at(s, p) == b'$' {
        if at(s, p + 1) == 0 || crate::glib::is_space(at(s, p + 1)) {
            return None;
        }
        start = p + 1;
        let mut c = find_close(s, start, b"$");
        while let Some(ci) = c {
            if !crate::glib::is_space(s[ci - 1]) && !at(s, ci + 1).is_ascii_digit() && at(s, ci + 1) != b'$' {
                break;
            }
            c = find_close(s, ci + 1, b"$");
        }
        // Not across inline code ("$PATH and `$x`")
        if let Some(ci) = c {
            if ci >= start && s[start..ci].contains(&b'`') {
                return None;
            }
        }
        close = c;
        close_len = 1;
        display = false;
    } else if at(s, p) == b'\\' && (at(s, p + 1) == b'(' || at(s, p + 1) == b'[') {
        start = p + 2;
        close = find_close(s, start, if at(s, p + 1) == b'(' { b"\\)" } else { b"\\]" });
        close_len = 2;
        display = at(s, p + 1) == b'[';
    } else {
        let env = env?;
        let mut end_tag = b"\\end{".to_vec();
        end_tag.extend_from_slice(env);
        end_tag.push(b'}');
        start = p;
        close = find(s, p, &end_tag).map(|f| f + end_tag.len());
        close_len = 0;
        display = true;
    }
    let close = close?;
    if close < start {
        return None;
    }
    let inner = &s[start..close];
    if is_blank(inner) {
        // nothing between the delimiters: text
        return None;
    }
    Some((inner.to_vec(), close + close_len, display))
}

impl Out<'_> {
    /// The struck, bold or italic text at p: the place after it
    fn append_emphasis(self, s: &[u8], p: usize, doc_dir: Option<&[u8]>) -> Option<usize> {
        let c = s[p];
        let c1 = at(s, p + 1);
        // Strikethrough: ~~text~~
        if c == b'~' && c1 == b'~' {
            if let Some(strike_end) = find(s, p + 2, b"~~") {
                self.append_inline_tagged(&s[p + 2..strike_end], "md_strike", doc_dir);
                return Some(strike_end + 2);
            }
        }

        // Bold + Italic: ***text*** or ___text___
        if has_prefix(s, p, b"***") || has_prefix(s, p, b"___") {
            let delim: &[u8] = if c == b'*' { b"***" } else { b"___" };
            if let Some(bi_end) = find(s, p + 3, delim) {
                self.append_inline_tagged(&s[p + 3..bi_end], "md_bold_italic", doc_dir);
                return Some(bi_end + 3);
            }
        }

        // Bold: **text** or __text__
        if has_prefix(s, p, b"**") || has_prefix(s, p, b"__") {
            let delim: &[u8] = if c == b'*' { b"**" } else { b"__" };
            if let Some(b_end) = find(s, p + 2, delim) {
                self.append_inline_tagged(&s[p + 2..b_end], "md_bold", doc_dir);
                return Some(b_end + 2);
            }
        }

        // Italic: *text* or _text_
        if c == b'*' || c == b'_' {
            let delim = c;
            // For underscore, ignore if in middle of word (e.g. snake_case)
            let skip = delim == b'_' && p > 0 && (s[p - 1].is_ascii_alphanumeric() || s[p - 1] == b'_');
            if !skip {
                if let Some(it_end) = find_byte(s, p + 1, delim) {
                    if it_end != p + 1 && (delim != b'_' || !at(s, it_end + 1).is_ascii_alphanumeric()) {
                        self.append_inline_tagged(&s[p + 1..it_end], "md_italic", doc_dir);
                        return Some(it_end + 1);
                    }
                }
            }
        }
        None
    }

    /// Inline formatting: emphasis, code, links, pictures, autolinks, entities, math
    fn append_inline(self, text: &[u8], doc_dir: Option<&[u8]>) {
        let s = text;
        let mut p = 0usize;
        while at(s, p) != 0 {
            let c = s[p];
            let c1 = at(s, p + 1);
            // Math: $x$, $$x$$, \(x\), \[x\], \begin{align}...\end{align}
            if c == b'$' || (c == b'\\' && (c1 == b'(' || c1 == b'[' || c1 == b'b')) {
                if let Some((tex, mut end, display)) = find_math(s, p) {
                    let ctex = crate::glib::until_nul(&tex);
                    if display {
                        self.with(|m| m.add_display_math(Some(ctex)));
                        while at(s, end) == b' ' {
                            end += 1;
                        }
                    } else {
                        self.with(|m| m.add_math(Some(ctex), false));
                    }
                    p = end;
                    continue;
                }
            }

            // Backslash escape
            if c == b'\\' && c1 != 0 {
                p += 1;
                let n = char_len(s, p);
                self.append(&s[p..p + n]);
                p += n;
                continue;
            }

            // Image: ![alt](url)
            if c == b'!' && c1 == b'[' {
                let alt_end = find_label_end(s, p + 2);
                let url_end = match alt_end {
                    Some(a) if at(s, a + 1) == b'(' => find_dest_end(s, a + 2),
                    _ => None,
                };
                if let (Some(alt_end), Some(url_end)) = (alt_end, url_end) {
                    let url = dest_url(&s[alt_end + 2..url_end]);
                    self.append_image(&s[p + 2..alt_end], &url, doc_dir, FIT_IMAGE_MAX_WIDTH);
                    p = url_end + 1;
                    continue;
                }
            }

            // Link: [label](url); the label may hold a picture (a badge)
            if c == b'[' {
                let label_end = find_label_end(s, p + 1);
                let url_end = match label_end {
                    Some(l) if at(s, l + 1) == b'(' => find_dest_end(s, l + 2),
                    _ => None,
                };
                if let (Some(label_end), Some(url_end)) = (label_end, url_end) {
                    let url = dest_url(&s[label_end + 2..url_end]);
                    if label_end == p + 1 {
                        self.append_link(&url, &url);
                    } else {
                        let start = self.offset();
                        self.append_inline(&s[p + 1..label_end], doc_dir);
                        self.tag_from(start, "md_link");
                        self.link_from(start, &url);
                    }
                    p = url_end + 1;
                    continue;
                }
            }

            // Inline code: `code` or ``code``
            if c == b'`' {
                let bcount = if c1 == b'`' { 2 } else { 1 };
                let code_start = p + bcount;
                let code_end = if bcount == 2 { find(s, code_start, b"``") } else { find_byte(s, code_start, b'`') };
                if let Some(code_end) = code_end {
                    let start = self.offset();
                    self.append(&s[code_start..code_end]);
                    self.tag_from(start, "md_inline_code");
                    p = code_end + bcount;
                    continue;
                }
            }

            if let Some(end) = self.append_emphasis(s, p, doc_dir) {
                p = end;
                continue;
            }

            // Autolink: <http://...> or <https://...>; <img>, <br>; other tags dropped
            if c == b'<' {
                if let Some(closing) = find_byte(s, p + 1, b'>') {
                    if has_prefix(s, p + 1, b"http://")
                        || has_prefix(s, p + 1, b"https://")
                        || has_prefix(s, p + 1, b"mailto:")
                    {
                        let url = &s[p + 1..closing];
                        self.append_link(url, url);
                    } else if ascii_ncase_eq(s, p, b"<img")
                        && (crate::glib::is_space(at(s, p + 4)) || at(s, p + 4) == b'/')
                    {
                        self.append_html_image(s, p, closing + 1 - p, doc_dir);
                    } else if ascii_ncase_eq(s, p, b"<br>")
                        || ascii_ncase_eq(s, p, b"<br/>")
                        || ascii_ncase_eq(s, p, b"<br />")
                    {
                        self.append(b"\n");
                    }
                    p = closing + 1;
                    continue;
                }
            }

            // HTML entities
            if c == b'&' {
                if let Some((entity, text)) = ENTITIES.iter().find(|(e, _)| has_prefix(s, p, e)) {
                    self.append(text);
                    p += entity.len();
                    continue;
                }
            }

            // Plain text up to the next special character
            let mut next = p;
            while next < s.len() && !b"\\![`~*_<&$".contains(&s[next]) {
                next += 1;
            }
            if next > p {
                self.append(&s[p..next]);
                p = next;
            } else {
                self.append(&s[p..p + 1]); // a special character starting nothing
                p += 1;
            }
        }
    }
}

fn is_hr_line(line: &[u8]) -> bool {
    let mut p = 0;
    while at(line, p) == b' ' || at(line, p) == b'\t' {
        p += 1;
    }
    let c = at(line, p);
    if c != b'-' && c != b'*' && c != b'_' {
        return false;
    }
    let mut count = 0;
    for &b in &line[p..] {
        if b == c {
            count += 1;
        } else if b != b' ' && b != b'\t' {
            return false;
        }
    }
    count >= 3
}

/// Lines that continue a paragraph: not blank and not the start of another block
fn is_paragraph_continuation(line: &[u8]) -> bool {
    let mut ti = 0;
    while at(line, ti) == b' ' {
        ti += 1;
    }
    let t = &line[ti..];
    let t0 = at(t, 0);
    if t0 == 0 || t0 == b'>' || t0 == b'|' || is_hr_line(line) || t.starts_with(b"```") || t.starts_with(b"~~~") {
        return false;
    }
    if t0 == b'#' {
        let mut n = 0;
        while at(t, n) == b'#' {
            n += 1;
        }
        if n <= 6 && (at(t, n) == b' ' || at(t, n) == 0) {
            return false;
        }
    }
    if (t0 == b'-' || t0 == b'*' || t0 == b'+') && at(t, 1) == b' ' {
        return false;
    }
    if t0 == b'=' || t0 == b'-' {
        let mut c = 0;
        while at(t, c) == t0 {
            c += 1;
        }
        while at(t, c) == b' ' {
            c += 1;
        }
        if at(t, c) == 0 {
            return false; // setext underline
        }
    }
    if t0.is_ascii_digit() {
        let mut d = 0;
        while at(t, d).is_ascii_digit() {
            d += 1;
        }
        if (at(t, d) == b'.' || at(t, d) == b')') && at(t, d + 1) == b' ' {
            return false;
        }
    }
    true
}

/// GitHub alert marker ("[!NOTE]"...) of a quote line: title, glyph (icons.rs) and tag
struct MdAlert {
    marker: &'static [u8],
    title: &'static [u8],
    glyph: &'static str,
    tag: &'static str,
}

const MD_ALERTS: [MdAlert; 5] = [
    MdAlert { marker: b"[!NOTE]", title: b"Note", glyph: "note", tag: "md_alert_note" },
    MdAlert { marker: b"[!TIP]", title: b"Tip", glyph: "tip", tag: "md_alert_tip" },
    MdAlert { marker: b"[!IMPORTANT]", title: b"Important", glyph: "important", tag: "md_alert_important" },
    MdAlert { marker: b"[!WARNING]", title: b"Warning", glyph: "warning", tag: "md_alert_warning" },
    MdAlert { marker: b"[!CAUTION]", title: b"Caution", glyph: "caution", tag: "md_alert_caution" },
];

/// The time that dot has for all the diagrams of a document
const DRAWING_MAX: std::time::Duration = std::time::Duration::from_secs(15);

/// Diagrams and math need a renderer (JavaScript, TeX): their source is
/// shown, with a label saying what it is
const SOURCE_LANGS: [&[u8]; 6] = [b"mermaid", b"plantuml", b"dot", b"graphviz", b"latex", b"tex"];

fn source_label(k: usize) -> String {
    match k {
        0 => tr("Mermaid diagram (source)"),
        1 => tr("PlantUML diagram (source)"),
        2 | 3 => tr("Graphviz diagram (source)"),
        4 => tr("Math (TeX source)"),
        _ => tr("TeX (source)"),
    }
}

/// Text of a list item: its first line plus the following continuation lines
/// (wrapped source lines, indented or lazy), joined with spaces like VS Code.
/// Advances *i to the last line used.
fn gather_item_text(lines: &[&[u8]], i: &mut usize, first: &[u8]) -> Vec<u8> {
    let mut text = first.to_vec();
    while *i + 1 < lines.len() && is_paragraph_continuation(lines[*i + 1]) {
        let next = lines[*i + 1];
        let skip = next.iter().position(|&c| c != b' ' && c != b'\t').unwrap_or(next.len());
        text.push(b' ');
        text.extend_from_slice(&next[skip..]);
        *i += 1;
    }
    text
}

struct Parser<'a> {
    out: Out<'a>,
    lines: Vec<&'a [u8]>,
    doc_dir: Option<&'a [u8]>,
    widget_tables: bool,
    prev_was_empty: bool,
    alert_tag: Option<&'static str>, // inside a GitHub alert: its colour tag
    last_was_li: bool,
    last_li_level: i32,
    last_li_is_ordered: bool,
}

fn skip_spaces(s: &[u8]) -> &[u8] {
    let n = s.iter().position(|&c| c != b' ').unwrap_or(s.len());
    &s[n..]
}

impl Parser<'_> {
    /// Fenced code block from line i: a padded panel, highlighted like the
    /// editor. Returns the closing fence line.
    fn parse_fence(&mut self, i: usize, trim: &[u8]) -> usize {
        let out = self.out;
        let fence = trim[0];
        let mut fence_len = 0;
        while at(trim, fence_len) == fence {
            fence_len += 1;
        }
        let info = skip_spaces(&trim[fence_len..]);

        let mut code: Vec<u8> = Vec::new();
        let mut j = i + 1;
        while j < self.lines.len() {
            let t = skip_spaces(self.lines[j]);
            let mut count = 0;
            while at(t, count) == fence {
                count += 1;
            }
            if count >= fence_len {
                break;
            }
            code.extend_from_slice(self.lines[j]);
            code.push(b'\n');
            j += 1;
        }
        // ```math (GitHub, GitLab) and ```katex: a display formula
        let word = info.iter().position(|&c| c == b' ' || c == b'\t' || c == b'{').unwrap_or(info.len());
        if (word == 4 && ascii_ncase_eq(info, 0, b"math")) || (word == 5 && ascii_ncase_eq(info, 0, b"katex")) {
            if !is_blank(&code) {
                out.display_math(&code);
            }
            return j;
        }
        // A diagram that dot can draw, else its source
        if [&b"dot"[..], b"graphviz"].contains(&&info[..word].to_ascii_lowercase()[..]) {
            // Once the diagrams of the document took long, the rest as source
            let before = std::time::Instant::now();
            let svg = if out.with(|m| m.drawing) < DRAWING_MAX { graphviz_svg(&code) } else { None };
            out.with(|m| m.drawing += before.elapsed());
            if let Some(pix) = svg.and_then(|svg| pixbuf_from_bytes(&svg, FIT_IMAGE_MAX_WIDTH)) {
                out.with(|m| {
                    m.mark_source(i as i32);
                    m.add_image(pix.upcast_ref());
                });
                out.append(b"\n");
                return j;
            }
        }
        // Space between the text and the panel, above and below
        out.tagged(b"\n", "md_block_gap");
        for (k, lang) in SOURCE_LANGS.iter().enumerate() {
            let n = lang.len();
            if ascii_ncase_eq(info, 0, lang) && !at(info, n).is_ascii_alphanumeric() {
                let mut label = source_label(k).into_bytes();
                label.push(b'\n');
                out.tagged(&label, "md_code_label");
                break;
            }
        }
        out.tagged(b" \n", "md_code_pad");
        let code_start = out.offset();
        // Each code line is a line of the panel
        let mut line = i + 1;
        let mut c = 0;
        while c < code.len() {
            out.with(|m| m.mark_source(line as i32));
            let len = match find_byte(&code, c, b'\n') {
                Some(nl) => nl - c + 1,
                None => code.len() - c,
            };
            out.append(&code[c..c + len]);
            c += len;
            line += 1;
        }
        out.tag_from(code_start, "md_code_block");
        out.with(|m| m.add_code(code_start, Some(&code), Some(info)));
        out.tagged(b" \n", "md_code_pad");
        out.tagged(b"\n", "md_block_gap");
        j
    }

    /// A display formula from line i ($$ ... $$, \[ ... \], a math
    /// environment) standing alone on its lines: shown centred. Returns its
    /// last line, or None when the lines are not one (then they are a
    /// paragraph).
    fn parse_display_math(&mut self, i: usize, trim: &[u8]) -> Option<usize> {
        const MAX_MATH_LINES: usize = 200;
        let mut text = trim.to_vec();
        let mut last = None;
        let mut j = i;
        while j < self.lines.len() && j < i + MAX_MATH_LINES {
            if j > i {
                if is_blank(self.lines[j]) {
                    break;
                }
                text.push(b'\n');
                text.extend_from_slice(self.lines[j]);
            }
            if let Some((tex, end, display)) = find_math(&text, 0) {
                if display && is_blank(&text[end.min(text.len())..]) {
                    self.out.display_math(&tex);
                    last = Some(j);
                }
                break;
            }
            j += 1;
        }
        last
    }

    /// text rendered inline, then a line break, all with tag; h1/h2 get a rule under
    fn append_heading(&mut self, text: &[u8], level: usize) {
        let tag = format!("md_h{level}");
        let start = self.out.offset();
        self.out.append_inline(text, self.doc_dir);
        self.out.append(b"\n");
        self.out.tag_from(start, &tag);
        if level <= 2 {
            self.out.tagged(b" \n", "md_rule"); // VS Code: border under h1/h2
        }
    }

    /// Quote line (tinted panel with a bar) or GitHub alert title
    fn parse_quote(&mut self, trim: &[u8]) {
        let out = self.out;
        let q_text = skip_spaces(&trim[1..]);
        let mut alert = None;
        for a in MD_ALERTS.iter() {
            if q_text.starts_with(a.marker) {
                alert = Some(a);
            }
        }
        let start = out.offset();
        if let Some(alert) = alert {
            self.alert_tag = Some(alert.tag);
            out.tagged("▌ ".as_bytes(), alert.tag);
            out.with(|m| m.add_glyph(Some(alert.glyph.as_bytes()), Some(alert.tag.as_bytes())));
            let mut title = alert.title.to_vec();
            title.push(b'\n');
            out.tagged(&title, alert.tag);
        } else {
            // An alert's text keeps the normal colour: only the bar is coloured
            out.tagged("▌ ".as_bytes(), self.alert_tag.unwrap_or("md_quote_bar"));
            out.append_inline(q_text, self.doc_dir);
            out.append(b"\n");
        }
        out.tag_from(start, "md_quote");
    }

    /// Table from line i (header and separator rows checked). Returns its last line.
    fn parse_table(&mut self, mut i: usize) -> usize {
        let mut rows = Vec::new();
        let row = |line: &[u8]| markdown_table_split_row(line);
        rows.push(row(self.lines[i])); // header
        let aligns = row(self.lines[i + 1]);
        i += 2; // skip header and separator row
        while i < self.lines.len() {
            let r = skip_spaces(self.lines[i]);
            if at(r, 0) != b'|' {
                break;
            }
            rows.push(row(self.lines[i]));
            i += 1;
        }
        let max_cols = rows.iter().map(|r| r.len() as u32).max().unwrap_or(0);
        if max_cols == 0 {
        } else if self.widget_tables {
            self.out.with(|m| m.add_table(rows, aligns, max_cols));
        } else {
            self.out.with(|m| m.append_table_text(&mut rows, max_cols));
        }
        i - 1
    }

    /// A list item: its marker (with marker_tag) and its text, the line with
    /// line_tag (hanging indent of its kind and level)
    fn append_item(&mut self, i: &mut usize, marker: &[u8], marker_tag: &str, text: &[u8], line_tag: &str) {
        let out = self.out;
        let start = out.offset();
        out.tagged(marker, marker_tag);
        let item_text = gather_item_text(&self.lines, i, text);
        out.append_inline(&item_text, self.doc_dir);
        out.tag_from(start, line_tag);
        out.append(b"\n");
        self.prev_was_empty = false;
        self.last_was_li = true;
    }

    /// List items of line i; false if it is none
    fn parse_list_item(&mut self, i: &mut usize, line: &'_ [u8]) -> bool {
        let mut leading_spaces = 0usize;
        while at(line, leading_spaces) == b' ' {
            leading_spaces += 1;
        }
        let item = &line[leading_spaces..];
        let level = (leading_spaces as i32 / 2).min(7);
        let i0 = at(item, 0);

        // Task list item: - [ ] todo, - [x] done, - [/] or - [-] running
        if (i0 == b'-' || i0 == b'*' || i0 == b'+')
            && at(item, 1) == b' '
            && at(item, 2) == b'['
            && at(item, 3) != 0
            && b" xX/-".contains(&at(item, 3))
            && at(item, 4) == b']'
            && at(item, 5) == b' '
        {
            let done = at(item, 3) == b'x' || at(item, 3) == b'X';
            let running = at(item, 3) == b'/' || at(item, 3) == b'-';
            let line_tag = format!("md_li_task_d{level}");
            let marker: &str = if done {
                "☑\t"
            } else if running {
                "◧\t"
            } else {
                "☐\t"
            };
            let marker_tag = if done {
                "md_list_task_done"
            } else if running {
                "md_list_task_running"
            } else {
                "md_list_task_todo"
            };
            self.append_item(i, marker.as_bytes(), marker_tag, &item[6..], &line_tag);
            self.last_li_level = level;
            self.last_li_is_ordered = false;
            return true;
        }

        // Unordered list item: - , * , + (the tab after the disc is untagged)
        if (i0 == b'-' || i0 == b'*' || i0 == b'+') && at(item, 1) == b' ' {
            let bullet: &str = if level % 3 == 0 {
                "●"
            } else if level % 3 == 1 {
                "○"
            } else {
                "■"
            };
            let line_tag = format!("md_li_ul_d{level}");
            let out = self.out;
            let start = out.offset();
            out.tagged(bullet.as_bytes(), "md_list_disc");
            out.append(b"\t");
            let item_text = gather_item_text(&self.lines, i, &item[2..]);
            out.append_inline(&item_text, self.doc_dir);
            out.tag_from(start, &line_tag);
            out.append(b"\n");
            self.prev_was_empty = false;
            self.last_was_li = true;
            self.last_li_level = level;
            self.last_li_is_ordered = false;
            return true;
        }

        // Ordered list item: 1. , 2. , etc.
        if i0.is_ascii_digit() {
            let mut odot = 0;
            while at(item, odot).is_ascii_digit() {
                odot += 1;
            }
            if (at(item, odot) == b'.' || at(item, odot) == b')') && at(item, odot + 1) == b' ' {
                let mut num = item[..odot + 1].to_vec();
                num.push(b'\t');
                let line_tag = format!("md_li_ol_d{level}");
                self.append_item(i, &num, "md_list_bullet", &item[odot + 2..], &line_tag);
                self.last_li_level = level;
                self.last_li_is_ordered = true;
                return true;
            }
        }

        // Indented continuation paragraph of a list item
        if self.last_was_li && leading_spaces >= 2 && i0 != 0 {
            let line_tag =
                format!("md_li_p_{}_d{}", if self.last_li_is_ordered { "ol" } else { "ul" }, self.last_li_level);
            let start = self.out.offset();
            self.out.append_inline(item, self.doc_dir);
            self.out.tag_from(start, &line_tag);
            self.out.append(b"\n");
            self.prev_was_empty = false;
            return true;
        }
        false
    }

    /// Paragraph from line i: consecutive source lines join into one wrapped
    /// paragraph (like VS Code); a line ending with two spaces or a backslash
    /// breaks. Returns its last line.
    fn parse_paragraph(&mut self, i: usize) -> usize {
        let mut para: Vec<u8> = Vec::new();
        let mut j = i;
        loop {
            let ln = skip_spaces(self.lines[j]);
            let mut len = ln.len();
            let hard = (len >= 2 && ln[len - 1] == b' ' && ln[len - 2] == b' ') || (len >= 1 && ln[len - 1] == b'\\');
            while len > 0 && (ln[len - 1] == b' ' || (hard && ln[len - 1] == b'\\')) {
                len -= 1;
            }
            para.extend_from_slice(&ln[..len]);
            if j + 1 >= self.lines.len() || !is_paragraph_continuation(self.lines[j + 1]) {
                break;
            }
            para.push(if hard { b'\n' } else { b' ' });
            j += 1;
        }
        self.out.append_inline(&para, self.doc_dir);
        // A display formula at the end already ended the line
        if self.out.last_byte() != Some(b'\n') {
            self.out.append(b"\n");
        }
        j
    }

    /// true if line i starts a table (a header row, then a separator row)
    fn is_table_start(&self, i: usize, trim: &[u8]) -> bool {
        if at(trim, 0) != b'|' || i + 1 >= self.lines.len() || !self.lines[i + 1].contains(&b'|') {
            return false;
        }
        let sep = skip_spaces(self.lines[i + 1]);
        let dashes = sep.iter().filter(|&&c| c == b'-').count();
        at(sep, 0) == b'|' && dashes >= 3
    }
}

/// doc_path: the Markdown file (relative pictures), or NULL. is_preview: the
/// text stops before the end of the file (a banner says so, with file_name
/// and total_size). widget_tables: tables as objects (grid widgets when
/// shown); false: text tables with box-drawing borders.
///
/// Each string is read up to a NUL.
pub fn markdown_parse(
    markdown_text: &[u8],
    doc_path: Option<&[u8]>,
    is_preview: bool,
    file_name: Option<&[u8]>,
    total_size: i64,
    widget_tables: bool,
) -> Box<MdOut> {
    let cell = RefCell::new(md_out_new());
    let out = Out(&cell);
    let doc_dir = doc_path.map(|p| crate::glib::dirname(crate::glib::until_nul(p)));
    if is_preview {
        let name: &[u8] = file_name.map_or(b"file", crate::glib::until_nul);
        let mut banner = b"  [ PREVIEW ] ".to_vec();
        banner.extend_from_slice(name);
        banner.extend_from_slice(format!(" ({total_size} bytes total) — Display truncated\n\n").as_bytes());
        out.tagged(&banner, "md_preview_banner");
    }

    let text: &[u8] = crate::glib::until_nul(markdown_text);
    // g_strsplit(): no line for an empty text
    let lines: Vec<&[u8]> = if text.is_empty() { Vec::new() } else { text.split(|&c| c == b'\n').collect() };
    let mut ps = Parser {
        out,
        lines,
        doc_dir: doc_dir.as_deref(),
        widget_tables,
        prev_was_empty: false,
        alert_tag: None,
        last_was_li: false,
        last_li_level: 0,
        last_li_is_ordered: false,
    };
    let num_lines = ps.lines.len();

    let mut i = 0usize;
    while i < num_lines {
        out.with(|m| m.mark_source(i as i32));
        let line = ps.lines[i];
        let trim = skip_spaces(line);

        if trim.starts_with(b"```") || trim.starts_with(b"~~~") {
            ps.last_was_li = false;
            ps.alert_tag = None;
            i = ps.parse_fence(i, trim); // closing fence (or end of text)
            ps.prev_was_empty = true; // the gap replaces the blank line that follows
            i += 1;
            continue;
        }

        if trim.starts_with(b"$$") || trim.starts_with(b"\\[") || math_env_at(trim, 0).is_some() {
            if let Some(last) = ps.parse_display_math(i, trim) {
                ps.last_was_li = false;
                ps.alert_tag = None;
                i = last;
                ps.prev_was_empty = false;
                i += 1;
                continue;
            }
        }

        // ATX headings: # through ######
        if at(trim, 0) == b'#' {
            let mut h_level = 0;
            while at(trim, h_level) == b'#' {
                h_level += 1;
            }
            if h_level <= 6 && (at(trim, h_level) == b' ' || at(trim, h_level) == 0) {
                ps.last_was_li = false;
                ps.alert_tag = None;
                let h_text = skip_spaces(&trim[h_level..]);
                let mut h_len = h_text.len();
                while h_len > 0 && (h_text[h_len - 1] == b' ' || h_text[h_len - 1] == b'#') {
                    h_len -= 1;
                }
                ps.append_heading(&h_text[..h_len], h_level);
                ps.prev_was_empty = false;
                i += 1;
                continue;
            }
        }

        if is_hr_line(line) {
            ps.last_was_li = false;
            ps.alert_tag = None;
            out.tagged(b"\n", "md_gap");
            out.tagged(b" \n", "md_hr");
            out.tagged(b"\n", "md_gap");
            ps.prev_was_empty = false;
            i += 1;
            continue;
        }

        if at(trim, 0) == b'>' {
            ps.last_was_li = false;
            ps.parse_quote(trim);
            ps.prev_was_empty = false;
            i += 1;
            continue;
        }
        ps.alert_tag = None;

        if ps.is_table_start(i, trim) {
            ps.last_was_li = false;
            i = ps.parse_table(i);
            ps.prev_was_empty = false;
            i += 1;
            continue;
        }

        if ps.parse_list_item(&mut i, line) {
            i += 1;
            continue;
        }

        // Setext heading: line followed by === or ---
        if at(trim, 0) != 0 && i + 1 < num_lines {
            let next_trim = skip_spaces(ps.lines[i + 1]);
            let h1 = at(next_trim, 0) == b'=' && at(next_trim, 1) == b'=';
            let h2 = at(next_trim, 0) == b'-' && at(next_trim, 1) == b'-' && !is_hr_line(next_trim);
            if h1 || h2 {
                ps.last_was_li = false;
                ps.append_heading(trim, if h1 { 1 } else { 2 });
                i += 1;
                ps.prev_was_empty = false;
                i += 1;
                continue;
            }
        }

        // Blank line
        if at(trim, 0) == 0 {
            if i > 0 && !ps.prev_was_empty {
                out.tagged(b"\n", "md_gap");
                ps.prev_was_empty = true;
            }
            i += 1;
            continue;
        }

        ps.last_was_li = false;
        i = ps.parse_paragraph(i);
        ps.prev_was_empty = false;
        i += 1;
    }
    out.tag_from(0, "md_body");
    drop(ps);
    cell.into_inner()
}

//! The diff of a commit or of a changed file in a text buffer
//! (git/git_diff_text.rs): cut to its first lines when huge, then laid
//! out line by line in the colours of the diff preview.

#![forbid(unsafe_code)]

use crate::gettext::ntr;
use crate::theme::text_tags::{text_tag_create, TagVal};
use gtk4::prelude::*;
use std::ffi::{c_uint, CStr};

pub const GIT_DIFF_MAX_LINES: c_uint = 5000;

/// text cut after max_lines lines, with a note of how many are left out
/// (text itself when it fits)
pub fn git_diff_text_cut(text: &[u8], max_lines: c_uint) -> Vec<u8> {
    let mut p = 0usize;
    for _ in 0..max_lines {
        match text[p..].iter().position(|&c| c == b'\n') {
            Some(i) => p += i + 1,
            None => return text.to_vec(),
        }
    }
    let mut rest = text[p..].iter().filter(|&&c| c == b'\n').count() as c_uint;
    if rest == 0 && p == text.len() {
        return text.to_vec();
    }
    rest = rest.max(1); // a last line without a line break
    let format = ntr("… %u more line not shown", "… %u more lines not shown", rest as u64);
    let more = crate::glib::printf_u(&format, &[rest]);
    [&text[..p], b"\n", &more, b"\n"].concat()
}

/// text_tag_create() with string properties (roles) and an int one
fn tag_create(buffer: &gtk4::TextBuffer, name: &CStr, strings: &[(&CStr, &CStr)], int: Option<(&CStr, i32)>) {
    let mut props: Vec<(&CStr, TagVal)> = strings.iter().map(|&(p, v)| (p, TagVal::S(v))).collect();
    if let Some((property, value)) = int {
        props.push((property, TagVal::I(value)));
    }
    text_tag_create(buffer, Some(name), false, &props);
}

/// The tags of the diff lines, once per buffer
fn ensure_tags(buffer: &gtk4::TextBuffer) {
    if buffer.tag_table().lookup("diff_add").is_some() {
        return;
    }
    // Same look as the diff preview (preview_doc_view.c)
    tag_create(
        buffer,
        c"diff_add",
        &[(c"foreground", c"@diff_added_fg"), (c"paragraph-background", c"@diff_added_bg")],
        None,
    );
    tag_create(
        buffer,
        c"diff_del",
        &[(c"foreground", c"@diff_removed_fg"), (c"paragraph-background", c"@diff_removed_bg")],
        None,
    );
    tag_create(
        buffer,
        c"diff_hunk",
        &[(c"foreground", c"@diff_hunk_fg"), (c"paragraph-background", c"@diff_hunk_bg")],
        None,
    );
    tag_create(
        buffer,
        c"diff_header",
        &[(c"foreground", c"@syn_function")],
        Some((c"weight", gtk4::pango::ffi::PANGO_WEIGHT_BOLD)),
    );
    tag_create(buffer, c"diff_dim", &[(c"foreground", c"@fg_subtle")], None);
}

/// Replace the text of buffer with raw, a patch as git prints it, in the
/// colours of the diff preview; the +/- lines before the first "diff --git"
/// (a commit message, the diffstat) stay plain
pub fn git_diff_text_show(buffer: &gtk4::TextBuffer, raw: &[u8]) {
    buffer.set_text("");
    if raw.is_empty() {
        return;
    }
    ensure_tags(buffer);

    let mut iter = buffer.end_iter();
    let mut in_diff = false; // +/- lines before the first diff are the message and stat
    for line in raw.split(|&c| c == b'\n') {
        let has = |prefix: &[u8]| line.starts_with(prefix);
        if has(b"diff --git") {
            in_diff = true;
        }
        let tag_name: Option<&str> = if has(b"commit ") || has(b"Author: ") || has(b"Date: ") {
            Some("diff_header")
        } else if has(b"diff --git") || has(b"index ") || has(b"--- ") || has(b"+++ ") {
            Some("diff_dim")
        } else if has(b"@@") {
            Some("diff_hunk")
        } else if in_diff && has(b"+") {
            Some("diff_add")
        } else if in_diff && has(b"-") {
            Some("diff_del")
        } else {
            None
        };
        let mut with_nl = String::from_utf8_lossy(line).into_owned();
        with_nl.push('\n');
        match tag_name {
            Some(tag) => buffer.insert_with_tags_by_name(&mut iter, &with_nl, &[tag]),
            None => buffer.insert(&mut iter, &with_nl),
        }
    }
}

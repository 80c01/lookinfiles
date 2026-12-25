//! Rich text parsed without widgets, shown in a text buffer
//! (markup/md_show.rs): one insertion of the text, the objects in place
//! of their U+FFFC characters (pictures fitted to view, glyphs, table
//! grids, formulas, code highlighted like the editor), then the tags by
//! range and the links (markdown_link).

#![forbid(unsafe_code)]

use crate::markup::markdown_link::{markdown_link_add, markdown_link_clear};
use crate::markup::markdown_table::markdown_table_insert_grid;
use crate::markup::math_paintable::math_paintable_new;
use crate::markup::md_out::MdObjectKind;
use crate::markup::md_out::{MdObject, MdOut};
use crate::media::inline_animation::inline_image;
use crate::theme::fonts::fonts_size;
use crate::theme::fonts::FontRole;
use crate::theme::icons::glyph_paintable_new;
use gtk4::prelude::*;

const PANGO_SCALE: i32 = gtk4::pango::SCALE;

#[cfg(have_gsv)]
mod gsv {
    use super::*;

    /// GtkSourceView language id of a code fence info string ("c", "py", "bash"...)
    fn code_language(info: &[u8]) -> Option<Vec<u8>> {
        let info = crate::glib::until_nul(info);
        if info.is_empty() {
            return None;
        }
        const ALIASES: [(&[u8], &[u8]); 20] = [
            (b"javascript", b"js"),
            (b"node", b"js"),
            (b"ts", b"typescript"),
            (b"py", b"python3"),
            (b"python", b"python3"),
            (b"bash", b"sh"),
            (b"shell", b"sh"),
            (b"zsh", b"sh"),
            (b"console", b"sh"),
            (b"yml", b"yaml"),
            (b"md", b"markdown"),
            (b"c++", b"cpp"),
            (b"cs", b"c-sharp"),
            (b"csharp", b"c-sharp"),
            (b"rs", b"rust"),
            (b"golang", b"go"),
            (b"rb", b"ruby"),
            (b"kt", b"kotlin"),
            (b"htm", b"html"),
            (b"patch", b"diff"),
        ];
        let word = &info[..info.iter().position(|&c| c == b' ' || c == b'\t' || c == b'{').unwrap_or(info.len())];
        let mut id = word.to_ascii_lowercase();
        if let Some((_, to)) = ALIASES.iter().find(|(alias, _)| *alias == id.as_slice()) {
            id = to.to_vec();
        }
        Some(id)
    }

    /// Colour a code block inserted at `start` (offset in buffer) like the
    /// editor: highlight a scratch GtkSourceBuffer with the Dark+ scheme and
    /// copy its colours as tags ("md_hl_RRGGBB[bi]")
    pub fn highlight_code(buffer: &gtk4::TextBuffer, start: i32, code: Option<&[u8]>, info: Option<&[u8]>) {
        let Some(id) = info.and_then(code_language) else { return };
        let Some(sb) = crate::theme::text_style::highlighted_code_buffer(&id, code.unwrap_or_default()) else {
            return;
        };
        let (mut it, end) = sb.bounds();
        let table = buffer.tag_table();
        while it != end {
            let mut next = it;
            if !next.forward_to_tag_toggle(None::<&gtk4::TextTag>) {
                next = end;
            }
            let mut fg = None;
            let (mut bold, mut italic) = (false, false);
            for tag in it.tags() {
                // ascending priority
                if tag.is_foreground_set() {
                    if let Some(rgba) = tag.foreground_rgba() {
                        fg = Some(rgba);
                    }
                }
                if tag.is_weight_set() {
                    bold = tag.weight() >= 600; // PANGO_WEIGHT_SEMIBOLD
                }
                if tag.is_style_set() {
                    italic = tag.style() == gtk4::pango::Style::Italic;
                }
            }
            if let Some(fg) = fg {
                let name = format!(
                    "md_hl_{:02x}{:02x}{:02x}{}{}",
                    (fg.red() as f64 * 255.0 + 0.5) as u32,
                    (fg.green() as f64 * 255.0 + 0.5) as u32,
                    (fg.blue() as f64 * 255.0 + 0.5) as u32,
                    if bold { "b" } else { "" },
                    if italic { "i" } else { "" }
                );
                if table.lookup(&name).is_none() {
                    let style = if italic { gtk4::pango::Style::Italic } else { gtk4::pango::Style::Normal };
                    buffer.create_tag(
                        Some(&name),
                        &[
                            ("foreground-rgba", &fg),
                            ("weight", &{
                                if bold {
                                    700
                                } else {
                                    400
                                }
                            }),
                            ("style", &style),
                        ],
                    );
                }
                let a = buffer.iter_at_offset(start + it.offset());
                let b = buffer.iter_at_offset(start + next.offset());
                buffer.apply_tag_by_name(&name, &a, &b);
            }
            it = next;
        }
    }
}

/// A formula at at (moved after it), lowered so that its baseline meets the text's
fn insert_math(buffer: &gtk4::TextBuffer, view: Option<&gtk4::TextView>, at: &mut gtk4::TextIter, o: &MdObject) {
    let pc = view.map(|v| v.pango_context());
    let tex = o.text.as_deref().unwrap_or_default();
    let (math, descent) = math_paintable_new(pc.as_ref(), tex, o.name.is_some(), fonts_size(FontRole::Ui) as f64);
    let offset = at.offset();
    buffer.insert_paintable(at, &math);
    if descent <= 0 {
        return;
    }
    let name = format!("md_math_rise_{descent}");
    let tag = buffer
        .tag_table()
        .lookup(&name)
        .or_else(|| buffer.create_tag(Some(&name), &[("rise", &(-descent * PANGO_SCALE))]));
    if let Some(tag) = tag {
        let start = buffer.iter_at_offset(offset);
        buffer.apply_tag(&tag, &start, at);
    }
}

/// Show the object o (its U+FFFC already in the text, except code)
fn show_object(buffer: &gtk4::TextBuffer, view: Option<&gtk4::TextView>, o: &MdObject) {
    if o.kind == MdObjectKind::Code {
        #[cfg(have_gsv)]
        gsv::highlight_code(buffer, o.offset, o.text.as_deref(), o.name.as_deref());
        return;
    }
    let mut at = buffer.iter_at_offset(o.offset);
    let mut after = at;
    after.forward_char();
    buffer.delete(&mut at, &mut after);
    match o.kind {
        MdObjectKind::Image => {
            if let Some(pix) = o.image.as_ref().and_then(|i| i.downcast_ref::<gtk4::gdk_pixbuf::Pixbuf>()) {
                buffer.insert_paintable(&mut at, &inline_image(pix, view));
            }
        }
        MdObjectKind::Glyph => buffer.insert_paintable(&mut at, &glyph_paintable_new(o.name.as_deref())),
        MdObjectKind::Table => {
            if let Some(view) = view {
                markdown_table_insert_grid(buffer, view, &mut at, &o.rows, &o.aligns, o.cols);
            }
        }
        MdObjectKind::Math => insert_math(buffer, view, &mut at, o),
        _ => {}
    }
}

/// Show md in buffer; view may be None (no table objects then, pictures at
/// natural size). The tags must exist in the buffer's tag table.
pub fn md_out_show(buffer: &gtk4::TextBuffer, view: Option<&gtk4::TextView>, md: &MdOut) {
    markdown_link_clear(buffer);
    // Invalid UTF-8 is refused by GTK: the buffer is left empty
    buffer.set_text(std::str::from_utf8(&md.text).unwrap_or(""));
    for o in &md.objects {
        show_object(buffer, view, o);
    }
    // Tags by name, looked up once per name
    let table = buffer.tag_table();
    let mut last_name: Option<&'static std::ffi::CStr> = None;
    let mut last_tag: Option<gtk4::TextTag> = None;
    for span in &md.spans {
        if !last_name.is_some_and(|n| std::ptr::eq(n, span.tag)) {
            last_name = Some(span.tag); // interned
            last_tag = span.tag.to_str().ok().and_then(|n| table.lookup(n));
        }
        if let Some(tag) = &last_tag {
            let a = buffer.iter_at_offset(span.start);
            let b = buffer.iter_at_offset(span.end);
            buffer.apply_tag(tag, &a, &b);
        }
    }
    for link in &md.links {
        let (a, b) = (buffer.iter_at_offset(link.start), buffer.iter_at_offset(link.end));
        markdown_link_add(buffer, &a, &b, &link.url);
    }
}

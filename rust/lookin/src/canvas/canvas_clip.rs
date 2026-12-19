//! Copy, cut, paste and duplicate the selected blocks of the Canvas page
//! (canvas/canvas_clip.rs). The clipboard holds the blocks (their
//! page.xml, with the note they come from, so pictures follow into another
//! note) and their text as Markdown for other applications; a picture in
//! the clipboard pastes as a picture block.

#![forbid(unsafe_code)]

use crate::canvas::canvas_doc::CanvasDoc;
use crate::canvas::canvas_media::{canvas_media_clipboard_has_picture, canvas_media_clipboard_has_text,
                                  canvas_media_save_texture};
use crate::canvas::canvas_page::{canvas_page_add_copies, canvas_page_new_picture, canvas_page_new_text_box,
                                 canvas_page_of, canvas_page_remove_selected, canvas_page_selected_doc};
use crate::canvas::canvas_page_private::*;
use gtk4 as gtk;
use gtk4::gdk;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};
use std::rc::Rc;

const CLIP_MIME: &str = "application/x-lookinfiles-canvas";
const COPY_OFFSET: c_int = 16; // a duplicate, or blocks pasted away from the pointer

fn warn(message: &str) {
    glib::g_log!(glib::LogLevel::Warning, "{}", message);
}

/// Top-left corner of the blocks of doc
fn doc_origin(doc: &CanvasDoc) -> (c_int, c_int) {
    doc.blocks.iter().fold((c_int::MAX, c_int::MAX), |(x, y), b| (x.min(b.x), y.min(b.y)))
}

/// Ctrl+D: copies of the selected blocks, a little lower right, selected
pub fn canvas_clip_duplicate(p: &CanvasPage) {
    let Some(dir) = p.dir() else {
        return;
    };
    let doc = canvas_page_selected_doc(p);
    canvas_page_add_copies(p, &doc, COPY_OFFSET, COPY_OFFSET, Some(&dir));
}

/// Ctrl+C / Ctrl+X: the selected blocks to the clipboard (cut: then
/// deleted); false when nothing is selected
pub fn canvas_clip_copy(p: &CanvasPage, cut: bool) -> bool {
    let Some(dir) = p.dir() else {
        return false;
    };
    let doc = canvas_page_selected_doc(p);
    if doc.blocks.is_empty() {
        return false;
    }
    // The note directory on the first line, then the blocks
    let data = [&crate::glib::path_bytes(&dir)[..], b"\n", doc.to_xml().as_bytes()].concat();
    let providers = [gdk::ContentProvider::for_bytes(CLIP_MIME, &glib::Bytes::from_owned(data)),
                     gdk::ContentProvider::for_value(&doc.to_markdown("").to_value())];
    let provider = gdk::ContentProvider::new_union(&providers);
    let _ = p.surface().clipboard().set_content(Some(&provider));
    if cut {
        canvas_page_remove_selected(p);
    }
    true
}

/// The page of root, if it still shows the note of generation
fn page_still(root: &gtk::Widget, generation: c_uint) -> Option<Rc<CanvasPage>> {
    canvas_page_of(root).filter(|p| !p.closed.get() && p.has_dir() && p.generation.get() == generation)
}

/// Blocks read from the clipboard pasted: at (x, y) (at), else at the
/// pointer, else a little lower right of where they were
fn paste_data(p: &CanvasPage, at: Option<(c_int, c_int)>, data: &[u8]) {
    let Some(nl) = data.iter().position(|&c| c == b'\n') else {
        return;
    };
    let from_dir = crate::glib::path_from_bytes(&data[..nl]);
    let doc = match CanvasDoc::parse(&data[nl + 1..]) {
        Ok(doc) => doc,
        Err(error) => {
            warn(&format!("canvas: cannot paste the blocks: {}", error.message()));
            return;
        }
    };
    let (x0, y0) = doc_origin(&doc);
    let (mut dx, mut dy) = (COPY_OFFSET, COPY_OFFSET);
    if let Some((x, y)) = at {
        dx = x.wrapping_sub(x0);
        dy = y.wrapping_sub(y0);
    } else if p.pointer_in.get() {
        dx = (p.pointer_x.get() as c_int).wrapping_sub(x0);
        dy = (p.pointer_y.get() as c_int).wrapping_sub(y0);
    }
    canvas_page_add_copies(p, &doc, dx, dy, Some(&from_dir));
}

/// The bytes of the clipboard in CLIP_MIME
async fn read_blocks(clip: &gdk::Clipboard) -> Result<glib::Bytes, glib::Error> {
    let (input, _) = clip.read_future(&[CLIP_MIME], glib::Priority::DEFAULT).await?;
    let out = gio::MemoryOutputStream::new_resizable();
    out.splice_future(&input, gio::OutputStreamSpliceFlags::CLOSE_SOURCE | gio::OutputStreamSpliceFlags::CLOSE_TARGET,
                      glib::Priority::DEFAULT)
       .await?;
    Ok(out.steal_as_bytes())
}

/// The page root kept alive while the clipboard is read; what is read is
/// dropped if another note was opened meanwhile
fn paste_blocks(p: &CanvasPage, at: Option<(c_int, c_int)>) -> bool {
    if !p.has_dir() {
        return false;
    }
    let clip = p.surface().clipboard();
    if !clip.formats().contain_mime_type(CLIP_MIME) {
        return false;
    }
    let (Some(root), generation) = (p.root(), p.generation.get()) else {
        return false;
    };
    glib::MainContext::default().spawn_local(async move {
        match read_blocks(&clip).await {
            Ok(bytes) => {
                if let Some(p) = page_still(&root, generation) {
                    paste_data(&p, at, &bytes);
                }
            }
            Err(error) => warn(&format!("canvas: cannot read the clipboard: {}", error.message())),
        }
    });
    true
}

/// Ctrl+V: true if the clipboard holds blocks; they are pasted at the
/// pointer (or a little lower right of where they were) once read
pub fn canvas_clip_paste(p: &CanvasPage) -> bool {
    paste_blocks(p, None)
}

/// A picture in the clipboard becomes a new picture block with its
/// top-left corner at (x, y), once read; false when the clipboard holds no
/// picture
pub fn canvas_clip_paste_picture(p: &CanvasPage, x: c_int, y: c_int) -> bool {
    if !p.has_dir() {
        return false;
    }
    let clip = p.surface().clipboard();
    if !canvas_media_clipboard_has_picture(Some(&clip)) {
        return false;
    }
    let (Some(root), generation) = (p.root(), p.generation.get()) else {
        return false;
    };
    glib::MainContext::default().spawn_local(async move {
        let Ok(Some(texture)) = clip.read_texture_future().await else {
            return;
        };
        let Some(p) = page_still(&root, generation) else {
            return;
        };
        let dir = p.dir().unwrap_or_default();
        match canvas_media_save_texture(Some(&texture), Some(&dir)) {
            Some(src) => {
                canvas_page_new_picture(&p, &src, x, y, texture.width(), texture.height());
            }
            None => warn(&format!("canvas: cannot save the pasted picture in {}", dir.display())),
        }
    });
    true
}

/// Text in the clipboard becomes a new text box at (x, y), once read
fn paste_text(p: &CanvasPage, x: c_int, y: c_int) -> bool {
    if !p.has_dir() {
        return false;
    }
    let clip = p.surface().clipboard();
    if !canvas_media_clipboard_has_text(Some(&clip)) {
        return false;
    }
    let (Some(root), generation) = (p.root(), p.generation.get()) else {
        return false;
    };
    glib::MainContext::default().spawn_local(async move {
        let Ok(Some(text)) = clip.read_text_future().await else {
            return;
        };
        if text.is_empty() {
            return;
        }
        if let Some(p) = page_still(&root, generation) {
            canvas_page_new_text_box(&p, x, y, &String::from_utf8_lossy(text.as_bytes()));
        }
    });
    true
}

/// true if canvas_clip_paste_at() has something to paste
pub fn canvas_clip_can_paste(p: &CanvasPage) -> bool {
    if !p.has_dir() {
        return false;
    }
    let clip = p.surface().clipboard();
    clip.formats().contain_mime_type(CLIP_MIME)
        || canvas_media_clipboard_has_picture(Some(&clip))
        || canvas_media_clipboard_has_text(Some(&clip))
}

/// Paste of the context menu, at (x, y): copied blocks, else a picture,
/// else text as a new text box; false when the clipboard holds none
pub fn canvas_clip_paste_at(p: &CanvasPage, x: c_int, y: c_int) -> bool {
    paste_blocks(p, Some((x, y))) || canvas_clip_paste_picture(p, x, y) || paste_text(p, x, y)
}

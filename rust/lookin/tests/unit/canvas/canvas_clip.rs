//! canvas_clip: the selected blocks copied (their note and page.xml, their
//! Markdown text), cut, duplicated a little lower right; blocks pasted at
//! the pointer, away from where they were, or at a place, pictures
//! following from another note; a picture or text pasted as a new block;
//! what can be pasted; a paste dropped when another note was opened
//! meanwhile (or the note gone); the Markdown text not the XML; blocks with
//! no note line or broken (a warning); blocks before a picture; no picture
//! pasted without a note.

use crate::support::canvas_page_test::{
    page_test_close, page_test_doc, page_test_items, page_test_open, page_test_png, page_test_run, PageTest,
};
use crate::support::display::no_display;
use crate::support::gui::pixbuf;
use crate::support::{assert_expected_messages, expect_message, setenv, Suite};
use gtk4::gdk::prelude::*;
use gtk4::gdk::{Clipboard, ContentProvider, Texture};
use gtk4::glib::{Bytes, GString, MainContext, Priority, Type};
use gtk4::prelude::WidgetExt;
use lookin::canvas::canvas_clip::*;
use lookin::canvas::canvas_doc::BlockKind;
use lookin::canvas::canvas_doc::ShapeKind;
use lookin::canvas::canvas_doc::*;
use lookin::canvas::canvas_item::canvas_item_select;
use lookin::canvas::canvas_page::*;
use lookin::canvas::canvas_page_private::CanvasPage;

pub const SUITE: Suite = Suite {
    name: "canvas_clip",
    display: true,
    cases: &[
        ("copy", copy),
        ("duplicate", duplicate),
        ("paste", paste),
        ("other_note", other_note),
        ("picture_text", picture_text),
        ("more", more),
    ],
    init: Some(init),
    ..Suite::BASE
};

fn init() {
    setenv("LANGUAGE", "C");
}

/// CLIP_MIME of canvas_clip.rs (private there)
const CLIP_MIME: &str = "application/x-lookinfiles-canvas";

/// The blocks in the clipboard
fn clip_blocks(clip: &Clipboard) -> String {
    MainContext::default().block_on(async {
        let (input, _mime) = clip.read_future(&[CLIP_MIME], Priority::DEFAULT).await.expect("the blocks");
        let mut data = Vec::new();
        loop {
            let part = input.read_bytes_future(4096, Priority::DEFAULT).await.expect("bytes");
            if part.is_empty() {
                return String::from_utf8(data).expect("UTF-8");
            }
            data.extend_from_slice(&part);
        }
    })
}

fn clip_text(clip: &Clipboard) -> Option<String> {
    MainContext::default().block_on(clip.read_text_future()).ok().flatten().map(GString::into)
}

fn open_page() -> PageTest {
    let mut doc = CanvasDoc::new();
    doc.add_shape(100, 120, 80, 60, ShapeKind::Rect);
    doc.add_shape(300, 200, 40, 40, ShapeKind::Ellipse);
    doc.add_text(50, 400, 200, "Hello");
    page_test_open(doc)
}

fn block(doc: &CanvasDoc, i: usize) -> &CanvasBlock {
    assert!(i < doc.blocks.len());
    &doc.blocks[i]
}

fn len(doc: &CanvasDoc) -> u32 {
    doc.blocks.len() as u32
}

fn n_blocks(t: &PageTest) -> u32 {
    let doc = page_test_doc(t);

    len(&doc)
}

fn clipboard(t: &PageTest) -> Clipboard {
    t.page.root().expect("a page root").clipboard()
}

fn dir_str(t: &PageTest) -> &str {
    t.dir.to_str().unwrap()
}

fn copy() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let clip = &clipboard(&t);
    clip.set_content(None::<&ContentProvider>).unwrap();
    canvas_page_selection_clear(p);
    canvas_page_deselect(p);
    // Nothing selected: nothing copied
    assert!(!canvas_clip_copy(p, false));
    assert!(!canvas_clip_can_paste(p));
    let items = page_test_items(&t);
    assert_eq!(items.len(), 3);
    canvas_item_select(&items[2]);
    canvas_page_select_toggle(p, Some(&items[0]));
    assert!(canvas_clip_copy(p, false));
    let f = clip.formats();
    assert!(f.contain_mime_type(CLIP_MIME));
    assert!(f.contains_type(Type::STRING));
    assert!(canvas_clip_can_paste(p));
    // The note on the first line, then the blocks in page order
    let data = clip_blocks(clip);
    let head = format!("{}\n", dir_str(&t));
    assert!(data.starts_with(&head));
    let doc = CanvasDoc::parse(&data.as_bytes()[head.len()..]).expect("blocks");
    assert_eq!(len(&doc), 2);
    assert_eq!(block(&doc, 0).kind, BlockKind::Shape);
    assert_eq!(block(&doc, 0).x, 100);
    assert_eq!(block(&doc, 1).kind, BlockKind::Text);
    // Their text for other applications
    let text = clip_text(clip).unwrap();
    assert!(text.contains("Hello"));
    assert_eq!(n_blocks(&t), 3);
    // Cut: copied, then removed
    canvas_item_select(&items[1]);
    assert!(canvas_clip_copy(p, true));
    assert_eq!(n_blocks(&t), 2);
    let data = clip_blocks(clip);
    assert!(data.contains("ellipse"));
    // No note open: nothing
    let dir = p.dir.take();
    canvas_page_select_all(p);
    assert!(!canvas_clip_copy(p, true));
    assert!(!canvas_clip_can_paste(p));
    assert!(!canvas_clip_paste(p));
    assert!(!canvas_clip_paste_at(p, 1, 1));
    canvas_clip_duplicate(p);
    *p.dir.borrow_mut() = dir.clone();
    assert_eq!(n_blocks(&t), 2);
    page_test_close(t);
}

fn duplicate() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let items = page_test_items(&t);
    canvas_item_select(&items[0]);
    canvas_page_select_toggle(p, Some(&items[1]));
    canvas_clip_duplicate(p);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 5);
    assert_eq!(block(&doc, 3).x, 116);
    assert_eq!(block(&doc, 3).y, 136);
    assert_eq!(block(&doc, 4).x, 316);
    assert_eq!(block(&doc, 4).y, 216);
    // The copies are selected
    let sel = canvas_page_selected(p);
    assert_eq!(sel.len(), 2);
    let items = page_test_items(&t);
    assert!(canvas_page_is_selected(p, Some(&items[3])));
    assert!(canvas_page_is_selected(p, Some(&items[4])));
    // Nothing selected: nothing
    canvas_page_selection_clear(p);
    canvas_page_deselect(p);
    canvas_clip_duplicate(p);
    assert_eq!(n_blocks(&t), 5);
    page_test_close(t);
}

/// The clipboard set to these bytes as blocks
fn set_blocks(clip: &Clipboard, data: &[u8]) {
    clip.set_content(Some(&ContentProvider::for_bytes(CLIP_MIME, &Bytes::from(data)))).unwrap();
}

fn paste() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let items = page_test_items(&t);
    canvas_item_select(&items[0]);
    canvas_page_select_toggle(p, Some(&items[1]));
    assert!(canvas_clip_copy(p, false));
    // Away from the pointer: a little lower right of where they were
    p.pointer_in.set(false);
    assert!(canvas_clip_paste(p));
    assert_eq!(n_blocks(&t), 3); // read later
    page_test_run(200);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 5);
    assert_eq!(block(&doc, 3).x, 116);
    assert_eq!(block(&doc, 4).y, 216);
    // At the pointer: their top-left corner there
    p.pointer_in.set(true);
    p.pointer_x.set(500.7);
    p.pointer_y.set(40.2);
    assert!(canvas_clip_paste(p));
    page_test_run(200);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 7);
    assert_eq!(block(&doc, 5).x, 500);
    assert_eq!(block(&doc, 5).y, 40);
    assert_eq!(block(&doc, 6).x, 700);
    assert_eq!(block(&doc, 6).y, 120);
    // At a place (the context menu), kept on the page
    assert!(canvas_clip_paste_at(p, -150, 10));
    page_test_run(200);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 9);
    assert_eq!(block(&doc, 7).x, 0);
    assert_eq!(block(&doc, 7).y, 10);
    assert_eq!(block(&doc, 8).x, 50);
    assert_eq!(block(&doc, 8).y, 90);
    // Another note opened while they are read: dropped
    assert!(canvas_clip_paste_at(p, 10, 10));
    let dir = p.dir().unwrap();
    canvas_page_load(p, &dir, Some("Note"));
    page_test_run(200);
    assert_eq!(n_blocks(&t), 9);
    // The page closed meanwhile: dropped too
    assert!(canvas_clip_paste(p));
    p.closed.set(true);
    page_test_run(200);
    p.closed.set(false);
    assert_eq!(n_blocks(&t), 9);
    // Blocks of no note (no first line): nothing
    let clip = &clipboard(&t);
    set_blocks(clip, b"<canvas/>");
    assert!(canvas_clip_can_paste(p));
    assert!(canvas_clip_paste(p));
    page_test_run(200);
    assert_eq!(n_blocks(&t), 9);
    // Nothing in the clipboard
    clip.set_content(None::<&ContentProvider>).unwrap();
    assert!(!canvas_clip_paste(p));
    assert!(!canvas_clip_paste_at(p, 0, 0));
    assert!(!canvas_clip_paste_picture(p, 0, 0));
    page_test_close(t);
}

fn other_note() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    // Blocks of another note with a picture: the picture copied over
    let other = t.base.join("other");
    let png = other.join("media").join("0001.png");
    page_test_png(&png, 6, 4, 0xff0000ff);
    let mut doc = CanvasDoc::new();
    doc.add_image(30, 40, 60, 40, "media/0001.png");
    doc.add_shape(130, 40, 20, 20, ShapeKind::Diamond);
    let xml = doc.to_xml();
    let data = format!("{}\n{}", other.to_str().unwrap(), xml);
    set_blocks(&clipboard(&t), data.as_bytes());
    assert!(canvas_clip_paste_at(p, 200, 300));
    page_test_run(200);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 5);
    let img = block(&doc, 3);
    assert_eq!(img.kind, BlockKind::Image);
    assert_eq!(img.x, 200);
    assert_eq!(img.y, 300);
    assert_eq!(Some(img.src.as_str()), Some("media/0001.png"));
    assert_eq!(block(&doc, 4).x, 300);
    let copied = t.dir.join(img.src.as_str());
    assert!(copied.is_file());
    page_test_close(t);
}

/// A 60 x 40 green texture
fn green_texture() -> Texture {
    Texture::for_pixbuf(&pixbuf(60, 40, false, 0x00ff00ff))
}

fn picture_text() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let clip = &clipboard(&t);
    // A picture: a new picture block at the place, its file in media/
    let tex = &green_texture();
    clip.set_texture(tex);
    assert!(canvas_clip_can_paste(p));
    assert!(!canvas_clip_paste(p));
    assert!(canvas_clip_paste_picture(p, 70, 80));
    page_test_run(300);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 4);
    let img = block(&doc, 3);
    assert_eq!(img.kind, BlockKind::Image);
    assert_eq!(img.x, 70);
    assert_eq!(img.y, 80);
    assert_eq!(img.w, 60);
    assert_eq!(img.h, 40);
    assert!(t.dir.join(img.src.as_str()).is_file());
    // paste_at: the picture too
    assert!(canvas_clip_paste_at(p, 5, 6));
    page_test_run(300);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 5);
    assert_eq!(block(&doc, 4).kind, BlockKind::Image);
    assert_eq!(block(&doc, 4).x, 5);
    // Another note opened meanwhile: dropped
    assert!(canvas_clip_paste_picture(p, 5, 6));
    let dir = p.dir().unwrap();
    canvas_page_load(p, &dir, Some("Note"));
    page_test_run(300);
    assert_eq!(n_blocks(&t), 5);
    // Text: a new text box at the place
    clip.set_text("pasted é text");
    assert!(canvas_clip_can_paste(p));
    assert!(!canvas_clip_paste_picture(p, 0, 0));
    assert!(canvas_clip_paste_at(p, 90, 110));
    page_test_run(300);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 6);
    let b = block(&doc, 5);
    assert_eq!(b.kind, BlockKind::Text);
    assert_eq!(b.x, 90);
    assert_eq!(b.y, 110);
    assert_eq!(b.text, "pasted é text");
    // Text read while another note is opened: dropped
    assert!(canvas_clip_paste_at(p, 90, 110));
    canvas_page_load(p, &dir, Some("Note"));
    page_test_run(300);
    assert_eq!(n_blocks(&t), 6);
    // Empty text: nothing
    clip.set_text("");
    assert!(canvas_clip_paste_at(p, 90, 110));
    page_test_run(300);
    assert_eq!(n_blocks(&t), 6);
    page_test_close(t);
}

fn more() {
    if no_display() {
        return;
    }
    let t = open_page();
    let p: &CanvasPage = &t.page;
    let clip = &clipboard(&t);
    let items = page_test_items(&t);
    assert_eq!(items.len(), 3);
    // The text for other applications is Markdown, not the page's XML
    canvas_item_select(&items[2]);
    assert!(canvas_clip_copy(p, false));
    let text = clip_text(clip).unwrap();
    assert!(text.contains("Hello"));
    assert!(!text.contains('<'));
    // Blocks with no note line at all: nothing pasted
    let mut doc = CanvasDoc::new();
    doc.add_shape(10, 10, 30, 30, ShapeKind::Rect);
    let xml = doc.to_xml().replace('\n', " ");
    set_blocks(clip, xml.as_bytes());
    assert!(canvas_clip_paste(p));
    page_test_run(200);
    assert_eq!(n_blocks(&t), 3);
    // Broken blocks: a warning, nothing pasted
    let broken = format!("{}\n<page><block kind=", dir_str(&t));
    set_blocks(clip, broken.as_bytes());
    expect_message(None, glib::ffi::G_LOG_LEVEL_WARNING, "canvas: cannot paste the blocks: *");
    assert!(canvas_clip_paste(p));
    page_test_run(200);
    assert_expected_messages();
    assert_eq!(n_blocks(&t), 3);
    // Blocks and a picture at once: the blocks are pasted
    let data = format!("{}\n{}", dir_str(&t), xml);
    let tex = &green_texture();
    let both = [
        ContentProvider::for_bytes(CLIP_MIME, &Bytes::from(data.as_bytes())),
        ContentProvider::for_value(&tex.to_value()),
    ];
    clip.set_content(Some(&ContentProvider::new_union(&both))).unwrap();
    assert!(canvas_clip_paste_at(p, 400, 300));
    page_test_run(300);
    let doc = page_test_doc(&t);
    assert_eq!(len(&doc), 4);
    assert_eq!(block(&doc, 3).kind, BlockKind::Shape);
    assert_eq!(block(&doc, 3).x, 400);
    // A picture, the page without a note: nothing; the note gone while
    // it is read: dropped, no file written
    clip.set_texture(tex);
    let dir = p.dir.take();
    assert!(!canvas_clip_paste_picture(p, 5, 6));
    *p.dir.borrow_mut() = dir.clone();
    assert!(canvas_clip_paste_picture(p, 5, 6));
    *p.dir.borrow_mut() = None;
    page_test_run(300);
    *p.dir.borrow_mut() = dir.clone();
    assert_eq!(n_blocks(&t), 4);
    let media = t.dir.join("media");
    assert!(std::fs::read_dir(&media).map_or(true, |mut d| d.next().is_none()));
    page_test_close(t);
}

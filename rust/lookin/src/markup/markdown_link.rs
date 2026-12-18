//! Links that can be followed in rendered Markdown (markup/markdown_link.rs)

#![forbid(unsafe_code)]

use crate::gtk_glue::{rust_data, set_rust_data};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

const LINKS_KEY: &str = "lookin-md-links"; // buffer: the links (links on)
const HANDLER_KEY: &str = "lookin-md-handler"; // view: LinkHandler

struct MdLink {
    start: i32, // character offsets in the buffer
    end: i32,
    url: Vec<u8>,
}

type Links = RefCell<Vec<MdLink>>;

/// Called with the view and the URL
struct LinkHandler(Box<dyn Fn(&gtk4::TextView, &[u8])>);

fn links_of(buffer: &gtk4::TextBuffer) -> Option<Rc<Links>> {
    rust_data::<_, Links>(buffer, LINKS_KEY)
}

/// Renderer side: true when the links of buffer are recorded
pub fn markdown_link_enabled(buffer: &gtk4::TextBuffer) -> bool {
    links_of(buffer).is_some()
}

/// Forget the recorded links (the buffer is rendered again)
pub fn markdown_link_clear(buffer: &gtk4::TextBuffer) {
    if let Some(links) = links_of(buffer) {
        links.borrow_mut().clear();
    }
}

/// Record a link to url (up to a NUL byte) on the text from start to end
pub fn markdown_link_add(buffer: &gtk4::TextBuffer, start: &gtk4::TextIter, end: &gtk4::TextIter, url: &[u8]) {
    let Some(links) = links_of(buffer) else { return };
    let url = crate::glib::until_nul(url).to_vec();
    links.borrow_mut().push(MdLink { start: start.offset(), end: end.offset(), url });
}

/// Links recorded in buffer, in text order (table cells not included)
pub fn markdown_link_count(buffer: &gtk4::TextBuffer) -> u32 {
    links_of(buffer).map_or(0, |l| l.borrow().len() as u32)
}

/// URL of link i and its text range, or None
pub fn markdown_link_get(buffer: &gtk4::TextBuffer, i: u32) -> Option<(Vec<u8>, gtk4::TextIter, gtk4::TextIter)> {
    let links = links_of(buffer)?;
    let links = links.borrow();
    let l = links.get(i as usize)?;
    Some((l.url.clone(), buffer.iter_at_offset(l.start), buffer.iter_at_offset(l.end)))
}

/// Index of the link at iter, or -1
pub fn markdown_link_index_at(buffer: &gtk4::TextBuffer, iter: &gtk4::TextIter) -> i32 {
    let Some(links) = links_of(buffer) else { return -1 };
    let offset = iter.offset();
    let links = links.borrow();
    links.iter().position(|l| offset >= l.start && offset < l.end).map_or(-1, |i| i as i32)
}

/// Follow url in view as if it was clicked
pub fn markdown_link_activate(view: &gtk4::TextView, url: &[u8]) {
    if let Some(h) = rust_data::<_, LinkHandler>(view, HANDLER_KEY) {
        (h.0)(view, url);
    }
}

/// Link under the widget point (x, y) of view, or -1
fn link_at_point(view: &gtk4::TextView, x: f64, y: f64) -> i32 {
    let (bx, by) = view.window_to_buffer_coords(gtk4::TextWindowType::Widget, x as i32, y as i32);
    match view.iter_at_location(bx, by) {
        Some(iter) => markdown_link_index_at(&view.buffer(), &iter),
        None => -1,
    }
}

fn on_released(gesture: &gtk4::GestureClick, n_press: i32, x: f64, y: f64) {
    let Some(view) = gesture.widget().and_downcast::<gtk4::TextView>() else { return };
    let buffer = view.buffer();
    // Not at the end of a selection drag
    if n_press != 1 || buffer.has_selection() {
        return;
    }
    let i = link_at_point(&view, x, y);
    if i >= 0 {
        if let Some((url, _, _)) = markdown_link_get(&buffer, i as u32) {
            markdown_link_activate(&view, &url);
        }
    }
}

fn on_motion(motion: &gtk4::EventControllerMotion, x: f64, y: f64) {
    let Some(view) = motion.widget().and_downcast::<gtk4::TextView>() else { return };
    let name = if link_at_point(&view, x, y) >= 0 { Some("pointer") } else { None };
    view.set_cursor_from_name(name);
}

/// A table cell label with <a href> links: clicking one follows it in view
pub fn markdown_link_connect_label(label: &gtk4::Label, view: &gtk4::TextView) {
    // Gone with the view, as g_signal_connect_object() did
    let view = view.downgrade();
    label.connect_activate_link(move |_, uri| {
        let Some(view) = view.upgrade() else { return gtk4::glib::Propagation::Proceed };
        markdown_link_activate(&view, uri.as_bytes());
        gtk4::glib::Propagation::Stop // not GTK's default (open with the system)
    });
}

/// Follow the links rendered in view with func (the view, the URL)
pub fn markdown_link_attach(view: &gtk4::TextView, func: impl Fn(&gtk4::TextView, &[u8]) + 'static) {
    set_rust_data(view, HANDLER_KEY, Rc::new(LinkHandler(Box::new(func))));
    set_rust_data::<_, Links>(&view.buffer(), LINKS_KEY, Rc::default());

    let click = gtk4::GestureClick::new();
    click.set_button(gtk4::gdk::BUTTON_PRIMARY);
    click.connect_released(on_released);
    view.add_controller(click);

    let motion = gtk4::EventControllerMotion::new();
    motion.connect_motion(on_motion);
    view.add_controller(motion);
}

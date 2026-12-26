//! The rendered pages of the PDF preview (preview/pdf_pages.rs): each page
//! has its place in the preview's text view from the start (pdf_page.rs), but
//! only those near what is shown keep their picture and their text: they are
//! rendered as the view scrolls, one job at a time in a worker thread
//! (pdf_worker.rs), and dropped past PICTURES_BUDGET. Also where a page is in
//! the view, for the navigation, the search and the selection.

#![forbid(unsafe_code)]

use crate::core::app_types::{App, Preview};
use crate::preview::pdf_page::PdfPage;
use crate::preview::pdf_text::{PageText, Rect};
use crate::preview::pdf_worker::{clamp, Done, Job, Mark, Rendered, Session};
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Memory for the pictures of the pages around the ones shown (about 20
/// pages of an ordinary panel); the pages shown are always rendered
const PICTURES_BUDGET: usize = 96 * 1024 * 1024;
/// Pages shown at once at most (more: the view is not laid out yet)
const MAX_SHOWN: usize = 12;

/// What works on the pages (search, selection), told of what is loaded
pub(crate) trait Follower {
    /// The page has its picture and its text
    fn page_loaded(&self, page: usize);
    /// Texts asked for with ask_texts()
    fn texts_loaded(&self, texts: &[(usize, PageText)]);
}

/// The pages of the PDF shown
pub(crate) struct Pages {
    pub(crate) app: App,
    pub(crate) path: Vec<u8>,
    me: Weak<Pages>,
    view: glib::WeakRef<gtk4::TextView>,
    buffer: glib::WeakRef<gtk4::TextBuffer>,
    cancel: gio::Cancellable,
    pages: Vec<PdfPage>,
    /// The buffer line of each page's badge; its picture is two lines below
    lines: Vec<i32>,
    max_w: i32,
    /// The open document, None while a job uses it
    session: RefCell<Option<Session>>,
    /// Pages rendered (even without a picture: a page that cannot be drawn)
    rendered: RefCell<Vec<bool>>,
    texts: RefCell<Vec<Option<Rc<PageText>>>>,
    /// The texts searched so far, kept for the whole document
    folded: RefCell<Vec<Option<Rc<Vec<u32>>>>>,
    /// A page to render first, wherever it is
    urgent: Cell<Option<usize>>,
    wanted_texts: RefCell<Vec<usize>>,
    marks_read: Cell<bool>,
    on_marks: Box<dyn Fn(Vec<Mark>)>,
    followers: RefCell<Vec<Rc<dyn Follower>>>,
    update_id: RefCell<Option<glib::SourceId>>,
    handlers: RefCell<Vec<(glib::WeakRef<glib::Object>, glib::SignalHandlerId)>>,
}

/// What pdf.rs knows of a document just shown
pub(crate) struct Opened {
    pub(crate) path: Vec<u8>,
    pub(crate) cancel: gio::Cancellable,
    pub(crate) pages: Vec<PdfPage>,
    pub(crate) lines: Vec<i32>,
    pub(crate) max_w: i32,
    pub(crate) session: Option<Session>,
    pub(crate) on_marks: Box<dyn Fn(Vec<Mark>)>,
}

/// The pages shown by an application, in its Ext
#[derive(Default)]
struct Slot(RefCell<Option<Rc<Pages>>>);

impl Preview {
    /// The pages in the preview now, None when it shows something else
    pub(crate) fn pdf_pages(&self) -> Option<Rc<Pages>> {
        self.ext.get::<Slot>().and_then(|s| s.0.borrow().clone())
    }

    fn set_pdf_pages(&self, pages: Option<Rc<Pages>>) {
        let old = self.ext.get_or_init::<Slot>().0.replace(pages);
        drop(old); // out of the borrow
    }
}

/// The pages just put in the preview's buffer are followed from now on,
/// until the buffer shows something else
pub(crate) fn pages_show(app: App, view: &gtk4::TextView, o: Opened, first: Vec<(i32, Rendered)>) -> Rc<Pages> {
    let n = o.pages.len();
    let buffer = view.buffer();
    let p = Rc::new_cyclic(|me| Pages {
        app,
        path: o.path,
        me: me.clone(),
        view: view.downgrade(),
        buffer: buffer.downgrade(),
        cancel: o.cancel,
        pages: o.pages,
        lines: o.lines,
        max_w: o.max_w,
        session: RefCell::new(o.session),
        rendered: RefCell::new(vec![false; n]),
        texts: RefCell::new(vec![None; n]),
        folded: RefCell::new(vec![None; n]),
        urgent: Cell::new(None),
        wanted_texts: RefCell::new(Vec::new()),
        marks_read: Cell::new(false),
        on_marks: o.on_marks,
        followers: RefCell::new(Vec::new()),
        update_id: RefCell::new(None),
        handlers: RefCell::new(Vec::new()),
    });
    p.connect(view, &buffer);
    app.preview.set_pdf_pages(Some(p.clone()));
    for (i, r) in first {
        p.set_rendered(i as usize, r);
    }
    p.schedule_update();
    p
}

impl Drop for Pages {
    fn drop(&mut self) {
        if let Some(id) = self.update_id.take() {
            id.remove();
        }
        for (object, id) in self.handlers.take() {
            if let Some(object) = object.upgrade() {
                object.disconnect(id);
            }
        }
    }
}

impl Pages {
    fn connect(&self, view: &gtk4::TextView, buffer: &gtk4::TextBuffer) {
        let mut handlers = Vec::new();
        let weak = self.me.clone();
        handlers.push((
            buffer.upcast_ref::<glib::Object>().downgrade(),
            buffer.connect_changed(move |_| {
                // Another preview took the buffer
                if let Some(p) = weak.upgrade().filter(|p| !p.in_buffer()) {
                    if p.app.preview.pdf_pages().is_some_and(|now| Rc::ptr_eq(&now, &p)) {
                        p.app.preview.set_pdf_pages(None);
                    }
                }
            }),
        ));
        if let Some(vadj) = view.vadjustment() {
            let weak = self.me.clone();
            let moved = move || {
                if let Some(p) = weak.upgrade() {
                    p.schedule_update();
                }
            };
            let object = vadj.upcast_ref::<glib::Object>().downgrade();
            handlers.push((
                object.clone(),
                vadj.connect_value_changed({
                    let moved = moved.clone();
                    move |_| moved()
                }),
            ));
            handlers.push((object, vadj.connect_changed(move |_| moved())));
        }
        self.handlers.replace(handlers);
    }

    /// The first page is still where it was put
    fn in_buffer(&self) -> bool {
        self.pages
            .first()
            .zip(self.picture_iter(0))
            .is_some_and(|(page, it)| it.paintable().is_some_and(|p| p == *page.upcast_ref::<gtk4::gdk::Paintable>()))
    }

    pub(crate) fn follow(&self, f: Rc<dyn Follower>) {
        self.followers.borrow_mut().push(f);
    }

    pub(crate) fn count(&self) -> usize {
        self.pages.len()
    }

    pub(crate) fn page(&self, page: usize) -> Option<&PdfPage> {
        self.pages.get(page)
    }

    pub(crate) fn view(&self) -> Option<gtk4::TextView> {
        self.view.upgrade()
    }

    /// The text of a page and where it is, None when the page is not loaded
    pub(crate) fn text(&self, page: usize) -> Option<Rc<PageText>> {
        self.texts.borrow().get(page).cloned().flatten()
    }

    /// The text of a page to search, None when it was not read yet
    pub(crate) fn folded(&self, page: usize) -> Option<Rc<Vec<u32>>> {
        self.folded.borrow().get(page).cloned().flatten()
    }

    // --- Where the pages are --------------------------------------------------

    fn picture_iter(&self, page: usize) -> Option<gtk4::TextIter> {
        self.buffer.upgrade()?.iter_at_line(self.lines.get(page)? + 2)
    }

    /// Height in the buffer of the badge of a page
    pub(crate) fn badge_top(&self, page: usize) -> Option<f64> {
        let it = self.buffer.upgrade()?.iter_at_line(*self.lines.get(page)?)?;
        Some(self.view()?.iter_location(&it).y() as f64)
    }

    /// The top left of the picture of a page in the buffer
    fn origin(&self, page: usize) -> Option<(f64, f64)> {
        let rect = self.view()?.iter_location(&self.picture_iter(page)?);
        // The picture stands on the line's baseline: its top is its height
        // above the line's bottom
        let top = rect.y() + rect.height() - self.pages.get(page)?.intrinsic_height();
        Some((rect.x() as f64, top as f64))
    }

    /// Height in the buffer of the point y (PDF points from the top) of a page
    pub(crate) fn point_top(&self, page: usize, y: f64) -> Option<f64> {
        Some(self.origin(page)?.1 + y * self.pages[page].scale())
    }

    /// The page at a height of the buffer (of its badge to the next one)
    pub(crate) fn page_at_height(&self, y: i32) -> usize {
        let Some(view) = self.view() else { return 0 };
        let line = view.line_at_y(y).0.line();
        self.lines.partition_point(|&l| l <= line).saturating_sub(1)
    }

    /// A point of the buffer in PDF points of a page (maybe out of it)
    pub(crate) fn to_page(&self, page: usize, x: i32, y: i32) -> Option<(f64, f64)> {
        let (left, top) = self.origin(page)?;
        let scale = self.pages[page].scale();
        Some(((x as f64 - left) / scale, (y as f64 - top) / scale))
    }

    /// The page whose picture is under a point of the buffer, and the point
    /// in PDF points
    pub(crate) fn page_at(&self, x: i32, y: i32) -> Option<(usize, f64, f64)> {
        let page = self.page_at_height(y);
        let (left, top) = self.origin(page)?;
        let picture = self.pages.get(page)?;
        let (dx, dy) = (x as f64 - left, y as f64 - top);
        let inside =
            dx >= 0.0 && dy >= 0.0 && dx <= picture.intrinsic_width() as f64 && dy <= picture.intrinsic_height() as f64;
        inside.then(|| (page, dx / picture.scale(), dy / picture.scale()))
    }

    /// The first and last pages shown
    pub(crate) fn shown(&self) -> (usize, usize) {
        let Some(view) = self.view() else { return (0, 0) };
        let r = view.visible_rect();
        let first = self.page_at_height(r.y());
        let last = self.page_at_height(r.y() + (r.height() - 1).max(0));
        (first, last.clamp(first, first + MAX_SHOWN - 1))
    }

    /// The page at the top of the view and the point there (PDF points), None
    /// at the start of the document
    pub(crate) fn top_place(&self) -> Option<(usize, f64)> {
        let y = self.view()?.visible_rect().y();
        if y <= 0 {
            return None;
        }
        let page = self.page_at_height(y);
        Some((page, self.to_page(page, 0, y)?.1))
    }

    /// Scroll to the height top of the buffer, at align of the view (0: top,
    /// 1: bottom)
    pub(crate) fn scroll_to(&self, top: f64, align: f64) {
        if let Some(vadj) = self.view().and_then(|v| v.vadjustment()) {
            let target = top - clamp(align, 0.0, 1.0) * vadj.page_size();
            vadj.set_value(clamp(target, vadj.lower(), vadj.upper() - vadj.page_size()));
        }
    }

    /// Scroll so that an area of a page is shown, if it is not already
    pub(crate) fn show_area(&self, page: usize, area: Rect) {
        let (Some(view), Some((left, top)), Some(picture)) = (self.view(), self.origin(page), self.page(page)) else {
            return;
        };
        let scale = picture.scale();
        let [x1, y1, x2, y2] = area.map(|v| v as f64 * scale);
        let r = view.visible_rect();
        let (vx, vy) = (r.x() as f64, r.y() as f64);
        if top + y1 < vy || top + y2 > vy + r.height() as f64 {
            self.scroll_to(top + y1, 0.4);
        }
        // A page zoomed wider than the view
        if let Some(hadj) = view.hadjustment().filter(|_| left + x1 < vx || left + x2 > vx + r.width() as f64) {
            let target = left + x1 - 0.3 * hadj.page_size();
            hadj.set_value(clamp(target, hadj.lower(), hadj.upper() - hadj.page_size()));
        }
    }

    // --- Loading ----------------------------------------------------------------

    /// The pages to keep loaded, the first to load first: those shown, then
    /// around them within PICTURES_BUDGET
    fn window(&self) -> Vec<usize> {
        let (first, last) = self.shown();
        let mut keep: Vec<usize> = (first..=last.min(self.count().saturating_sub(1))).collect();
        let mut bytes: usize = keep.iter().map(|&i| self.pages[i].bytes()).sum();
        let (mut before, mut after) = (first, last + 1);
        while before > 0 || after < self.count() {
            let mut sides = Vec::new();
            if after < self.count() {
                sides.push(after);
                after += 1;
            }
            if before > 0 {
                before -= 1;
                sides.push(before);
            }
            for i in sides {
                bytes += self.pages[i].bytes();
                if bytes > PICTURES_BUDGET {
                    return keep;
                }
                keep.push(i);
            }
        }
        keep
    }

    fn next_job(&self) -> Option<Job> {
        let missing = |i: &usize| !self.rendered.borrow()[*i];
        let page = |i: usize| Job::Page(i as i32, self.max_w);
        if let Some(i) = self.urgent.get().filter(missing) {
            return Some(page(i));
        }
        let (first, last) = self.shown();
        if let Some(i) = (first..=last.min(self.count().saturating_sub(1))).find(missing) {
            return Some(page(i));
        }
        if !self.marks_read.get() {
            return Some(Job::Marks);
        }
        let texts = self.wanted_texts.borrow().clone();
        if !texts.is_empty() {
            return Some(Job::Texts(texts));
        }
        self.window().into_iter().find(missing).map(page)
    }

    /// Start the next job, if none is running and there is one
    pub(crate) fn pump(&self) {
        if self.cancel.is_cancelled() || self.session.borrow().is_none() || self.pages.is_empty() {
            return;
        }
        let Some(job) = self.next_job() else { return };
        let Some(session) = self.session.take() else { return };
        let cancel = self.cancel.clone();
        let work = gio::spawn_blocking(move || {
            let done = job.run(&session, &cancel);
            (session, done)
        });
        let weak = self.me.clone();
        glib::MainContext::default().spawn_local(async move {
            if let (Ok((session, done)), Some(p)) = (work.await, weak.upgrade()) {
                p.session.replace(Some(session));
                if !p.cancel.is_cancelled() {
                    p.job_done(done);
                    p.pump();
                }
            }
        });
    }

    fn job_done(&self, done: Done) {
        match done {
            Done::Page(i, r) => {
                self.set_rendered(i as usize, r);
                self.drop_far_pages();
                self.app.preview.minimap_redraw();
            }
            Done::Texts(texts) => {
                self.wanted_texts.borrow_mut().retain(|i| !texts.iter().any(|(t, _)| t == i));
                {
                    let mut folded = self.folded.borrow_mut();
                    for (i, t) in &texts {
                        folded[*i].get_or_insert_with(|| Rc::new(t.folded.clone()));
                    }
                }
                let followers = self.followers.borrow().clone();
                for f in followers {
                    f.texts_loaded(&texts);
                }
            }
            Done::Marks(marks) => {
                self.marks_read.set(true);
                (self.on_marks)(marks);
            }
        }
    }

    fn set_rendered(&self, i: usize, r: Rendered) {
        if i >= self.count() {
            return;
        }
        let text = Rc::new(r.text);
        self.rendered.borrow_mut()[i] = true;
        self.folded.borrow_mut()[i].get_or_insert_with(|| Rc::new(text.folded.clone()));
        self.texts.borrow_mut()[i] = Some(text);
        self.pages[i].set_texture(r.texture);
        let followers = self.followers.borrow().clone();
        for f in followers {
            f.page_loaded(i);
        }
        if self.urgent.get() == Some(i) {
            self.urgent.set(None);
        }
    }

    /// Pages far from the ones shown go back to blank sheets
    fn drop_far_pages(&self) {
        let keep = self.window();
        for i in 0..self.count() {
            if self.rendered.borrow()[i] && !keep.contains(&i) {
                self.rendered.borrow_mut()[i] = false;
                self.texts.borrow_mut()[i] = None;
                self.pages[i].set_texture(None);
                self.pages[i].set_marks(Default::default());
            }
        }
    }

    /// Load what is shown now, once the view has settled
    fn schedule_update(&self) {
        if self.update_id.borrow().is_some() {
            return;
        }
        let weak = self.me.clone();
        let id = glib::idle_add_local_once(move || {
            if let Some(p) = weak.upgrade() {
                p.update_id.replace(None);
                p.pump();
            }
        });
        self.update_id.replace(Some(id));
    }

    /// Load this page before any other
    pub(crate) fn ask_page(&self, page: usize) {
        self.urgent.set(Some(page));
        self.pump();
    }

    /// Read the text of these pages, in this order; texts_loaded() gets them
    pub(crate) fn ask_texts(&self, pages: &[usize]) {
        {
            let mut wanted = self.wanted_texts.borrow_mut();
            wanted.retain(|i| !pages.contains(i));
            wanted.splice(0..0, pages.iter().copied());
        }
        self.pump();
    }

    /// The pages loaded now
    pub(crate) fn loaded(&self) -> Vec<usize> {
        let texts = self.texts.borrow();
        (0..texts.len()).filter(|&i| texts[i].is_some()).collect()
    }
}

//! PDF preview (preview/pdf.rs): the pages of a PDF (PostScript and DVI
//! through their PDF conversion) in the preview's text view, a picture under
//! a badge each (pdf_pages.rs renders those near what is shown, in a worker
//! thread, pdf_worker.rs); or their text (m). The document outline goes to
//! the tagbar. Search: pdf_find.rs, selection: pdf_select.rs, go to page:
//! pdf_goto.rs. Without poppler (HAVE_POPPLER), a message says how to get it.

use crate::core::app_types::App;
use crate::gettext::tr;
#[cfg(have_poppler)]
use gtk4::gio;
use gtk4::prelude::*;
use std::ffi::{c_char, c_int};

/// The preview's buffer, None without one (tests)
fn buffer_of(app: App) -> Option<gtk4::TextBuffer> {
    app.buffer.get()
}

/// Cancel the preview's task, if any, and forget its cancellable
///
/// # Safety
/// `app` the application's data.
fn cancel_preview(app: App) {
    if let Some(old) = app.preview_cancellable.take() {
        old.cancel();
    }
}

#[cfg(have_poppler)]
pub use with_poppler::*;

#[cfg(have_poppler)]
mod with_poppler {
    use super::*;
    use crate::code::code_outline_tree::CodeOutlineEntry;
    use crate::core::app_events::{app_emit, APP_EVENT_PREVIEW_STALE};
    use crate::core::file_types::FILE_KIND_PDF;
    use crate::explorer::nav_keys::NAV_STYLE_EMACS;
    use crate::gettext::ntr;
    use crate::glib::{printf, printf_strs, Arg, FALSE};
    use crate::gtk_glue::{rust_data, set_data_ptr, set_rust_data};
    use crate::preview::pdf_find::{find_attach, find_state};
    use crate::preview::pdf_goto::{goto_dialog, goto_page};
    use crate::preview::pdf_page::PdfPage;
    use crate::preview::pdf_pages::{pages_of, pages_show, Opened, Pages};
    use crate::preview::pdf_select::{copy_selection, select_attach, selection};
    use crate::preview::pdf_worker::{page_scale, Mark, Task, MAX_RENDER_PAGES, PREVIEW_BYTES};
    use crate::preview::preview_busy::preview_busy_stop;
    use crate::preview::preview_full::{preview_full_path, preview_full_update_count, preview_full_wanted,
                                       PREVIEW_FULL_PAGES};
    use crate::preview::preview_state::{preview_state_kind, preview_state_raw, preview_state_zoom};
    use crate::preview::preview_tagbar::preview_tagbar_set_outline;
    use crate::search::search::search_forget_viewer_match;
    use crate::theme::fonts::{FONT_SCALE_SMALL, FONT_SCALE_TITLE};
    use crate::theme::icons::text_insert_file_icon_at;
    use crate::theme::text_style::{apply_viewer_language, view_monospace, view_text_padding};
    use crate::theme::text_tags::{text_tag_create, TagVal};
    use crate::widgets::minimap::minimap_viewer_is_hidden;
    use crate::widgets::minimap_render::MINIMAP_WIDTH;
    use crate::widgets::panels::nav_style;
    use gtk4::gdk::{self, Key, ModifierType};
    use gtk4::glib;
    use gtk4::glib::translate::IntoGlib;

    use gtk4::pango::ffi::PANGO_WEIGHT_BOLD as WEIGHT_BOLD;
    use std::cell::RefCell;
    use std::ffi::{c_uint, c_void};
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::Duration;

    /// Start of the page badges (not translated)
    const PAGE_BADGE_PREFIX: &str = "─── ";
    /// Pages rendered before the preview is first shown; the others follow
    const FIRST_RENDER_PAGES: c_int = 2;
    /// Settling of the scroll after a jump: the places of far pages are only
    /// estimates until the view is laid out
    const SETTLE: Duration = Duration::from_millis(60);
    const SETTLE_TIMES: u32 = 10;

    /// The state of the UI thread
    #[derive(Default)]
    struct Ui {
        /// Width of the last PDF render
        last_fit_w: c_int,
        refit_timeout: Option<glib::SourceId>,
        watched: bool,
    }

    thread_local! {
        static UI: RefCell<Ui> = RefCell::new(Ui::default());
    }

    /// f on the UI thread's state (never calls out while it holds it)
    fn with_ui<R>(f: impl FnOnce(&mut Ui) -> R) -> R {
        UI.with(|ui| f(&mut ui.borrow_mut()))
    }

    /// The preview's text view (borrowed: it may be floating in a test),
    /// None without one (tests)
    fn view_of(app: App) -> Option<gtk4::TextView> {
        app.text_view.get().and_downcast::<gtk4::TextView>()
    }

    /// c is the preview's cancellable now
    ///
    /// # Safety
    /// `app` the application's data.
    fn is_current(app: App, c: &gio::Cancellable) -> bool {
        c.as_ptr() == app.preview_cancellable.ptr().cast()
    }

    /// The text of bytes known to be UTF-8 (or made so)
    fn text(b: &[u8]) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(b)
    }

    fn ensure_pdf_tags(buffer: &gtk4::TextBuffer) {
        let tags = buffer.tag_table();
        let missing = |name: &str| tags.lookup(name).is_none();
        let center = TagVal::I(gtk4::ffi::GTK_JUSTIFY_CENTER);
        if missing("pdf_center") {
            let _ = buffer.create_tag(Some("pdf_center"), &[("justification", &gtk4::Justification::Center)]);
        }
        if missing("pdf_header") {
            text_tag_create(buffer, Some(c"pdf_header"), false,
                            &[(c"justification", center), (c"weight", TagVal::I(WEIGHT_BOLD)),
                              (c"scale", TagVal::D(FONT_SCALE_TITLE)), (c"foreground", TagVal::S(c"@fg_strong"))]);
        }
        if missing("pdf_meta") {
            text_tag_create(buffer, Some(c"pdf_meta"), false,
                            &[(c"justification", center), (c"foreground", TagVal::S(c"@fg_subtle")),
                              (c"scale", TagVal::D(FONT_SCALE_SMALL))]);
        }
        if missing("pdf_page_badge") {
            text_tag_create(buffer, Some(c"pdf_page_badge"), false,
                            &[(c"justification", center), (c"weight", TagVal::I(WEIGHT_BOLD)),
                              (c"foreground", TagVal::S(c"@fg_muted")), (c"scale", TagVal::D(FONT_SCALE_SMALL))]);
        }
        if missing("pdf_text_header") {
            text_tag_create(buffer, Some(c"pdf_text_header"), false,
                            &[(c"weight", TagVal::I(WEIGHT_BOLD)), (c"foreground", TagVal::S(c"@fg_strong"))]);
        }
    }

    /// Insert text at iter with the named tag
    fn insert_tagged(buffer: &gtk4::TextBuffer, iter: &mut gtk4::TextIter, s: &[u8], tag: &str) {
        buffer.insert_with_tags_by_name(iter, &text(s), &[tag]);
    }

    /// Hand the bookmarks to the tagbar, on the buffer line of their page; a
    /// group without a page of its own goes to the page of the next bookmark
    fn outline_publish(app: App, cancellable: &gio::Cancellable, marks: &[Mark], lines: &[c_int]) {
        let mut entries = Vec::new();
        let mut page = -1;
        for (i, m) in marks.iter().enumerate().rev() {
            if m.page >= 0 {
                page = m.page;
            }
            let Some(&line) = usize::try_from(page).ok().and_then(|p| lines.get(p)) else { continue };
            let Some(mut e) = CodeOutlineEntry::heading(&m.title, m.level, line) else { continue };
            e.column = i as c_int; // keeps the outline order on a page
            entries.push(e);
        }
        entries.reverse();
        if !marks.is_empty() {
            // SAFETY: the preview's cancellable, alive during the call
            unsafe { preview_tagbar_set_outline(app, cancellable.as_ptr(), Some(Rc::new(entries))) };
        }
    }

    /// Run task in a worker thread with the preview's cancellable, then show
    /// its result
    fn start_task(app: App, mut task: Task, cancellable: gio::Cancellable) {
        let cancel = cancellable.clone();
        let worker = gio::spawn_blocking(move || {
            task.run(&cancel);
            task
        });
        glib::MainContext::default().spawn_local(async move {
            if let Ok(mut task) = worker.await {
                on_ready(app, &mut task, &cancellable);
            }
        });
    }

    /// Put the place of every page in the buffer: its badge, then its picture
    /// (centered, but for a page wider than room: its left would be out of
    /// reach of the scroll)
    fn insert_pages(buffer: &gtk4::TextBuffer, iter: &mut gtk4::TextIter, task: &Task, room: c_int)
                    -> (Vec<PdfPage>, Vec<c_int>) {
        let (mut pages, mut lines) = (Vec::new(), Vec::new());
        let (mut badges, mut centered) = (Vec::new(), Vec::new());
        for (i, &(w, h)) in task.page_sizes.iter().enumerate() {
            let label = printf(&tr("Page %1$d of %2$d"), &[Arg::D(i as c_int + 1), Arg::D(task.total_pages)]);
            lines.push(iter.line());
            let from = iter.offset();
            buffer.insert(iter, &format!("{PAGE_BADGE_PREFIX}{} ───\n\n", text(&label)));
            badges.push((from, iter.offset()));
            let page = PdfPage::new(w, h, page_scale(w, task.max_w));
            let picture = iter.offset();
            buffer.insert_paintable(iter, &page);
            if page.intrinsic_width() <= room {
                centered.push((picture, iter.offset()));
            }
            buffer.insert(iter, "\n\n");
            pages.push(page);
        }
        for (ranges, tag) in [(badges, "pdf_page_badge"), (centered, "pdf_center")] {
            for (from, to) in ranges {
                buffer.apply_tag_by_name(tag, &buffer.iter_at_offset(from), &buffer.iter_at_offset(to));
            }
        }
        (pages, lines)
    }

    /// What stays when the same document is shown again (zoom, refit, a new
    /// version of the file)
    struct Kept {
        place: Option<(usize, f64)>,
        find: Option<crate::preview::pdf_find::State>,
        selection: Option<(crate::preview::pdf_select::Place, crate::preview::pdf_select::Place)>,
    }

    fn keep(app: App, task: &Task) -> Option<Kept> {
        let old = pages_of(app).filter(|p| p.path == task.full && !task.render_raw)?;
        let same = old.count() == task.total_pages as usize;
        Some(Kept {
            place: old.top_place(),
            find: find_state(app).filter(|_| same),
            selection: selection(app).filter(|_| same),
        })
    }

    /// A task is done: show its result if its preview is still the current one
    fn on_ready(app: App, task: &mut Task, cancellable: &gio::Cancellable) {
        if cancellable.is_cancelled() || !is_current(app, cancellable) {
            return;
        }
        preview_busy_stop(app); // the first pages are ready
        let (Some(buffer), Some(view)) = (buffer_of(app), view_of(app)) else { return };
        let kept = keep(app, task);

        // SAFETY: no name and no type: the language is taken off
        unsafe { apply_viewer_language(app, std::ptr::null(), std::ptr::null()) };
        view_monospace(&view, false);
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        view_text_padding(&view);
        if let Some(hadj) = view.hadjustment() {
            hadj.set_value(hadj.lower());
        }
        if let Some(vadj) = view.vadjustment() {
            vadj.set_value(vadj.lower());
        }

        buffer.set_text("");
        search_forget_viewer_match(app);

        if let Some(msg) = &task.error_msg {
            buffer.set_text(&text(msg));
            return;
        }

        ensure_pdf_tags(&buffer);
        // Text not shown (a PDF only, a conversion has no more): offer it all
        if !task.converted {
            let shown = match &task.page_texts {
                Some(texts) if task.text_cut => texts.len() as i64,
                _ => task.total_pages as i64,
            };
            preview_full_update_count(app, Some(crate::glib::path_from_bytes(&task.full).as_path()), shown,
                                      task.total_pages as i64, PREVIEW_FULL_PAGES);
        }

        let mut iter = buffer.end_iter();
        insert_header(&buffer, &mut iter, task);
        if let Some(texts) = task.page_texts.as_deref() {
            set_data_ptr(&buffer, c"minimap_paged", std::ptr::null_mut());
            let lines = insert_texts(&buffer, &mut iter, task, texts);
            outline_publish(app, cancellable, task.marks.as_deref().unwrap_or(&[]), &lines);
            return;
        }
        set_data_ptr(&buffer, c"minimap_paged", 1 as *mut c_void);
        let (pages, lines) = insert_pages(&buffer, &mut iter, task,
                                          view.width() - view.left_margin() - view.right_margin());
        let (owner, mark_lines) = (cancellable.clone(), lines.clone());
        let opened = Opened {
            path: task.full.clone(),
            cancel: cancellable.clone(),
            pages,
            lines,
            max_w: task.max_w,
            session: task.session.take(),
            on_marks: Box::new(move |marks| outline_publish(app, &owner, &marks, &mark_lines)),
        };
        let pages = pages_show(app, &view, opened, std::mem::take(&mut task.rendered));
        attach_menu(app, &view);
        let kept = kept.unwrap_or(Kept { place: None, find: None, selection: None });
        select_attach(&pages, kept.selection);
        find_attach(&pages, kept.find);
        if let Some((page, y)) = kept.place {
            settle_at(&pages, move |p| p.point_top(page, y));
        }
    }

    /// The title, then the facts of the document
    fn insert_header(buffer: &gtk4::TextBuffer, iter: &mut gtk4::TextIter, task: &Task) {
        // Top spacing
        insert_tagged(buffer, iter, b"\n", "pdf_center");

        // Header title (document title or file name)
        let header_text = match task.doc_title.as_deref().filter(|t| !t.is_empty()) {
            Some(title) => [title, &b" ("[..], &task.name, &b")\n"[..]].concat(),
            None => [&task.name[..], &b"\n"[..]].concat(),
        };
        text_insert_file_icon_at(buffer, iter, &task.name, false, Some("pdf_header"));
        insert_tagged(buffer, iter, &header_text, "pdf_header");

        // Metadata subtitle: pages, version, size, mode toggle hint
        let mode_hint = if task.render_raw {
            tr("  [text mode, press m for rendered pages]")
        } else {
            tr("  [rendered pages, press m for text]")
        };
        let type_text: Vec<u8> = if task.converted {
            if task.is_dvi { b"DVI".to_vec() } else { b"PostScript".to_vec() }
        } else {
            // poppler's version string already starts with "PDF-"
            let ver = task.doc_ver.as_deref().unwrap_or(b"1.x");
            let ver = ver.strip_prefix(b"PDF-").unwrap_or(ver);
            [&b"PDF "[..], ver].concat()
        };
        let pages_text = if task.converted && task.total_pages >= MAX_RENDER_PAGES {
            printf(&tr("first %d pages"), &[Arg::D(MAX_RENDER_PAGES)])
        } else {
            printf(&ntr("%d page", "%d pages", task.total_pages as u64), &[Arg::D(task.total_pages)])
        };
        let meta_text = match task.doc_author.as_deref().filter(|a| !a.is_empty()) {
            Some(author) => printf_strs(&tr("By %1$s  •  %2$s  •  %3$s  •  %4$s%5$s\n\n"),
                                        &[author, &type_text, &pages_text, &task.size_str, mode_hint.to_bytes()]),
            None => printf_strs(c"%s  •  %s  •  %s%s\n\n",
                                &[&type_text, &pages_text, &task.size_str, mode_hint.to_bytes()]),
        };
        insert_tagged(buffer, iter, &meta_text, "pdf_meta");
    }

    /// The text of each page under its header; the buffer line of each
    fn insert_texts(buffer: &gtk4::TextBuffer, iter: &mut gtk4::TextIter, task: &Task, texts: &[Vec<u8>]) -> Vec<c_int> {
        let mut lines = Vec::new();
        for (i, page_text) in texts.iter().enumerate() {
            lines.push(iter.line());
            let page_hdr = printf(&tr("--- Page %1$u of %2$d ---\n\n"),
                                  &[Arg::U((i + 1) as u32), Arg::D(task.total_pages)]);
            insert_tagged(buffer, iter, &page_hdr, "pdf_text_header");
            if !page_text.is_empty() {
                buffer.insert(iter, &text(page_text));
            } else {
                buffer.insert(iter, &text(tr("(no text on this page)\n").to_bytes()));
            }
            buffer.insert(iter, "\n\n");
        }
        if task.text_cut {
            let notice = printf(&tr("[ Text shown up to page %1$u of %2$d (first %3$d KB) ]\n\n"),
                                &[Arg::U(texts.len() as u32), Arg::D(task.total_pages),
                                  Arg::D((PREVIEW_BYTES / 1024) as c_int)]);
            insert_tagged(buffer, iter, &notice, "pdf_meta");
        }
        lines
    }

    // --- Navigation ---------------------------------------------------------

    /// The pages shown in the preview, None when it shows something else
    fn shown_pages(app: App) -> Option<Rc<Pages>> {
        pages_of(app).filter(|_| preview_state_kind(app) == FILE_KIND_PDF && preview_state_raw(app) == FALSE)
    }

    /// Scroll to a height now, then again while the view is laid out, until
    /// something else scrolls it
    fn settle_at(pages: &Rc<Pages>, top: impl Fn(&Pages) -> Option<f64> + 'static) {
        let vadj_value = |p: &Pages| p.view().and_then(|v| v.vadjustment()).map(|v| v.value());
        let go = move |p: &Pages| {
            if let Some(top) = top(p) {
                p.scroll_to(top, 0.0);
            }
            vadj_value(p)
        };
        let mut at = go(pages);
        let weak = Rc::downgrade(pages);
        let mut left = SETTLE_TIMES;
        glib::timeout_add_local(SETTLE, move || {
            left -= 1;
            let Some(p) = weak.upgrade().filter(|p| left > 0 && vadj_value(p) == at) else {
                return glib::ControlFlow::Break;
            };
            at = go(&p);
            glib::ControlFlow::Continue
        });
    }

    /// PDF preview: scroll to the next (direction > 0) or previous page. False
    /// if the preview does not show rendered PDF pages.
    pub fn pdf_preview_jump(app: App, direction: c_int) -> bool {
        let Some(pages) = shown_pages(app) else { return false };
        let Some(current) = pages.view().and_then(|v| v.vadjustment()).map(|v| v.value()) else { return true };
        // The first badge below the scroll position, or the last one above it.
        // Vertical scroll only (the badges are centered).
        let near = pages.page_at_height(current as c_int);
        let top = |i: usize| pages.badge_top(i).unwrap_or(0.0);
        let target = if direction > 0 {
            (near..pages.count()).map(top).find(|&y| y > current + 2.0)
        } else {
            Some((0..=near).rev().map(top).find(|&y| y < current - 2.0).unwrap_or(0.0))
        };
        if let Some(target) = target {
            pages.scroll_to(target, 0.0);
        }
        true
    }

    /// PDF preview: scroll to the point y (PDF points from the top) of page
    /// (0-based), at height align of the view (0: top, 1: bottom). False if the
    /// preview does not show that page.
    pub fn pdf_preview_show_point(app: App, page: c_int, y: f64, align: f64) -> bool {
        let place = shown_pages(app).zip(usize::try_from(page).ok());
        let Some((pages, top)) = place.and_then(|(p, page)| p.point_top(page, y).map(|top| (p, top))) else {
            return false;
        };
        pages.scroll_to(top, align);
        true
    }

    /// Height in the view (0: top, 1: bottom) of the point y of page, -1 if it is
    /// not on screen
    pub fn pdf_preview_point_align(app: App, page: c_int, y: f64) -> f64 {
        let place = shown_pages(app).zip(usize::try_from(page).ok());
        let Some((view, top)) = place.and_then(|(p, page)| p.view().zip(p.point_top(page, y))) else {
            return -1.0;
        };
        let visible = view.visible_rect();
        if visible.height() <= 0 || top < visible.y() as f64 || top > (visible.y() + visible.height()) as f64 {
            return -1.0;
        }
        (top - visible.y() as f64) / visible.height() as f64
    }

    /// The rendered page under the point (x, y) of the preview's buffer
    /// (gtk_text_view_window_to_buffer_coords()): its index (0-based) and the
    /// point in PDF points from its top left. None when no page is there.
    pub fn pdf_preview_page_at(app: App, x: c_int, y: c_int) -> Option<(c_int, f64, f64)> {
        shown_pages(app)?.page_at(x, y).map(|(page, px, py)| (page as c_int, px, py))
    }

    /// Rendered PDF pages are shown (Go to Page applies)
    pub fn pdf_preview_shown(app: App) -> bool {
        shown_pages(app).is_some()
    }

    /// Go to a page (from 1; the last one past the end); false when no
    /// rendered page is shown
    pub fn pdf_preview_goto_page(app: App, number: usize) -> bool {
        shown_pages(app).map(|p| goto_page(&p, number)).is_some()
    }

    /// Ask for a page, and go there
    pub fn pdf_preview_goto(app: App) {
        if shown_pages(app).is_some() {
            goto_dialog(app);
        }
    }

    /// Keys of the rendered pages: Ctrl+G (Emacs: M-g g, prefixed) asks for a
    /// page, y copies the selected text. True if the key was used.
    pub fn pdf_preview_key(app: App, keyval: c_uint, state: c_uint, meta_g: bool) -> bool {
        if shown_pages(app).is_none() {
            return false;
        }
        let mods = ModifierType::from_bits_truncate(state)
            & (ModifierType::CONTROL_MASK | ModifierType::ALT_MASK | ModifierType::SHIFT_MASK);
        let is = |key: Key| key.into_glib() == keyval;
        let g = is(Key::g) || is(Key::G);
        if meta_g || (g && mods == ModifierType::CONTROL_MASK && nav_style(app) != NAV_STYLE_EMACS) {
            if !g {
                return false;
            }
            // Out of the key's handler: the dialog runs until it is closed
            glib::idle_add_local_once(move || pdf_preview_goto(app));
            return true;
        }
        is(Key::y) && mods.is_empty() && copy_selection(app)
    }

    /// Copy Selected Text and Go to Page in the right-click menu of the view,
    /// while they apply (once per view)
    fn attach_menu(app: App, view: &gtk4::TextView) {
        const KEY: &str = "pdf-menu-attached";
        if rust_data::<_, ()>(view, KEY).is_some() {
            return;
        }
        set_rust_data(view, KEY, Rc::new(()));
        let group = gio::SimpleActionGroup::new();
        let copy = gio::SimpleAction::new("copy-text", None);
        copy.connect_activate(move |_, _| {
            copy_selection(app);
        });
        let goto = gio::SimpleAction::new("go-to-page", None);
        goto.connect_activate(move |_, _| pdf_preview_goto(app));
        group.add_action(&copy);
        group.add_action(&goto);
        view.insert_action_group("pdf", Some(&group));

        let menu = match view.property::<Option<gio::MenuModel>>("extra-menu").and_downcast::<gio::Menu>() {
            Some(menu) => menu,
            None => {
                let menu = gio::Menu::new();
                view.set_extra_menu(Some(&menu));
                menu
            }
        };
        for (label, action) in [(tr("Copy Selected Text"), "pdf.copy-text"), (tr("Go to Page…"), "pdf.go-to-page")] {
            let item = gio::MenuItem::new(Some(&label.to_string_lossy()), Some(action));
            item.set_attribute_value("hidden-when", Some(&"action-disabled".to_variant()));
            menu.append_item(&item);
        }
        let click = gtk4::GestureClick::new();
        click.set_button(gdk::BUTTON_SECONDARY);
        click.set_propagation_phase(gtk4::PropagationPhase::Capture);
        click.connect_pressed(move |_, _, _, _| {
            let shown = pdf_preview_shown(app);
            goto.set_enabled(shown);
            copy.set_enabled(shown && selection(app).is_some());
        });
        view.add_controller(click);
    }

    /// Width the pages are fitted to. Measure the viewport, not the text view: the
    /// view can be wider than the scrolled window when the previous file had long
    /// unwrapped lines.
    fn pdf_fit_width(app: App) -> c_int {
        {
            let mut alloc_w = match view_of(app) {
                Some(view) => match view.ancestor(gtk4::ScrolledWindow::static_type()) {
                    Some(scroller) => scroller.width(),
                    None => view.width(),
                },
                None => 0,
            };
            // The minimap appears once the tall content is loaded and then takes its
            // width from the viewport: reserve it up front.
            if minimap_viewer_is_hidden(app) != FALSE {
                alloc_w -= MINIMAP_WIDTH;
            }
            if alloc_w > 120 { alloc_w - 60 } else { 700 }
        }
    }

    /// The viewport was resized (editor pane opened, pane dragged...): refit once
    /// the size has settled.
    fn on_viewport_resized(app: App) {
        let old = with_ui(|ui| ui.refit_timeout.take());
        if let Some(id) = old {
            id.remove();
        }
        let id = glib::timeout_add_local_once(Duration::from_millis(150), move || {
            // Done: forget the source (removed by GLib)
            drop(with_ui(|ui| ui.refit_timeout.take()));
            pdf_preview_refit(app);
        });
        with_ui(|ui| ui.refit_timeout = Some(id));
    }

    fn watch_viewport(app: App) {
        {
            let Some(scroller) = view_of(app)
                .and_then(|v| v.ancestor(gtk4::ScrolledWindow::static_type()))
                .and_then(|w| w.downcast::<gtk4::ScrolledWindow>().ok())
            else {
                return;
            };
            if with_ui(|ui| std::mem::replace(&mut ui.watched, true)) {
                return;
            }
            scroller.hadjustment().connect_notify_local(Some("page-size"), move |_, _| on_viewport_resized(app));
            // Gone with its window (tests build one per case): a pending refit
            // would reach the freed view, and the next scroller gets watched
            scroller.connect_destroy(|_| {
                let pending = with_ui(|ui| {
                    ui.watched = false;
                    ui.refit_timeout.take()
                });
                if let Some(id) = pending {
                    id.remove();
                }
            });
        }
    }

    /// Re-render the shown PDF if the viewport width changed since it was fitted.
    pub fn pdf_preview_refit(app: App) {
        let shown = preview_state_kind(app) == FILE_KIND_PDF && preview_state_raw(app) == FALSE;
        if !shown || !app.text_view.is_set() {
            return;
        }
        let w = pdf_fit_width(app);
        if w != with_ui(|ui| ui.last_fit_w) && w > 700 {
            app_emit(app, APP_EVENT_PREVIEW_STALE);
        }
    }

    /// # Safety
    /// `app` is a valid AppData with its preview view and buffer; name and
    /// full are C strings
    pub unsafe fn render_pdf_preview(app: App, name: *const c_char, full: *const c_char) {
        cancel_preview(app);
        let cancellable = gio::Cancellable::new();
        app.preview_cancellable.set(Some(cancellable.clone()));

        watch_viewport(app);
        let max_w = pdf_fit_width(app);
        with_ui(|ui| ui.last_fit_w = max_w);

        let full_path: Option<PathBuf> = preview_full_path(full);
        // Zoomed pages are at most 4096 px wide (memory)
        let zoom = preview_state_zoom(app);
        // Shown again: the pages it will come back to first
        let full_bytes = crate::glib::cstr(full).unwrap_or_default();
        let first_page = pages_of(app).filter(|p| p.path == full_bytes).and_then(|p| p.top_place()).map_or(0, |t| t.0);
        let task = Task {
            name: crate::glib::cstr(name).unwrap_or_default().to_vec(),
            full: crate::glib::cstr(full).unwrap_or_default().to_vec(),
            render_raw: preview_state_raw(app) != FALSE,
            whole: preview_full_wanted(app, full_path.as_deref()),
            max_w: ((max_w as f64 * if zoom > 0.0 { zoom } else { 1.0 }) as c_int).min(4096),
            first_page: first_page as c_int,
            page_count: FIRST_RENDER_PAGES,
            ..Task::default()
        };
        start_task(app, task, cancellable);
    }

}

#[cfg(not(have_poppler))]
pub use without_poppler::*;

#[cfg(not(have_poppler))]
mod without_poppler {
    use super::*;
    use std::ffi::c_uint;

    pub fn pdf_preview_refit(_app: App) {}

    pub fn pdf_preview_show_point(_app: App, _page: c_int, _y: f64, _align: f64) -> bool {
        false
    }

    pub fn pdf_preview_point_align(_app: App, _page: c_int, _y: f64) -> f64 {
        -1.0
    }

    pub fn pdf_preview_jump(_app: App, _direction: c_int) -> bool {
        false
    }

    pub fn pdf_preview_shown(_app: App) -> bool {
        false
    }

    pub fn pdf_preview_goto(_app: App) {}

    pub fn pdf_preview_key(_app: App, _keyval: c_uint, _state: c_uint, _meta_g: bool) -> bool {
        false
    }

    pub fn pdf_preview_page_at(_app: App, _x: c_int, _y: c_int) -> Option<(c_int, f64, f64)> {
        None
    }

    /// # Safety
    /// `app` is a valid AppData with its preview buffer; name a C string
    pub unsafe fn render_pdf_preview(app: App, name: *const c_char, _full: *const c_char) {
        cancel_preview(app);
        let msg = crate::glib::printf_s(
            &tr("[ PDF preview disabled for %s:\n  install libpoppler-glib-dev then rebuild (make). ]"),
            crate::glib::cstr(name).unwrap_or_default());
        if let Some(buffer) = buffer_of(app) {
            buffer.set_text(&String::from_utf8_lossy(&msg));
        }
    }
}

//! PDF preview (preview/pdf.rs): the pages of a PDF (PostScript and DVI
//! through their PDF conversion) rendered by poppler in a worker thread
//! (pdf_worker.rs) and shown in the preview's text view as pictures under
//! page badges, a few first then the next ones as they come; or their
//! text (m). The document outline goes to the tagbar. Without poppler
//! (HAVE_POPPLER), a message says how to get it.

use crate::core::app_types::AppData;
use crate::gettext::tr;
use gtk4::gio;
use gtk4::glib::translate::{from_glib_borrow, from_glib_full, Borrowed};
use gtk4::prelude::*;
use std::ffi::{c_char, c_int};

/// The preview's buffer (borrowed: no reference taken), None without one (tests)
///
/// # Safety
/// `app` the application's data.
unsafe fn buffer_of(app: *mut AppData) -> Option<Borrowed<gtk4::TextBuffer>> {
    (!(*app).buffer.is_null()).then(|| from_glib_borrow((*app).buffer))
}

/// Cancel the preview's task, if any, and forget its cancellable
///
/// # Safety
/// `app` the application's data.
unsafe fn cancel_preview(app: *mut AppData) {
    let old = (*app).preview_cancellable;
    if !old.is_null() {
        let old: gio::Cancellable = from_glib_full(old.cast::<gio::ffi::GCancellable>());
        old.cancel();
        (*app).preview_cancellable = std::ptr::null_mut();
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
    use crate::gettext::ntr;
    use crate::glib::{printf, printf_strs, Arg, FALSE};
    use crate::gtk_glue::set_data_ptr;
    use crate::preview::pdf_worker::{clamp, Mark, Task, MAX_RENDER_PAGES, PAGE_SCALE_KEY, PREVIEW_BYTES};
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
    use gtk4::glib;
    use gtk4::glib::translate::IntoGlibPtr;
    use gtk4::pango::ffi::PANGO_WEIGHT_BOLD as WEIGHT_BOLD;
    use std::cell::RefCell;
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::rc::Rc;
    use std::time::Duration;

    /// Start of the page badges, found again by PgUp / PgDn (not translated)
    const PAGE_BADGE_PREFIX: &str = "─── ";
    /// Pages rendered before the preview is first shown; the others follow
    const FIRST_RENDER_PAGES: c_int = 3;
    /// Pages rendered by each next task: they show as they come
    const NEXT_RENDER_PAGES: c_int = 3;

    /// The state of the UI thread
    #[derive(Default)]
    struct Ui {
        /// The bookmarks of the preview shown (its cancellable), and the
        /// buffer line of each page shown so far (-1: not shown)
        owner: Option<gio::Cancellable>,
        marks: Option<Vec<Mark>>,
        page_lines: Option<Vec<c_int>>,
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
    ///
    /// # Safety
    /// `app` the application's data.
    unsafe fn view_of(app: *mut AppData) -> Option<Borrowed<gtk4::TextView>> {
        (!(*app).text_view.is_null()).then(|| from_glib_borrow((*app).text_view.cast::<gtk4::ffi::GtkTextView>()))
    }

    /// c is the preview's cancellable now
    ///
    /// # Safety
    /// `app` the application's data.
    unsafe fn is_current(app: *mut AppData, c: &gio::Cancellable) -> bool {
        c.as_ptr() == (*app).preview_cancellable.cast()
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

    /// The bookmarks read by a task, for the preview shown
    ///
    /// # Safety
    /// `app` the application's data.
    unsafe fn outline_take_marks(app: *mut AppData, task: &mut Task) {
        let current = (*app).preview_cancellable;
        with_ui(|ui| {
            let owner_ok = ui.owner.as_ref().is_some_and(|o| o.as_ptr() == current.cast());
            if !owner_ok || ui.marks.is_some() || task.marks.as_ref().is_none_or(|m| m.is_empty()) {
                return;
            }
            ui.marks = task.marks.take();
        });
    }

    /// A new preview of task (its cancellable: the preview's)
    ///
    /// # Safety
    /// `app` the application's data.
    unsafe fn outline_reset(app: *mut AppData, task: &mut Task, cancellable: &gio::Cancellable) {
        let kept = with_ui(|ui| {
            ui.owner = None;
            ui.marks = None;
            ui.page_lines = None;
            if task.total_pages <= 0 {
                return false;
            }
            ui.owner = Some(cancellable.clone());
            true
        });
        if !kept {
            return;
        }
        outline_take_marks(app, task);
        with_ui(|ui| ui.page_lines = Some(vec![-1; task.total_pages as usize]));
    }

    fn outline_note_page(owner: &gio::Cancellable, page: c_int, at: &gtk4::TextIter) {
        with_ui(|ui| {
            if ui.owner.as_ref() != Some(owner) || page < 0 {
                return;
            }
            if let Some(slot) = ui.page_lines.as_mut().and_then(|lines| lines.get_mut(page as usize)) {
                *slot = at.line();
            }
        });
    }

    /// Hand the bookmarks of the pages shown to the tagbar; a group without a
    /// page of its own goes to the page of the next bookmark
    ///
    /// # Safety
    /// `app` the application's data.
    unsafe fn outline_publish(app: *mut AppData) {
        let current = (*app).preview_cancellable;
        let found = with_ui(|ui| {
            let owner = ui.owner.clone().filter(|o| o.as_ptr() == current.cast())?;
            let marks = ui.marks.as_ref()?;
            let lines: &[c_int] = ui.page_lines.as_deref().unwrap_or(&[]);
            let mut entries = Vec::new();
            let mut next_page = -1;
            let mut pages = vec![0; marks.len()];
            for k in (1..=marks.len()).rev() {
                let m = &marks[k - 1];
                if m.page >= 0 {
                    next_page = m.page;
                }
                pages[k - 1] = if m.page >= 0 { m.page } else { next_page };
            }
            for (i, m) in marks.iter().enumerate() {
                let page = pages[i];
                if page < 0 || page as usize >= lines.len() {
                    continue;
                }
                let line = lines[page as usize];
                if line < 0 {
                    continue;
                }
                let Some(mut e) = CodeOutlineEntry::heading(&m.title, m.level, line) else {
                    continue;
                };
                e.column = i as c_int; // keeps the outline order on a page
                entries.push(e);
            }
            Some((owner, entries))
        });
        if let Some((owner, entries)) = found {
            preview_tagbar_set_outline(app, owner.as_ptr(), Some(Rc::new(entries)));
        }
    }

    /// Run task in a worker thread with the preview's cancellable, then show
    /// its result
    fn start_task(app: *mut AppData, mut task: Task, cancellable: gio::Cancellable) {
        let cancel = cancellable.clone();
        let worker = gio::spawn_blocking(move || {
            task.run(&cancel);
            task
        });
        glib::MainContext::default().spawn_local(async move {
            if let Ok(mut task) = worker.await {
                // SAFETY: the application's data, alive while its preview runs
                unsafe { on_ready(app, &mut task, &cancellable) };
            }
        });
    }

    /// Append the rendered pages of a task at the end of the preview, then start
    /// the task of the next pages (or say how many pages are not shown)
    ///
    /// # Safety
    /// `app` the application's data with its buffer.
    unsafe fn append_pdf_pages(app: *mut AppData, task: &mut Task, cancellable: &gio::Cancellable) {
        if task.error_msg.is_some() || task.page_textures.is_none() {
            return;
        }
        outline_take_marks(app, task);
        let Some(buffer) = buffer_of(app) else { return };
        let mut iter = buffer.end_iter();
        let textures = task.page_textures.as_deref().unwrap_or(&[]);
        let render_count = textures.len();
        for (i, tex) in textures.iter().enumerate() {
            outline_note_page(cancellable, task.first_page + i as c_int, &iter);
            let page = printf(&tr("Page %1$d of %2$d"), &[Arg::D(task.first_page + i as c_int + 1),
                                                           Arg::D(task.total_pages)]);
            let badge = format!("{PAGE_BADGE_PREFIX}{} ───\n\n", text(&page));
            insert_tagged(&buffer, &mut iter, badge.as_bytes(), "pdf_page_badge");

            buffer.insert_paintable(&mut iter, tex);
            let mut start_img = iter;
            start_img.backward_char();
            buffer.apply_tag_by_name("pdf_center", &start_img, &iter);
            insert_tagged(&buffer, &mut iter, b"\n\n", "pdf_center");
        }
        outline_publish(app);
        let shown = task.first_page + render_count as c_int;
        let limit = task.page_limit();
        if shown < limit && render_count > 0 {
            // The next pages, in the background (same cancellable: a new selection drops them)
            let next = Task {
                name: task.name.clone(),
                full: task.full.clone(),
                render_raw: false,
                max_w: task.max_w,
                first_page: shown,
                page_count: NEXT_RENDER_PAGES,
                converted: task.converted,
                is_dvi: task.is_dvi,
                whole: task.whole,
                session: task.session.take(),
                total_pages: task.total_pages,
                read_marks: task.first_page == 0 && !task.read_marks,
                ..Task::default()
            };
            start_task(app, next, cancellable.clone());
            return;
        }
        if task.total_pages > limit {
            let notice = printf(&tr("[ Showing first %1$d of %2$d pages • press m for the extracted text ]\n\n"),
                                &[Arg::D(limit), Arg::D(task.total_pages)]);
            insert_tagged(&buffer, &mut iter, &notice, "pdf_meta");
        }
    }

    /// A task is done: show its result if its preview is still the current one
    ///
    /// # Safety
    /// `app` the application's data with its preview view and buffer, unless
    /// cancellable is cancelled.
    unsafe fn on_ready(app: *mut AppData, task: &mut Task, cancellable: &gio::Cancellable) {
        if cancellable.is_cancelled() || !is_current(app, cancellable) {
            return;
        }
        preview_busy_stop(app); // the first pages are ready

        if task.first_page > 0 {
            append_pdf_pages(app, task, cancellable);
            return;
        }
        let Some(buffer) = buffer_of(app) else { return };

        apply_viewer_language(app, std::ptr::null(), std::ptr::null());
        if let Some(view) = view_of(app) {
            view_monospace(&*view, false);
            view.set_wrap_mode(gtk4::WrapMode::WordChar);
            view_text_padding(&*view);

            if let Some(hadj) = view.hadjustment() {
                hadj.set_value(hadj.lower());
            }
            if let Some(vadj) = view.vadjustment() {
                vadj.set_value(vadj.lower());
            }
        }

        buffer.set_text("");
        search_forget_viewer_match(app);
        outline_reset(app, task, cancellable);

        if let Some(msg) = &task.error_msg {
            buffer.set_text(&text(msg));
            return;
        }

        ensure_pdf_tags(&buffer);
        // Pages not shown (a PDF only, a conversion has no more): offer them all
        if !task.converted {
            let shown = if task.render_raw {
                if task.text_cut { task.page_texts.as_ref().map_or(0, |t| t.len()) as c_int } else { task.total_pages }
            } else {
                task.page_limit()
            };
            preview_full_update_count(app, Some(crate::glib::path_from_bytes(&task.full).as_path()), shown as i64,
                                      task.total_pages as i64, PREVIEW_FULL_PAGES);
        }

        let mut iter = buffer.end_iter();

        // Top spacing
        insert_tagged(&buffer, &mut iter, b"\n", "pdf_center");

        // Header title (document title or file name)
        let header_text = match task.doc_title.as_deref().filter(|t| !t.is_empty()) {
            Some(title) => [title, &b" ("[..], &task.name, &b")\n"[..]].concat(),
            None => [&task.name[..], &b"\n"[..]].concat(),
        };
        text_insert_file_icon_at(&buffer, &mut iter, &task.name, false, Some("pdf_header"));
        insert_tagged(&buffer, &mut iter, &header_text, "pdf_header");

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
        insert_tagged(&buffer, &mut iter, &meta_text, "pdf_meta");

        if !task.render_raw && task.page_textures.is_some() {
            set_data_ptr(&*buffer, c"minimap_paged", 1 as *mut c_void);
            append_pdf_pages(app, task, cancellable);
        } else {
            set_data_ptr(&*buffer, c"minimap_paged", std::ptr::null_mut());
        }
        if task.render_raw {
            if let Some(texts) = task.page_texts.as_deref() {
                for (i, page_text) in texts.iter().enumerate() {
                    outline_note_page(cancellable, i as c_int, &iter);
                    let page_hdr = printf(&tr("--- Page %1$u of %2$d ---\n\n"),
                                          &[Arg::U((i + 1) as u32), Arg::D(task.total_pages)]);
                    insert_tagged(&buffer, &mut iter, &page_hdr, "pdf_text_header");

                    if !page_text.is_empty() {
                        buffer.insert(&mut iter, &text(page_text));
                    } else {
                        buffer.insert(&mut iter, &text(tr("(no text on this page)\n").to_bytes()));
                    }
                    buffer.insert(&mut iter, "\n\n");
                }
                if task.text_cut {
                    let notice = printf(&tr("[ Text shown up to page %1$u of %2$d (first %3$d KB) ]\n\n"),
                                        &[Arg::U(texts.len() as u32), Arg::D(task.total_pages),
                                          Arg::D((PREVIEW_BYTES / 1024) as c_int)]);
                    insert_tagged(&buffer, &mut iter, &notice, "pdf_meta");
                }
                outline_publish(app);
            }
        }
    }

    /// The next page badge from `from` before limit: (match start, match end)
    fn next_badge(from: &gtk4::TextIter, limit: Option<&gtk4::TextIter>) -> Option<(gtk4::TextIter, gtk4::TextIter)> {
        from.forward_search(PAGE_BADGE_PREFIX, gtk4::TextSearchFlags::TEXT_ONLY, limit)
    }

    /// The preview shows rendered PDF pages
    ///
    /// # Safety
    /// `app` the application's data.
    unsafe fn shows_pages(app: *mut AppData) -> bool {
        preview_state_kind(app) == FILE_KIND_PDF && preview_state_raw(app) == FALSE
    }

    /// The scale of a page picture (pixels per PDF point), None for another picture
    fn page_scale(picture: &gtk4::gdk::Paintable) -> Option<f64> {
        // SAFETY: pdf_worker.rs keeps an f64 under this key
        unsafe { picture.data::<f64>(PAGE_SCALE_KEY).map(|p| *p.as_ref()) }
    }

    /// PDF preview: scroll to the next (direction > 0) or previous page. False
    /// if the preview does not show rendered PDF pages.
    ///
    /// # Safety
    /// `app` is a valid AppData with its preview view and buffer
    pub unsafe fn pdf_preview_jump(app: *mut AppData, direction: c_int) -> bool {
        if !shows_pages(app) {
            return false;
        }
        // The page badges, from the first: the next one below the scroll
        // position, or the last one above it. Vertical scroll only (the badges
        // are centered: scroll_to_iter would also scroll sideways).
        let (Some(view), Some(buffer)) = (view_of(app), buffer_of(app)) else {
            return true;
        };
        let Some(vadj) = view.vadjustment() else {
            return true;
        };
        let current = vadj.value();
        let mut from = buffer.start_iter();
        let mut target: f64 = if direction > 0 { -1.0 } else { 0.0 };
        while let Some((match_start, match_end)) = next_badge(&from, None) {
            let rect = view.iter_location(&match_start);
            if direction > 0 && rect.y() as f64 > current + 2.0 {
                target = rect.y() as f64;
                break;
            }
            if direction < 0 && (rect.y() as f64) < current - 2.0 {
                target = rect.y() as f64;
            }
            from = match_end;
        }
        if target >= 0.0 {
            vadj.set_value(target);
        }
        true
    }

    /// Height in the buffer of the point y (PDF points from the top) of page; None
    /// if the preview does not show that page rendered (yet)
    ///
    /// # Safety
    /// `app` the application's data.
    unsafe fn point_top(app: *mut AppData, page: c_int, y: f64) -> Option<f64> {
        if !shows_pages(app) || page < 0 {
            return None;
        }
        // The picture of the page follows its badge
        let (view, buffer) = (view_of(app)?, buffer_of(app)?);
        let mut from = buffer.start_iter();
        let mut n = 0;
        while let Some((_, match_end)) = next_badge(&from, None) {
            from = match_end;
            let before = n < page;
            n += 1;
            if before {
                continue;
            }
            let mut it = match_end;
            let mut i = 0;
            while i < 256 && it.paintable().is_none() {
                if !it.forward_char() {
                    return None;
                }
                i += 1;
            }
            let picture = it.paintable()?;
            let scale = page_scale(&picture)?;
            let rect = view.iter_location(&it);
            // The picture stands on the line's baseline: its top is its height above the line's bottom
            let bottom = rect.y().wrapping_add(rect.height());
            return Some(bottom.wrapping_sub(picture.intrinsic_height()) as f64 + y * scale);
        }
        None
    }

    /// PDF preview: scroll to the point y (PDF points from the top) of page
    /// (0-based), at height align of the view (0: top, 1: bottom). False if the
    /// preview does not show that page rendered (yet).
    ///
    /// # Safety
    /// `app` is a valid AppData with its preview buffer
    pub unsafe fn pdf_preview_show_point(app: *mut AppData, page: c_int, y: f64, align: f64) -> bool {
        let Some(top) = point_top(app, page, y) else {
            return false;
        };
        if let Some(vadj) = view_of(app).and_then(|v| v.vadjustment()) {
            let target = top - clamp(align, 0.0, 1.0) * vadj.page_size();
            vadj.set_value(clamp(target, vadj.lower(), vadj.upper() - vadj.page_size()));
        }
        true
    }

    /// Height in the view (0: top, 1: bottom) of the point y of page, -1 if it is
    /// not on screen
    ///
    /// # Safety
    /// `app` is a valid AppData with its preview buffer
    pub unsafe fn pdf_preview_point_align(app: *mut AppData, page: c_int, y: f64) -> f64 {
        let Some(top) = point_top(app, page, y) else {
            return -1.0;
        };
        let Some(view) = view_of(app) else {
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
    ///
    /// # Safety
    /// `app` is a valid AppData with its preview buffer
    pub unsafe fn pdf_preview_page_at(app: *mut AppData, x: c_int, y: c_int) -> Option<(c_int, f64, f64)> {
        if !shows_pages(app) {
            return None;
        }
        let (view, buffer) = (view_of(app)?, buffer_of(app)?);
        // The character under the point: get_iter_at_location() gives the
        // iter after the picture on its right half
        let (it, _trailing) = view.iter_at_position(x, y)?;
        let picture = it.paintable()?;
        let scale = page_scale(&picture).filter(|s| *s > 0.0)?;
        let rect = view.iter_location(&it);
        // As in point_top(): the picture stands on the line's baseline
        let top = rect.y().wrapping_add(rect.height()).wrapping_sub(picture.intrinsic_height()) as f64;
        let dx = x.wrapping_sub(rect.x()) as f64;
        let dy = y as f64 - top;
        if dx < 0.0 || dy < 0.0 || dx > picture.intrinsic_width() as f64 || dy > picture.intrinsic_height() as f64 {
            return None;
        }
        // Its page: the badges before it
        let mut n = 0;
        let mut from = buffer.start_iter();
        while let Some((_, match_end)) = next_badge(&from, Some(&it)) {
            n += 1;
            from = match_end;
        }
        if n == 0 {
            return None;
        }
        Some((n - 1, dx / scale, dy / scale))
    }

    /// Width the pages are fitted to. Measure the viewport, not the text view: the
    /// view can be wider than the scrolled window when the previous file had long
    /// unwrapped lines.
    ///
    /// # Safety
    /// `app` the application's data with its text view.
    unsafe fn pdf_fit_width(app: *mut AppData) -> c_int {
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

    /// The viewport was resized (editor pane opened, pane dragged...): refit once
    /// the size has settled.
    fn on_viewport_resized(app: *mut AppData) {
        let old = with_ui(|ui| ui.refit_timeout.take());
        if let Some(id) = old {
            id.remove();
        }
        let id = glib::timeout_add_local_once(Duration::from_millis(150), move || {
            // Done: forget the source (removed by GLib)
            drop(with_ui(|ui| ui.refit_timeout.take()));
            // SAFETY: the application's data, alive with its scroller (the
            // timeout goes with it)
            unsafe { pdf_preview_refit(app) };
        });
        with_ui(|ui| ui.refit_timeout = Some(id));
    }

    /// # Safety
    /// `app` the application's data with its text view.
    unsafe fn watch_viewport(app: *mut AppData) {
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

    /// Re-render the shown PDF if the viewport width changed since it was fitted.
    ///
    /// # Safety
    /// `app` is a valid AppData
    pub unsafe fn pdf_preview_refit(app: *mut AppData) {
        if !shows_pages(app) || (*app).text_view.is_null() {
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
    pub unsafe fn render_pdf_preview(app: *mut AppData, name: *const c_char, full: *const c_char) {
        cancel_preview(app);
        let cancellable = gio::Cancellable::new();
        (*app).preview_cancellable =
            IntoGlibPtr::<*mut gio::ffi::GCancellable>::into_glib_ptr(cancellable.clone()).cast();

        watch_viewport(app);
        let max_w = pdf_fit_width(app);
        with_ui(|ui| ui.last_fit_w = max_w);

        let full_path: Option<PathBuf> = preview_full_path(full);
        // Zoomed pages are at most 4096 px wide (memory: up to MAX_RENDER_PAGES textures)
        let zoom = preview_state_zoom(app);
        let task = Task {
            name: crate::glib::cstr(name).unwrap_or_default().to_vec(),
            full: crate::glib::cstr(full).unwrap_or_default().to_vec(),
            render_raw: preview_state_raw(app) != FALSE,
            whole: preview_full_wanted(app, full_path.as_deref()),
            max_w: ((max_w as f64 * if zoom > 0.0 { zoom } else { 1.0 }) as c_int).min(4096),
            first_page: 0,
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

    /// # Safety
    /// Nothing is read
    pub unsafe fn pdf_preview_refit(_app: *mut AppData) {}

    /// # Safety
    /// Nothing is read
    pub unsafe fn pdf_preview_show_point(_app: *mut AppData, _page: c_int, _y: f64, _align: f64) -> bool {
        false
    }

    /// # Safety
    /// Nothing is read
    pub unsafe fn pdf_preview_point_align(_app: *mut AppData, _page: c_int, _y: f64) -> f64 {
        -1.0
    }

    /// # Safety
    /// Nothing is read
    pub unsafe fn pdf_preview_jump(_app: *mut AppData, _direction: c_int) -> bool {
        false
    }

    /// # Safety
    /// Nothing is read
    pub unsafe fn pdf_preview_page_at(_app: *mut AppData, _x: c_int, _y: c_int) -> Option<(c_int, f64, f64)> {
        None
    }

    /// # Safety
    /// `app` is a valid AppData with its preview buffer; name a C string
    pub unsafe fn render_pdf_preview(app: *mut AppData, name: *const c_char, _full: *const c_char) {
        cancel_preview(app);
        let msg = crate::glib::printf_s(
            &tr("[ PDF preview disabled for %s:\n  install libpoppler-glib-dev then rebuild (make). ]"),
            crate::glib::cstr(name).unwrap_or_default());
        if let Some(buffer) = buffer_of(app) {
            buffer.set_text(&String::from_utf8_lossy(&msg));
        }
    }
}

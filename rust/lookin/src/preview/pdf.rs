//! PDF preview (src/preview/pdf.h): the pages of a PDF (PostScript and DVI
//! through their PDF conversion) rendered by poppler in a worker thread
//! (pdf_worker.rs) and shown in the preview's text view as pictures under
//! page badges, a few first then the next ones as they come; or their
//! text (m). The document outline goes to the tagbar. Without poppler
//! (HAVE_POPPLER), a message says how to get it.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::AppData;
use crate::gettext::tr;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as glib;
use std::ffi::{c_char, c_int};

#[cfg(have_poppler)]
pub use with_poppler::*;

#[cfg(have_poppler)]
mod with_poppler {
    use super::*;
    use crate::code::code_outline_tree::{code_outline_entries_new, code_outline_heading_new};
    use crate::core::app_events::app_emit;
    use crate::glib::{Gboolean, FALSE, TRUE};
    use crate::gettext::ntr;
    use crate::preview::pdf_worker::{clamp, task_data_free, thread_func, TaskData, MAX_RENDER_PAGES,
                                     PAGE_SCALE_KEY, PREVIEW_BYTES};
    use crate::preview::preview_busy::preview_busy_stop;
    use crate::preview::preview_full::{preview_full_update_count, preview_full_wanted, PREVIEW_FULL_PAGES};
    use crate::preview::preview_state::{preview_state_kind, preview_state_raw, preview_state_zoom};
    use crate::preview::preview_tagbar::preview_tagbar_set_outline;
    use crate::search::search::search_forget_viewer_match;
    use crate::theme::icons::text_insert_file_icon;
    use crate::theme::text_style::{apply_viewer_language, set_view_monospace, set_view_text_padding};
    use crate::theme::text_tags::text_tag_make;
    use crate::widgets::minimap::minimap_viewer_is_hidden;
    use crate::widgets::minimap_render::MINIMAP_WIDTH;
    use gtk4::gdk::ffi as gdk;
    use gtk4::gio::ffi as gio;
    use gtk4::glib::gobject_ffi as gobject;
    use std::cell::UnsafeCell;
    use std::ffi::{c_uint, c_ulong, c_void, CStr};
    use std::ptr::{null, null_mut};

    /// Start of the page badges, found again by PgUp / PgDn (not translated)
    const PAGE_BADGE_PREFIX: &CStr = c"─── ";
    /// Pages rendered before the preview is first shown; the others follow
    const FIRST_RENDER_PAGES: c_int = 3;
    /// Pages rendered by each next task: they show as they come
    const NEXT_RENDER_PAGES: c_int = 3;
    /// FONT_SCALE_TITLE, FONT_SCALE_SMALL (fonts.h)
    const FONT_SCALE_TITLE: f64 = 1.2;
    const FONT_SCALE_SMALL: f64 = 0.85;
    /// PANGO_WEIGHT_BOLD
    const WEIGHT_BOLD: c_int = 700;
    /// FILE_KIND_PDF (file_types.h)
    const FILE_KIND_PDF: c_int = 5;
    /// APP_EVENT_PREVIEW_STALE (app_events.h)
    const APP_EVENT_PREVIEW_STALE: c_int = 6;

    /// The state of the UI thread
    struct Ui {
        /// The bookmarks of the preview shown (its cancellable, ref'd), and
        /// the buffer line of each page shown so far (-1: not shown)
        owner: *mut gio::GCancellable,
        marks: Option<Vec<crate::preview::pdf_worker::Mark>>,
        page_lines: Option<Vec<c_int>>,
        /// Width of the last PDF render
        last_fit_w: c_int,
        refit_timeout_id: c_uint,
        watched: bool,
    }

    struct UiCell(UnsafeCell<Ui>);
    // SAFETY: only the UI thread touches it
    unsafe impl Sync for UiCell {}

    static UI: UiCell = UiCell(UnsafeCell::new(Ui {
        owner: null_mut(),
        marks: None,
        page_lines: None,
        last_fit_w: 0,
        refit_timeout_id: 0,
        watched: false,
    }));

    /// The UI thread's state (never held across a call that may come back here)
    unsafe fn ui() -> &'static mut Ui {
        &mut *UI.0.get()
    }

    /// A value of a tag property, set as the property's own type
    enum Val<'a> {
        Int(c_int),
        Double(f64),
        Str(&'a CStr),
    }

    /// text_tag_create() of these properties (role values such as "@fg_strong"
    /// resolved and followed by text_tags)
    unsafe fn tag_create(buffer: *mut gtk::GtkTextBuffer, name: &CStr, props: &[(&CStr, Val)]) {
        let klass = gobject::g_type_class_ref(gtk::gtk_text_tag_get_type()) as *mut gobject::GObjectClass;
        let mut values: Vec<gobject::GValue> = Vec::with_capacity(props.len());
        let mut names: Vec<*const c_char> = Vec::with_capacity(props.len());
        for (property, val) in props {
            let pspec = gobject::g_object_class_find_property(klass, property.as_ptr());
            let mut v: gobject::GValue = std::mem::zeroed();
            gobject::g_value_init(&mut v, (*pspec).value_type);
            match val {
                Val::Int(i) => {
                    if gobject::g_type_check_value_holds(&v, gobject::G_TYPE_ENUM) != FALSE {
                        gobject::g_value_set_enum(&mut v, *i);
                    } else {
                        gobject::g_value_set_int(&mut v, *i);
                    }
                }
                Val::Double(d) => gobject::g_value_set_double(&mut v, *d),
                Val::Str(s) => gobject::g_value_set_string(&mut v, s.as_ptr()),
            }
            values.push(v);
            names.push(property.as_ptr());
        }
        text_tag_make(buffer, name.as_ptr(), FALSE, props.len() as u32, names.as_ptr(), values.as_ptr(), null(),
                      null());
        for v in values.iter_mut() {
            gobject::g_value_unset(v);
        }
        gobject::g_type_class_unref(klass.cast());
    }

    unsafe fn ensure_pdf_tags(buffer: *mut gtk::GtkTextBuffer) {
        let tags = gtk::gtk_text_buffer_get_tag_table(buffer);
        let missing = |name: &CStr| gtk::gtk_text_tag_table_lookup(tags, name.as_ptr()).is_null();
        if missing(c"pdf_center") {
            gtk::gtk_text_buffer_create_tag(buffer, c"pdf_center".as_ptr(), c"justification".as_ptr(),
                                            gtk::GTK_JUSTIFY_CENTER, null::<c_char>());
        }
        if missing(c"pdf_header") {
            tag_create(buffer, c"pdf_header", &[(c"justification", Val::Int(gtk::GTK_JUSTIFY_CENTER)),
                                                (c"weight", Val::Int(WEIGHT_BOLD)),
                                                (c"scale", Val::Double(FONT_SCALE_TITLE)),
                                                (c"foreground", Val::Str(c"@fg_strong"))]);
        }
        if missing(c"pdf_meta") {
            tag_create(buffer, c"pdf_meta", &[(c"justification", Val::Int(gtk::GTK_JUSTIFY_CENTER)),
                                              (c"foreground", Val::Str(c"@fg_subtle")),
                                              (c"scale", Val::Double(FONT_SCALE_SMALL))]);
        }
        if missing(c"pdf_page_badge") {
            tag_create(buffer, c"pdf_page_badge", &[(c"justification", Val::Int(gtk::GTK_JUSTIFY_CENTER)),
                                                    (c"weight", Val::Int(WEIGHT_BOLD)),
                                                    (c"foreground", Val::Str(c"@fg_muted")),
                                                    (c"scale", Val::Double(FONT_SCALE_SMALL))]);
        }
        if missing(c"pdf_text_header") {
            tag_create(buffer, c"pdf_text_header", &[(c"weight", Val::Int(WEIGHT_BOLD)),
                                                     (c"foreground", Val::Str(c"@fg_strong"))]);
        }
    }

    /// Insert text at iter with the named tag
    unsafe fn insert_tagged(buffer: *mut gtk::GtkTextBuffer, iter: *mut gtk::GtkTextIter, text: *const c_char,
                            tag: &CStr) {
        gtk::gtk_text_buffer_insert_with_tags_by_name(buffer, iter, text, -1, tag.as_ptr(), null::<c_char>());
    }

    /// Insert a g_malloc'd text at iter with the named tag, then free it
    unsafe fn insert_owned(buffer: *mut gtk::GtkTextBuffer, iter: *mut gtk::GtkTextIter, text: *mut c_char,
                           tag: &CStr) {
        insert_tagged(buffer, iter, text, tag);
        glib::g_free(text.cast());
    }

    /// The bookmarks read by a task, for the preview shown
    unsafe fn outline_take_marks(app: *mut AppData, td: &mut TaskData) {
        let ui = ui();
        if ui.owner != (*app).preview_cancellable || ui.marks.is_some() || td.marks.as_ref().is_none_or(|m| m.is_empty())
        {
            return;
        }
        ui.marks = td.marks.take();
    }

    unsafe fn outline_reset(app: *mut AppData, td: &mut TaskData) {
        let ui = ui();
        if !ui.owner.is_null() {
            gobject::g_object_unref(ui.owner.cast());
            ui.owner = null_mut();
        }
        ui.marks = None;
        ui.page_lines = None;
        if td.total_pages <= 0 {
            return;
        }
        ui.owner = gobject::g_object_ref((*app).preview_cancellable.cast()).cast();
        outline_take_marks(app, td);
        (*UI.0.get()).page_lines = Some(vec![-1; td.total_pages as usize]);
    }

    unsafe fn outline_note_page(owner: *mut gio::GCancellable, page: c_int, at: *const gtk::GtkTextIter) {
        let ui = ui();
        if ui.owner != owner || page < 0 {
            return;
        }
        if let Some(slot) = ui.page_lines.as_mut().and_then(|lines| lines.get_mut(page as usize)) {
            *slot = gtk::gtk_text_iter_get_line(at);
        }
    }

    /// Hand the bookmarks of the pages shown to the tagbar; a group without a
    /// page of its own goes to the page of the next bookmark
    unsafe fn outline_publish(app: *mut AppData) {
        let ui = ui();
        let (Some(marks), false) = (ui.marks.as_ref(), ui.owner.is_null() || ui.owner != (*app).preview_cancellable)
        else {
            return;
        };
        let lines: &[c_int] = ui.page_lines.as_deref().unwrap_or(&[]);
        let entries = code_outline_entries_new();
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
            let e = code_outline_heading_new(m.title, m.level, line);
            if e.is_null() {
                continue;
            }
            (*e).column = i as c_int; // keeps the outline order on a page
            glib::g_ptr_array_add(entries.cast(), e.cast());
        }
        let owner = ui.owner;
        preview_tagbar_set_outline(app, owner, entries.cast());
        glib::g_ptr_array_unref(entries.cast());
    }

    /// Start the task of td in a thread (the preview's cancellable)
    unsafe fn start_task(app: *mut AppData, td: Box<TaskData>) {
        let task = gio::g_task_new(null_mut(), (*app).preview_cancellable, Some(on_ready), null_mut());
        gio::g_task_set_task_data(task, Box::into_raw(td).cast(), Some(task_data_free));
        gio::g_task_run_in_thread(task, Some(thread_func));
        gobject::g_object_unref(task.cast());
    }

    /// Append the rendered pages of a task at the end of the preview, then start
    /// the task of the next pages (or say how many pages are not shown)
    unsafe fn append_pdf_pages(app: *mut AppData, td: &mut TaskData) {
        if !td.error_msg.is_null() || td.page_textures.is_none() {
            return;
        }
        outline_take_marks(app, td);
        let buffer = (*app).buffer;
        let mut iter: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_end_iter(buffer, &mut iter);
        let textures = td.page_textures.as_deref().unwrap_or(&[]);
        let render_count = textures.len();
        for (i, &tex) in textures.iter().enumerate() {
            outline_note_page((*app).preview_cancellable, td.first_page + i as c_int, &iter);
            let page = glib::g_strdup_printf(tr("Page %1$d of %2$d").as_ptr(), td.first_page + i as c_int + 1,
                                             td.total_pages);
            let badge = glib::g_strdup_printf(c"─── %s ───\n\n".as_ptr(), page);
            glib::g_free(page.cast());
            insert_owned(buffer, &mut iter, badge, c"pdf_page_badge");

            gtk::gtk_text_buffer_insert_paintable(buffer, &mut iter, tex.cast());
            let mut start_img = iter;
            gtk::gtk_text_iter_backward_char(&mut start_img);
            gtk::gtk_text_buffer_apply_tag_by_name(buffer, c"pdf_center".as_ptr(), &start_img, &iter);
            insert_tagged(buffer, &mut iter, c"\n\n".as_ptr(), c"pdf_center");
        }
        outline_publish(app);
        let shown = td.first_page + render_count as c_int;
        let limit = td.page_limit();
        if shown < limit && render_count > 0 {
            // The next pages, in the background (same cancellable: a new selection drops them)
            let mut next = Box::new(TaskData::new(app));
            next.name = glib::g_strdup(td.name);
            next.full = glib::g_strdup(td.full);
            next.render_raw = false;
            next.max_w = td.max_w;
            next.first_page = shown;
            next.page_count = NEXT_RENDER_PAGES;
            next.converted = td.converted;
            next.is_dvi = td.is_dvi;
            next.whole = td.whole;
            next.session = td.session.clone();
            next.total_pages = td.total_pages;
            next.read_marks = td.first_page == 0 && !td.read_marks;
            start_task(app, next);
            return;
        }
        if td.total_pages > limit {
            let notice = glib::g_strdup_printf(
                tr("[ Showing first %1$d of %2$d pages • press m for the extracted text ]\n\n").as_ptr(), limit,
                td.total_pages);
            insert_owned(buffer, &mut iter, notice, c"pdf_meta");
        }
    }

    unsafe extern "C" fn on_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
        let task = res.cast::<gio::GTask>();
        let cancellable = gio::g_task_get_cancellable(task);
        let td = gio::g_task_get_task_data(task).cast::<TaskData>();

        if td.is_null() || gio::g_cancellable_is_cancelled(cancellable) != FALSE
            || cancellable != (*(*td).app).preview_cancellable
        {
            return;
        }
        let td = &mut *td;
        let app = td.app;
        preview_busy_stop(app); // the first pages are ready

        if td.first_page > 0 {
            append_pdf_pages(app, td);
            return;
        }
        let view = (*app).text_view;
        let buffer = (*app).buffer;

        apply_viewer_language(app, null(), null());
        set_view_monospace(view, FALSE);
        gtk::gtk_text_view_set_wrap_mode(view.cast(), gtk::GTK_WRAP_WORD_CHAR);
        set_view_text_padding(view);

        let hadj = gtk::gtk_scrollable_get_hadjustment(view.cast());
        if !hadj.is_null() {
            gtk::gtk_adjustment_set_value(hadj, gtk::gtk_adjustment_get_lower(hadj));
        }
        let vadj = gtk::gtk_scrollable_get_vadjustment(view.cast());
        if !vadj.is_null() {
            gtk::gtk_adjustment_set_value(vadj, gtk::gtk_adjustment_get_lower(vadj));
        }

        gtk::gtk_text_buffer_set_text(buffer, c"".as_ptr(), -1);
        search_forget_viewer_match(app);
        outline_reset(app, td);

        if !td.error_msg.is_null() {
            gtk::gtk_text_buffer_set_text(buffer, td.error_msg, -1);
            return;
        }

        ensure_pdf_tags(buffer);
        // Pages not shown (a PDF only, a conversion has no more): offer them all
        if !td.converted {
            let shown = if td.render_raw {
                if td.text_cut { td.page_texts.as_ref().map_or(0, |t| t.len()) as c_int } else { td.total_pages }
            } else {
                td.page_limit()
            };
            preview_full_update_count(app, td.full, shown as i64, td.total_pages as i64, PREVIEW_FULL_PAGES);
        }

        let mut iter: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_end_iter(buffer, &mut iter);

        // Top spacing
        insert_tagged(buffer, &mut iter, c"\n".as_ptr(), c"pdf_center");

        // Header title (document title or file name)
        let header_text = if !td.doc_title.is_null() && *td.doc_title != 0 {
            glib::g_strdup_printf(c"%s (%s)\n".as_ptr(), td.doc_title, td.name)
        } else {
            glib::g_strdup_printf(c"%s\n".as_ptr(), td.name)
        };
        text_insert_file_icon(buffer, &mut iter, td.name, FALSE, c"pdf_header".as_ptr());
        insert_owned(buffer, &mut iter, header_text, c"pdf_header");

        // Metadata subtitle: pages, version, size, mode toggle hint
        let mode_hint = if td.render_raw {
            tr("  [text mode, press m for rendered pages]")
        } else {
            tr("  [rendered pages, press m for text]")
        };
        let type_text = if td.converted {
            glib::g_strdup(if td.is_dvi { c"DVI".as_ptr() } else { c"PostScript".as_ptr() })
        } else {
            // poppler's version string already starts with "PDF-"
            let mut ver = if !td.doc_ver.is_null() { td.doc_ver as *const c_char } else { c"1.x".as_ptr() };
            if CStr::from_ptr(ver).to_bytes().starts_with(b"PDF-") {
                ver = ver.add(4);
            }
            glib::g_strdup_printf(c"PDF %s".as_ptr(), ver)
        };
        let pages_text = if td.converted && td.total_pages >= MAX_RENDER_PAGES {
            glib::g_strdup_printf(tr("first %d pages").as_ptr(), MAX_RENDER_PAGES)
        } else {
            glib::g_strdup_printf(ntr("%d page", "%d pages", td.total_pages as c_ulong as u64).as_ptr(),
                                  td.total_pages)
        };
        let meta_text = if !td.doc_author.is_null() && *td.doc_author != 0 {
            glib::g_strdup_printf(tr("By %1$s  •  %2$s  •  %3$s  •  %4$s%5$s\n\n").as_ptr(), td.doc_author,
                                  type_text, pages_text, td.size_str, mode_hint.as_ptr())
        } else {
            glib::g_strdup_printf(c"%s  •  %s  •  %s%s\n\n".as_ptr(), type_text, pages_text, td.size_str,
                                  mode_hint.as_ptr())
        };
        glib::g_free(type_text.cast());
        glib::g_free(pages_text.cast());
        insert_owned(buffer, &mut iter, meta_text, c"pdf_meta");

        if !td.render_raw && td.page_textures.is_some() {
            gobject::g_object_set_data(buffer.cast(), c"minimap_paged".as_ptr(), 1 as *mut c_void);
            append_pdf_pages(app, td);
        } else {
            gobject::g_object_set_data(buffer.cast(), c"minimap_paged".as_ptr(), null_mut());
        }
        if td.render_raw {
            if let Some(texts) = td.page_texts.as_deref() {
                for (i, &text) in texts.iter().enumerate() {
                    outline_note_page((*app).preview_cancellable, i as c_int, &iter);
                    let page_hdr = glib::g_strdup_printf(tr("--- Page %1$u of %2$d ---\n\n").as_ptr(),
                                                         (i + 1) as c_uint, td.total_pages);
                    insert_owned(buffer, &mut iter, page_hdr, c"pdf_text_header");

                    if !text.is_null() && *text != 0 {
                        gtk::gtk_text_buffer_insert(buffer, &mut iter, text, -1);
                    } else {
                        gtk::gtk_text_buffer_insert(buffer, &mut iter, tr("(no text on this page)\n").as_ptr(), -1);
                    }
                    gtk::gtk_text_buffer_insert(buffer, &mut iter, c"\n\n".as_ptr(), -1);
                }
                if td.text_cut {
                    let notice = glib::g_strdup_printf(
                        tr("[ Text shown up to page %1$u of %2$d (first %3$d KB) ]\n\n").as_ptr(),
                        texts.len() as c_uint, td.total_pages, (PREVIEW_BYTES / 1024) as c_int);
                    insert_owned(buffer, &mut iter, notice, c"pdf_meta");
                }
                outline_publish(app);
            }
        }
    }

    /// The next page badge from `from` (TRUE: match_start, match_end set)
    unsafe fn next_badge(from: *const gtk::GtkTextIter, start: *mut gtk::GtkTextIter, end: *mut gtk::GtkTextIter,
                         limit: *const gtk::GtkTextIter) -> bool {
        gtk::gtk_text_iter_forward_search(from, PAGE_BADGE_PREFIX.as_ptr(), gtk::GTK_TEXT_SEARCH_TEXT_ONLY, start, end,
                                          limit)
            != FALSE
    }

    /// The preview shows rendered PDF pages
    unsafe fn shows_pages(app: *mut AppData) -> bool {
        preview_state_kind(app) == FILE_KIND_PDF && preview_state_raw(app) == FALSE
    }

    /// PDF preview: scroll to the next (direction > 0) or previous page. FALSE
    /// if the preview does not show rendered PDF pages.
    ///
    /// # Safety
    /// `app` is a valid AppData with its preview view and buffer
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_jump(app: *mut AppData, direction: c_int) -> Gboolean {
        if !shows_pages(app) {
            return FALSE;
        }
        // The page badges, from the first: the next one below the scroll
        // position, or the last one above it. Vertical scroll only (the badges
        // are centered: scroll_to_iter would also scroll sideways).
        let view = (*app).text_view as *mut gtk::GtkTextView;
        let vadj = gtk::gtk_scrollable_get_vadjustment(view.cast());
        let current = gtk::gtk_adjustment_get_value(vadj);
        let mut from: gtk::GtkTextIter = std::mem::zeroed();
        let mut match_start: gtk::GtkTextIter = std::mem::zeroed();
        let mut match_end: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_start_iter((*app).buffer, &mut from);
        let mut target: f64 = if direction > 0 { -1.0 } else { 0.0 };
        while next_badge(&from, &mut match_start, &mut match_end, null()) {
            let mut rect: gdk::GdkRectangle = std::mem::zeroed();
            gtk::gtk_text_view_get_iter_location(view, &match_start, &mut rect);
            if direction > 0 && rect.y as f64 > current + 2.0 {
                target = rect.y as f64;
                break;
            }
            if direction < 0 && (rect.y as f64) < current - 2.0 {
                target = rect.y as f64;
            }
            from = match_end;
        }
        if target >= 0.0 {
            gtk::gtk_adjustment_set_value(vadj, target);
        }
        TRUE
    }

    /// Height in the buffer of the point y (PDF points from the top) of page; None
    /// if the preview does not show that page rendered (yet)
    unsafe fn point_top(app: *mut AppData, page: c_int, y: f64) -> Option<f64> {
        if !shows_pages(app) || (*app).text_view.is_null() || page < 0 {
            return None;
        }
        // The picture of the page follows its badge
        let view = (*app).text_view as *mut gtk::GtkTextView;
        let mut from: gtk::GtkTextIter = std::mem::zeroed();
        let mut match_start: gtk::GtkTextIter = std::mem::zeroed();
        let mut match_end: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_start_iter((*app).buffer, &mut from);
        let mut n = 0;
        while next_badge(&from, &mut match_start, &mut match_end, null()) {
            from = match_end;
            let before = n < page;
            n += 1;
            if before {
                continue;
            }
            let mut it = match_end;
            let mut i = 0;
            while i < 256 && gtk::gtk_text_iter_get_paintable(&it).is_null() {
                if gtk::gtk_text_iter_forward_char(&mut it) == FALSE {
                    return None;
                }
                i += 1;
            }
            let picture = gtk::gtk_text_iter_get_paintable(&it);
            let scale = if !picture.is_null() {
                gobject::g_object_get_data(picture.cast(), PAGE_SCALE_KEY.as_ptr()) as *const f64
            } else {
                null()
            };
            if scale.is_null() {
                return None;
            }
            let mut rect: gdk::GdkRectangle = std::mem::zeroed();
            gtk::gtk_text_view_get_iter_location(view, &it, &mut rect);
            // The picture stands on the line's baseline: its top is its height above the line's bottom
            let bottom = rect.y.wrapping_add(rect.height);
            return Some(bottom.wrapping_sub(gdk::gdk_paintable_get_intrinsic_height(picture)) as f64 + y * *scale);
        }
        None
    }

    /// PDF preview: scroll to the point y (PDF points from the top) of page
    /// (0-based), at height align of the view (0: top, 1: bottom). FALSE if the
    /// preview does not show that page rendered (yet).
    ///
    /// # Safety
    /// `app` is a valid AppData with its preview buffer
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_show_point(app: *mut AppData, page: c_int, y: f64, align: f64) -> Gboolean {
        let Some(top) = point_top(app, page, y) else {
            return FALSE;
        };
        let vadj = gtk::gtk_scrollable_get_vadjustment((*app).text_view.cast());
        let target = top - clamp(align, 0.0, 1.0) * gtk::gtk_adjustment_get_page_size(vadj);
        gtk::gtk_adjustment_set_value(vadj, clamp(target, gtk::gtk_adjustment_get_lower(vadj),
                                                  gtk::gtk_adjustment_get_upper(vadj)
                                                      - gtk::gtk_adjustment_get_page_size(vadj)));
        TRUE
    }

    /// Height in the view (0: top, 1: bottom) of the point y of page, -1 if it is
    /// not on screen
    ///
    /// # Safety
    /// `app` is a valid AppData with its preview buffer
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_point_align(app: *mut AppData, page: c_int, y: f64) -> f64 {
        let Some(top) = point_top(app, page, y) else {
            return -1.0;
        };
        let mut visible: gdk::GdkRectangle = std::mem::zeroed();
        gtk::gtk_text_view_get_visible_rect((*app).text_view.cast(), &mut visible);
        if visible.height <= 0 || top < visible.y as f64 || top > (visible.y + visible.height) as f64 {
            return -1.0;
        }
        (top - visible.y as f64) / visible.height as f64
    }

    /// The rendered page under the point (x, y) of the preview's buffer
    /// (gtk_text_view_window_to_buffer_coords()): its index (0-based) and the
    /// point in PDF points from its top left. FALSE when no page is there.
    ///
    /// # Safety
    /// `app` is a valid AppData with its preview buffer; page, px and py are
    /// writable
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_page_at(app: *mut AppData, x: c_int, y: c_int, page: *mut c_int,
                                                 px: *mut f64, py: *mut f64) -> Gboolean {
        if !shows_pages(app) || (*app).text_view.is_null() {
            return FALSE;
        }
        let view = (*app).text_view as *mut gtk::GtkTextView;
        // The character under the point: get_iter_at_location() gives the
        // iter after the picture on its right half
        let mut it: gtk::GtkTextIter = std::mem::zeroed();
        let mut trailing: c_int = 0;
        if gtk::gtk_text_view_get_iter_at_position(view, &mut it, &mut trailing, x, y) == FALSE {
            return FALSE;
        }
        let picture = gtk::gtk_text_iter_get_paintable(&it);
        if picture.is_null() {
            return FALSE;
        }
        let scale = gobject::g_object_get_data(picture.cast(), PAGE_SCALE_KEY.as_ptr()) as *const f64;
        if scale.is_null() || *scale <= 0.0 {
            return FALSE;
        }
        let mut rect: gdk::GdkRectangle = std::mem::zeroed();
        gtk::gtk_text_view_get_iter_location(view, &it, &mut rect);
        // As in point_top(): the picture stands on the line's baseline
        let top = rect.y.wrapping_add(rect.height).wrapping_sub(gdk::gdk_paintable_get_intrinsic_height(picture)) as f64;
        let dx = x.wrapping_sub(rect.x) as f64;
        let dy = y as f64 - top;
        if dx < 0.0 || dy < 0.0 || dx > gdk::gdk_paintable_get_intrinsic_width(picture) as f64
            || dy > gdk::gdk_paintable_get_intrinsic_height(picture) as f64
        {
            return FALSE;
        }
        // Its page: the badges before it
        let mut n = 0;
        let mut from: gtk::GtkTextIter = std::mem::zeroed();
        let mut match_start: gtk::GtkTextIter = std::mem::zeroed();
        let mut match_end: gtk::GtkTextIter = std::mem::zeroed();
        gtk::gtk_text_buffer_get_start_iter((*app).buffer, &mut from);
        while next_badge(&from, &mut match_start, &mut match_end, &it) {
            n += 1;
            from = match_end;
        }
        if n == 0 {
            return FALSE;
        }
        *page = n - 1;
        *px = dx / *scale;
        *py = dy / *scale;
        TRUE
    }

    /// Width the pages are fitted to. Measure the viewport, not the text view: the
    /// view can be wider than the scrolled window when the previous file had long
    /// unwrapped lines.
    unsafe fn pdf_fit_width(app: *mut AppData) -> c_int {
        let view = (*app).text_view;
        let scroller = gtk::gtk_widget_get_ancestor(view, gtk::gtk_scrolled_window_get_type());
        let mut alloc_w = gtk::gtk_widget_get_width(if !scroller.is_null() { scroller } else { view });
        // The minimap appears once the tall content is loaded and then takes its
        // width from the viewport: reserve it up front.
        if minimap_viewer_is_hidden(app) != FALSE {
            alloc_w -= MINIMAP_WIDTH;
        }
        if alloc_w > 120 { alloc_w - 60 } else { 700 }
    }

    unsafe extern "C" fn refit_timeout_cb(data: *mut c_void) -> glib::gboolean {
        ui().refit_timeout_id = 0;
        pdf_preview_refit(data.cast());
        glib::G_SOURCE_REMOVE
    }

    /// The viewport was resized (editor pane opened, pane dragged...): refit once
    /// the size has settled.
    unsafe extern "C" fn on_viewport_resized(_obj: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec,
                                             data: *mut c_void) {
        let ui = ui();
        if ui.refit_timeout_id != 0 {
            glib::g_source_remove(ui.refit_timeout_id);
        }
        ui.refit_timeout_id = glib::g_timeout_add(150, Some(refit_timeout_cb), data);
    }

    unsafe fn watch_viewport(app: *mut AppData) {
        let scroller = gtk::gtk_widget_get_ancestor((*app).text_view, gtk::gtk_scrolled_window_get_type());
        let ui = ui();
        if ui.watched || scroller.is_null() {
            return;
        }
        ui.watched = true;
        let hadj = gtk::gtk_scrolled_window_get_hadjustment(scroller.cast());
        let handler = std::mem::transmute::<
            unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void),
            unsafe extern "C" fn(),
        >(on_viewport_resized);
        gobject::g_signal_connect_data(hadj.cast(), c"notify::page-size".as_ptr(), Some(handler), app.cast(), None,
                                       0);
        // Gone with its window (tests build one per case): a pending refit
        // would reach the freed view, and the next scroller gets watched
        let destroyed = std::mem::transmute::<unsafe extern "C" fn(*mut gtk::GtkWidget, *mut c_void),
                                              unsafe extern "C" fn()>(on_scroller_destroyed);
        gobject::g_signal_connect_data(scroller.cast(), c"destroy".as_ptr(), Some(destroyed), null_mut(), None, 0);
    }

    unsafe extern "C" fn on_scroller_destroyed(_scroller: *mut gtk::GtkWidget, _data: *mut c_void) {
        let ui = ui();
        if ui.refit_timeout_id != 0 {
            glib::g_source_remove(ui.refit_timeout_id);
            ui.refit_timeout_id = 0;
        }
        ui.watched = false;
    }

    /// Re-render the shown PDF if the viewport width changed since it was fitted.
    ///
    /// # Safety
    /// `app` is a valid AppData
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_refit(app: *mut AppData) {
        if !shows_pages(app) || (*app).text_view.is_null() {
            return;
        }
        let w = pdf_fit_width(app);
        if w != ui().last_fit_w && w > 700 {
            app_emit(app, APP_EVENT_PREVIEW_STALE);
        }
    }

    /// # Safety
    /// `app` is a valid AppData with its preview view and buffer; name and
    /// full are C strings
    #[no_mangle]
    pub unsafe extern "C" fn render_pdf_preview(app: *mut AppData, name: *const c_char, full: *const c_char) {
        if !(*app).preview_cancellable.is_null() {
            gio::g_cancellable_cancel((*app).preview_cancellable);
            gobject::g_object_unref((*app).preview_cancellable.cast());
        }
        (*app).preview_cancellable = gio::g_cancellable_new();

        watch_viewport(app);
        let max_w = pdf_fit_width(app);
        ui().last_fit_w = max_w;

        let mut td = Box::new(TaskData::new(app));
        td.name = glib::g_strdup(name);
        td.full = glib::g_strdup(full);
        td.render_raw = preview_state_raw(app) != FALSE;
        td.whole = preview_full_wanted(app, full) != FALSE;
        // Zoomed pages are at most 4096 px wide (memory: up to MAX_RENDER_PAGES textures)
        let zoom = preview_state_zoom(app);
        td.max_w = ((max_w as f64 * if zoom > 0.0 { zoom } else { 1.0 }) as c_int).min(4096);
        td.first_page = 0;
        td.page_count = FIRST_RENDER_PAGES;
        start_task(app, td);
    }
}

#[cfg(not(have_poppler))]
pub use without_poppler::*;

#[cfg(not(have_poppler))]
mod without_poppler {
    use super::*;
    use crate::glib::{Gboolean, FALSE};
    use gtk4::gio::ffi as gio;
    use gtk4::glib::gobject_ffi as gobject;

    /// # Safety
    /// Nothing is read
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_refit(_app: *mut AppData) {}

    /// # Safety
    /// Nothing is read
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_show_point(_app: *mut AppData, _page: c_int, _y: f64, _align: f64)
                                                    -> Gboolean {
        FALSE
    }

    /// # Safety
    /// Nothing is read
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_point_align(_app: *mut AppData, _page: c_int, _y: f64) -> f64 {
        -1.0
    }

    /// # Safety
    /// Nothing is read
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_jump(_app: *mut AppData, _direction: c_int) -> Gboolean {
        FALSE
    }

    /// # Safety
    /// Nothing is read
    #[no_mangle]
    pub unsafe extern "C" fn pdf_preview_page_at(_app: *mut AppData, _x: c_int, _y: c_int, _page: *mut c_int,
                                                 _px: *mut f64, _py: *mut f64) -> Gboolean {
        FALSE
    }

    /// # Safety
    /// `app` is a valid AppData with its preview buffer; name a C string
    #[no_mangle]
    pub unsafe extern "C" fn render_pdf_preview(app: *mut AppData, name: *const c_char, _full: *const c_char) {
        if !(*app).preview_cancellable.is_null() {
            gio::g_cancellable_cancel((*app).preview_cancellable);
            gobject::g_object_unref((*app).preview_cancellable.cast());
            (*app).preview_cancellable = std::ptr::null_mut();
        }
        let msg = glib::g_strdup_printf(
            tr("[ PDF preview disabled for %s:\n  install libpoppler-glib-dev then rebuild (make). ]").as_ptr(),
            name);
        gtk::gtk_text_buffer_set_text((*app).buffer, msg, -1);
        glib::g_free(msg.cast());
    }
}

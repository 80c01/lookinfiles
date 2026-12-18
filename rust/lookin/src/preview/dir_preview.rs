//! Directory preview in the right pane (preview/dir_preview.rs): header
//! with totals and a table of the entries (icon, name, size, date). Reads
//! one directory level only, in a worker thread started after a short
//! delay, so moving quickly through the explorer never waits on a
//! directory. Two buttons over its top right corner open the Deep Search
//! and Disk Usage tabs on the folder.
//!
//! Written on the C API of GTK, as the C was.

use crate::core::app_types::AppData;
use crate::core::file_types::file_kind_from_name;
use crate::core::profile;
use crate::core::remote_path::{remote_path_display, remote_path_display_name, remote_path_display_parent};
use crate::core::vfs::{vfs_is_remote, vfs_list, VfsEntry};
use crate::diskuse::disk_usage_tab::disk_usage_tab_show;
use crate::gettext::{ctr_static, ntr, tr, tr_static};
use crate::git::git_remote::git_remote_branch;
use crate::git::git_state::{git_state_badge, git_state_badges, git_state_branch, git_state_root};
use crate::git::git_utils::git_read_branch;
use crate::glib::{printf_u, Gboolean, FALSE, TRUE};
use crate::mail::mail_dir::mail_dir_preview;
use crate::markup::markdown::ensure_markdown_tags;
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_out::MdOut;
use crate::markup::md_show::md_out_show;
use crate::org::org_render::org_render_parse;
use crate::org::orgmode::orgmode_show;
use crate::preview::dir_summary::{dir_summary_count_git, dir_summary_equal, dir_summary_format_age, dir_summary_free,
                                  dir_summary_git_letter, dir_summary_kinds_line, dir_summary_new, dir_summary_pad,
                                  dir_summary_sort, dir_summary_add, DirGitCounts, DirSummary, DirSummaryEntry};
use crate::preview::preview_cache::{FileStamp, PreviewCache};
use crate::preview::preview_doc::{preview_doc_free, PreviewDoc};
use crate::preview::preview_doc_view::preview_doc_show;
use crate::preview::preview_source::{preview_source_close, preview_source_open, preview_source_read,
                                     preview_source_stamp};
use crate::search::deep_search_tab::deep_search_tab_show;
use crate::search::search::search_forget_viewer_match;
use crate::theme::icons::{icon_button_set_content, text_insert_file_icon, text_insert_glyph};
use crate::theme::text_style::{apply_viewer_language, set_view_monospace, set_view_text_padding};
use crate::theme::text_tags::text_tag_make;
use crate::theme::theme::theme_add_css;
use gtk4::ffi as gtk;
use gtk4::gio::ffi as gio;
use gtk4::glib::ffi as glib;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

/// Wait before reading: holding j/k through folders starts no work until the
/// selection stops on one.
const DIR_PREVIEW_DELAY_MS: c_uint = 50;
/// Table rows shown at most
const DIR_PREVIEW_ROWS: c_uint = 200;
/// Name column width in characters (longer names are cut with "…")
const DIR_PREVIEW_NAME_MIN: c_long = 8;
const DIR_PREVIEW_NAME_MAX: c_long = 40;
use crate::core::app_types::PREVIEW_BYTES;
use crate::preview::dir_summary::DIR_SUMMARY_SCAN_LIMIT;
use crate::core::app_types::{SORT_DATE, SORT_EXT, SORT_SIZE};
use crate::preview::dir_summary::{DIR_SUMMARY_SORT_DATE, DIR_SUMMARY_SORT_EXT, DIR_SUMMARY_SORT_NAME,
                                  DIR_SUMMARY_SORT_SIZE};
use crate::core::file_types::{FILE_KIND_MARKDOWN, FILE_KIND_ORG, FILE_KIND_TEXT};
use crate::org::org_render::ORG_GLOBAL_SHOW_ALL;
use crate::theme::fonts::FONT_SCALE_TITLE;

extern "C" {
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_filename_display_name(filename: *const c_char) -> *mut c_char;
    fn g_utf8_make_valid(s: *const c_char, len: isize) -> *mut c_char;
}

struct DirPreviewJob {
    app: *mut AppData,
    cancellable: *mut gio::GCancellable,
    name: *mut c_char,
    full: *mut c_char,
    show_hidden: bool,
    sort: c_int,
    /// filled by the worker thread
    summary: *mut DirSummary,
    unreadable: bool,
    /// git branch, NULL outside a repository
    branch: *mut c_char,
    /// README shown under the table, NULL if none
    readme_path: *mut c_char,
    /// its first PREVIEW_BYTES, valid UTF-8
    readme_text: *mut c_char,
    readme_size: i64,
    /// a Markdown or Org README, parsed by the worker (its pictures read there)
    readme_md: Option<Box<MdOut>>,
    /// an Org README's line maps
    readme_lines: *mut glib::GPtrArray,
    /// Maildir / MH folder: its message table instead
    mail: *mut PreviewDoc,
    /// the cached overview was shown at the selection
    cached_shown: bool,
    /// profile_start() at the selection
    start_us: i64,
}

unsafe extern "C" fn job_free(data: *mut c_void) {
    if data.is_null() {
        return;
    }
    let job = Box::from_raw(data.cast::<DirPreviewJob>());
    if !job.cancellable.is_null() {
        gobject::g_object_unref(job.cancellable.cast());
    }
    glib::g_free(job.name.cast());
    glib::g_free(job.full.cast());
    dir_summary_free(job.summary);
    glib::g_free(job.branch.cast());
    glib::g_free(job.readme_path.cast());
    glib::g_free(job.readme_text.cast());
    if !job.readme_lines.is_null() {
        glib::g_ptr_array_unref(job.readme_lines);
    }
    preview_doc_free(job.mail);
}

fn summary_sort(sort_mode: c_int) -> c_int {
    match sort_mode {
        SORT_DATE => DIR_SUMMARY_SORT_DATE,
        SORT_SIZE => DIR_SUMMARY_SORT_SIZE,
        SORT_EXT => DIR_SUMMARY_SORT_EXT,
        _ => DIR_SUMMARY_SORT_NAME,
    }
}

/// First PREVIEW_BYTES of the README (never the whole file), as valid UTF-8
unsafe fn read_readme(job: &mut DirPreviewJob) {
    let readme = (*job.summary).readme;
    job.readme_path = glib::g_build_filename(job.full, readme, null::<c_char>());
    let f = preview_source_open(job.readme_path, TRUE, null_mut()); // over SFTP when remote
    if f.is_null() {
        glib::g_free(job.readme_path.cast());
        job.readme_path = null_mut();
        return;
    }
    let buf = glib::g_malloc(PREVIEW_BYTES + 1) as *mut c_char;
    let mut len = 0usize;
    while len < PREVIEW_BYTES {
        let n = preview_source_read(f, buf.add(len).cast(), PREVIEW_BYTES - len);
        if n == 0 {
            break;
        }
        len += n;
    }
    *buf.add(len) = 0;
    preview_source_close(f);
    let mut st = FileStamp { size: 0, mtime_ns: 0, inode: 0 };
    job.readme_size = if preview_source_stamp(job.readme_path, &mut st) != FALSE { st.size } else { len as i64 };
    job.readme_text = g_utf8_make_valid(buf, len as isize);
    glib::g_free(buf.cast());
    // Parsed here: the pictures of a remote machine's README are copied off
    // the interface thread
    let truncated = (job.readme_size > PREVIEW_BYTES as i64) as Gboolean;
    match file_kind_from_name(crate::glib::cstr(readme).unwrap_or_default()) {
        FILE_KIND_MARKDOWN => {
            job.readme_md = Some(markdown_parse(crate::glib::cstr(job.readme_text).unwrap_or_default(), crate::glib::cstr(job.readme_path),
                                               truncated != 0, crate::glib::cstr(readme), job.readme_size, true));
        }
        FILE_KIND_ORG => {
            job.readme_md = Some(org_render_parse(job.readme_text, job.readme_path, truncated, readme, job.readme_size,
                                             null_mut(), ORG_GLOBAL_SHOW_ALL, &mut job.readme_lines));
        }
        _ => {}
    }
}

/// After the listing: the README, the git branch
unsafe fn finish_listing(job: &mut DirPreviewJob, cancellable: *mut gio::GCancellable) {
    dir_summary_sort(job.summary, job.sort);
    if !(*job.summary).readme.is_null() && gio::g_cancellable_is_cancelled(cancellable) == FALSE {
        read_readme(job);
    }
    if gio::g_cancellable_is_cancelled(cancellable) == FALSE && !vfs_is_remote(crate::glib::cstr(job.full).unwrap_or_default()) {
        // remote: set with the job
        job.branch = git_read_branch(job.full); // reads .git/HEAD, no subprocess
    }
}

/// A remote machine's folder listed over SFTP (vfs.rs). FALSE when it is not
/// remote.
unsafe fn remote_listing(job: &mut DirPreviewJob, cancellable: *mut gio::GCancellable) -> bool {
    if !vfs_is_remote(crate::glib::cstr(job.full).unwrap_or_default()) {
        return false;
    }
    let mut error: *mut c_void = null_mut();
    let list = vfs_list(job.full, cancellable.cast(), &mut error).cast::<glib::GPtrArray>();
    if list.is_null() {
        glib::g_error_free(error.cast());
        job.unreadable = true; // never the empty local folder it is seen at
        return true;
    }
    let mut repository = false; // holds .git: a repository's top
    for i in 0..(*list).len as usize {
        let e = &*(*(*list).pdata.add(i)).cast::<VfsEntry>();
        if CStr::from_ptr(e.name).to_bytes() == b".git" {
            repository = true;
        }
        if !job.show_hidden && *e.name == b'.' as c_char {
            continue;
        }
        let size = if e.is_dir != FALSE { 0 } else { e.size as u64 };
        if dir_summary_add(job.summary, e.name, e.is_dir, size, e.mtime) == FALSE {
            break;
        }
    }
    glib::g_ptr_array_unref(list);
    finish_listing(job, cancellable);
    if repository && job.branch.is_null() && gio::g_cancellable_is_cancelled(cancellable) == FALSE {
        // outside the explorer's repository: asked there
        job.branch = git_remote_branch(job.full, cancellable.cast());
    }
    true
}

/// Worker thread: one enumeration of the directory (type, size and date come
/// with the names, no extra stat per entry), never recursive.
unsafe extern "C" fn job_thread(task: *mut gio::GTask, _source: *mut gobject::GObject, task_data: *mut c_void,
                                cancellable: *mut gio::GCancellable) {
    let job = &mut *task_data.cast::<DirPreviewJob>();
    job.summary = dir_summary_new();
    // Mail folders: the messages, not the cur / new / tmp listing
    let c: Option<gtk4::gio::Cancellable> = gtk4::glib::translate::from_glib_none(cancellable);
    job.mail = mail_dir_preview(crate::glib::cstr(job.full).unwrap_or_default(), crate::glib::cstr(job.name).unwrap_or_default(),
                                DIR_PREVIEW_ROWS, c.as_ref()).map_or(std::ptr::null_mut(), |d| d.into_raw());
    if !job.mail.is_null() || remote_listing(job, cancellable) {
        if gio::g_task_return_error_if_cancelled(task) != FALSE {
            return;
        }
        gio::g_task_return_boolean(task, TRUE);
        return;
    }
    let dir = gio::g_file_new_for_path(job.full);
    let en = gio::g_file_enumerate_children(dir, c"standard::name,standard::type,standard::size,time::modified".as_ptr(),
                                            gio::G_FILE_QUERY_INFO_NONE, cancellable, null_mut());
    gobject::g_object_unref(dir.cast());
    if en.is_null() {
        job.unreadable = true;
    } else {
        loop {
            let info = gio::g_file_enumerator_next_file(en, cancellable, null_mut());
            if info.is_null() {
                break;
            }
            let raw = gio::g_file_info_get_attribute_byte_string(info, c"standard::name".as_ptr());
            if !raw.is_null() && (job.show_hidden || *raw != b'.' as c_char) {
                let name = g_filename_display_name(raw);
                let is_dir = gio::g_file_info_get_attribute_uint32(info, c"standard::type".as_ptr())
                    == gio::G_FILE_TYPE_DIRECTORY as u32;
                let size = gio::g_file_info_get_attribute_uint64(info, c"standard::size".as_ptr());
                let mtime = gio::g_file_info_get_attribute_uint64(info, c"time::modified".as_ptr()) as i64;
                let added = dir_summary_add(job.summary, name, is_dir as Gboolean, size, mtime);
                glib::g_free(name.cast());
                if added == FALSE {
                    gobject::g_object_unref(info.cast());
                    break;
                }
            }
            gobject::g_object_unref(info.cast());
        }
        gobject::g_object_unref(en.cast());
        finish_listing(job, cancellable);
    }
    if gio::g_task_return_error_if_cancelled(task) != FALSE {
        return;
    }
    gio::g_task_return_boolean(task, TRUE);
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
    text_tag_make(buffer, name.as_ptr(), FALSE, props.len() as u32, names.as_ptr(), values.as_ptr(), null(), null());
    for v in values.iter_mut() {
        gobject::g_value_unset(v);
    }
    gobject::g_type_class_unref(klass.cast());
}

/// Git status colours, as in the explorer tree: tag, palette role
const GIT_TAGS: [(&CStr, &CStr); 6] = [
    (c"dir_git_M", c"@git_modified"),
    (c"dir_git_U", c"@git_added"),
    (c"dir_git_A", c"@git_added"),
    (c"dir_git_D", c"@git_deleted"),
    (c"dir_git_R", c"@git_renamed"),
    (c"dir_git_!", c"@git_conflict"),
];

unsafe fn ensure_tags(buffer: *mut gtk::GtkTextBuffer) {
    let tt = gtk::gtk_text_buffer_get_tag_table(buffer);
    if !gtk::gtk_text_tag_table_lookup(tt, c"dir_title".as_ptr()).is_null() {
        return;
    }
    tag_create(buffer, c"dir_title", &[
        (c"weight", Val::Int(600)),
        (c"scale", Val::Double(FONT_SCALE_TITLE)),
        (c"foreground", Val::Str(c"@fg_strong")),
        (c"pixels-below-lines", Val::Int(2)),
    ]);
    tag_create(buffer, c"dir_dim", &[(c"foreground", Val::Str(c"@fg_subtle"))]);
    tag_create(buffer, c"dir_table", &[
        (c"family", Val::Str(c"@font_code")),
        (c"wrap-mode", Val::Int(gtk::GTK_WRAP_NONE)),
    ]);
    gtk::gtk_text_buffer_create_tag(buffer, c"dir_folder".as_ptr(), c"weight".as_ptr(), 600 as c_int,
                                    null::<c_char>());
    tag_create(buffer, c"dir_section", &[
        (c"weight", Val::Int(600)),
        (c"foreground", Val::Str(c"@fg_strong")),
        (c"paragraph-background", Val::Str(c"@bg_block")),
        (c"pixels-above-lines", Val::Int(6)),
        (c"pixels-below-lines", Val::Int(6)),
    ]);
    tag_create(buffer, c"dir_plain", &[(c"family", Val::Str(c"@font_code"))]);
    for (name, role) in GIT_TAGS {
        tag_create(buffer, name, &[(c"foreground", Val::Str(role))]);
    }
}

/// Tag colouring a git status letter, None if none
fn git_tag(letter: u8) -> Option<&'static CStr> {
    match letter {
        b'M' => Some(c"dir_git_M"),
        b'U' => Some(c"dir_git_U"),
        b'A' => Some(c"dir_git_A"),
        b'D' => Some(c"dir_git_D"),
        b'R' => Some(c"dir_git_R"),
        b'!' => Some(c"dir_git_!"),
        _ => None,
    }
}

unsafe fn insert_tagged(buffer: *mut gtk::GtkTextBuffer, it: *mut gtk::GtkTextIter, text: *const c_char,
                        tag1: *const c_char, tag2: *const c_char) {
    gtk::gtk_text_buffer_insert_with_tags_by_name(buffer, it, text, -1, tag1, tag2, null::<c_char>());
}

/// "  <file-type icon> " in the table (folders get the folder glyph)
unsafe fn insert_icon(buffer: *mut gtk::GtkTextBuffer, it: *mut gtk::GtkTextIter, name: *const c_char, is_dir: Gboolean) {
    insert_tagged(buffer, it, c"  ".as_ptr(), c"dir_table".as_ptr(), null());
    text_insert_file_icon(buffer, it, name, is_dir, c"dir_table".as_ptr());
}

/// Append bytes formatted by g_strdup_printf() of one unsigned argument
unsafe fn append_u(out: &mut Vec<u8>, format: &CStr, n: u32) {
    out.extend_from_slice(&printf_u(format, &[n]));
}

/// "3 files · 1 folder · 48.2 kB · last change 2 h ago"
unsafe fn totals_line(s: &DirSummary, now: i64) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    if s.truncated != FALSE {
        out.extend_from_slice(&printf_u(&tr("%1$u+ entries (only the first %2$u are read)"),
                                        &[DIR_SUMMARY_SCAN_LIMIT, DIR_SUMMARY_SCAN_LIMIT]));
    } else {
        // Zero counts are left out, unless both are zero
        if s.n_files > 0 || s.n_dirs == 0 {
            append_u(&mut out, &ntr("%u file", "%u files", s.n_files as u64), s.n_files);
        }
        if s.n_dirs > 0 {
            if !out.is_empty() {
                out.extend_from_slice(" · ".as_bytes());
            }
            append_u(&mut out, &ntr("%u folder", "%u folders", s.n_dirs as u64), s.n_dirs);
        }
    }
    if s.n_files > 0 {
        let size = g_format_size(s.total_size);
        out.extend_from_slice(" · ".as_bytes());
        let text = glib::g_strdup_printf(tr("%s in files").as_ptr(), size);
        out.extend_from_slice(CStr::from_ptr(text).to_bytes());
        glib::g_free(text.cast());
        glib::g_free(size.cast());
    }
    if s.newest_mtime > 0 {
        let age = dir_summary_format_age(s.newest_mtime, now);
        out.extend_from_slice(" · ".as_bytes());
        // TRANSLATORS: %s is an age: "2 h ago", "yesterday", "2026-01-31"
        let text = glib::g_strdup_printf(tr("last change %s").as_ptr(), age);
        out.extend_from_slice(CStr::from_ptr(text).to_bytes());
        glib::g_free(text.cast());
        glib::g_free(age.cast());
    }
    out
}

/// "⎇ main · 2 untracked · 1 modified" (changes known from the explorer's git scan)
unsafe fn git_line(app: *mut AppData, job: &DirPreviewJob) -> Vec<u8> {
    let mut c = DirGitCounts { modified: 0, added: 0, untracked: 0, deleted: 0, renamed: 0, conflicts: 0 };
    dir_summary_count_git(git_state_badges((*app).git_state.cast()).cast(), job.full, &mut c);
    let mut out: Vec<u8> = "⎇ ".as_bytes().to_vec();
    out.extend_from_slice(CStr::from_ptr(job.branch).to_bytes());
    // TRANSLATORS: counts of git changes: "2 untracked"
    let parts = [
        (c.conflicts, ntr("%u conflict", "%u conflicts", c.conflicts as u64)),
        (c.modified, ntr("%u modified", "%u modified", c.modified as u64)),
        (c.added, ntr("%u added", "%u added", c.added as u64)),
        (c.untracked, ntr("%u untracked", "%u untracked", c.untracked as u64)),
        (c.deleted, ntr("%u deleted", "%u deleted", c.deleted as u64)),
        (c.renamed, ntr("%u renamed", "%u renamed", c.renamed as u64)),
    ];
    for (n, format) in parts.iter() {
        if *n > 0 {
            out.extend_from_slice(" · ".as_bytes());
            append_u(&mut out, format, *n);
        }
    }
    out
}

/// A C string of bytes followed by more bytes (g_strconcat), freed by the caller
unsafe fn concat(a: &[u8], b: &[u8]) -> *mut c_char {
    let p = glib::g_malloc(a.len() + b.len() + 1) as *mut u8;
    std::ptr::copy_nonoverlapping(a.as_ptr(), p, a.len());
    std::ptr::copy_nonoverlapping(b.as_ptr(), p.add(a.len()), b.len());
    *p.add(a.len() + b.len()) = 0;
    p.cast()
}

unsafe fn entries<'a>(s: &DirSummary) -> &'a [DirSummaryEntry] {
    let a = &*s.entries;
    if a.len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(a.data.cast(), a.len as usize)
    }
}

unsafe fn insert_table(buffer: *mut gtk::GtkTextBuffer, it: *mut gtk::GtkTextIter, app: *mut AppData,
                       job: &DirPreviewJob, now: i64) {
    let s = &*job.summary;
    let all = entries(s);
    let shown = all.len().min(DIR_PREVIEW_ROWS as usize);
    let mut name_width = DIR_PREVIEW_NAME_MIN;
    let mut age_width: c_long = 0;
    for e in &all[..shown] {
        name_width = name_width.max(glib::g_utf8_strlen(e.name, -1) + if e.is_dir != FALSE { 1 } else { 0 });
        let age = dir_summary_format_age(e.mtime, now);
        age_width = age_width.max(glib::g_utf8_strlen(age, -1));
        glib::g_free(age.cast());
    }
    name_width = name_width.min(DIR_PREVIEW_NAME_MAX);

    let table = c"dir_table".as_ptr();
    for e in &all[..shown] {
        let label = if e.is_dir != FALSE {
            concat(CStr::from_ptr(e.name).to_bytes(), b"/")
        } else {
            glib::g_strdup(e.name)
        };
        let name = dir_summary_pad(label, name_width, FALSE);
        let size_text = if e.is_dir != FALSE { glib::g_strdup(c"".as_ptr()) } else { g_format_size(e.size) };
        let size = dir_summary_pad(size_text, 10, TRUE);
        let age_text = dir_summary_format_age(e.mtime, now);
        let age = dir_summary_pad(age_text, age_width, FALSE);

        insert_icon(buffer, it, e.name, e.is_dir);
        insert_tagged(buffer, it, name, table, if e.is_dir != FALSE { c"dir_folder".as_ptr() } else { null() });
        let rest = glib::g_strdup_printf(c"  %s  ".as_ptr(), size);
        insert_tagged(buffer, it, rest, table, null());
        insert_tagged(buffer, it, age, table, c"dir_dim".as_ptr());
        let git = (*app).git_state.cast();
        if !git_state_badges(git).is_null() {
            let path = glib::g_build_filename(job.full, e.name, null::<c_char>());
            if let Some(tag) = git_tag(dir_summary_git_letter(git_state_badge(git, path)) as u8) {
                let letter = [b' ' as c_char, tag.to_bytes()[8] as c_char, 0]; // "dir_git_X" -> " X"
                insert_tagged(buffer, it, letter.as_ptr(), table, tag.as_ptr());
            }
            glib::g_free(path.cast());
        }
        insert_tagged(buffer, it, c"\n".as_ptr(), table, null());

        for p in [rest, age, age_text, size, size_text, name, label] {
            glib::g_free(p.cast());
        }
    }
    if all.len() > shown {
        let more = printf_u(&tr("  … and %1$u more (showing %2$u)\n"), &[(all.len() - shown) as u32, shown as u32]);
        let more = concat(&more, b"");
        insert_tagged(buffer, it, more, c"dir_dim".as_ptr(), null());
        glib::g_free(more.cast());
    }
}

/// Fill the buffer with the README alone (Markdown and Org rendered, other
/// names as plain text); the overview is inserted above it afterwards.
unsafe fn render_readme(app: *mut AppData, job: &DirPreviewJob) {
    let buffer = (*app).buffer;
    if job.readme_text.is_null() {
        gtk::gtk_text_buffer_set_text(buffer, c"".as_ptr(), 0);
        return;
    }
    let truncated = job.readme_size > PREVIEW_BYTES as i64;
    // Not parsed: shown as plain text
    let kind = if job.readme_md.is_some() { file_kind_from_name(crate::glib::cstr((*job.summary).readme).unwrap_or_default()) } else { FILE_KIND_TEXT };
    match (kind, job.readme_md.as_deref()) {
        (FILE_KIND_MARKDOWN, Some(md)) => {
            ensure_markdown_tags(&gtk4::glib::translate::from_glib_none(buffer));
            md_out_show(&gtk4::glib::translate::from_glib_none(buffer),
                    Option::as_ref(&*gtk4::glib::translate::from_glib_borrow::<_, Option<gtk4::TextView>>((*app).text_view.cast::<gtk4::ffi::GtkTextView>())), md);
        }
        (FILE_KIND_ORG, Some(md)) => {
            orgmode_show(buffer, (*app).text_view.cast(), md, job.readme_lines);
        }
        _ => {
            gtk::gtk_text_buffer_set_text(buffer, c"".as_ptr(), 0);
            let mut end: gtk::GtkTextIter = std::mem::zeroed();
            gtk::gtk_text_buffer_get_end_iter(buffer, &mut end);
            insert_tagged(buffer, &mut end, job.readme_text, c"dir_plain".as_ptr(), null());
            if truncated {
                insert_tagged(buffer, &mut end, c"\n…\n".as_ptr(), c"dir_dim".as_ptr(), null());
            }
        }
    }
}

/// Overviews already read, shown again at once (then checked in the background)
const DIR_CACHE_ENTRIES: usize = 16;
const DIR_CACHE_BYTES: usize = 4 * 1024 * 1024;

/// A finished job owned by the cache
struct CachedJob(*mut DirPreviewJob);

impl Drop for CachedJob {
    fn drop(&mut self) {
        // SAFETY: owned
        unsafe { job_free(self.0.cast()) };
    }
}

thread_local! {
    /// The interface thread's cache
    static DIR_CACHE: std::cell::RefCell<PreviewCache<CachedJob>> =
        std::cell::RefCell::new(PreviewCache::new(DIR_CACHE_ENTRIES, DIR_CACHE_BYTES));
}

/// The cached job of key (owned by the cache), or NULL
unsafe fn dir_cache_lookup(key: *const c_char) -> *mut DirPreviewJob {
    let key = CStr::from_ptr(key).to_bytes();
    DIR_CACHE.with(|c| c.borrow_mut().lookup(key).map_or(null_mut(), |(job, _)| job.0))
}

unsafe fn dir_cache_key(job: &DirPreviewJob) -> *mut c_char {
    glib::g_strdup_printf(c"%d:%d:%s".as_ptr(), job.show_hidden as c_int, job.sort, job.full)
}

/// Same overview read twice (mail folders are never cached)
unsafe fn jobs_equal(a: &DirPreviewJob, b: &DirPreviewJob) -> bool {
    a.unreadable == b.unreadable && dir_summary_equal(a.summary, b.summary) != FALSE
        && glib::g_strcmp0(a.branch, b.branch) == 0 && glib::g_strcmp0(a.readme_text, b.readme_text) == 0
}

/// Keep a finished job's results (moved out of job)
unsafe fn cache_job(job: &mut DirPreviewJob) {
    let kept = Box::new(DirPreviewJob {
        app: job.app,
        cancellable: null_mut(),
        name: std::mem::replace(&mut job.name, null_mut()),
        full: std::mem::replace(&mut job.full, null_mut()),
        show_hidden: job.show_hidden,
        sort: job.sort,
        summary: std::mem::replace(&mut job.summary, null_mut()),
        unreadable: job.unreadable,
        branch: std::mem::replace(&mut job.branch, null_mut()),
        readme_path: std::mem::replace(&mut job.readme_path, null_mut()),
        readme_text: std::mem::replace(&mut job.readme_text, null_mut()),
        readme_size: job.readme_size,
        readme_md: job.readme_md.take(),
        readme_lines: std::mem::replace(&mut job.readme_lines, null_mut()),
        mail: null_mut(), // never cached: always NULL here
        cached_shown: false,
        start_us: job.start_us,
    });
    let text_len = if kept.readme_text.is_null() { 0 } else { CStr::from_ptr(kept.readme_text).to_bytes().len() };
    // sizeof(DirPreviewJob) of the C, on 64-bit systems
    let bytes = 128 + (*(*kept.summary).entries).len as usize * (std::mem::size_of::<DirSummaryEntry>() + 24) + text_len;
    let key = dir_cache_key(&kept);
    let none = FileStamp { size: 0, mtime_ns: 0, inode: 0 };
    let value = CachedJob(Box::into_raw(kept));
    // (the jobs dropped only free memory: no call back into the cache)
    DIR_CACHE.with(|c| c.borrow_mut().insert(CStr::from_ptr(key).to_bytes(), none, value, bytes));
    glib::g_free(key.cast());
}

/// the buttons' box, on app->text_view
const FOLDER_BUTTONS_KEY: &CStr = c"lookin-dir-buttons";
/// the folder shown, on the box
const FOLDER_PATH_KEY: &CStr = c"lookin-dir-preview-path";

/// The folder the buttons act on (their box holds it)
unsafe fn button_folder(button: *mut gtk::GtkWidget) -> *const c_char {
    let bx = gtk::gtk_widget_get_parent(button);
    if bx.is_null() {
        null()
    } else {
        gobject::g_object_get_data(bx.cast(), FOLDER_PATH_KEY.as_ptr()) as *const c_char
    }
}

unsafe extern "C" fn on_disk_usage_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let path = button_folder(button.cast());
    if !path.is_null() {
        disk_usage_tab_show(data.cast(), path);
    }
}

unsafe extern "C" fn on_deep_search_clicked(button: *mut gtk::GtkButton, data: *mut c_void) {
    let path = button_folder(button.cast());
    if !path.is_null() {
        deep_search_tab_show(data.cast(), path);
    }
}

unsafe fn folder_buttons(app: *mut AppData) -> *mut gtk::GtkWidget {
    if (*app).text_view.is_null() {
        null_mut()
    } else {
        gobject::g_object_get_data((*app).text_view.cast(), FOLDER_BUTTONS_KEY.as_ptr()).cast()
    }
}

/// Anything else shown in the preview text: the buttons go
unsafe extern "C" fn on_buffer_changed(_buffer: *mut gtk::GtkTextBuffer, data: *mut c_void) {
    gtk::gtk_widget_set_visible(data.cast(), FALSE);
}

unsafe extern "C" fn on_view_buffer(view: *mut gobject::GObject, _pspec: *mut gobject::GParamSpec, data: *mut c_void) {
    gtk::gtk_widget_set_visible(data.cast(), FALSE);
    let handler = std::mem::transmute::<unsafe extern "C" fn(*mut gtk::GtkTextBuffer, *mut c_void),
                                        unsafe extern "C" fn()>(on_buffer_changed);
    gobject::g_signal_connect_object(gtk::gtk_text_view_get_buffer(view.cast()).cast(), c"changed".as_ptr(),
                                     Some(handler), data.cast(), 0);
}

unsafe fn connect(instance: *mut c_void, signal: &CStr, handler: unsafe extern "C" fn(), data: *mut c_void) {
    gobject::g_signal_connect_data(instance.cast(), signal.as_ptr(), Some(handler), data, None, 0);
}

unsafe fn folder_button(icon: &CStr, text: *const c_char, tooltip: *const c_char,
                        clicked: unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void), app: *mut AppData)
                        -> *mut gtk::GtkWidget {
    let button = gtk::gtk_button_new();
    icon_button_set_content(button, icon.as_ptr(), text);
    gtk::gtk_widget_set_tooltip_text(button, tooltip);
    gtk::gtk_widget_add_css_class(button, c"dir-tool".as_ptr());
    gtk::gtk_widget_set_focusable(button, FALSE);
    let handler = std::mem::transmute::<unsafe extern "C" fn(*mut gtk::GtkButton, *mut c_void),
                                        unsafe extern "C" fn()>(clicked);
    connect(button.cast(), c"clicked", handler, app.cast());
    button
}

/// Put the Search and Disk Usage buttons over content (the preview's text
/// area, after app->text_view is set): framed buttons in the top right
/// corner, shown while a folder overview is the text shown; returns the
/// overlay to put in place of content
///
/// # Safety
/// `app` the application's data; content a widget.
pub unsafe extern "C" fn dir_preview_wrap(app: *mut AppData, content: *mut gtk::GtkWidget) -> *mut gtk::GtkWidget {
    theme_add_css(c".dir-tool { background-color: @bg_raised; border: 1px solid @border; }.dir-tool:hover { background-color: @bg_hover; }".as_ptr());
    let bx = gtk::gtk_box_new(gtk::GTK_ORIENTATION_HORIZONTAL, 6);
    gtk::gtk_box_append(bx.cast(), folder_button(c"edit-find", ctr_static("action", "Search"),
                                                 tr_static("Search in This Folder (Shift+F)"), on_deep_search_clicked,
                                                 app));
    gtk::gtk_box_append(bx.cast(), folder_button(c"drive-harddisk", tr_static("Disk Usage"),
                                                 tr_static("Disk Usage of This Folder (Shift+S)"),
                                                 on_disk_usage_clicked, app));
    gtk::gtk_widget_set_halign(bx, gtk::GTK_ALIGN_END);
    gtk::gtk_widget_set_valign(bx, gtk::GTK_ALIGN_START);
    gtk::gtk_widget_set_margin_top(bx, 8);
    gtk::gtk_widget_set_margin_end(bx, 20); // clear of the overlay scrollbar
    gtk::gtk_widget_set_visible(bx, FALSE);
    if !(*app).text_view.is_null() {
        gobject::g_object_set_data((*app).text_view.cast(), FOLDER_BUTTONS_KEY.as_ptr(), bx.cast());
        on_view_buffer((*app).text_view.cast(), null_mut(), bx.cast());
        let handler = std::mem::transmute::<
            unsafe extern "C" fn(*mut gobject::GObject, *mut gobject::GParamSpec, *mut c_void),
            unsafe extern "C" fn(),
        >(on_view_buffer);
        gobject::g_signal_connect_object((*app).text_view.cast(), c"notify::buffer".as_ptr(), Some(handler),
                                         bx.cast(), 0);
    }
    let overlay = gtk::gtk_overlay_new();
    gtk::gtk_widget_set_hexpand(overlay, TRUE);
    gtk::gtk_widget_set_vexpand(overlay, TRUE);
    gtk::gtk_overlay_set_child(overlay.cast(), content);
    gtk::gtk_overlay_add_overlay(overlay.cast(), bx);
    overlay
}

/// The folder full is shown: the buttons open the Deep Search and Disk Usage
/// tabs on it (its whole tree is read there, never here)
unsafe fn show_folder_buttons(app: *mut AppData, full: *const c_char) {
    let bx = folder_buttons(app);
    if bx.is_null() {
        return;
    }
    gobject::g_object_set_data_full(bx.cast(), FOLDER_PATH_KEY.as_ptr(), glib::g_strdup(full).cast(),
                                    Some(glib::g_free));
    gtk::gtk_widget_set_visible(bx, TRUE);
}

unsafe extern "C" fn job_ready(_source: *mut gobject::GObject, res: *mut gio::GAsyncResult, _data: *mut c_void) {
    let task = res.cast::<gio::GTask>();
    let job = &mut *gio::g_task_get_task_data(task).cast::<DirPreviewJob>();
    let app = job.app;
    if gio::g_cancellable_is_cancelled(job.cancellable) != FALSE || job.cancellable != (*app).preview_cancellable
        || job.summary.is_null()
    {
        return;
    }
    let ready_us = profile::start();
    let label = if job.start_us != 0 { glib::g_strdup(job.full) } else { null_mut() }; // cache_job() moves it
    if !job.mail.is_null() {
        render_job(app, job);
    } else {
        let key = dir_cache_key(job);
        let cached = dir_cache_lookup(key);
        glib::g_free(key.cast());
        // Nothing changed since the cached overview shown: leave it (and its scroll)
        if !(job.cached_shown && !cached.is_null() && jobs_equal(&*cached, job)) {
            render_job(app, job);
        }
        cache_job(job);
    }
    if job.start_us != 0 && profile::enabled() {
        let end_us = glib::g_get_monotonic_time();
        let text = glib::g_strdup_printf(c"preview %s [Folder]: %s ms (worker %s ms, display %s ms)".as_ptr(), label,
                                         crate::glib::cstring(profile::ms(end_us - job.start_us, 1).as_bytes()).as_ptr(),
                                         crate::glib::cstring(profile::ms(ready_us - job.start_us, 1).as_bytes()).as_ptr(),
                                         crate::glib::cstring(profile::ms(end_us - ready_us, 1).as_bytes()).as_ptr());
        profile::log(CStr::from_ptr(text).to_bytes());
        glib::g_free(text.cast());
    }
    glib::g_free(label.cast());
}

unsafe fn render_job(app: *mut AppData, job: &DirPreviewJob) {
    let buffer = (*app).buffer;
    apply_viewer_language(app, null(), null());
    if !job.mail.is_null() {
        search_forget_viewer_match(app);
        preview_doc_show((*app).text_view.cast(), job.mail, job.full, job.name, -1);
        return;
    }
    set_view_monospace((*app).text_view, FALSE);
    gtk::gtk_text_view_set_wrap_mode((*app).text_view.cast(), gtk::GTK_WRAP_WORD_CHAR);
    set_view_text_padding((*app).text_view);
    search_forget_viewer_match(app);
    ensure_tags(buffer);
    render_readme(app, job);

    let now = glib::g_get_real_time() / 1_000_000;
    let s = &*job.summary;
    let mut it: gtk::GtkTextIter = std::mem::zeroed();
    gtk::gtk_text_buffer_get_start_iter(buffer, &mut it);
    let dim = c"dir_dim".as_ptr();

    text_insert_glyph(buffer, &mut it, c"folder".as_ptr(), c"dir_title".as_ptr());
    let where_ = remote_path_display_parent(job.app, job.full);
    let machine_root = !where_.is_null() && *where_ == 0; // titled with the machine's name
    glib::g_free(where_.cast());
    let name = if machine_root { remote_path_display_name(job.app, job.full) } else { glib::g_strdup(job.name) };
    let title = glib::g_strdup_printf(c"%s\n".as_ptr(), name);
    glib::g_free(name.cast());
    insert_tagged(buffer, &mut it, title, c"dir_title".as_ptr(), null());
    glib::g_free(title.cast());
    let shown = remote_path_display(job.app, job.full); // machine:path, not the mount
    let path = g_filename_display_name(shown);
    glib::g_free(shown.cast());
    let path_line = concat(CStr::from_ptr(path).to_bytes(), b"\n");
    insert_tagged(buffer, &mut it, path_line, dim, null());
    glib::g_free(path_line.cast());
    glib::g_free(path.cast());
    if !job.unreadable {
        let line = concat(&totals_line(s, now), b"\n");
        insert_tagged(buffer, &mut it, line, dim, null());
        glib::g_free(line.cast());
    }
    let kinds = if job.unreadable { null_mut() } else { dir_summary_kinds_line(s) };
    if !kinds.is_null() {
        let line = concat(CStr::from_ptr(kinds).to_bytes(), b"\n");
        insert_tagged(buffer, &mut it, line, dim, null());
        glib::g_free(line.cast());
        glib::g_free(kinds.cast());
    }
    if !job.branch.is_null() {
        let line = concat(&git_line(app, job), b"\n");
        insert_tagged(buffer, &mut it, line, dim, null());
        glib::g_free(line.cast());
    }
    gtk::gtk_text_buffer_insert(buffer, &mut it, c"\n".as_ptr(), 1);

    if job.unreadable {
        insert_tagged(buffer, &mut it, tr("  (cannot read directory)\n").as_ptr(), dim, null());
    } else if (*s.entries).len == 0 {
        insert_tagged(buffer, &mut it, tr("  (empty)\n").as_ptr(), dim, null());
    } else {
        insert_table(buffer, &mut it, app, job, now);
    }
    if !job.readme_text.is_null() {
        insert_tagged(buffer, &mut it, c"\n".as_ptr(), c"dir_section".as_ptr(), null());
        text_insert_file_icon(buffer, &mut it, s.readme, FALSE, c"dir_section".as_ptr());
        let heading = glib::g_strdup_printf(c"%s\n".as_ptr(), s.readme);
        insert_tagged(buffer, &mut it, heading, c"dir_section".as_ptr(), null());
        glib::g_free(heading.cast());
    }

    if !job.unreadable {
        show_folder_buttons(app, job.full);
    }

    let hadj = gtk::gtk_scrollable_get_hadjustment((*app).text_view.cast());
    if !hadj.is_null() {
        gtk::gtk_adjustment_set_value(hadj, gtk::gtk_adjustment_get_lower(hadj));
    }
    let vadj = gtk::gtk_scrollable_get_vadjustment((*app).text_view.cast());
    if !vadj.is_null() {
        gtk::gtk_adjustment_set_value(vadj, gtk::gtk_adjustment_get_lower(vadj));
    }
}

/// After the delay: start reading, unless another row was selected meanwhile
unsafe extern "C" fn job_start(data: *mut c_void) -> glib::gboolean {
    let job = data.cast::<DirPreviewJob>();
    if gio::g_cancellable_is_cancelled((*job).cancellable) != FALSE {
        job_free(data);
        return glib::G_SOURCE_REMOVE;
    }
    let task = gio::g_task_new(null_mut(), (*job).cancellable, Some(job_ready), null_mut());
    gio::g_task_set_task_data(task, data, Some(job_free));
    gio::g_task_run_in_thread(task, Some(job_thread));
    gobject::g_object_unref(task.cast());
    glib::G_SOURCE_REMOVE
}

/// Show the overview of directory full (display name name) in app->buffer.
/// Cancels the current preview task and replaces app->preview_cancellable.
///
/// # Safety
/// `app` the application's data; name and full C strings.
pub unsafe extern "C" fn dir_preview_show(app: *mut AppData, name: *const c_char, full: *const c_char) {
    if !(*app).preview_cancellable.is_null() {
        gio::g_cancellable_cancel((*app).preview_cancellable.cast());
        gobject::g_object_unref((*app).preview_cancellable.cast());
        (*app).preview_cancellable = null_mut();
    }
    (*app).preview_cancellable = gio::g_cancellable_new().cast();

    let mut job = Box::new(DirPreviewJob {
        app,
        cancellable: gobject::g_object_ref((*app).preview_cancellable.cast()).cast(),
        name: glib::g_strdup(name),
        full: glib::g_strdup(full),
        show_hidden: (*app).show_hidden != FALSE,
        sort: summary_sort((*app).sort_mode),
        summary: null_mut(),
        unreadable: false,
        branch: null_mut(),
        readme_path: null_mut(),
        readme_text: null_mut(),
        readme_size: 0,
        readme_md: None,
        readme_lines: null_mut(),
        mail: null_mut(),
        cached_shown: false,
        start_us: profile::start(),
    });
    let git = (*app).git_state.cast();
    let root = git_state_root(git);
    if !root.is_null() && vfs_is_remote(crate::glib::cstr(full).unwrap_or_default()) {
        let r = CStr::from_ptr(root).to_bytes();
        let f = CStr::from_ptr(full).to_bytes();
        if f == r || (f.starts_with(r) && f[r.len()] == b'/') {
            job.branch = glib::g_strdup(git_state_branch(git)); // read by the explorer's git status there
        }
    }

    let key = dir_cache_key(&job);
    let cached = dir_cache_lookup(key);
    glib::g_free(key.cast());
    if !cached.is_null() {
        (*cached).app = app;
        render_job(app, &*cached);
        job.cached_shown = true;
    }
    glib::g_timeout_add(DIR_PREVIEW_DELAY_MS, Some(job_start), Box::into_raw(job).cast());
}

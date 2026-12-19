//! Directory preview in the right pane (preview/dir_preview.rs): header
//! with totals and a table of the entries (icon, name, size, date). Reads
//! one directory level only, in a worker thread started after a short
//! delay, so moving quickly through the explorer never waits on a
//! directory. Two buttons over its top right corner open the Deep Search
//! and Disk Usage tabs on the folder.

use crate::core::app_types::AppData;
use crate::core::app_types::PREVIEW_BYTES;
use crate::core::app_types::{SORT_DATE, SORT_EXT, SORT_SIZE};
use crate::core::file_types::file_kind_from_name;
use crate::core::file_types::{FILE_KIND_MARKDOWN, FILE_KIND_ORG, FILE_KIND_TEXT};
use crate::core::profile;
use crate::core::remote_path::{remote_path_display, remote_path_display_name, remote_path_display_parent};
use crate::core::vfs::{vfs_is_remote, vfs_list, VfsEntry};
use crate::diskuse::disk_usage_tab::disk_usage_tab_show;
use crate::gettext::{ctr, ntr, tr};
use crate::git::git_remote::git_remote_branch;
use crate::git::git_state::{git_state_badge, git_state_badges, git_state_branch, git_state_root};
use crate::git::git_utils::git_read_branch;
use crate::glib::{cstr, cstring, printf_s, printf_u, FALSE};
use crate::mail::mail_dir::mail_dir_preview;
use crate::markup::markdown::ensure_markdown_tags;
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_out::MdOut;
use crate::markup::md_show::md_out_show;
use crate::org::org_render::org_render_parse;
use crate::org::org_render::ORG_GLOBAL_SHOW_ALL;
use crate::org::orgmode::orgmode_show;
use crate::preview::dir_summary::DIR_SUMMARY_SCAN_LIMIT;
use crate::preview::dir_summary::{dir_summary_count_git, dir_summary_equal, dir_summary_format_age, dir_summary_git_letter,
                                  dir_summary_pad, dir_summary_strlen, DirSummary};
use crate::preview::dir_summary::{DIR_SUMMARY_SORT_DATE, DIR_SUMMARY_SORT_EXT, DIR_SUMMARY_SORT_NAME,
                                  DIR_SUMMARY_SORT_SIZE};
use crate::preview::preview_cache::{FileStamp, PreviewCache};
use crate::preview::preview_doc::OwnedDoc;
use crate::preview::preview_doc_view::preview_doc_show;
use crate::preview::preview_source::{preview_source_stamp, PreviewSource};
use crate::search::deep_search_tab::deep_search_tab_show;
use crate::search::search::search_forget_viewer_match;
use crate::theme::fonts::FONT_SCALE_TITLE;
use crate::theme::icons::{icon_button_set_content, text_insert_file_icon, text_insert_glyph};
use crate::theme::text_style::{apply_viewer_language, set_view_monospace, set_view_text_padding};
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::theme::theme::theme_add_css;
use gtk4::gio;
use gtk4::glib;
use gtk4::glib::translate::{from_glib_full, from_glib_none, IntoGlibPtr, ToGlibPtr, ToGlibPtrMut};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_long, c_uint, CStr};
use std::ptr::null_mut;
use std::rc::Rc;

/// Wait before reading: holding j/k through folders starts no work until the
/// selection stops on one.
const DIR_PREVIEW_DELAY_MS: u64 = 50;
/// Table rows shown at most
const DIR_PREVIEW_ROWS: c_uint = 200;
/// Name column width in characters (longer names are cut with "…")
const DIR_PREVIEW_NAME_MIN: c_long = 8;
const DIR_PREVIEW_NAME_MAX: c_long = 40;

/// An Org README's line maps (a GPtrArray of OrgLineInfo), freed with it
struct OrgLines(*mut glib::ffi::GPtrArray);

impl Drop for OrgLines {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the array of org_render_parse(), owned
            unsafe { glib::ffi::g_ptr_array_unref(self.0) }
        }
    }
}

struct DirPreviewJob {
    name: Vec<u8>,
    full: Vec<u8>,
    show_hidden: bool,
    sort: c_int,
    /// filled by the worker thread
    summary: Option<DirSummary>,
    unreadable: bool,
    /// git branch, none outside a repository
    branch: Option<Vec<u8>>,
    /// README shown under the table, none if none
    readme_path: Option<Vec<u8>>,
    /// its first PREVIEW_BYTES, valid UTF-8
    readme_text: Option<Vec<u8>>,
    readme_size: i64,
    /// a Markdown or Org README, parsed by the worker (its pictures read there)
    readme_md: Option<Box<MdOut>>,
    /// an Org README's line maps
    readme_lines: OrgLines,
    /// Maildir / MH folder: its message table instead
    mail: Option<OwnedDoc>,
    /// the cached overview was shown at the selection
    cached_shown: bool,
    /// profile_start() at the selection
    start_us: i64,
}

/// A job handed to the worker thread and back
struct SendJob(Box<DirPreviewJob>);

// SAFETY: the job's GLib data (a PreviewDoc, a GPtrArray of OrgLineInfo) is
// its own, made by the worker and used by the interface thread once it is
// back: one thread at a time, nothing shared (as the GTask passed it)
unsafe impl Send for SendJob {}

fn summary_sort(sort_mode: c_int) -> c_int {
    match sort_mode {
        SORT_DATE => DIR_SUMMARY_SORT_DATE,
        SORT_SIZE => DIR_SUMMARY_SORT_SIZE,
        SORT_EXT => DIR_SUMMARY_SORT_EXT,
        _ => DIR_SUMMARY_SORT_NAME,
    }
}

/// dir joined with name (g_build_filename() of two parts)
fn build_filename(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut path = dir.to_vec();
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(name.strip_prefix(b"/").unwrap_or(name));
    path
}

/// First PREVIEW_BYTES of the README (never the whole file), as valid UTF-8
fn read_readme(job: &mut DirPreviewJob) {
    let readme = job.summary.as_ref().and_then(|s| s.readme.clone()).unwrap_or_default();
    let path = build_filename(&job.full, readme.to_bytes());
    let Some(mut f) = PreviewSource::open(&path, true, None) else { return }; // over SFTP when remote
    let mut buf = vec![0u8; PREVIEW_BYTES];
    let len = f.read(&mut buf);
    drop(f);
    job.readme_size = preview_source_stamp(&path).map_or(len as i64, |st| st.size);
    // (up to a NUL, as the C string it was)
    let text = crate::glib::until_nul(&crate::glib::make_valid(&buf[..len])).to_vec();
    // Parsed here: the pictures of a remote machine's README are copied off
    // the interface thread
    let truncated = job.readme_size > PREVIEW_BYTES as i64;
    match file_kind_from_name(readme.to_bytes()) {
        FILE_KIND_MARKDOWN => {
            job.readme_md = Some(markdown_parse(&text, Some(&path), truncated, Some(readme.to_bytes()), job.readme_size, true));
        }
        FILE_KIND_ORG => {
            let (ctext, cpath) = (cstring(&text), cstring(&path));
            let mut lines = null_mut();
            // SAFETY: C strings; the line maps returned are ours
            let md = unsafe {
                org_render_parse(ctext.as_ptr(), cpath.as_ptr(), truncated as c_int, readme.as_ptr(), job.readme_size,
                                 null_mut(), ORG_GLOBAL_SHOW_ALL, &mut lines)
            };
            job.readme_md = Some(md);
            job.readme_lines = OrgLines(lines);
        }
        _ => {}
    }
    job.readme_path = Some(path);
    job.readme_text = Some(text);
}

/// After the listing: the README, the git branch
fn finish_listing(job: &mut DirPreviewJob, cancellable: &gio::Cancellable) {
    let Some(summary) = job.summary.as_mut() else { return };
    summary.sort(job.sort);
    if summary.readme.is_some() && !cancellable.is_cancelled() {
        read_readme(job);
    }
    if !cancellable.is_cancelled() && !vfs_is_remote(&job.full) {
        // remote: set with the job
        // reads .git/HEAD, no subprocess
        job.branch = git_read_branch(&job.full);
    }
}

/// The summary being filled (the worker thread made it)
fn summary_of(job: &mut DirPreviewJob) -> &mut DirSummary {
    job.summary.get_or_insert_with(DirSummary::default)
}

/// A remote machine's folder listed over SFTP (vfs.rs). FALSE when it is not
/// remote.
fn remote_listing(job: &mut DirPreviewJob, cancellable: &gio::Cancellable) -> bool {
    if !vfs_is_remote(&job.full) {
        return false;
    }
    let full = cstring(&job.full);
    let mut entries: Vec<(Vec<u8>, bool, u64, i64)> = Vec::new();
    // SAFETY: a C string, a cancellable, an error location; the list is
    // a GPtrArray of VfsEntry, read then freed
    let listed = unsafe {
        let mut error = null_mut();
        let cancel: *mut gio::ffi::GCancellable = cancellable.to_glib_none().0;
        let list = vfs_list(full.as_ptr(), cancel.cast(), &mut error).cast::<glib::ffi::GPtrArray>();
        if list.is_null() {
            drop(from_glib_full::<_, Option<glib::Error>>(error.cast::<glib::ffi::GError>()));
            false
        } else {
            for &e in crate::glib::ptr_array_items::<VfsEntry>(list.cast()) {
                let e = &*e;
                entries.push((cstr(e.name).unwrap_or_default().to_vec(), e.is_dir != FALSE, e.size as u64, e.mtime));
            }
            glib::ffi::g_ptr_array_unref(list);
            true
        }
    };
    if !listed {
        job.unreadable = true; // never the empty local folder it is seen at
        return true;
    }
    let mut repository = false; // holds .git: a repository's top
    for (name, is_dir, size, mtime) in entries {
        if name == b".git" {
            repository = true;
        }
        if !job.show_hidden && name.first() == Some(&b'.') {
            continue;
        }
        if !summary_of(job).add(&name, is_dir, if is_dir { 0 } else { size }, mtime) {
            break;
        }
    }
    finish_listing(job, cancellable);
    if repository && job.branch.is_none() && !cancellable.is_cancelled() {
        // outside the explorer's repository: asked there
        job.branch = git_remote_branch(&job.full, Some(cancellable));
    }
    true
}

/// Worker thread: one enumeration of the directory (type, size and date come
/// with the names, no extra stat per entry), never recursive.
fn job_thread(job: &mut DirPreviewJob, cancellable: &gio::Cancellable) {
    job.summary = Some(DirSummary::default());
    // Mail folders: the messages, not the cur / new / tmp listing
    job.mail = mail_dir_preview(&job.full, &job.name, DIR_PREVIEW_ROWS, Some(cancellable));
    if job.mail.is_some() || remote_listing(job, cancellable) {
        return;
    }
    let dir = gio::File::for_path(crate::glib::path_from_bytes(&job.full));
    let attrs = "standard::name,standard::type,standard::size,time::modified";
    match dir.enumerate_children(attrs, gio::FileQueryInfoFlags::NONE, Some(cancellable)) {
        Err(_) => job.unreadable = true,
        Ok(en) => {
            while let Ok(Some(info)) = en.next_file(Some(cancellable)) {
                let raw = info.name();
                let raw_bytes = raw.as_os_str().as_encoded_bytes();
                if raw_bytes.is_empty() || (!job.show_hidden && raw_bytes[0] == b'.') {
                    continue;
                }
                let name = glib::filename_display_name(&raw);
                let is_dir = info.file_type() == gio::FileType::Directory;
                let size = info.attribute_uint64("standard::size");
                let mtime = info.attribute_uint64("time::modified") as i64;
                if !summary_of(job).add(name.as_bytes(), is_dir, size, mtime) {
                    break;
                }
            }
            finish_listing(job, cancellable);
        }
    }
}

// --- Display ---

/// A value of a tag property, set as the property's own type
enum Val<'a> {
    Int(c_int),
    Double(f64),
    Str(&'a CStr),
}

/// text_tag_create() of these properties (role values such as "@fg_strong"
/// resolved and followed by text_tags)
fn tag_create(buffer: &gtk4::TextBuffer, name: &CStr, props: &[(&CStr, Val)]) {
    let props: Vec<(&CStr, TagVal)> = props
        .iter()
        .map(|(n, v)| (*n, match v {
            Val::Int(i) => TagVal::I(*i),
            Val::Double(d) => TagVal::D(*d),
            Val::Str(s) => TagVal::S(s),
        }))
        .collect();
    text_tag_create(buffer, Some(name), false, &props);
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

fn ensure_tags(buffer: &gtk4::TextBuffer) {
    if buffer.tag_table().lookup("dir_title").is_some() {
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
        (c"wrap-mode", Val::Int(gtk4::ffi::GTK_WRAP_NONE)),
    ]);
    buffer.create_tag(Some("dir_folder"), &[("weight", &600i32)]);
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
fn git_tag(letter: u8) -> Option<&'static str> {
    match letter {
        b'M' => Some("dir_git_M"),
        b'U' => Some("dir_git_U"),
        b'A' => Some("dir_git_A"),
        b'D' => Some("dir_git_D"),
        b'R' => Some("dir_git_R"),
        b'!' => Some("dir_git_!"),
        _ => None,
    }
}

/// text inserted at it with up to two tags (by name)
fn insert_tagged(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, text: &[u8], tag1: &str, tag2: Option<&str>) {
    let text = String::from_utf8_lossy(crate::glib::until_nul(text));
    match tag2 {
        Some(tag2) => buffer.insert_with_tags_by_name(it, &text, &[tag1, tag2]),
        None => buffer.insert_with_tags_by_name(it, &text, &[tag1]),
    }
}

/// The file-type icon of name at it, in tag
fn insert_file_icon(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, name: &CStr, is_dir: bool, tag: &CStr) {
    let raw: *mut gtk4::ffi::GtkTextBuffer = buffer.to_glib_none().0;
    // SAFETY: a buffer, an iter of it, C strings
    unsafe { text_insert_file_icon(raw, it.to_glib_none_mut().0, name.as_ptr(), is_dir as c_int, tag.as_ptr()) }
}

/// "  <file-type icon> " in the table (folders get the folder glyph)
fn insert_icon(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, name: &CStr, is_dir: bool) {
    insert_tagged(buffer, it, b"  ", "dir_table", None);
    insert_file_icon(buffer, it, name, is_dir, c"dir_table");
}

/// "3 files · 1 folder · 48.2 kB · last change 2 h ago"
fn totals_line(s: &DirSummary, now: i64) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    if s.truncated {
        out.extend_from_slice(&printf_u(&tr("%1$u+ entries (only the first %2$u are read)"),
                                        &[DIR_SUMMARY_SCAN_LIMIT, DIR_SUMMARY_SCAN_LIMIT]));
    } else {
        // Zero counts are left out, unless both are zero
        if s.n_files > 0 || s.n_dirs == 0 {
            out.extend_from_slice(&printf_u(&ntr("%u file", "%u files", s.n_files as u64), &[s.n_files]));
        }
        if s.n_dirs > 0 {
            if !out.is_empty() {
                out.extend_from_slice(" · ".as_bytes());
            }
            out.extend_from_slice(&printf_u(&ntr("%u folder", "%u folders", s.n_dirs as u64), &[s.n_dirs]));
        }
    }
    if s.n_files > 0 {
        out.extend_from_slice(" · ".as_bytes());
        out.extend_from_slice(&printf_s(&tr("%s in files"), &crate::glib::format_size(s.total_size)));
    }
    if s.newest_mtime > 0 {
        out.extend_from_slice(" · ".as_bytes());
        // TRANSLATORS: %s is an age: "2 h ago", "yesterday", "2026-01-31"
        out.extend_from_slice(&printf_s(&tr("last change %s"), &dir_summary_format_age(s.newest_mtime, now)));
    }
    out
}

/// The badges of the explorer's git scan, path -> status
///
/// # Safety
/// `app` the application's data.
unsafe fn git_badges(app: *mut AppData) -> Vec<(Vec<u8>, Vec<u8>)> {
    let table = git_state_badges((*app).git_state.cast()).cast::<crate::glib::GHashTable>();
    if table.is_null() {
        return Vec::new();
    }
    crate::glib::hash_table_pairs(table)
        .into_iter()
        .map(|(k, v)| (CStr::from_ptr(k.cast()).to_bytes().to_vec(), CStr::from_ptr(v.cast()).to_bytes().to_vec()))
        .collect()
}

/// "⎇ main · 2 untracked · 1 modified" (changes known from the explorer's git scan)
///
/// # Safety
/// `app` the application's data.
unsafe fn git_line(app: *mut AppData, job: &DirPreviewJob, branch: &[u8]) -> Vec<u8> {
    let badges = git_badges(app);
    let pairs: Vec<(&[u8], &[u8])> = badges.iter().map(|(k, v)| (&k[..], &v[..])).collect();
    let c = dir_summary_count_git(&pairs, &job.full);
    let mut out: Vec<u8> = "⎇ ".as_bytes().to_vec();
    out.extend_from_slice(branch);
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
            out.extend_from_slice(&printf_u(format, &[*n]));
        }
    }
    out
}

/// # Safety
/// `app` the application's data.
unsafe fn insert_table(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, app: *mut AppData, job: &DirPreviewJob,
                       now: i64) {
    let Some(s) = job.summary.as_ref() else { return };
    let all = &s.entries[..];
    let shown = all.len().min(DIR_PREVIEW_ROWS as usize);
    let mut name_width = DIR_PREVIEW_NAME_MIN;
    let mut age_width: c_long = 0;
    for e in &all[..shown] {
        name_width = name_width.max(dir_summary_strlen(e.name.to_bytes()) + if e.is_dir { 1 } else { 0 });
        age_width = age_width.max(dir_summary_strlen(&dir_summary_format_age(e.mtime, now)));
    }
    name_width = name_width.min(DIR_PREVIEW_NAME_MAX);

    let git = (*app).git_state.cast();
    for e in &all[..shown] {
        let mut label = e.name.to_bytes().to_vec();
        if e.is_dir {
            label.push(b'/');
        }
        let name = dir_summary_pad(&label, name_width, false);
        let size = dir_summary_pad(&if e.is_dir { Vec::new() } else { crate::glib::format_size(e.size) }, 10, true);
        let age = dir_summary_pad(&dir_summary_format_age(e.mtime, now), age_width, false);

        insert_icon(buffer, it, &e.name, e.is_dir);
        insert_tagged(buffer, it, &name, "dir_table", e.is_dir.then_some("dir_folder"));
        insert_tagged(buffer, it, &[b"  ", &size[..], b"  "].concat(), "dir_table", None);
        insert_tagged(buffer, it, &age, "dir_table", Some("dir_dim"));
        if !git_state_badges(git).is_null() {
            let path = cstring(&build_filename(&job.full, e.name.to_bytes()));
            if let Some(tag) = git_tag(dir_summary_git_letter(cstr(git_state_badge(git, path.as_ptr())))) {
                let letter = [b' ', tag.as_bytes()[8]]; // "dir_git_X" -> " X"
                insert_tagged(buffer, it, &letter, "dir_table", Some(tag));
            }
        }
        insert_tagged(buffer, it, b"\n", "dir_table", None);
    }
    if all.len() > shown {
        let more = printf_u(&tr("  … and %1$u more (showing %2$u)\n"), &[(all.len() - shown) as u32, shown as u32]);
        insert_tagged(buffer, it, &more, "dir_dim", None);
    }
}

/// The buffer and view of the preview
///
/// # Safety
/// `app` the application's data.
unsafe fn buffer_of(app: *mut AppData) -> gtk4::TextBuffer {
    from_glib_none((*app).buffer.cast::<gtk4::ffi::GtkTextBuffer>())
}

/// # Safety
/// `app` the application's data.
unsafe fn view_of(app: *mut AppData) -> gtk4::TextView {
    from_glib_none((*app).text_view.cast::<gtk4::ffi::GtkTextView>())
}

/// Fill the buffer with the README alone (Markdown and Org rendered, other
/// names as plain text); the overview is inserted above it afterwards.
///
/// # Safety
/// `app` the application's data.
unsafe fn render_readme(app: *mut AppData, job: &DirPreviewJob) {
    let buffer = buffer_of(app);
    let Some(text) = &job.readme_text else {
        buffer.set_text("");
        return;
    };
    let truncated = job.readme_size > PREVIEW_BYTES as i64;
    // Not parsed: shown as plain text
    let readme = job.summary.as_ref().and_then(|s| s.readme.as_ref()).map_or(&b""[..], |r| r.to_bytes());
    let kind = if job.readme_md.is_some() { file_kind_from_name(readme) } else { FILE_KIND_TEXT };
    match (kind, job.readme_md.as_deref()) {
        (FILE_KIND_MARKDOWN, Some(md)) => {
            ensure_markdown_tags(&buffer);
            md_out_show(&buffer, Some(&view_of(app)), md);
        }
        (FILE_KIND_ORG, Some(md)) => {
            orgmode_show((*app).buffer.cast(), (*app).text_view.cast(), md, job.readme_lines.0);
        }
        _ => {
            buffer.set_text("");
            let mut end = buffer.end_iter();
            insert_tagged(&buffer, &mut end, text, "dir_plain", None);
            if truncated {
                insert_tagged(&buffer, &mut end, "\n…\n".as_bytes(), "dir_dim", None);
            }
        }
    }
}

/// Overviews already read, shown again at once (then checked in the background)
const DIR_CACHE_ENTRIES: usize = 16;
const DIR_CACHE_BYTES: usize = 4 * 1024 * 1024;

thread_local! {
    /// The interface thread's cache
    static DIR_CACHE: RefCell<PreviewCache<Rc<DirPreviewJob>>> =
        RefCell::new(PreviewCache::new(DIR_CACHE_ENTRIES, DIR_CACHE_BYTES));
}

/// The cached job of key
fn dir_cache_lookup(key: &[u8]) -> Option<Rc<DirPreviewJob>> {
    DIR_CACHE.with(|c| c.borrow_mut().lookup(key).map(|(job, _)| job.clone()))
}

fn dir_cache_key(job: &DirPreviewJob) -> Vec<u8> {
    let mut key = format!("{}:{}:", job.show_hidden as c_int, job.sort).into_bytes();
    key.extend_from_slice(&job.full);
    key
}

/// Same overview read twice (mail folders are never cached)
fn jobs_equal(a: &DirPreviewJob, b: &DirPreviewJob) -> bool {
    a.unreadable == b.unreadable && dir_summary_equal(a.summary.as_ref(), b.summary.as_ref()) && a.branch == b.branch
        && a.readme_text == b.readme_text
}

/// Keep a finished job's results
fn cache_job(job: DirPreviewJob) {
    let text_len = job.readme_text.as_ref().map_or(0, Vec::len);
    // sizeof(DirPreviewJob) of the C, on 64-bit systems
    // sizeof(DirSummaryEntry) of the C: 32
    let bytes = 128 + job.summary.as_ref().map_or(0, |s| s.entries.len()) * (32 + 24) + text_len;
    let key = dir_cache_key(&job);
    let none = FileStamp { size: 0, mtime_ns: 0, inode: 0 };
    // (the jobs dropped only free memory: no call back into the cache)
    DIR_CACHE.with(|c| c.borrow_mut().insert(&key, none, Rc::new(job), bytes));
}

// --- The folder buttons ---

/// The buttons over a text view, and the folder they act on
struct FolderButtons {
    view: glib::WeakRef<gtk4::TextView>,
    bx: glib::WeakRef<gtk4::Box>,
    folder: Rc<RefCell<Option<Vec<u8>>>>,
}

thread_local! {
    static BUTTONS: RefCell<Vec<FolderButtons>> = const { RefCell::new(Vec::new()) };
}

/// The buttons' box over view, and its folder
fn folder_buttons(view: &gtk4::TextView) -> Option<(gtk4::Box, Rc<RefCell<Option<Vec<u8>>>>)> {
    BUTTONS.with(|b| {
        let mut b = b.borrow_mut();
        b.retain(|f| f.view.upgrade().is_some() && f.bx.upgrade().is_some());
        b.iter().find(|f| f.view.upgrade().as_ref() == Some(view)).and_then(|f| Some((f.bx.upgrade()?, f.folder.clone())))
    })
}

fn folder_button(icon: &CStr, text: &CStr, tooltip: &CStr, folder: &Rc<RefCell<Option<Vec<u8>>>>,
                 open: unsafe extern "C" fn(*mut AppData, *const c_char), app: *mut AppData) -> gtk4::Button {
    let button = gtk4::Button::new();
    let raw: *mut gtk4::ffi::GtkButton = button.to_glib_none().0;
    // SAFETY: a button, C strings
    unsafe { icon_button_set_content(raw.cast(), icon.as_ptr(), text.as_ptr()) };
    button.set_tooltip_text(tooltip.to_str().ok());
    button.add_css_class("dir-tool");
    button.set_focusable(false);
    let folder = folder.clone();
    button.connect_clicked(move |_| {
        let Some(path) = folder.borrow().clone() else { return };
        let path = cstring(&path);
        // SAFETY: the application's data (it outlives its widgets), a C string
        unsafe { open(app, path.as_ptr()) }
    });
    button
}

/// Anything else shown in the preview text: the buttons go
fn hide_on_change(buffer: &gtk4::TextBuffer, bx: &gtk4::Box) {
    buffer.connect_changed(glib::clone!(#[weak] bx, move |_| bx.set_visible(false)));
}

/// Put the Search and Disk Usage buttons over content (the preview's text
/// area, after app->text_view is set): framed buttons in the top right
/// corner, shown while a folder overview is the text shown; returns the
/// overlay to put in place of content
///
/// # Safety
/// `app` the application's data.
pub unsafe fn dir_preview_wrap(app: *mut AppData, content: &gtk4::Widget) -> gtk4::Overlay {
    theme_add_css(c".dir-tool { background-color: @bg_raised; border: 1px solid @border; }.dir-tool:hover { background-color: @bg_hover; }".as_ptr());
    let folder = Rc::new(RefCell::new(None));
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bx.append(&folder_button(c"edit-find", &ctr("action", "Search"), &tr("Search in This Folder (Shift+F)"), &folder,
                             deep_search_tab_show, app));
    bx.append(&folder_button(c"drive-harddisk", &tr("Disk Usage"), &tr("Disk Usage of This Folder (Shift+S)"), &folder,
                             disk_usage_tab_show, app));
    bx.set_halign(gtk4::Align::End);
    bx.set_valign(gtk4::Align::Start);
    bx.set_margin_top(8);
    bx.set_margin_end(20); // clear of the overlay scrollbar
    bx.set_visible(false);
    if !(*app).text_view.is_null() {
        let view = view_of(app);
        BUTTONS.with(|b| b.borrow_mut().push(FolderButtons { view: view.downgrade(), bx: bx.downgrade(), folder }));
        hide_on_change(&view.buffer(), &bx);
        view.connect_buffer_notify(glib::clone!(#[weak] bx, move |view| {
            bx.set_visible(false);
            hide_on_change(&view.buffer(), &bx);
        }));
    }
    let overlay = gtk4::Overlay::new();
    overlay.set_hexpand(true);
    overlay.set_vexpand(true);
    overlay.set_child(Some(content));
    overlay.add_overlay(&bx);
    overlay
}

/// The buttons' box over view and the folder they act on (for the tests)
pub fn dir_preview_buttons(view: &gtk4::TextView) -> Option<(gtk4::Box, Option<Vec<u8>>)> {
    folder_buttons(view).map(|(bx, folder)| (bx, folder.borrow().clone()))
}

/// The folder full is shown: the buttons open the Deep Search and Disk Usage
/// tabs on it (its whole tree is read there, never here)
fn show_folder_buttons(view: &gtk4::TextView, full: &[u8]) {
    let Some((bx, folder)) = folder_buttons(view) else { return };
    *folder.borrow_mut() = Some(full.to_vec());
    bx.set_visible(true);
}

// --- The job ---

/// The cancellable of the preview now
///
/// # Safety
/// `app` the application's data.
unsafe fn current_cancellable(app: *mut AppData) -> *mut gio::ffi::GCancellable {
    (*app).preview_cancellable.cast()
}

/// # Safety
/// `app` the application's data.
unsafe fn job_ready(app: *mut AppData, job: DirPreviewJob, cancellable: &gio::Cancellable) {
    let ours: *mut gio::ffi::GCancellable = cancellable.to_glib_none().0;
    if cancellable.is_cancelled() || ours != current_cancellable(app) || job.summary.is_none() {
        return;
    }
    let ready_us = profile::start();
    let label = String::from_utf8_lossy(&job.full).into_owned();
    let start_us = job.start_us;
    if job.mail.is_some() {
        render_job(app, &job);
    } else {
        let cached = dir_cache_lookup(&dir_cache_key(&job));
        // Nothing changed since the cached overview shown: leave it (and its scroll)
        if !(job.cached_shown && cached.is_some_and(|c| jobs_equal(&c, &job))) {
            render_job(app, &job);
        }
        cache_job(job);
    }
    if start_us != 0 && profile::enabled() {
        let end_us = glib::monotonic_time();
        let text = format!("preview {label} [Folder]: {} ms (worker {} ms, display {} ms)", profile::ms(end_us - start_us, 1),
                           profile::ms(ready_us - start_us, 1), profile::ms(end_us - ready_us, 1));
        profile::log(text.as_bytes());
    }
}

/// # Safety
/// `app` the application's data.
unsafe fn render_job(app: *mut AppData, job: &DirPreviewJob) {
    let (buffer, view) = (buffer_of(app), view_of(app));
    let (full, name) = (cstring(&job.full), cstring(&job.name));
    apply_viewer_language(app, std::ptr::null(), std::ptr::null());
    if let Some(mail) = &job.mail {
        search_forget_viewer_match(app);
        preview_doc_show((*app).text_view.cast(), mail.as_ptr(), full.as_ptr(), name.as_ptr(), -1);
        return;
    }
    set_view_monospace((*app).text_view, FALSE);
    view.set_wrap_mode(gtk4::WrapMode::WordChar);
    set_view_text_padding((*app).text_view);
    search_forget_viewer_match(app);
    ensure_tags(&buffer);
    render_readme(app, job);

    let now = glib::real_time() / 1_000_000;
    let Some(s) = job.summary.as_ref() else { return };
    let mut it = buffer.start_iter();

    let raw: *mut gtk4::ffi::GtkTextBuffer = buffer.to_glib_none().0;
    text_insert_glyph(raw, it.to_glib_none_mut().0, c"folder".as_ptr(), c"dir_title".as_ptr());
    let where_ = crate::glib::take(remote_path_display_parent(app, full.as_ptr()));
    let machine_root = where_.is_some_and(|w| w.is_empty()); // titled with the machine's name
    let title = if machine_root { crate::glib::take(remote_path_display_name(app, full.as_ptr())).unwrap_or_default() } else { job.name.clone() };
    insert_tagged(&buffer, &mut it, &[&title[..], b"\n"].concat(), "dir_title", None);
    let shown = crate::glib::take(remote_path_display(app, full.as_ptr())).unwrap_or_default(); // machine:path, not the mount
    let path = glib::filename_display_name(crate::glib::path_from_bytes(&shown));
    insert_tagged(&buffer, &mut it, &[path.as_bytes(), b"\n"].concat(), "dir_dim", None);
    if !job.unreadable {
        insert_tagged(&buffer, &mut it, &[&totals_line(s, now)[..], b"\n"].concat(), "dir_dim", None);
    }
    let kinds = if job.unreadable { None } else { s.kinds_line() };
    if let Some(kinds) = kinds {
        insert_tagged(&buffer, &mut it, &[&kinds[..], b"\n"].concat(), "dir_dim", None);
    }
    if let Some(branch) = &job.branch {
        insert_tagged(&buffer, &mut it, &[&git_line(app, job, branch)[..], b"\n"].concat(), "dir_dim", None);
    }
    buffer.insert(&mut it, "\n");

    if job.unreadable {
        insert_tagged(&buffer, &mut it, tr("  (cannot read directory)\n").as_bytes(), "dir_dim", None);
    } else if s.entries.is_empty() {
        insert_tagged(&buffer, &mut it, tr("  (empty)\n").as_bytes(), "dir_dim", None);
    } else {
        insert_table(&buffer, &mut it, app, job, now);
    }
    if job.readme_text.is_some() {
        insert_tagged(&buffer, &mut it, b"\n", "dir_section", None);
        let readme = s.readme.clone().unwrap_or_default();
        insert_file_icon(&buffer, &mut it, &readme, false, c"dir_section");
        insert_tagged(&buffer, &mut it, &[readme.to_bytes(), b"\n"].concat(), "dir_section", None);
    }

    if !job.unreadable {
        show_folder_buttons(&view, &job.full);
    }

    if let Some(hadj) = view.hadjustment() {
        hadj.set_value(hadj.lower());
    }
    if let Some(vadj) = view.vadjustment() {
        vadj.set_value(vadj.lower());
    }
}

/// After the delay: read in a worker thread, unless another row was
/// selected meanwhile
fn job_start(app: *mut AppData, job: Box<DirPreviewJob>, cancellable: gio::Cancellable) {
    if cancellable.is_cancelled() {
        return;
    }
    let job = SendJob(job);
    let cancel = cancellable.clone();
    let worker = gio::spawn_blocking(move || {
        let mut job = job;
        job_thread(&mut job.0, &cancel);
        job
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(job) = worker.await {
            // SAFETY: the application's data, alive while it runs
            unsafe { job_ready(app, *job.0, &cancellable) };
        }
    });
}

/// Show the overview of directory full (display name name) in app->buffer.
/// Cancels the current preview task and replaces app->preview_cancellable.
///
/// # Safety
/// `app` the application's data; name and full C strings.
pub unsafe extern "C" fn dir_preview_show(app: *mut AppData, name: *const c_char, full: *const c_char) {
    let old = current_cancellable(app);
    if !old.is_null() {
        let old: gio::Cancellable = from_glib_full(old);
        old.cancel();
        (*app).preview_cancellable = null_mut();
    }
    let cancellable = gio::Cancellable::new();
    (*app).preview_cancellable = IntoGlibPtr::<*mut gio::ffi::GCancellable>::into_glib_ptr(cancellable.clone()).cast();

    let full_bytes = cstr(full).unwrap_or_default().to_vec();
    let mut job = Box::new(DirPreviewJob {
        name: cstr(name).unwrap_or_default().to_vec(),
        full: full_bytes.clone(),
        show_hidden: (*app).show_hidden != FALSE,
        sort: summary_sort((*app).sort_mode),
        summary: None,
        unreadable: false,
        branch: None,
        readme_path: None,
        readme_text: None,
        readme_size: 0,
        readme_md: None,
        readme_lines: OrgLines(null_mut()),
        mail: None,
        cached_shown: false,
        start_us: profile::start(),
    });
    let git = (*app).git_state.cast();
    if let Some(r) = cstr(git_state_root(git)) {
        let f = &full_bytes[..];
        if vfs_is_remote(f) && (f == r || (f.starts_with(r) && f.get(r.len()) == Some(&b'/'))) {
            job.branch = cstr(git_state_branch(git)).map(<[u8]>::to_vec); // read by the explorer's git status there
        }
    }

    if let Some(cached) = dir_cache_lookup(&dir_cache_key(&job)) {
        render_job(app, &cached);
        job.cached_shown = true;
    }
    glib::timeout_add_local_once(std::time::Duration::from_millis(DIR_PREVIEW_DELAY_MS), move || {
        job_start(app, job, cancellable)
    });
}

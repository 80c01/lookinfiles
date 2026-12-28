//! Directory preview in the right pane (preview/dir_preview.rs): header
//! with totals and a table of the entries (icon, name, size, date). Reads
//! one directory level only, in a worker thread started after a short
//! delay, so moving quickly through the explorer never waits on a
//! directory. Two buttons over its top right corner open the Deep Search
//! and Disk Usage tabs on the folder.

use crate::core::app_types::PREVIEW_BYTES;
use crate::core::app_types::{App, Preview};
use crate::core::file_types::file_kind_from_name;
use crate::core::file_types::FileKind;
use crate::core::profile;
use crate::core::vfs::{vfs_is_remote, vfs_list_entries};
use crate::core::view_modes::SortMode;
use crate::diskuse::disk_usage_tab::disk_usage_tab_show;
use crate::gettext::{ctr, ntr, tr};
use crate::git::git_remote::git_remote_branch;
use crate::git::git_state::git_state_in;
use crate::git::git_utils::git_read_branch;
use crate::glib::{printf_s, printf_u};
use crate::mail::mail_dir::mail_dir_preview;
use crate::markup::light_markup::light_markup_parse;
use crate::markup::markdown::ensure_markdown_tags;
use crate::markup::markdown_parse::markdown_parse;
use crate::markup::md_out::MdOut;
use crate::markup::md_show::md_out_show;
use crate::org::org_doc::OrgVisibility;
use crate::org::org_render::{org_render_parse, OrgLineInfo};
use crate::org::orgmode::orgmode_show;
use crate::preview::dir_summary::DIR_SUMMARY_SCAN_LIMIT;
use crate::preview::dir_summary::{
    dir_summary_count_git, dir_summary_equal, dir_summary_format_age, dir_summary_git_letter, dir_summary_pad,
    dir_summary_strlen, DirSummary,
};
use crate::preview::preview_cache::{FileStamp, PreviewCache};
use crate::preview::preview_doc::OwnedDoc;
use crate::preview::preview_doc_view::preview_doc_show;
use crate::preview::preview_source::{preview_source_stamp, PreviewSource};
use crate::search::deep_search_tab::deep_search_tab_show;
use crate::search::search::search_forget_viewer_match;
use crate::theme::fonts::FONT_SCALE_TITLE;
use crate::theme::icons::{icon_button_content, text_insert_file_icon_at, text_insert_glyph_at};
use crate::theme::text_style::{view_monospace, view_text_padding, viewer_language};
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::theme::theme::theme_add_css_str;
use gtk4::gio;
use gtk4::glib;
use gtk4::prelude::*;
use std::cell::RefCell;
use std::ffi::c_long;
use std::rc::Rc;

/// Wait before reading: holding j/k through folders starts no work until the
/// selection stops on one.
const DIR_PREVIEW_DELAY_MS: u64 = 50;
/// Table rows shown at most
const DIR_PREVIEW_ROWS: u32 = 200;
/// Name column width in characters (longer names are cut with "…")
const DIR_PREVIEW_NAME_MIN: c_long = 8;
const DIR_PREVIEW_NAME_MAX: c_long = 40;

struct DirPreviewJob {
    name: Vec<u8>,
    full: Vec<u8>,
    show_hidden: bool,
    sort: SortMode,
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
    readme_lines: Vec<OrgLineInfo>,
    /// Maildir / MH folder: its message table instead
    mail: Option<OwnedDoc>,
    /// the cached overview was shown at the selection
    cached_shown: bool,
    /// profile_start() at the selection
    start_us: i64,
}

/// A job handed to the worker thread and back
struct SendJob(Box<DirPreviewJob>);

// SAFETY: the job's GLib data (a PreviewDoc, an MdOut's objects) is
// its own, made by the worker and used by the interface thread once it is
// back: one thread at a time, nothing shared (as the GTask passed it)
unsafe impl Send for SendJob {}

/// dir joined with name (g_build_filename() of two parts)
fn build_filename(dir: &[u8], name: &[u8]) -> Vec<u8> {
    let mut path = dir.to_vec();
    if !path.ends_with(b"/") {
        path.push(b'/');
    }
    path.extend_from_slice(name.strip_prefix(b"/").unwrap_or(name));
    path
}

impl DirPreviewJob {
    /// First PREVIEW_BYTES of the README (never the whole file), as valid UTF-8
    fn read_readme(&mut self) {
        let readme = self.summary.as_ref().and_then(|s| s.readme.clone()).unwrap_or_default();
        let path = build_filename(&self.full, readme.as_bytes());
        let Some(mut f) = PreviewSource::open(&path, true, None) else { return }; // over SFTP when remote
        let mut buf = vec![0u8; PREVIEW_BYTES];
        let len = f.read(&mut buf);
        drop(f);
        self.readme_size = preview_source_stamp(&path).map_or(len as i64, |st| st.size);
        // (up to a NUL)
        let text = crate::glib::until_nul(&crate::glib::make_valid(&buf[..len])).to_vec();
        // Parsed here: the pictures of a remote machine's README are copied off
        // the interface thread
        let truncated = self.readme_size > PREVIEW_BYTES as i64;
        match file_kind_from_name(readme.as_bytes()) {
            FileKind::Markdown => {
                self.readme_md = Some(markdown_parse(
                    &text,
                    Some(&path),
                    truncated,
                    Some(readme.as_bytes()),
                    self.readme_size,
                    true,
                ));
            }
            kind @ (FileKind::Rst | FileKind::AsciiDoc) => {
                let name = Some(readme.as_bytes());
                self.readme_md = light_markup_parse(kind, &text, Some(&path), truncated, name, self.readme_size);
            }
            FileKind::Org => {
                let (md, lines) = org_render_parse(
                    &text,
                    Some(&path),
                    truncated,
                    Some(readme.as_bytes()),
                    self.readme_size,
                    None,
                    OrgVisibility::ShowAll,
                );
                self.readme_md = Some(md);
                self.readme_lines = lines;
            }
            _ => {}
        }
        self.readme_path = Some(path);
        self.readme_text = Some(text);
    }

    /// After the listing: the README, the git branch
    fn finish_listing(&mut self, cancellable: &gio::Cancellable) {
        let Some(summary) = self.summary.as_mut() else { return };
        summary.sort(self.sort);
        if summary.readme.is_some() && !cancellable.is_cancelled() {
            self.read_readme();
        }
        if !cancellable.is_cancelled() && !vfs_is_remote(&self.full) {
            // remote: set with the job
            // reads .git/HEAD, no subprocess
            self.branch = git_read_branch(&self.full);
        }
    }

    /// The summary being filled (the worker thread made it)
    fn summary_of(&mut self) -> &mut DirSummary {
        self.summary.get_or_insert_with(DirSummary::default)
    }

    /// A remote machine's folder listed over SFTP (vfs.rs). false when it is not
    /// remote.
    fn remote_listing(&mut self, cancellable: &gio::Cancellable) -> bool {
        if !vfs_is_remote(&self.full) {
            return false;
        }
        let Ok(entries) = vfs_list_entries(&self.full, Some(cancellable)) else {
            self.unreadable = true; // never the empty local folder it is seen at
            return true;
        };
        let mut repository = false; // holds .git: a repository's top
        for e in entries {
            let (name, is_dir) = (e.name, e.is_dir);
            if name == b".git" {
                repository = true;
            }
            if !self.show_hidden && name.first() == Some(&b'.') {
                continue;
            }
            if !self.summary_of().add(&name, is_dir, if is_dir { 0 } else { e.size as u64 }, e.mtime) {
                break;
            }
        }
        self.finish_listing(cancellable);
        if repository && self.branch.is_none() && !cancellable.is_cancelled() {
            // outside the explorer's repository: asked there
            self.branch = git_remote_branch(&self.full, Some(cancellable));
        }
        true
    }

    /// Worker thread: one enumeration of the directory (type, size and date come
    /// with the names, no extra stat per entry), never recursive.
    fn run(&mut self, cancellable: &gio::Cancellable) {
        self.summary = Some(DirSummary::default());
        // Mail folders: the messages, not the cur / new / tmp listing
        self.mail = mail_dir_preview(&self.full, &self.name, DIR_PREVIEW_ROWS, Some(cancellable));
        if self.mail.is_some() || self.remote_listing(cancellable) {
            return;
        }
        let dir = gio::File::for_path(crate::glib::path_from_bytes(&self.full));
        let attrs = "standard::name,standard::type,standard::size,time::modified";
        match dir.enumerate_children(attrs, gio::FileQueryInfoFlags::NONE, Some(cancellable)) {
            Err(_) => self.unreadable = true,
            Ok(en) => {
                while let Ok(Some(info)) = en.next_file(Some(cancellable)) {
                    let raw = info.name();
                    let raw_bytes = raw.as_os_str().as_encoded_bytes();
                    if raw_bytes.is_empty() || (!self.show_hidden && raw_bytes[0] == b'.') {
                        continue;
                    }
                    let name = glib::filename_display_name(&raw);
                    let is_dir = info.file_type() == gio::FileType::Directory;
                    let size = info.attribute_uint64("standard::size");
                    let mtime = info.attribute_uint64("time::modified") as i64;
                    if !self.summary_of().add(name.as_bytes(), is_dir, size, mtime) {
                        break;
                    }
                }
                self.finish_listing(cancellable);
            }
        }
    }
}

// --- Display ---

/// A value of a tag property, set as the property's own type
enum Val<'a> {
    Int(i32),
    Double(f64),
    Str(&'a str),
}

/// text_tag_create() of these properties (role values such as "@fg_strong"
/// resolved and followed by text_tags)
fn tag_create(buffer: &gtk4::TextBuffer, name: &str, props: &[(&str, Val)]) {
    let props: Vec<(&str, TagVal)> = props
        .iter()
        .map(|(n, v)| {
            (
                *n,
                match v {
                    Val::Int(i) => TagVal::I(*i),
                    Val::Double(d) => TagVal::D(*d),
                    Val::Str(s) => TagVal::S(s),
                },
            )
        })
        .collect();
    text_tag_create(buffer, Some(name), false, &props);
}

/// Git status colours, as in the explorer tree: tag, palette role
const GIT_TAGS: [(&str, &str); 6] = [
    ("dir_git_M", "@git_modified"),
    ("dir_git_U", "@git_added"),
    ("dir_git_A", "@git_added"),
    ("dir_git_D", "@git_deleted"),
    ("dir_git_R", "@git_renamed"),
    ("dir_git_!", "@git_conflict"),
];

fn ensure_tags(buffer: &gtk4::TextBuffer) {
    if buffer.tag_table().lookup("dir_title").is_some() {
        return;
    }
    tag_create(
        buffer,
        "dir_title",
        &[
            ("weight", Val::Int(600)),
            ("scale", Val::Double(FONT_SCALE_TITLE)),
            ("foreground", Val::Str("@fg_strong")),
            ("pixels-below-lines", Val::Int(2)),
        ],
    );
    tag_create(buffer, "dir_dim", &[("foreground", Val::Str("@fg_subtle"))]);
    tag_create(
        buffer,
        "dir_table",
        &[("family", Val::Str("@font_code")), ("wrap-mode", Val::Int(gtk4::ffi::GTK_WRAP_NONE))],
    );
    buffer.create_tag(Some("dir_folder"), &[("weight", &600i32)]);
    tag_create(
        buffer,
        "dir_section",
        &[
            ("weight", Val::Int(600)),
            ("foreground", Val::Str("@fg_strong")),
            ("paragraph-background", Val::Str("@bg_block")),
            ("pixels-above-lines", Val::Int(6)),
            ("pixels-below-lines", Val::Int(6)),
        ],
    );
    tag_create(buffer, "dir_plain", &[("family", Val::Str("@font_code"))]);
    for (name, role) in GIT_TAGS {
        tag_create(buffer, name, &[("foreground", Val::Str(role))]);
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
fn insert_file_icon(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, name: &str, is_dir: bool, tag: &str) {
    text_insert_file_icon_at(buffer, it, name.as_bytes(), is_dir, Some(tag));
}

/// "  <file-type icon> " in the table (folders get the folder glyph)
fn insert_icon(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, name: &str, is_dir: bool) {
    insert_tagged(buffer, it, b"  ", "dir_table", None);
    insert_file_icon(buffer, it, name, is_dir, "dir_table");
}

impl DirSummary {
    /// "3 files · 1 folder · 48.2 kB · last change 2 h ago"
    fn totals_line(&self, now: i64) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        if self.truncated {
            out.extend_from_slice(&printf_u(
                &tr("%1$u+ entries (only the first %2$u are read)"),
                &[DIR_SUMMARY_SCAN_LIMIT, DIR_SUMMARY_SCAN_LIMIT],
            ));
        } else {
            // Zero counts are left out, unless both are zero
            if self.n_files > 0 || self.n_dirs == 0 {
                out.extend_from_slice(&printf_u(&ntr("%u file", "%u files", self.n_files as u64), &[self.n_files]));
            }
            if self.n_dirs > 0 {
                if !out.is_empty() {
                    out.extend_from_slice(" · ".as_bytes());
                }
                out.extend_from_slice(&printf_u(&ntr("%u folder", "%u folders", self.n_dirs as u64), &[self.n_dirs]));
            }
        }
        if self.n_files > 0 {
            out.extend_from_slice(" · ".as_bytes());
            out.extend_from_slice(&printf_s(&tr("%s in files"), &crate::glib::format_size(self.total_size)));
        }
        if self.newest_mtime > 0 {
            out.extend_from_slice(" · ".as_bytes());
            // TRANSLATORS: %s is an age: "2 h ago", "yesterday", "2026-01-31"
            out.extend_from_slice(&printf_s(&tr("last change %s"), &dir_summary_format_age(self.newest_mtime, now)));
        }
        out
    }
}

/// "⎇ main · 2 untracked · 1 modified" (changes known from the explorer's git scan)
fn git_line(app: App, job: &DirPreviewJob, branch: &[u8]) -> Vec<u8> {
    {
        let git = git_state_in(&app.ext);
        let pairs: Vec<(&[u8], &[u8])> = git.iter().flat_map(|g| g.statuses()).map(|(k, v)| (&k[..], &v[..])).collect();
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
}

fn insert_table(buffer: &gtk4::TextBuffer, it: &mut gtk4::TextIter, app: App, job: &DirPreviewJob, now: i64) {
    let Some(s) = job.summary.as_ref() else { return };
    let all = &s.entries[..];
    let shown = all.len().min(DIR_PREVIEW_ROWS as usize);
    let mut name_width = DIR_PREVIEW_NAME_MIN;
    let mut age_width: c_long = 0;
    for e in &all[..shown] {
        name_width = name_width.max(dir_summary_strlen(e.name.as_bytes()) + if e.is_dir { 1 } else { 0 });
        age_width = age_width.max(dir_summary_strlen(&dir_summary_format_age(e.mtime, now)));
    }
    name_width = name_width.min(DIR_PREVIEW_NAME_MAX);

    let git = git_state_in(&app.ext);
    for e in &all[..shown] {
        let mut label = e.name.as_bytes().to_vec();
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
        if let Some(git) = &git {
            let path = build_filename(&job.full, e.name.as_bytes());
            if let Some(tag) = git_tag(dir_summary_git_letter(git.badge(&path))) {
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

impl Preview {
    /// Fill the buffer with the README alone (Markdown and Org rendered, other
    /// names as plain text); the overview is inserted above it afterwards.
    fn render_readme(&self, job: &DirPreviewJob) {
        {
            let buffer = self.shown_buffer();
            let Some(text) = &job.readme_text else {
                buffer.set_text("");
                return;
            };
            let truncated = job.readme_size > PREVIEW_BYTES as i64;
            // Not parsed: shown as plain text
            let readme = job.summary.as_ref().and_then(|s| s.readme.as_ref()).map_or(&b""[..], |r| r.as_bytes());
            let kind = if job.readme_md.is_some() { file_kind_from_name(readme) } else { FileKind::Text };
            match (kind, job.readme_md.as_deref()) {
                (FileKind::Markdown | FileKind::Rst | FileKind::AsciiDoc, Some(md)) => {
                    ensure_markdown_tags(&buffer);
                    md_out_show(&buffer, Some(&self.shown_view()), md);
                }
                (FileKind::Org, Some(md)) => {
                    orgmode_show(&buffer, Some(&self.shown_view()), md, &job.readme_lines);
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

impl DirPreviewJob {
    fn cache_key(&self) -> Vec<u8> {
        let mut key = format!("{}:{}:", self.show_hidden as i32, self.sort as i32).into_bytes();
        key.extend_from_slice(&self.full);
        key
    }

    /// Same overview read twice (mail folders are never cached)
    fn same_as(&self, b: &DirPreviewJob) -> bool {
        self.unreadable == b.unreadable
            && dir_summary_equal(self.summary.as_ref(), b.summary.as_ref())
            && self.branch == b.branch
            && self.readme_text == b.readme_text
    }

    /// Keep a finished job's results
    fn cache(self) {
        let text_len = self.readme_text.as_ref().map_or(0, Vec::len);
        // About the size of the job, then of each entry with its strings
        let bytes = 128 + self.summary.as_ref().map_or(0, |s| s.entries.len()) * (32 + 24) + text_len;
        let key = self.cache_key();
        let none = FileStamp { size: 0, mtime_ns: 0, inode: 0 };
        // (the jobs dropped only free memory: no call back into the cache)
        DIR_CACHE.with(|c| c.borrow_mut().insert(&key, none, Rc::new(self), bytes));
    }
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
        b.iter()
            .find(|f| f.view.upgrade().as_ref() == Some(view))
            .and_then(|f| Some((f.bx.upgrade()?, f.folder.clone())))
    })
}

fn folder_button(
    icon: &str,
    text: &str,
    tooltip: &str,
    folder: &Rc<RefCell<Option<Vec<u8>>>>,
    open: fn(App, &[u8]),
    app: App,
) -> gtk4::Button {
    let button = gtk4::Button::new();
    icon_button_content(&button, icon, Some(text));
    button.set_tooltip_text(Some(tooltip));
    button.add_css_class("dir-tool");
    button.set_focusable(false);
    let folder = folder.clone();
    button.connect_clicked(move |_| {
        let Some(path) = folder.borrow().clone() else { return };
        open(app, &path);
    });
    button
}

/// Anything else shown in the preview text: the buttons go
fn hide_on_change(buffer: &gtk4::TextBuffer, bx: &gtk4::Box) {
    buffer.connect_changed(glib::clone!(
        #[weak]
        bx,
        move |_| bx.set_visible(false)
    ));
}

/// Put the Search and Disk Usage buttons over content (the preview's text
/// area, after app.preview.text_view is set): framed buttons in the top right
/// corner, shown while a folder overview is the text shown; returns the
/// overlay to put in place of content
pub fn dir_preview_wrap(app: App, content: &gtk4::Widget) -> gtk4::Overlay {
    theme_add_css_str(".dir-tool { background-color: @bg_raised; border: 1px solid @border; }.dir-tool:hover { background-color: @bg_hover; }");
    let folder = Rc::new(RefCell::new(None));
    let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    bx.append(&folder_button(
        "edit-find",
        &ctr("action", "Search"),
        &tr("Search in This Folder (Shift+F)"),
        &folder,
        deep_search_tab_show,
        app,
    ));
    bx.append(&folder_button(
        "drive-harddisk",
        &tr("Disk Usage"),
        &tr("Disk Usage of This Folder (Shift+S)"),
        &folder,
        disk_usage_tab_show,
        app,
    ));
    bx.set_halign(gtk4::Align::End);
    bx.set_valign(gtk4::Align::Start);
    bx.set_margin_top(8);
    bx.set_margin_end(20); // clear of the overlay scrollbar
    bx.set_visible(false);
    if app.preview.text_view.is_set() {
        let view = app.preview.shown_view();
        BUTTONS.with(|b| b.borrow_mut().push(FolderButtons { view: view.downgrade(), bx: bx.downgrade(), folder }));
        hide_on_change(&view.buffer(), &bx);
        view.connect_buffer_notify(glib::clone!(
            #[weak]
            bx,
            move |view| {
                bx.set_visible(false);
                hide_on_change(&view.buffer(), &bx);
            }
        ));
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

fn job_ready(app: App, job: DirPreviewJob, cancellable: &gio::Cancellable) {
    {
        if cancellable.is_cancelled()
            || app.preview.cancellable.get().as_ref() != Some(cancellable)
            || job.summary.is_none()
        {
            return;
        }
        let ready_us = profile::start();
        let label = String::from_utf8_lossy(&job.full).into_owned();
        let start_us = job.start_us;
        if job.mail.is_some() {
            render_job(app, &job);
        } else {
            let cached = dir_cache_lookup(&job.cache_key());
            // Nothing changed since the cached overview shown: leave it (and its scroll)
            if !(job.cached_shown && cached.is_some_and(|c| c.same_as(&job))) {
                render_job(app, &job);
            }
            job.cache();
        }
        if start_us != 0 && profile::enabled() {
            let end_us = glib::monotonic_time();
            let text = format!(
                "preview {label} [Folder]: {} ms (worker {} ms, display {} ms)",
                profile::ms(end_us - start_us, 1),
                profile::ms(ready_us - start_us, 1),
                profile::ms(end_us - ready_us, 1)
            );
            profile::log(text.as_bytes());
        }
    }
}

fn render_job(app: App, job: &DirPreviewJob) {
    let (buffer, view) = (app.preview.shown_buffer(), app.preview.shown_view());
    let full = &job.full[..];
    viewer_language(Some(&buffer), None, None);
    if let Some(mail) = &job.mail {
        search_forget_viewer_match(app);
        preview_doc_show(&view, mail, Some(full), Some(&job.name), -1);
        return;
    }
    view_monospace(&view, false);
    view.set_wrap_mode(gtk4::WrapMode::WordChar);
    view_text_padding(&view);
    search_forget_viewer_match(app);
    ensure_tags(&buffer);
    app.preview.render_readme(job);

    let now = glib::real_time() / 1_000_000;
    let Some(s) = job.summary.as_ref() else { return };
    let mut it = buffer.start_iter();

    text_insert_glyph_at(&buffer, &mut it, b"folder", Some("dir_title"));
    let where_ = app.explorer.display_parent(full);
    let machine_root = where_.is_some_and(|w| w.is_empty()); // titled with the machine's name
    let title = if machine_root { app.explorer.display_name(full).unwrap_or_default() } else { job.name.clone() };
    insert_tagged(&buffer, &mut it, &[&title[..], b"\n"].concat(), "dir_title", None);
    let shown = app.explorer.display_path(full); // machine:path, not the mount
    let path = glib::filename_display_name(crate::glib::path_from_bytes(&shown));
    insert_tagged(&buffer, &mut it, &[path.as_bytes(), b"\n"].concat(), "dir_dim", None);
    if !job.unreadable {
        insert_tagged(&buffer, &mut it, &[&s.totals_line(now)[..], b"\n"].concat(), "dir_dim", None);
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
        insert_file_icon(&buffer, &mut it, &readme, false, "dir_section");
        insert_tagged(&buffer, &mut it, &[readme.as_bytes(), b"\n"].concat(), "dir_section", None);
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
fn job_start(app: App, job: Box<DirPreviewJob>, cancellable: gio::Cancellable) {
    if cancellable.is_cancelled() {
        return;
    }
    let job = SendJob(job);
    let cancel = cancellable.clone();
    let worker = gio::spawn_blocking(move || {
        let mut job = job;
        job.0.run(&cancel);
        job
    });
    glib::MainContext::default().spawn_local(async move {
        if let Ok(job) = worker.await {
            job_ready(app, *job.0, &cancellable);
        }
    });
}

/// Show the overview of directory full (display name name) in app.preview.buffer.
/// Cancels the current preview task and replaces app.preview.cancellable.
pub fn dir_preview_show(app: App, name: &[u8], full: &[u8]) {
    if let Some(old) = app.preview.cancellable.take() {
        old.cancel();
    }
    let cancellable = gio::Cancellable::new();
    app.preview.cancellable.set(Some(cancellable.clone()));

    let mut job = Box::new(DirPreviewJob {
        name: name.to_vec(),
        full: full.to_vec(),
        show_hidden: app.explorer.show_hidden.get(),
        sort: app.explorer.sort_mode.get(),
        summary: None,
        unreadable: false,
        branch: None,
        readme_path: None,
        readme_text: None,
        readme_size: 0,
        readme_md: None,
        readme_lines: Vec::new(),
        mail: None,
        cached_shown: false,
        start_us: profile::start(),
    });
    let git = git_state_in(&app.ext);
    if let Some(git) = git.filter(|g| g.covers(full) && vfs_is_remote(full)) {
        job.branch = git.branch().map(<[u8]>::to_vec); // read by the explorer's git status there
    }

    if let Some(cached) = dir_cache_lookup(&job.cache_key()) {
        render_job(app, &cached);
        job.cached_shown = true;
    }
    glib::timeout_add_local_once(std::time::Duration::from_millis(DIR_PREVIEW_DELAY_MS), move || {
        job_start(app, job, cancellable)
    });
}

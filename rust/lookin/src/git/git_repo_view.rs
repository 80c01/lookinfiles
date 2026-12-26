//! The Repository view of the Git tab (git/git_repo_view.rs): the
//! identity commits are made with (and the level it comes from), the
//! remotes, the local branches with their upstream and how far ahead or
//! behind, and the whole configuration with a filter and the level of each
//! entry (git_repo_info; secrets masked). Read only; buttons open
//! .git/config and the global config in an editor tab
//! (AppEvent::EditPath). Read on a worker thread each time the view comes
//! on screen, and on a reload while shown.

#![forbid(unsafe_code)]

use crate::core::app_types::App;
use crate::gettext::{ntr, tr};
use crate::git::git_repo_info::SettingLevel;
use crate::git::git_repo_info::{git_repo_info_read, GitConfigItem, GitRepoInfo};
use crate::glib::{printf, Arg};
use crate::theme::icons::{icon_button, icon_button_content};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use gtk4::prelude::*;
use gtk4::{gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

#[derive(Default)]
struct State {
    /// shown, or None
    info: Option<GitRepoInfo>,
    root: Option<Vec<u8>>,
    cancellable: Option<gio::Cancellable>,
}

struct Inner {
    app: App,
    /// the view
    widget: gtk4::ScrolledWindow,
    /// reading, unreadable
    status: gtk4::Label,
    identity: gtk4::Grid,
    remotes: gtk4::Grid,
    branches: gtk4::Grid,
    config: gtk4::Grid,
    /// search entry over the configuration
    filter: gtk4::SearchEntry,
    /// button opening the global config file
    edit_global: gtk4::Button,
    state: RefCell<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(c) = self.state.get_mut().cancellable.take() {
            c.cancel();
        }
    }
}

/// The Repository view (a handle: clones share it)
#[derive(Clone)]
pub struct GitRepoView(Rc<Inner>);

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(".git-repo { padding: 6px 14px 14px 14px; }.git-repo .git-repo-title { color: @fg_strong; font-weight: 600; margin-top: 14px; }.git-repo .git-repo-key { color: @fg_subtle; }.git-repo .git-repo-value { color: @fg_text; }.git-repo .git-repo-code { color: @fg_text; font-family: @font_code; }.git-repo .git-repo-level { color: @fg_subtle; }.git-repo .git-repo-head { color: @fg_strong; font-weight: 600; }.git-repo .git-repo-ahead { color: @git_added; }.git-repo .git-repo-behind { color: @git_modified; }.git-repo .git-repo-warn { color: @git_deleted; }.git-repo .git-repo-dim, .git-repo .git-repo-dim label { color: @fg_subtle; }.git-repo .git-repo-overridden { color: @fg_subtle; text-decoration-line: line-through; }");
}

fn clear_grid(grid: &gtk4::Grid) {
    while let Some(child) = grid.first_child() {
        grid.remove(&child);
    }
}

/// A label in grid at col, row; selectable values can be copied
fn cell(grid: &gtk4::Grid, text: &str, css_class: Option<&str>, col: i32, row: i32, selectable: bool) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(0.0);
    label.set_selectable(selectable);
    // Wrapped: a long setting or message never widens the preview panel (a
    // notebook is as wide as its widest page)
    label.set_wrap(true);
    label.set_wrap_mode(pango::WrapMode::WordChar);
    label.set_focusable(false); // selectable labels would take the Tab key
    if let Some(css_class) = css_class {
        label.add_css_class(css_class);
    }
    grid.attach(&label, col, row, 1, 1);
    label
}

fn new_grid() -> gtk4::Grid {
    let grid = gtk4::Grid::new();
    grid.set_column_spacing(16);
    grid.set_row_spacing(3);
    grid
}

impl SettingLevel {
    /// "(Global)": where a setting comes from
    fn note(self) -> String {
        format!("({})", String::from(self.title()))
    }
}

impl Inner {
    fn identity_row(&self, row: i32, key: &str, value: Option<&str>, level: SettingLevel) {
        cell(&self.identity, key, Some("git-repo-key"), 0, row, false);
        let Some(value) = value else {
            // TRANSLATORS: an identity setting of Git (user.name, user.email) missing
            cell(&self.identity, &tr("Not set"), Some("git-repo-warn"), 1, row, false);
            return;
        };
        cell(&self.identity, &String::from(value), Some("git-repo-value"), 1, row, true);
        cell(&self.identity, &level.note(), Some("git-repo-level"), 2, row, false);
    }

    fn show_identity(&self, info: Option<&GitRepoInfo>) {
        clear_grid(&self.identity);
        let Some(info) = info else { return };
        self.identity_row(0, &tr("Name"), info.user_name.as_deref(), info.user_name_level);
        self.identity_row(1, &tr("Email"), info.user_email.as_deref(), info.user_email_level);
        if info.signs {
            cell(&self.identity, &tr("Signing"), Some("git-repo-key"), 0, 2, false);
            let text = if let Some(key) = &info.signing_key {
                let format = tr("Commits are signed with %s");
                String::from_utf8_lossy(&printf(&format, &[Arg::S(key.as_bytes())])).into_owned()
            } else {
                tr("Commits are signed")
            };
            cell(&self.identity, &text, Some("git-repo-value"), 1, 2, true);
        }
    }

    fn show_remotes(&self, info: Option<&GitRepoInfo>) {
        let grid = &self.remotes;
        clear_grid(grid);
        let Some(info) = info else { return };
        let remotes = &info.remotes;
        if remotes.is_empty() {
            cell(grid, &tr("No remote: this repository is not pushed anywhere."), Some("git-repo-dim"), 0, 0, false);
            return;
        }
        let mut row = 0;
        for r in remotes {
            cell(grid, &String::from(&r.name), Some("git-repo-head"), 0, row, true);
            cell(grid, &String::from(&r.url), Some("git-repo-code"), 1, row, true);
            if let Some(push_url) = &r.push_url {
                // TRANSLATORS: the URL this remote fetches from
                cell(grid, &tr("fetch"), Some("git-repo-level"), 2, row, false);
                row += 1;
                cell(grid, &String::from(push_url), Some("git-repo-code"), 1, row, true);
                // TRANSLATORS: the URL this remote pushes to, when it differs
                cell(grid, &tr("push"), Some("git-repo-level"), 2, row, false);
            }
            row += 1;
        }
    }
}

/// "↑3" or "↓3" with its tooltip, in bx
fn count_label(bx: &gtk4::Box, arrow: &str, n: u32, css_class: &str, tip_format: String) {
    let l = gtk4::Label::new(Some(&format!("{arrow}{n}")));
    l.add_css_class(css_class);
    l.set_tooltip_text(Some(&String::from_utf8_lossy(&printf(&tip_format, &[Arg::U(n)]))));
    bx.append(&l);
}

impl Inner {
    fn show_branches(&self, info: Option<&GitRepoInfo>) {
        let grid = &self.branches;
        clear_grid(grid);
        let Some(info) = info else { return };
        let branches = &info.branches;
        if branches.is_empty() {
            cell(grid, &tr("No branch yet: nothing is committed."), Some("git-repo-dim"), 0, 0, false);
            return;
        }
        for (i, b) in branches.iter().enumerate() {
            let row = i as i32;
            let head = b.is_head;
            let name = cell(
                grid,
                &String::from(&b.name),
                Some(if head { "git-repo-head" } else { "git-repo-value" }),
                0,
                row,
                true,
            );
            if head {
                name.set_tooltip_text(Some(&tr("Checked out")));
            }
            let Some(upstream) = &b.upstream else {
                cell(grid, &tr("no upstream"), Some("git-repo-dim"), 1, row, false);
                continue;
            };
            cell(grid, &String::from(upstream), Some("git-repo-code"), 1, row, true);
            if b.gone {
                cell(grid, &tr("upstream gone"), Some("git-repo-warn"), 2, row, false);
            } else if b.ahead == 0 && b.behind == 0 {
                cell(grid, &tr("up to date"), Some("git-repo-dim"), 2, row, false);
            } else {
                let bx = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
                if b.ahead > 0 {
                    count_label(
                        &bx,
                        "↑",
                        b.ahead,
                        "git-repo-ahead",
                        ntr("%u commit to push", "%u commits to push", b.ahead as u64),
                    );
                }
                if b.behind > 0 {
                    count_label(
                        &bx,
                        "↓",
                        b.behind,
                        "git-repo-behind",
                        ntr("%u commit to pull", "%u commits to pull", b.behind as u64),
                    );
                }
                grid.attach(&bx, 2, row, 1, 1);
            }
        }
    }
}

impl GitConfigItem {
    /// item matches every word of the filter (key or value, any case)
    fn matches(&self, words: &[&str]) -> bool {
        if words.is_empty() {
            return true;
        }
        let text = glib::casefold(format!("{} {}", String::from(&self.key), String::from(&self.value)));
        words.iter().all(|w| text.contains(w))
    }
}

impl Inner {
    fn show_config(&self) {
        let grid = &self.config;
        clear_grid(grid);
        let state = self.state.borrow();
        let Some(info) = state.info.as_ref() else { return };
        let folded = glib::casefold(self.filter.text());
        let words: Vec<&str> = folded
            .trim_matches(|c: char| c.is_ascii_whitespace() || c == '\x0b')
            .split([' ', '\t'])
            .filter(|w| !w.is_empty())
            .collect();
        let mut row = 0;
        for item in &info.config {
            if !item.matches(&words) {
                continue;
            }
            let look = if item.overridden { "git-repo-overridden" } else { "git-repo-code" };
            let key = cell(grid, &String::from(&item.key), Some(look), 0, row, true);
            let value = cell(grid, &String::from(&item.value), Some(look), 1, row, true);
            value.set_hexpand(true);
            cell(grid, &String::from(item.level.title()), Some("git-repo-level"), 2, row, false);
            if item.overridden {
                let tip = tr("Not in effect: set again at a closer level");
                key.set_tooltip_text(Some(&tip));
                value.set_tooltip_text(Some(&tip));
            }
            row += 1;
        }
        if row == 0 {
            let text = if words.is_empty() { tr("No setting.") } else { tr("No setting matches the filter.") };
            cell(grid, &text, Some("git-repo-dim"), 0, 0, false);
        }
    }

    fn show_info(&self, info: Option<GitRepoInfo>) {
        self.status.set_visible(false);
        self.edit_global.set_sensitive(info.as_ref().is_some_and(|i| i.global_config.is_some()));
        self.show_identity(info.as_ref());
        self.show_remotes(info.as_ref());
        self.show_branches(info.as_ref());
        self.state.borrow_mut().info = info;
        self.show_config();
    }

    /// Open a config file in an editor tab, through the event bus
    fn edit_file(&self, path: &[u8]) {
        crate::core::app_events::emit_edit_path(self.app, path);
    }
}

// --- Reading

impl Inner {
    fn cancel_read(&self) {
        let c = self.state.borrow_mut().cancellable.take();
        if let Some(c) = c {
            c.cancel();
        }
    }
}

fn start_read(v: &Rc<Inner>) {
    v.cancel_read();
    let cancel = gio::Cancellable::new();
    let (root, empty) = {
        let mut s = v.state.borrow_mut();
        s.cancellable = Some(cancel.clone());
        (s.root.clone().unwrap_or_default(), s.info.is_none())
    };
    if empty {
        v.status.set_text(&tr("Reading the repository…"));
        v.status.set_visible(true);
    }
    let weak: Weak<Inner> = Rc::downgrade(v);
    let job = gio::spawn_blocking(move || git_repo_info_read(&root));
    glib::MainContext::default().spawn_local(async move {
        let info = job.await.ok().flatten();
        if cancel.is_cancelled() {
            return; // cancelled: a newer read, or exit
        }
        let Some(v) = weak.upgrade() else { return };
        if info.is_none() {
            v.show_info(None);
            v.status.set_text(&tr("This repository cannot be read."));
            v.status.set_visible(true);
            return;
        }
        v.show_info(info);
    });
}

impl GitRepoView {
    /// Show the repository at root (None: none); reload: read again even when
    /// root is the one shown (.git changed)
    pub fn set_root(&self, root: Option<&[u8]>, reload: bool) {
        let v = &self.0;
        let same = v.state.borrow().root.as_deref() == root;
        if !same {
            v.cancel_read();
            v.state.borrow_mut().root = root.map(<[u8]>::to_vec);
            v.show_info(None);
        } else if !reload {
            return;
        }
        if root.is_some() && v.widget.is_mapped() {
            start_read(v);
        }
    }

    /// Cancel the read running (at exit)
    pub fn cancel(&self) {
        self.0.cancel_read();
    }
}

fn section(bx: &gtk4::Box, title: &str, content: Option<&gtk4::Grid>) {
    let label = gtk4::Label::new(Some(title));
    label.set_xalign(0.0);
    label.add_css_class("git-repo-title");
    bx.append(&label);
    if let Some(content) = content {
        bx.append(content);
    }
}

/// A new view; app is the application's data
pub fn git_repo_view_new(app: App) -> GitRepoView {
    ensure_css();
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bx.add_css_class("git-repo");
    let status = gtk4::Label::new(None);
    status.set_xalign(0.0);
    status.add_css_class("git-repo-dim");
    status.set_visible(false);
    bx.append(&status);

    let (identity, remotes, branches, config) = (new_grid(), new_grid(), new_grid(), new_grid());
    // TRANSLATORS: the name and email commits are made with
    section(&bx, &tr("Identity"), Some(&identity));
    section(&bx, &tr("Remotes"), Some(&remotes));
    section(&bx, &tr("Branches"), Some(&branches));
    section(&bx, &tr("Configuration"), None);

    // Above the configuration: its filter, then the files to edit (on two
    // rows: on one, they would make the preview panel wide)
    let bar = gtk4::Box::new(gtk4::Orientation::Horizontal, 8);
    let filter = gtk4::SearchEntry::new();
    filter.set_placeholder_text(Some(&tr("Filter the settings")));
    filter.set_tooltip_text(Some(&tr("Only the settings whose name or value hold every word")));
    filter.set_width_chars(24);
    filter.set_halign(gtk4::Align::Start);
    bx.append(&filter);
    let edit_repo = icon_button("document-edit", Some(tr("Open .git/config in an Editor Tab").as_str()));
    icon_button_content(&edit_repo, "document-edit", Some(tr("Edit .git/config").as_str()));
    bar.append(&edit_repo);
    let edit_global = icon_button("document-edit", Some(tr("Open the Global Config File in an Editor Tab").as_str()));
    icon_button_content(&edit_global, "document-edit", Some(tr("Edit Global Config").as_str()));
    bar.append(&edit_global);
    bx.append(&bar);
    bx.append(&config);

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_child(Some(&bx));
    focus_route::mark_focus(&scroll);

    let v = Rc::new(Inner {
        app,
        widget: scroll,
        status,
        identity,
        remotes,
        branches,
        config,
        filter,
        edit_global,
        state: RefCell::new(State::default()),
    });
    let weak = Rc::downgrade(&v);
    v.filter.connect_search_changed(move |_| {
        if let Some(v) = weak.upgrade() {
            v.show_config();
        }
    });
    let weak = Rc::downgrade(&v);
    edit_repo.connect_clicked(move |_| {
        let Some(v) = weak.upgrade() else { return };
        let path = v.state.borrow().info.as_ref().map(|i| i.repo_config.to_vec());
        if let Some(path) = path {
            v.edit_file(&path);
        }
    });
    let weak = Rc::downgrade(&v);
    v.edit_global.connect_clicked(move |_| {
        let Some(v) = weak.upgrade() else { return };
        let path = v.state.borrow().info.as_ref().and_then(|i| i.global_config.as_ref()).map(|p| p.to_vec());
        if let Some(path) = path {
            v.edit_file(&path);
        }
    });
    // The view comes on screen: read again (the global config is not watched)
    let weak = Rc::downgrade(&v);
    v.widget.connect_map(move |_| {
        let Some(v) = weak.upgrade() else { return };
        let has_root = v.state.borrow().root.is_some();
        if has_root {
            start_read(&v);
        }
    });
    GitRepoView(v)
}

impl GitRepoView {
    /// The view's widget
    pub fn widget(&self) -> gtk4::Widget {
        self.0.widget.clone().upcast()
    }
}

//! The Statistics view of the Git tab (git/git_stats_view.rs): how many
//! commits, by whom, over the last year (a square per day), by day of the
//! week and hour, by month (git_stats, git_stats_charts), then the files of
//! HEAD by language (git_code_view). The whole history is read on a worker
//! thread only while the view is on screen.

#![forbid(unsafe_code)]

use crate::cmacros::{max, min};
use crate::gettext::{ntr, tr};
use crate::git::git_code_view::{git_code_view_new, GitCodeView};
use crate::git::git_stats::{git_stats_read, GitStats};
use crate::git::git_stats_charts::GitChart;
use crate::git::git_stats_charts::{git_stats_chart_new, git_stats_chart_set, GitStatsChart};
use crate::glib::{printf, Arg};
use crate::theme::theme::theme_add_css_str;
use crate::widgets::focus_route;
use gtk4::prelude::*;
use gtk4::{gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

/// Authors listed at most (the others are counted in a last line)
const AUTHORS_SHOWN: u32 = 20;

#[derive(Default)]
struct State {
    /// shown, or None
    stats: Option<GitStats>,
    root: Option<Vec<u8>>,
    cancellable: Option<gio::Cancellable>,
    /// read when the view is shown
    stale: bool,
}

struct Inner {
    /// the view
    widget: gtk4::ScrolledWindow,
    /// commits, authors, from when to when
    summary: gtk4::Label,
    /// GitChartKind order
    charts: [GitStatsChart; 3],
    /// GtkGrid of the authors
    authors: gtk4::Grid,
    /// the Languages section
    code: GitCodeView,
    state: RefCell<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(c) = self.state.get_mut().cancellable.take() {
            c.cancel();
        }
    }
}

/// The Statistics view (a handle: clones share it)
#[derive(Clone)]
pub struct GitStatsView(Rc<Inner>);

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(".git-stats { padding: 6px 14px 14px 14px; }.git-stats .git-stats-title { color: @fg_strong; font-weight: 600; margin-top: 14px; }.git-stats .git-stats-summary { color: @fg_text; }.git-stats .git-chart { font-size: @size_small; }.git-stats .git-author { color: @fg_text; }.git-stats .git-author-dim { color: @fg_subtle; font-feature-settings: \"tnum\"; }");
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes).into_owned()
}

impl Inner {
    fn cancel_read(&self) {
        let c = self.state.borrow_mut().cancellable.take();
        if let Some(c) = c {
            c.cancel();
        }
    }
}

fn month_of(time: i64) -> String {
    glib::DateTime::from_unix_local(time)
        .ok()
        .and_then(|t| t.format("%Y-%m").ok())
        .map(|t| t.to_string())
        .unwrap_or_default()
}

fn cell(grid: &gtk4::Grid, text: &str, css_class: &str, col: i32, row: i32, right: bool) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(if right { 1.0 } else { 0.0 });
    label.add_css_class(css_class);
    grid.attach(&label, col, row, 1, 1);
    label
}

impl Inner {
    /// One row per author, most commits first: name, commits and share, the
    /// months of the first and the last commit
    fn show_authors(&self, s: Option<&GitStats>) {
        let grid = &self.authors;
        while let Some(child) = grid.first_child() {
            grid.remove(&child);
        }
        let Some(s) = s else { return };
        let authors = &s.authors;
        let shown = min(authors.len() as u32, AUTHORS_SHOWN);
        for (i, a) in authors.iter().take(shown as usize).enumerate() {
            let row = i as i32;
            let name = cell(grid, a.name.as_str(), "git-author", 0, row, false);
            name.set_ellipsize(pango::EllipsizeMode::End);
            name.set_max_width_chars(32);
            cell(grid, &a.commits.to_string(), "git-author", 1, row, true);
            let share = printf("%.0f %%", &[Arg::F(100.0 * a.commits as f64 / max(s.commits, 1) as f64)]);
            cell(grid, &text(share), "git-author-dim", 2, row, true);
            let (first, last) = (month_of(a.first), month_of(a.last));
            let span = if first == last { first } else { format!("{first} – {last}") };
            cell(grid, &span, "git-author-dim", 3, row, false);
        }
        if authors.len() as u32 > shown {
            let rest = authors.len() as u32 - shown;
            let format = ntr("and %u more author", "and %u more authors", rest as u64);
            cell(grid, &text(printf(&format, &[Arg::U(rest)])), "git-author-dim", 0, shown as i32, false);
        }
    }
}

impl GitStats {
    fn summary_text(&self) -> String {
        if self.commits == 0 {
            return tr("No commits in this repository.");
        }
        let (first, last) = (month_of(self.first), month_of(self.last));
        let format = ntr("%u commit", "%u commits", self.commits as u64);
        let commits = printf(&format, &[Arg::U(self.commits)]);
        let n_authors = self.authors.len() as u32;
        let format = ntr("%u author", "%u authors", n_authors as u64);
        let authors = printf(&format, &[Arg::U(n_authors)]);
        // TRANSLATORS: summary of the Statistics view: "120 commits", "3 authors", first and last months
        let format = tr("%s by %s, from %s to %s");
        text(printf(&format, &[Arg::S(&commits), Arg::S(&authors), Arg::S(first.as_bytes()), Arg::S(last.as_bytes())]))
    }
}

impl Inner {
    /// Show stats (taken)
    fn show_stats(&self, stats: Option<GitStats>) {
        for chart in &self.charts {
            git_stats_chart_set(chart.upcast_ref(), stats.as_ref());
        }
        self.show_authors(stats.as_ref());
        let summary = stats.as_ref().map(GitStats::summary_text);
        self.state.borrow_mut().stats = stats;
        if let Some(summary) = summary {
            self.summary.set_text(&summary);
        }
    }
}

fn start_read(v: &Rc<Inner>) {
    v.cancel_read();
    let cancel = gio::Cancellable::new();
    let (root, empty) = {
        let mut s = v.state.borrow_mut();
        s.stale = false;
        s.cancellable = Some(cancel.clone());
        (s.root.clone().unwrap_or_default(), s.stats.is_none())
    };
    if empty {
        v.summary.set_text(&tr("Reading the history…"));
    }
    let weak: Weak<Inner> = Rc::downgrade(v);
    let thread_cancel = cancel.clone();
    let job = gio::spawn_blocking(move || git_stats_read(&root, Some(&thread_cancel)));
    glib::MainContext::default().spawn_local(async move {
        let read = job.await.ok().flatten();
        if cancel.is_cancelled() {
            return; // cancelled: a newer read, or exit
        }
        let Some(v) = weak.upgrade() else { return };
        match read {
            Some(stats) => v.show_stats(Some(stats)),
            None => {
                v.show_stats(None);
                v.summary.set_text(&tr("The history of this repository cannot be read."));
            }
        }
    });
}

impl GitStatsView {
    /// Count the history and the files of the repository at root (None: none);
    /// reload: again even when root is the one shown (commits were made)
    pub fn set_root(&self, root: Option<&[u8]>, reload: bool) {
        let v = &self.0;
        v.code.set_root(root, reload);
        let same = v.state.borrow().root.as_deref() == root;
        if !same {
            v.cancel_read();
            v.state.borrow_mut().root = root.map(<[u8]>::to_vec);
            v.show_stats(None);
            v.summary.set_text("");
        } else if !reload {
            return;
        }
        if root.is_none() {
            return;
        }
        let stale = !v.widget.is_mapped();
        v.state.borrow_mut().stale = stale;
        if !stale {
            start_read(v);
        }
    }

    /// Cancel the read running (at exit)
    pub fn cancel(&self) {
        self.0.cancel_read();
        self.0.code.cancel();
    }
}

fn add_section(bx: &gtk4::Box, title: &str, content: &impl IsA<gtk4::Widget>) {
    let label = gtk4::Label::new(Some(title));
    label.set_xalign(0.0);
    label.add_css_class("git-stats-title");
    bx.append(&label);
    bx.append(content);
}

/// A new view
pub fn git_stats_view_new() -> GitStatsView {
    ensure_css();
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 6);
    bx.add_css_class("git-stats");
    let summary = gtk4::Label::new(None);
    summary.set_xalign(0.0);
    summary.set_wrap(true);
    summary.add_css_class("git-stats-summary");
    bx.append(&summary);

    let charts = [GitChart::Calendar, GitChart::Punch, GitChart::Months].map(git_stats_chart_new);
    add_section(&bx, &tr("The Last Twelve Months"), &charts[GitChart::Calendar as usize]);
    add_section(&bx, &tr("By Day of the Week and Hour (Author's Time)"), &charts[GitChart::Punch as usize]);
    add_section(&bx, &tr("By Month"), &charts[GitChart::Months as usize]);

    let authors = gtk4::Grid::new();
    authors.set_column_spacing(16);
    authors.set_row_spacing(2);
    add_section(&bx, &tr("Authors"), &authors);

    let code = git_code_view_new();
    add_section(&bx, &tr("Languages"), &code.widget());

    let scroll = gtk4::ScrolledWindow::new();
    scroll.set_hexpand(true);
    scroll.set_vexpand(true);
    scroll.set_policy(gtk4::PolicyType::Never, gtk4::PolicyType::Automatic);
    scroll.set_child(Some(&bx));
    focus_route::mark_focus(&scroll);

    let v = Rc::new(Inner { widget: scroll, summary, charts, authors, code, state: RefCell::new(State::default()) });
    let weak = Rc::downgrade(&v);
    v.widget.connect_map(move |_| {
        let Some(v) = weak.upgrade() else { return };
        let go = {
            let s = v.state.borrow();
            s.stale && s.root.is_some()
        };
        if go {
            start_read(&v);
        }
    });
    GitStatsView(v)
}

impl GitStatsView {
    /// The view's widget
    pub fn widget(&self) -> gtk4::Widget {
        self.0.widget.clone().upcast()
    }
}

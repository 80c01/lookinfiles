//! The Languages section of the Statistics view of the Git tab
//! (git/git_code_view.rs): the files of HEAD counted by language
//! (git_code_stats), a summary, a bar of the share of each language's lines
//! (palette colours, a tooltip on each part) and a table: files, lines,
//! non-blank lines, size and share. Read on a worker thread while the
//! section is on screen; read again on a reload only when the tree of HEAD
//! changed.

#![forbid(unsafe_code)]

use crate::cmacros::{max, min};
use crate::gettext::{ntr, tr};
use crate::git::git_code_stats::{git_code_stats_read, GitCodeRead, GitCodeStats, GitLangStats};
use crate::glib::{printf, Arg};
use crate::theme::palette::{
    palette_rgb, PAL_BG_BLOCK, PAL_ICON_BLUE, PAL_ICON_GREEN, PAL_ICON_GREY_LIGHT, PAL_ICON_ORANGE, PAL_ICON_PINK,
    PAL_ICON_PURPLE, PAL_ICON_RED, PAL_ICON_YELLOW, PAL_SYN_STRING, PAL_SYN_TYPE, PAL_SYN_VARIABLE,
};
use crate::theme::theme::theme_add_css_str;
use gtk4::prelude::*;
use gtk4::{cairo, gio, glib, pango};
use std::cell::{Cell, RefCell};
use std::ffi::c_ulong;
use std::rc::{Rc, Weak};

/// Languages listed at most (the others are summed in a last row)
const LANGS_SHOWN: usize = 15;
const BAR_H: f64 = 12.0;
const SWATCH: i32 = 10;

/// Colours of the languages, in their order (the others: the last one)
const COLORS: [usize; 10] = [
    PAL_ICON_BLUE,
    PAL_ICON_ORANGE,
    PAL_ICON_GREEN,
    PAL_ICON_PURPLE,
    PAL_ICON_YELLOW,
    PAL_ICON_RED,
    PAL_ICON_PINK,
    PAL_SYN_TYPE,
    PAL_SYN_STRING,
    PAL_SYN_VARIABLE,
];
const OTHER_COLOR: usize = PAL_ICON_GREY_LIGHT;

/// A row of the table and a part of the bar
struct Part {
    name: String,
    files: u32,
    lines: u64,
    nonblank: u64,
    bytes: u64,
    color: usize,
}

#[derive(Default)]
struct State {
    /// in the order of the table
    parts: Vec<Part>,
    /// of all the parts
    lines: u64,
    /// shown, or None
    stats: Option<GitCodeStats>,
    root: Option<Vec<u8>>,
    cancellable: Option<gio::Cancellable>,
    /// read when the section is shown
    stale: bool,
}

struct Inner {
    /// the section
    widget: gtk4::Box,
    summary: gtk4::Label,
    bar: gtk4::DrawingArea,
    table: gtk4::Grid,
    state: RefCell<State>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        if let Some(c) = self.state.get_mut().cancellable.take() {
            c.cancel();
        }
    }
}

/// The Languages section (a handle: clones share it)
#[derive(Clone)]
pub struct GitCodeView(Rc<Inner>);

thread_local! {
    static CSS_DONE: Cell<bool> = const { Cell::new(false) };
}

fn ensure_css() {
    if CSS_DONE.with(|d| d.replace(true)) {
        return;
    }
    theme_add_css_str(".git-code-head { color: @fg_subtle; font-weight: 600; }.git-code-cell { color: @fg_text; font-feature-settings: \"tnum\"; }.git-code-dim { color: @fg_subtle; font-feature-settings: \"tnum\"; }");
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

impl State {
    fn share_of(&self, lines: u64) -> f64 {
        if self.lines > 0 {
            100.0 * lines as f64 / self.lines as f64
        } else {
            0.0
        }
    }
}

fn share_text(share: f64) -> String {
    text(printf("%.1f %%", &[Arg::F(share)]))
}

impl State {
    /// The parts of stats: the first languages, then the others summed, the
    /// files of no known language last
    fn fill_parts(&mut self) {
        self.parts.clear();
        self.lines = 0;
        let Some(s) = self.stats.as_ref() else { return };
        let mut rest = Part { name: String::new(), files: 0, lines: 0, nonblank: 0, bytes: 0, color: OTHER_COLOR };
        let mut rest_langs: u32 = 0;
        let mut unknown: Option<&GitLangStats> = None;
        let mut parts = Vec::new();
        for l in &s.languages {
            let Some(name) = l.name else {
                unknown = Some(l);
                continue;
            };
            if parts.len() < LANGS_SHOWN {
                let k = parts.len();
                parts.push(Part {
                    name: name.to_string(),
                    files: l.files,
                    lines: l.lines,
                    nonblank: l.nonblank,
                    bytes: l.bytes,
                    color: if k < COLORS.len() { COLORS[k] } else { OTHER_COLOR },
                });
            } else {
                rest_langs += 1;
                rest.files = rest.files.wrapping_add(l.files);
                rest.lines = rest.lines.wrapping_add(l.lines);
                rest.nonblank = rest.nonblank.wrapping_add(l.nonblank);
                rest.bytes = rest.bytes.wrapping_add(l.bytes);
            }
        }
        if rest_langs > 0 {
            let format = ntr("%u other language", "%u other languages", rest_langs as u64);
            rest.name = text(printf(&format, &[Arg::U(rest_langs)]));
            parts.push(rest);
        }
        if let Some(u) = unknown {
            parts.push(Part {
                name: tr("Other files"),
                files: u.files,
                lines: u.lines,
                nonblank: u.nonblank,
                bytes: u.bytes,
                color: OTHER_COLOR,
            });
        }
        self.parts = parts;
        self.lines = self.parts.iter().fold(0u64, |n, p| n.wrapping_add(p.lines));
    }
}

fn set_color(cr: &cairo::Context, role: usize) {
    let (r, g, b) = palette_rgb(role as i32);
    cr.set_source_rgb(r, g, b);
}

impl State {
    /// Left edge and width of part i in a bar width wide
    fn part_span(&self, i: usize, width: f64) -> (f64, f64) {
        let before = self.parts[..i].iter().fold(0u64, |n, p| n.wrapping_add(p.lines));
        let total = max(self.lines, 1) as f64;
        (width * before as f64 / total, width * self.parts[i].lines as f64 / total)
    }

    fn draw_bar(&self, cr: &cairo::Context, width: i32, height: i32) {
        let y = (height as f64 - BAR_H) / 2.0;
        if self.lines == 0 {
            set_color(cr, PAL_BG_BLOCK);
            cr.rectangle(0.0, y, width as f64, BAR_H);
            let _ = cr.fill();
            return;
        }
        for i in 0..self.parts.len() {
            let (x, w) = self.part_span(i, width as f64);
            if w <= 0.0 {
                continue;
            }
            set_color(cr, self.parts[i].color);
            // A thin gap between parts wide enough to keep one
            cr.rectangle(x, y, if w > 3.0 { w - 1.0 } else { w }, BAR_H);
            let _ = cr.fill();
        }
    }

    fn bar_tip(&self, width: f64, x: i32) -> Option<String> {
        if self.lines == 0 {
            return None;
        }
        let x = x as f64;
        (0..self.parts.len()).find_map(|i| {
            let (px, pw) = self.part_span(i, width);
            if x < px || x >= px + pw {
                return None;
            }
            let p = &self.parts[i];
            let lines = p.lines.to_string();
            // TRANSLATORS: tooltip of a part of the languages bar: "C: 1200 lines (85.2 %)"
            let format = tr("%s: %s lines (%.1f %%)");
            Some(text(printf(
                &format,
                &[Arg::S(p.name.as_bytes()), Arg::S(lines.as_bytes()), Arg::F(self.share_of(p.lines))],
            )))
        })
    }
}

fn cell(grid: &gtk4::Grid, text: &str, css_class: &str, col: i32, row: i32, right: bool) -> gtk4::Label {
    let label = gtk4::Label::new(Some(text));
    label.set_xalign(if right { 1.0 } else { 0.0 });
    label.add_css_class(css_class);
    grid.attach(&label, col, row, 1, 1);
    label
}

fn count_cell(grid: &gtk4::Grid, n: u64, css_class: &str, col: i32, row: i32) {
    cell(grid, &n.to_string(), css_class, col, row, true);
}

impl Inner {
    fn show_table(&self) {
        let table = &self.table;
        while let Some(child) = table.first_child() {
            table.remove(&child);
        }
        let s = self.state.borrow();
        if s.parts.is_empty() {
            return;
        }
        let head = |t: &str, col: i32, right: bool| {
            cell(table, t, "git-code-head", col, 0, right);
        };
        head(&tr("Language"), 1, false);
        head(&tr("Files"), 2, true);
        head(&tr("Lines"), 3, true);
        head(&tr("Non-Blank"), 4, true);
        head(&tr("Size"), 5, true);
        head(&tr("Share"), 6, true);
        for (i, p) in s.parts.iter().enumerate() {
            let row = i as i32 + 1;
            let swatch = gtk4::DrawingArea::new();
            swatch.set_size_request(SWATCH, SWATCH);
            let color = p.color;
            swatch.set_draw_func(move |_, cr, width, height| {
                set_color(cr, color);
                cr.rectangle(0.0, (height - SWATCH) as f64 / 2.0, min(width, SWATCH) as f64, SWATCH as f64);
                let _ = cr.fill();
            });
            table.attach(&swatch, 0, row, 1, 1);
            let name = cell(table, &p.name, "git-code-cell", 1, row, false);
            name.set_ellipsize(pango::EllipsizeMode::End);
            name.set_max_width_chars(28);
            count_cell(table, p.files as u64, "git-code-cell", 2, row);
            count_cell(table, p.lines, "git-code-cell", 3, row);
            count_cell(table, p.nonblank, "git-code-dim", 4, row);
            cell(table, &glib::format_size(p.bytes), "git-code-dim", 5, row, true);
            cell(table, &share_text(s.share_of(p.lines)), "git-code-dim", 6, row, true);
        }
    }
}

impl GitCodeStats {
    fn summary_text(&self) -> String {
        if self.tree.is_none() {
            return tr("No commits in this repository.");
        }
        let format = ntr("%u file", "%u files", self.files as u64);
        let files = printf(&format, &[Arg::U(self.files)]);
        let count = self.lines.to_string();
        let format = ntr("%s line", "%s lines", min(self.lines, c_ulong::MAX as u64) as c_ulong as u64);
        let lines = printf(&format, &[Arg::S(count.as_bytes())]);
        let size = glib::format_size(self.bytes);
        // TRANSLATORS: summary of the Languages section: "120 files", "4000 lines", a size
        let format = tr("%s, %s, %s at HEAD");
        let mut out = text(printf(&format, &[Arg::S(&files), Arg::S(&lines), Arg::S(size.as_bytes())]));
        let left = self.binary.wrapping_add(self.generated).wrapping_add(self.large);
        if left > 0 {
            out.push('\n');
            let format = ntr(
                "%u file left out (binary, generated, vendored or too large)",
                "%u files left out (binary, generated, vendored or too large)",
                left as u64,
            );
            out.push_str(&text(printf(&format, &[Arg::U(left)])));
        }
        out
    }
}

impl Inner {
    /// Show stats (taken; None: nothing)
    fn show_stats(&self, stats: Option<GitCodeStats>) {
        let (summary, has_lines) = {
            let mut s = self.state.borrow_mut();
            s.stats = stats;
            s.fill_parts();
            (s.stats.as_ref().map(GitCodeStats::summary_text), s.lines > 0)
        };
        self.show_table();
        if let Some(summary) = summary {
            self.summary.set_text(&summary);
        }
        self.bar.set_visible(has_lines);
        self.bar.queue_draw();
    }
}

fn start_read(v: &Rc<Inner>) {
    v.cancel_read();
    let cancel = gio::Cancellable::new();
    let (root, unless_tree, empty) = {
        let mut s = v.state.borrow_mut();
        s.stale = false;
        s.cancellable = Some(cancel.clone());
        (
            s.root.clone().unwrap_or_default(),
            s.stats.as_ref().and_then(|st| st.tree.as_ref()).map(|t| t.to_vec()),
            s.stats.is_none(),
        )
    };
    if empty {
        v.summary.set_text(&tr("Counting the files…"));
    }
    let weak: Weak<Inner> = Rc::downgrade(v);
    let thread_cancel = cancel.clone();
    let job = gio::spawn_blocking(move || git_code_stats_read(&root, unless_tree.as_deref(), Some(&thread_cancel)));
    glib::MainContext::default().spawn_local(async move {
        let read = job.await.ok();
        if cancel.is_cancelled() {
            return; // cancelled: a newer read, or exit
        }
        let Some(v) = weak.upgrade() else { return };
        match read {
            Some(GitCodeRead::Unchanged) => {} // the tree shown
            Some(GitCodeRead::Counted(stats)) => v.show_stats(Some(stats)),
            _ => {
                v.show_stats(None);
                v.summary.set_text(&tr("The files of this repository cannot be read."));
            }
        }
    });
}

impl GitCodeView {
    /// Count the files of the repository at root (None: none); reload: again
    /// even when root is the one shown (commits were made)
    pub fn set_root(&self, root: Option<&[u8]>, reload: bool) {
        let v = &self.0;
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
    }
}

/// A new section
pub fn git_code_view_new() -> GitCodeView {
    ensure_css();
    let bx = gtk4::Box::new(gtk4::Orientation::Vertical, 8);
    let summary = gtk4::Label::new(None);
    summary.set_xalign(0.0);
    summary.set_wrap(true);
    summary.add_css_class("git-stats-summary");
    bx.append(&summary);

    let bar = gtk4::DrawingArea::new();
    bar.set_content_height(BAR_H as i32 + 4);
    bar.set_hexpand(true);
    bar.set_has_tooltip(true);
    bar.set_visible(false);
    bx.append(&bar);

    let table = gtk4::Grid::new();
    table.set_column_spacing(16);
    table.set_row_spacing(2);
    table.set_halign(gtk4::Align::Start);
    bx.append(&table);

    let v = Rc::new(Inner { widget: bx, summary, bar, table, state: RefCell::new(State::default()) });
    let weak = Rc::downgrade(&v);
    v.bar.set_draw_func(move |_, cr, width, height| {
        if let Some(v) = weak.upgrade() {
            v.state.borrow().draw_bar(cr, width, height);
        }
    });
    let weak = Rc::downgrade(&v);
    v.bar.connect_query_tooltip(move |bar, x, _y, keyboard, tooltip| {
        let Some(v) = weak.upgrade() else { return false };
        if keyboard {
            return false;
        }
        let tip = v.state.borrow().bar_tip(bar.width() as f64, x);
        match tip {
            Some(tip) => {
                tooltip.set_text(Some(&tip));
                true
            }
            None => false,
        }
    });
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
    GitCodeView(v)
}

impl GitCodeView {
    /// The section's widget
    pub fn widget(&self) -> gtk4::Widget {
        self.0.widget.clone().upcast()
    }
}

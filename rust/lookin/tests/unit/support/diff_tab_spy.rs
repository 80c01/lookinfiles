//! The real Diff tabs for the suites of modules that open them.
//! take(window, out) finds the Diff tabs open in a window, waits for each
//! comparison to end (polled, up to 10 s), appends
//! "[diff <tab title>|<left header>|<right header>|<stats>|<left text>|<right text>]"
//! per tab to out, then closes them. The app needs a notebook and an
//! editor box (a hidden one: the tabs go to the preview notebook) for the
//! tabs to open. (The old tests/diff_tab_spy.h)

use super::gui::{all, ancestor, first, label_text, last, nth, to, tooltip};
use gtk4::prelude::*;
use gtk4::{Notebook, Paned, Stack, TextView, Widget};
use lookin::preview::diff_tab::diff_tab_is_page;
use std::time::Duration;

/// The parts of a Diff tab (its root box): the stats label, the left and
/// right boxes of the split view (header, scrolled view)
pub fn stats(page: &Widget) -> Widget {
    first(first(page))
}

pub fn side(page: &Widget, right: bool) -> Widget {
    let paned: Paned = to(to::<Stack>(last(page)).child_by_name("split").expect("the split view"));
    if right { paned.end_child() } else { paned.start_child() }.expect("a side")
}

/// The text shown on a side
pub fn text(side: &Widget) -> String {
    super::gui::buffer_text(&nth::<TextView>(side, 0).buffer(), true)
}

/// The comparison of page done (its stats no longer "Comparing…"), polled up to 10 s
pub fn wait(page: &Widget) -> bool {
    let stats = stats(page);
    super::wait_for(Duration::from_secs(10), || label_text(&stats) != "Comparing…")
}

fn describe(page: &Widget, out: &mut String) {
    assert!(wait(page));
    let tab = ancestor::<Notebook>(page).and_then(|nb| nb.tab_label(page));
    let title = tab.and_then(tooltip).unwrap_or_else(|| "(no tab)".to_string());
    let (left, right) = (side(page, false), side(page, true));
    out.push_str(&format!(
        "[diff {title}|{}|{}|{}|{}|{}]",
        label_text(first(&left)),
        label_text(first(&right)),
        label_text(stats(page)),
        text(&left),
        text(&right)
    ));
}

/// Describe then close the Diff tabs of window; false when there is none
pub fn take(window: &impl IsA<Widget>, out: &mut String) -> bool {
    let pages: Vec<Widget> = all(window.upcast_ref::<Widget>()).into_iter().filter(diff_tab_is_page).collect();
    for page in &pages {
        describe(page, out);
        if let Some(nb) = ancestor::<Notebook>(page) {
            nb.remove_page(nb.page_num(page));
        }
    }
    !pages.is_empty()
}

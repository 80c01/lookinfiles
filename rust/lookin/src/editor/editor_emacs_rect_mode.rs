//! rectangle-mark-mode of the Emacs mode (C-x SPC): the region is the
//! columns between the mark and point, shown as such. The columns may be past
//! the end of a line, where point cannot be: they are kept apart.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::{tab_buffer, tab_view};
use crate::editor::editor_emacs_area::{at, places};
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_rect::{ask_text, cut, cut_shown, Cut};
use crate::glib::{FALSE, TRUE};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use std::ffi::{c_int, c_uint};
use std::rc::Rc;

/// C-x SPC: on (from point without a region), then off, the region staying
pub fn rectangle_toggle(tab: &Tab) {
    let Some(b) = tab_buffer(tab) else { return };
    let p = b.iter_at_mark(&b.get_insert());
    if rectangle(tab).is_some() {
        rectangle_end(tab);
        move_point(tab, &p); // selects from the mark
        return emacs_echo(tab, "Rectangle-Mark mode disabled");
    }
    if get(tab, |s| s.emacs_mark_active == FALSE || s.emacs_mark.is_none()) {
        set_mark(tab, &p);
        set(tab, |s| s.emacs_mark_active = TRUE);
    }
    let Some(mark) = get(tab, |s| s.emacs_mark.clone()) else { return };
    b.place_cursor(&p); // no selection: the columns are tagged
    let weak = Rc::downgrade(tab);
    // Point moved by something else than a key of the mode (a click)
    let watch = b.connect_mark_set(move |b, _, m| {
        if let Some(tab) = weak.upgrade().filter(|_| *m == b.get_insert()) {
            if !rectangle_moving(&tab) {
                emacs_deactivate_mark(&tab);
            }
        }
    });
    rectangle_start(
        tab,
        Rectangle { column: p.line_offset(), mark_column: b.iter_at_mark(&mark).line_offset(), ..Rectangle::default() },
        watch,
    );
    emacs_echo(tab, "Mark set (rectangle mode)");
}

/// Point at a column of its line, or as near as the line goes
fn place(tab: &Tab, line: c_int, r: Rectangle) {
    let Some(b) = tab_buffer(tab) else { return };
    rectangle_set(tab, r);
    move_point(tab, &at(&b, line, r.column));
}

/// The keys the mode changes; false: the key does what it always does
pub fn rectangle_key(tab: &Tab, keyval: c_uint, name: &str) -> bool {
    let (Some(mut r), Some(b)) = (rectangle(tab), tab_buffer(tab)) else { return false };
    let is = |k: c_int| keyval == key(k);
    let line = b.iter_at_mark(&b.get_insert()).line();
    let n = argument(tab).unwrap_or(1);
    let plain = name == "that key" || name == "DEL"; // neither C- nor M-
    let (mut right, mut down) = (0, 0);
    match name {
        "C-f" => right = n,
        "C-b" => right = -n,
        "C-n" => down = n,
        "C-p" => down = -n,
        "C-w" => cut_shown(tab, Cut::Kill),
        "M-w" => cut_shown(tab, Cut::Copy),
        "C-o" => cut(tab, Cut::Open),
        "C-t" => ask_text(tab),
        _ if !plain => return false,
        _ if is(gdk::GDK_KEY_Right) => right = n,
        _ if is(gdk::GDK_KEY_Left) => right = -n,
        _ if is(gdk::GDK_KEY_Down) => down = n,
        _ if is(gdk::GDK_KEY_Up) => down = -n,
        // Of no size: the character before
        _ if (is(gdk::GDK_KEY_BackSpace) || is(gdk::GDK_KEY_Delete)) && places(tab).0 == places(tab).1 => return false,
        _ if is(gdk::GDK_KEY_BackSpace) || is(gdk::GDK_KEY_Delete) => {
            cut(tab, Cut::Delete);
            emacs_deactivate_mark(tab);
        }
        _ => return false,
    }
    if (right, down) != (0, 0) {
        let to = line.saturating_add(down).clamp(0, b.line_count() - 1);
        let column = r.column.saturating_add(right).clamp(0, COLUMN_MAX);
        if (to, column) == (line, r.column) {
            fail(tab);
        }
        r.column = column;
        place(tab, to, r);
    }
    true
}

/// A key ran: other moves give point the column where they went, pages keep it
/// (was_on: the mode was on before it)
pub fn rectangle_after_key(tab: &Tab, was_on: bool, name: &str, keyval: c_uint, before: (c_int, c_int)) {
    if get(tab, |s| s.emacs_mark_active == FALSE) {
        return rectangle_end(tab);
    }
    if !was_on {
        return;
    }
    let (Some(mut r), Some(b)) = (rectangle(tab), tab_buffer(tab)) else { return };
    let (point, mark) = places(tab);
    let p = b.iter_at_offset(point);
    if mark != before.1 {
        r.mark_column = b.iter_at_offset(mark).line_offset();
    }
    if point != before.0 {
        let page = matches!(name, "C-v" | "M-v")
            || [gdk::GDK_KEY_Page_Up, gdk::GDK_KEY_Page_Down].iter().any(|&k| key(k) == keyval);
        if page {
            place(tab, p.line(), r);
        } else {
            r.column = p.line_offset();
        }
    }
    rectangle_set(tab, r);
}

/// C-x C-x: point goes to the other corners in turn; false: not in the mode
pub fn rectangle_exchange(tab: &Tab) -> bool {
    let (Some(mut r), Some(b)) = (rectangle(tab), tab_buffer(tab)) else { return false };
    let (point, mark) = places(tab);
    let (point, mark) = (b.iter_at_offset(point).line(), b.iter_at_offset(mark).line());
    // Right after itself, it goes to the other line in the same column
    let sideways = r.corner == Some((point, r.column)) && !r.sideways;
    if !sideways {
        std::mem::swap(&mut r.column, &mut r.mark_column);
    }
    let (to, from) = (mark, point);
    r.sideways = sideways;
    r.corner = Some((to, r.column));
    if let Some(m) = get(tab, |s| s.emacs_mark.clone()) {
        b.move_mark(&m, &at(&b, from, r.mark_column));
    }
    place(tab, to, r);
    true
}

/// Point goes elsewhere by a search or a line number: the region goes on to it
pub fn jump_point(tab: &Tab, it: &gtk4::TextIter) {
    let moving = rectangle_moving(tab);
    rectangle_set_moving(tab, true);
    move_point(tab, it);
    if let Some(r) = rectangle(tab) {
        rectangle_set(tab, Rectangle { column: it.line_offset(), ..r });
        rectangle_show(tab);
    }
    rectangle_set_moving(tab, moving);
}

/// Show the columns: each line's, point's own line too
pub fn rectangle_show(tab: &Tab) {
    let (Some(r), Some(b)) = (rectangle(tab), tab_buffer(tab)) else { return };
    let (point, mark) = places(tab);
    let (point, mark) = (b.iter_at_offset(point).line(), b.iter_at_offset(mark).line());
    let tag = isearch_tag(&b, RECTANGLE_TAG, c"@editor_selection");
    let (s, e) = b.bounds();
    b.remove_tag(&tag, &s, &e);
    let (from, to) = (r.column.min(r.mark_column), r.column.max(r.mark_column));
    for line in point.min(mark)..=point.max(mark) {
        b.apply_tag(&tag, &at(&b, line, from), &at(&b, line, to));
    }
    // The block cursor over them
    if let Some(cursor) = b.tag_table().lookup("emacs_block_cursor") {
        cursor.set_priority(b.tag_table().size() - 1);
    }
    if let Some(v) = tab_view(tab) {
        v.scroll_mark_onscreen(&b.get_insert());
    }
}

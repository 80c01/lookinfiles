//! org_table: Org-mode table alignment and editing. "‸" marks the cursor.

use crate::support::org_test_util::{doc_new, doc_text, lines_new, OrgPos};
use crate::support::Suite;
use glib::ffi::{g_ptr_array_unref, GPtrArray};
use lookin::org::org_table::{
    org_table_align, org_table_bounds, org_table_delete_column, org_table_delete_row, org_table_insert_column,
    org_table_insert_hline, org_table_insert_row, org_table_move_column, org_table_move_row, org_table_next_field,
    org_table_next_row, org_table_prev_field,
};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "org_table",
    display: false,
    cases: &[
        ("bounds", bounds),
        ("align", align),
        ("next_prev_field", next_prev_field),
        ("next_row", next_row),
        ("rows_and_columns", rows_and_columns),
    ],
    ..Suite::BASE
};

/// The C functions take the lookin GPtrArray and OrgPos types
type Op = unsafe extern "C" fn(*mut lookin::glib::GPtrArray, *mut lookin::org::org_table::OrgPos) -> i32;
type Wrap = fn(*mut GPtrArray, &mut OrgPos) -> bool;

fn check_with(before: &str, op: impl Fn(*mut GPtrArray, &mut OrgPos) -> bool, ok: bool, after: &str) {
    let mut pos = OrgPos::default();
    let lines = doc_new(before, &mut pos);
    let r = op(lines, &mut pos);
    assert_eq!(r, ok);
    let got = doc_text(lines, &pos);
    assert_eq!(got, after);
}

fn check(before: &str, op: Op, ok: bool, after: &str) {
    // SAFETY: lines of org_lines_new(); a position of ours
    check_with(before, |l, p| unsafe { op(l.cast(), p.ptr::<lookin::org::org_table::OrgPos>()) != 0 }, ok, after);
}

fn op_row_up(l: *mut GPtrArray, p: &mut OrgPos) -> bool {
    // SAFETY: lines of org_lines_new(); a position of ours; no message
    unsafe { org_table_move_row(l.cast(), p.ptr::<lookin::org::org_table::OrgPos>(), -1, null_mut()) != 0 }
}
fn op_col_right(l: *mut GPtrArray, p: &mut OrgPos) -> bool {
    // SAFETY: as op_row_up()
    unsafe { org_table_move_column(l.cast(), p.ptr::<lookin::org::org_table::OrgPos>(), 1, null_mut()) != 0 }
}
fn op_col_left(l: *mut GPtrArray, p: &mut OrgPos) -> bool {
    // SAFETY: as op_row_up()
    unsafe { org_table_move_column(l.cast(), p.ptr::<lookin::org::org_table::OrgPos>(), -1, null_mut()) != 0 }
}

fn check_w(before: &str, op: Wrap, ok: bool, after: &str) {
    check_with(before, op, ok, after);
}

fn bounds() {
    let l = lines_new("text\n| a |\n|---|\n| b |\nafter");
    let (mut s, mut e) = (0, 0);
    // SAFETY: lines of org_lines_new(); outputs of ours
    unsafe {
        assert!(org_table_bounds(l.cast(), 2, &mut s, &mut e) != 0);
        assert_eq!(s, 1);
        assert_eq!(e, 4);
        assert!(org_table_bounds(l.cast(), 0, &mut s, &mut e) == 0);
        g_ptr_array_unref(l);
    }
}

fn align() {
    check(
        "|name|qty|\n|-\n|apple‸|3|\n|kiwi|12|",
        org_table_align,
        true,
        "| name  | qty |\n|-------+-----|\n| apple‸ |   3 |\n| kiwi  |  12 |",
    );
    // Missing cells are added, indentation kept
    check("  | a | b‸\n  | c |", org_table_align, true, "  | a | b‸ |\n  | c |   |");
    // Wide characters count as one column each
    check("| é‸ | x |\n| ab | y |", org_table_align, true, "| é‸  | x |\n| ab | y |");
    check("no table‸", org_table_align, false, "no table‸");
}

fn next_prev_field() {
    check("| a‸ | b |\n| c | d |", org_table_next_field, true, "| a | ‸b |\n| c | d |");
    check("| a | b‸ |\n|---+---|\n| c | d |", org_table_next_field, true, "| a | b |\n|---+---|\n| ‸c | d |");
    // After the last cell: a new row
    check("| a | b‸ |", org_table_next_field, true, "| a | b |\n| ‸  |   |");
    // "|-" becomes a rule
    check("| a | b |\n|-‸", org_table_next_field, true, "| a | b |\n|---+---|\n| ‸  |   |");
    check("| a | b |\n| c‸ | d |", org_table_prev_field, true, "| a | ‸b |\n| c | d |");
    check("| a‸ | b |", org_table_prev_field, true, "| ‸a | b |");
}

fn next_row() {
    check("| a | b‸ |\n| c | d |", org_table_next_row, true, "| a | b |\n| c | ‸d |");
    check("| a | b‸ |", org_table_next_row, true, "| a | b |\n|   | ‸  |");
    check("| a‸ | b |\n|---+---|", org_table_next_row, true, "| a | b |\n| ‸  |   |\n|---+---|");
}

fn rows_and_columns() {
    check_w("| a |\n| b‸ |", op_row_up, true, "| b‸ |\n| a |");
    check_w("| a‸ |\n| b |", op_row_up, false, "| a‸ |\n| b |");
    check_w("| a‸ | bb |\n| c | d |", op_col_right, true, "| bb | a‸ |\n| d  | c |");
    check_w("| a‸ | b |", op_col_left, false, "| a‸ | b |");
    check("| a |\n| b‸ |", org_table_insert_row, true, "| a |\n| ‸  |\n| b |");
    check("| a |\n| b‸ |\n| c |", org_table_delete_row, true, "| a |\n| ‸c |");
    check("| a | b‸ |", org_table_insert_column, true, "| a | ‸  | b |");
    check("| a | b‸ | c |", org_table_delete_column, true, "| a | ‸c |");
    check("x\n| a‸ |\ny", org_table_delete_column, true, "x\n‸y");
    check("| a‸ |\n| b |", org_table_insert_hline, true, "| a‸ |\n|---|\n| b |");
}

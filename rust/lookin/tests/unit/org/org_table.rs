//! org_table: Org-mode table alignment and editing. "‸" marks the cursor.

use crate::support::org_test_util::{doc_vec, doc_vec_text, lines_vec};
use crate::support::Suite;
use lookin::org::org_doc::{Lines, OrgPos};
use lookin::org::org_table::{
    org_table_align, org_table_bounds, org_table_delete_column, org_table_delete_row, org_table_insert_column,
    org_table_insert_hline, org_table_insert_row, org_table_move_column, org_table_move_row, org_table_next_field,
    org_table_next_row, org_table_prev_field,
};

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

type Op = fn(&mut Lines, &mut OrgPos) -> bool;

fn check(before: &str, op: Op, ok: bool, after: &str) {
    let mut pos = OrgPos { line: 0, col: 0 };
    let mut lines = doc_vec(before, &mut pos);
    let r = op(&mut lines, &mut pos);
    assert_eq!(r, ok);
    assert_eq!(doc_vec_text(&lines, &pos), after);
}

fn op_row_up(l: &mut Lines, p: &mut OrgPos) -> bool {
    org_table_move_row(l, p, -1, &mut None)
}
fn op_col_right(l: &mut Lines, p: &mut OrgPos) -> bool {
    org_table_move_column(l, p, 1, &mut None)
}
fn op_col_left(l: &mut Lines, p: &mut OrgPos) -> bool {
    org_table_move_column(l, p, -1, &mut None)
}

fn check_w(before: &str, op: Op, ok: bool, after: &str) {
    check(before, op, ok, after);
}

fn bounds() {
    let l = lines_vec("text\n| a |\n|---|\n| b |\nafter");
    assert_eq!(org_table_bounds(&l, 2), Some((1, 4)));
    assert_eq!(org_table_bounds(&l, 0), None);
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

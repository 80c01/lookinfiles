//! split_ratio: split shares and collapsed sides.

use crate::support::Suite;
use lookin::widgets::split_ratio::*;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "split_ratio",
    display: false,
    cases: &[
        ("position", position_of_shares),
        ("minimum_sizes", position_keeps_minimum_sizes),
        ("reachable", reachable_and_matches),
        ("collapsed", collapsed_sides),
        ("expand", expand),
        ("share_sets", share_sets),
        ("fit", fit),
        ("width", width),
    ],
    ..Suite::BASE
};

// src/widgets/split_ratio.h
const SPLIT_RATIO_COUNT: c_int = 3;
const SPLIT_SHARES_EVEN: c_int = 0;
const SPLIT_SHARES_SIDE: c_int = 1;
const SPLIT_SIDE_NONE: c_int = 0;
const SPLIT_SIDE_START: c_int = 1 << 0;
const SPLIT_SIDE_END: c_int = 1 << 1;

fn position_of_shares() {
    assert_eq!(split_ratio_position(900, 1.0 / 3.0, 0, 0), 300);
    assert_eq!(split_ratio_position(900, 0.5, 0, 0), 450);
    assert_eq!(split_ratio_position(900, 2.0 / 3.0, 0, 0), 600);
    assert_eq!(split_ratio_position(900, 0.0, 0, 0), 0);
    assert_eq!(split_ratio_position(900, 1.0, 0, 0), 900);
    assert_eq!(split_ratio_position(900, 1.5, 0, 0), 900);
    assert_eq!(split_ratio_position(0, 0.5, 0, 0), 0);
}

fn position_keeps_minimum_sizes() {
    // 1/3 of 300 is 100, but the start side needs 150
    assert_eq!(split_ratio_position(300, 1.0 / 3.0, 150, 0), 150);
    // 2/3 of 300 is 200, but the end side needs 150
    assert_eq!(split_ratio_position(300, 2.0 / 3.0, 0, 150), 150);
    // Not enough room for both: the share as is
    assert_eq!(split_ratio_position(200, 1.0 / 3.0, 150, 150), 67);
}

fn reachable_and_matches() {
    assert!(split_ratio_reachable(900, 0.5, 150, 150) != 0);
    assert!(split_ratio_reachable(300, 1.0 / 3.0, 150, 0) == 0);
    assert!(split_ratio_reachable(0, 0.5, 0, 0) == 0);
    assert!(split_ratio_matches(452, 900, 0.5, 0, 0) != 0);
    assert!(split_ratio_matches(460, 900, 0.5, 0, 0) == 0);
    assert!(split_ratio_matches(150, 300, 1.0 / 3.0, 150, 0) != 0);
}

fn collapsed_sides() {
    assert_eq!(split_ratio_collapsed(0, 900), SPLIT_SIDE_START);
    assert_eq!(split_ratio_collapsed(2, 900), SPLIT_SIDE_START);
    assert_eq!(split_ratio_collapsed(900, 900), SPLIT_SIDE_END);
    assert_eq!(split_ratio_collapsed(898, 900), SPLIT_SIDE_END);
    assert_eq!(split_ratio_collapsed(450, 900), SPLIT_SIDE_NONE);
    assert_eq!(split_ratio_collapsed(0, 4), SPLIT_SIDE_NONE);
}

fn expand() {
    assert_eq!(split_ratio_expand(900, 0.25, 0, 0), 225);
    assert_eq!(split_ratio_expand(900, -1.0, 0, 0), 450);
    // The share before was collapsed too: a half
    assert_eq!(split_ratio_expand(900, 0.0, 0, 0), 450);
    assert_eq!(split_ratio_expand(900, 1.0, 0, 0), 450);
    assert_eq!(split_ratio_expand(900, 0.05, 150, 0), 150);
}

fn share_sets() {
    let (mut n_even, mut n_side) = (0, 0);
    // SAFETY: static arrays of the returned counts
    unsafe {
        let even = std::slice::from_raw_parts(split_ratio_shares(SPLIT_SHARES_EVEN, &mut n_even), n_even as usize);
        let side = std::slice::from_raw_parts(split_ratio_shares(SPLIT_SHARES_SIDE, &mut n_side), n_side as usize);
        assert_eq!(n_even, SPLIT_RATIO_COUNT);
        assert!((even[1] - 0.5).abs() <= 1e-9);
        for i in 1..even.len() {
            assert!(even[i - 1] < even[i]);
        }
        // A side panel: a fifth and a half, its other widths are absolute
        assert_eq!(n_side, 2);
        assert!((side[0] - 0.2).abs() <= 1e-9);
        assert!((side[1] - 0.5).abs() <= 1e-9);
        assert!(!split_ratio_shares(SPLIT_SHARES_EVEN, std::ptr::null_mut()).is_null());
    }
}

fn width() {
    assert_eq!(split_ratio_width(260, 1900, 0, 0), 260);
    // Kept within the room, and the end side keeps its minimum
    assert_eq!(split_ratio_width(2500, 1900, 0, 0), 1900);
    assert_eq!(split_ratio_width(260, 400, 0, 200), 200);
    assert_eq!(split_ratio_width(100, 900, 150, 0), 150);
    assert_eq!(split_ratio_width(0, 1900, 0, 0), -1);
    assert_eq!(split_ratio_width(260, 0, 0, 0), -1);
}

fn fit() {
    assert_eq!(split_ratio_fit(260, 1920, 0.4), 260);
    // A very long name: at most 40 % of the window
    assert_eq!(split_ratio_fit(1500, 1920, 0.4), 768);
    assert_eq!(split_ratio_fit(0, 1920, 0.4), -1);
    assert_eq!(split_ratio_fit(260, 0, 0.4), -1);
}

//! Split shares and collapsed sides (src/widgets/split_ratio.h)

use crate::cmacros::{clamp, lround_i32};
use crate::glib::{Gboolean, FALSE};
use std::ffi::c_int;

/// SPLIT_RATIO_COUNT
const RATIO_COUNT: usize = 3;
/// SPLIT_COLLAPSE_SLACK
const COLLAPSE_SLACK: i32 = 2;
/// SPLIT_RATIO_SLACK
const RATIO_SLACK: i64 = 3;

/// SplitShares
pub const SHARES_EVEN: c_int = 0;
pub const SHARES_SIDE: c_int = 1;

/// SplitSide
const SIDE_NONE: c_int = 0;
pub const SIDE_START: c_int = 1 << 0;
pub const SIDE_END: c_int = 1 << 1;

/// SPLIT_SIDE_DEFAULT_WIDTH: the explorer's default width, in pixels
pub const SIDE_DEFAULT_WIDTH: c_int = 260;
/// SPLIT_SIDE_MAX_SHARE: the widest share of a fitted side panel
pub const SIDE_MAX_SHARE: f64 = 0.40;

static EVEN: [f64; RATIO_COUNT] = [1.0 / 3.0, 0.5, 2.0 / 3.0];
static SIDE: [f64; 2] = [0.2, 0.5];

/// # Safety
/// `count` is NULL or points to a gint.
#[no_mangle]
pub unsafe extern "C" fn split_ratio_shares(set: c_int, count: *mut c_int) -> *const f64 {
    let side = set == SHARES_SIDE;
    if !count.is_null() {
        *count = if side { SIDE.len() as c_int } else { RATIO_COUNT as c_int };
    }
    if side {
        SIDE.as_ptr()
    } else {
        EVEN.as_ptr()
    }
}

fn keep_minimums(mut pos: i32, max: i32, min_start: i32, min_end: i32) -> i32 {
    let min_start = min_start.max(0);
    let min_end = min_end.max(0);
    if (min_start as i64) + (min_end as i64) <= max as i64 {
        pos = clamp(pos, min_start, max - min_end);
    }
    clamp(pos, 0, max)
}

fn exact(max: i32, share: f64) -> i32 {
    lround_i32(clamp(share, 0.0, 1.0) * max as f64)
}

#[no_mangle]
pub extern "C" fn split_ratio_position(max: c_int, share: f64, min_start: c_int, min_end: c_int) -> c_int {
    if max <= 0 {
        return 0;
    }
    keep_minimums(exact(max, share), max, min_start, min_end)
}

#[no_mangle]
pub extern "C" fn split_ratio_width(width: c_int, max: c_int, min_start: c_int, min_end: c_int) -> c_int {
    if width <= 0 || max <= 0 {
        return -1;
    }
    keep_minimums(width, max, min_start, min_end)
}

#[no_mangle]
pub extern "C" fn split_ratio_reachable(max: c_int, share: f64, min_start: c_int, min_end: c_int) -> Gboolean {
    if max <= 0 {
        return FALSE;
    }
    let pos = split_ratio_position(max, share, min_start, min_end) as i64;
    ((pos - exact(max, share) as i64).abs() <= RATIO_SLACK) as Gboolean
}

#[no_mangle]
pub extern "C" fn split_ratio_matches(pos: c_int, max: c_int, share: f64, min_start: c_int, min_end: c_int) -> Gboolean {
    if max <= 0 {
        return FALSE;
    }
    let want = split_ratio_position(max, share, min_start, min_end) as i64;
    ((pos as i64 - want).abs() <= RATIO_SLACK) as Gboolean
}

#[no_mangle]
pub extern "C" fn split_ratio_collapsed(pos: c_int, max: c_int) -> c_int {
    if max <= 4 * COLLAPSE_SLACK {
        SIDE_NONE
    } else if pos <= COLLAPSE_SLACK {
        SIDE_START
    } else if pos >= max - COLLAPSE_SLACK {
        SIDE_END
    } else {
        SIDE_NONE
    }
}

#[no_mangle]
pub extern "C" fn split_ratio_expand(max: c_int, before_share: f64, min_start: c_int, min_end: c_int) -> c_int {
    if max <= 0 {
        return 0;
    }
    let mut share = 0.5;
    if before_share >= 0.0 && split_ratio_collapsed(exact(max, before_share), max) == SIDE_NONE {
        share = before_share;
    }
    split_ratio_position(max, share, min_start, min_end)
}

#[no_mangle]
pub extern "C" fn split_ratio_fit(natural: c_int, total: c_int, max_share: f64) -> c_int {
    if natural <= 0 || total <= 0 {
        return -1;
    }
    natural.min(exact(total, max_share))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_inputs_do_not_panic() {
        assert_eq!(split_ratio_position(100, f64::NAN, 0, 0), 0);
        assert_eq!(split_ratio_position(10, 0.5, 8, 8), 5);
        assert_eq!(split_ratio_width(50, 100, 80, 80), 50);
        assert_eq!(split_ratio_collapsed(i32::MIN, 100), SIDE_START);
        assert_eq!(split_ratio_matches(i32::MIN, i32::MAX, 1.0, 0, 0), FALSE);
    }
}

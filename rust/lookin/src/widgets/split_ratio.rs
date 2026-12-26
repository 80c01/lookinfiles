//! Split shares and collapsed sides (widgets/split_ratio.rs)

#![forbid(unsafe_code)]

use crate::cmacros::{clamp, lround_i32};

/// SPLIT_RATIO_COUNT
pub const RATIO_COUNT: usize = 3;
/// SPLIT_COLLAPSE_SLACK
const COLLAPSE_SLACK: i32 = 2;
/// SPLIT_RATIO_SLACK
const RATIO_SLACK: i64 = 3;

/// How the panes share the room
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Shares {
    #[default]
    Even,
    Side,
}

bitflags::bitflags! {
    /// Sides of a split
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct Sides: u32 {
        const START = 1 << 0;
        const END = 1 << 1;
    }
}

/// SPLIT_SIDE_DEFAULT_WIDTH: the explorer's default width, in pixels
pub const SIDE_DEFAULT_WIDTH: i32 = 260;
/// SPLIT_SIDE_MAX_SHARE: the widest share of a fitted side panel
pub const SIDE_MAX_SHARE: f64 = 0.40;

static EVEN: [f64; RATIO_COUNT] = [1.0 / 3.0, 0.5, 2.0 / 3.0];
static SIDE: [f64; 2] = [0.2, 0.5];

impl Shares {
    /// The shares of a set
    pub fn values(self) -> &'static [f64] {
        if self == Shares::Side {
            &SIDE
        } else {
            &EVEN
        }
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

pub fn split_ratio_position(max: i32, share: f64, min_start: i32, min_end: i32) -> i32 {
    if max <= 0 {
        return 0;
    }
    keep_minimums(exact(max, share), max, min_start, min_end)
}

pub fn split_ratio_width(width: i32, max: i32, min_start: i32, min_end: i32) -> Option<i32> {
    if width <= 0 || max <= 0 {
        return None;
    }
    Some(keep_minimums(width, max, min_start, min_end))
}

pub fn split_ratio_reachable(max: i32, share: f64, min_start: i32, min_end: i32) -> bool {
    if max <= 0 {
        return false;
    }
    let pos = split_ratio_position(max, share, min_start, min_end) as i64;
    (pos - exact(max, share) as i64).abs() <= RATIO_SLACK
}

pub fn split_ratio_matches(pos: i32, max: i32, share: f64, min_start: i32, min_end: i32) -> bool {
    if max <= 0 {
        return false;
    }
    let want = split_ratio_position(max, share, min_start, min_end) as i64;
    (pos as i64 - want).abs() <= RATIO_SLACK
}

pub fn split_ratio_collapsed(pos: i32, max: i32) -> Sides {
    if max <= 4 * COLLAPSE_SLACK {
        Sides::empty()
    } else if pos <= COLLAPSE_SLACK {
        Sides::START
    } else if pos >= max - COLLAPSE_SLACK {
        Sides::END
    } else {
        Sides::empty()
    }
}

pub fn split_ratio_expand(max: i32, before_share: f64, min_start: i32, min_end: i32) -> i32 {
    if max <= 0 {
        return 0;
    }
    let mut share = 0.5;
    if before_share >= 0.0 && split_ratio_collapsed(exact(max, before_share), max).is_empty() {
        share = before_share;
    }
    split_ratio_position(max, share, min_start, min_end)
}

pub fn split_ratio_fit(natural: i32, total: i32, max_share: f64) -> Option<i32> {
    if natural <= 0 || total <= 0 {
        return None;
    }
    Some(natural.min(exact(total, max_share)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_inputs_do_not_panic() {
        assert_eq!(split_ratio_position(100, f64::NAN, 0, 0), 0);
        assert_eq!(split_ratio_position(10, 0.5, 8, 8), 5);
        assert_eq!(split_ratio_width(50, 100, 80, 80), Some(50));
        assert_eq!(split_ratio_collapsed(i32::MIN, 100), Sides::START);
        assert!(!split_ratio_matches(i32::MIN, i32::MAX, 1.0, 0, 0));
    }
}

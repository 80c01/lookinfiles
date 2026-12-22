//! GLib's macros as the C code uses them, for ports that must give the same
//! results on every input (no panic where C would go on).

#![forbid(unsafe_code)]

/// CLAMP(x, lo, hi) of GLib: x > hi ? hi : (x < lo ? lo : x), even when
/// lo > hi (where Rust's clamp panics) and for NaN (kept)
pub fn clamp<T: PartialOrd>(x: T, lo: T, hi: T) -> T {
    if x > hi {
        hi
    } else if x < lo {
        lo
    } else {
        x
    }
}

/// lround() of C: to the nearest, halves away from zero, then cast to gint as
/// the C code does with (gint)lround(...) (NaN gives 0, out of range saturates)
pub fn lround_i32(x: f64) -> i32 {
    x.round() as i32
}

/// MIN(a, b) of GLib: a < b ? a : b (b when either is NaN)
pub fn min<T: PartialOrd>(a: T, b: T) -> T {
    if a < b {
        a
    } else {
        b
    }
}

/// MAX(a, b) of GLib: a > b ? a : b (b when either is NaN)
pub fn max<T: PartialOrd>(a: T, b: T) -> T {
    if a > b {
        a
    } else {
        b
    }
}

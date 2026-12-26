//! GLib's macros: they compare as C does on every input, NaN and crossed
//! bounds included, and never panic.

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

/// lround() of C: to the nearest, halves away from zero, then cast to
/// i32 (NaN gives 0, out of range saturates)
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

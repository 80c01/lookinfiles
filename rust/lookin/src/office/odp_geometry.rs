//! Outlines of OpenDocument drawing shapes as slide paths
//! (src/office/odp_geometry.h): SVG paths, point lists and custom shape
//! geometries (draw:enhanced-path with its equations and modifiers). Arcs
//! become Bézier curves.

use crate::glib::{self, GArray, Gboolean};
use std::f64::consts::PI;
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::null_mut;

const MAX_STEPS: usize = 100000;
const MAX_EXPR_DEPTH: c_int = 64;
const MAX_MODIFIERS: usize = 32;
const KAPPA: f64 = 0.5522847498;

const PATH_MOVE: c_int = 0;
const PATH_LINE: c_int = 1;
const PATH_CURVE: c_int = 2;
const PATH_CLOSE: c_int = 3;

extern "C" {
    fn g_ascii_strtod(s: *const c_char, end: *mut *mut c_char) -> f64;
    fn g_ascii_strtoull(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> u64;
}

/// SlidePathStep (slide_render.h)
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct SlidePathStep {
    pub(crate) op: c_int,
    pub(crate) x: [f64; 3],
    pub(crate) y: [f64; 3],
}

/// OdpEnhanced (odp_geometry.h)
#[repr(C)]
pub struct OdpEnhanced {
    pub(crate) path: *const c_char,
    pub(crate) modifiers: *const c_char,
    pub(crate) eq_names: *const *const c_char,
    pub(crate) eq_formulas: *const *const c_char,
    pub(crate) n_equations: c_uint,
    pub(crate) box_: [f64; 4],
    pub(crate) width: f64,
    pub(crate) height: f64,
}

/// A C string with its NUL: at() reads it, numbers parse in place
#[derive(Clone, Copy)]
struct Text<'a>(&'a [u8]);

impl<'a> Text<'a> {
    /// # Safety
    /// `p` is a C string
    unsafe fn of(p: *const c_char) -> Text<'a> {
        Text(CStr::from_ptr(p).to_bytes_with_nul())
    }

    fn at(&self, i: usize) -> u8 {
        self.0.get(i).copied().unwrap_or(0)
    }

    /// g_ascii_strtod() at i: the value and the index after it
    fn strtod(&self, i: usize) -> (f64, usize) {
        let base = self.0.as_ptr();
        let mut end: *mut c_char = null_mut();
        // SAFETY: i is inside the string, which ends with its NUL
        let v = unsafe { g_ascii_strtod(base.add(i).cast(), &mut end) };
        (v, end as usize - base as usize)
    }

    fn strtoull(&self, i: usize) -> (u64, usize) {
        let base = self.0.as_ptr();
        let mut end: *mut c_char = null_mut();
        // SAFETY: as strtod()
        let v = unsafe { g_ascii_strtoull(base.add(i).cast(), &mut end, 10) };
        (v, end as usize - base as usize)
    }

    /// strlen() from i: the index of the NUL
    fn end_from(&self, i: usize) -> usize {
        i + self.0[i..].iter().position(|&c| c == 0).unwrap_or(0)
    }
}

/// # Safety
/// `value` is NULL or a C string; `box_` holds four doubles
#[no_mangle]
pub unsafe extern "C" fn odp_geometry_viewbox(value: *const c_char, box_: *mut f64) -> Gboolean {
    if value.is_null() {
        return 0;
    }
    let t = Text::of(value);
    let b = std::slice::from_raw_parts_mut(box_, 4);
    let mut p = 0;
    for v in b.iter_mut() {
        while matches!(t.at(p), b' ' | b',') {
            p += 1;
        }
        let (x, end) = t.strtod(p);
        *v = x;
        if end == p || !x.is_finite() {
            return 0;
        }
        p = end;
    }
    (b[2] > 0.0 && b[3] > 0.0) as Gboolean
}

// ---- Pen: steps with the current point ----

#[derive(Default)]
struct Pen {
    steps: Vec<SlidePathStep>,
    x: f64,
    y: f64,
    start_x: f64,
    start_y: f64,
    has_point: bool,
    ox: f64,
    oy: f64,
}

impl Pen {
    fn new(ox: f64, oy: f64) -> Pen {
        Pen { ox, oy, ..Default::default() }
    }

    fn add(&mut self, op: c_int, xs: &[f64], ys: &[f64]) {
        if self.steps.len() >= MAX_STEPS {
            return;
        }
        let mut st = SlidePathStep { op, x: [0.0; 3], y: [0.0; 3] };
        for i in 0..xs.len() {
            st.x[i] = xs[i] - self.ox;
            st.y[i] = ys[i] - self.oy;
        }
        self.steps.push(st);
    }

    fn move_to(&mut self, x: f64, y: f64) {
        self.add(PATH_MOVE, &[x], &[y]);
        self.x = x;
        self.start_x = x;
        self.y = y;
        self.start_y = y;
        self.has_point = true;
    }

    fn line(&mut self, x: f64, y: f64) {
        if !self.has_point {
            self.move_to(x, y);
            return;
        }
        self.add(PATH_LINE, &[x], &[y]);
        self.x = x;
        self.y = y;
    }

    fn curve(&mut self, x1: f64, y1: f64, x2: f64, y2: f64, x: f64, y: f64) {
        if !self.has_point {
            self.move_to(x1, y1);
        }
        self.add(PATH_CURVE, &[x1, x2, x], &[y1, y2, y]);
        self.x = x;
        self.y = y;
    }

    fn close(&mut self) {
        if self.has_point {
            self.add(PATH_CLOSE, &[], &[]);
            self.x = self.start_x;
            self.y = self.start_y;
        }
    }

    /// Quadratic curve as a cubic one
    fn quad(&mut self, qx: f64, qy: f64, x: f64, y: f64) {
        let x0 = if self.has_point { self.x } else { qx };
        let y0 = if self.has_point { self.y } else { qy };
        self.curve(x0 + 2.0 / 3.0 * (qx - x0), y0 + 2.0 / 3.0 * (qy - y0), x + 2.0 / 3.0 * (qx - x), y + 2.0 / 3.0 * (qy - y), x, y);
    }

    /// Elliptical arc from angle a0 to a1 (radians, y down), as curves of at
    /// most a quarter turn; the pen moves (mv) or draws a line to the start
    #[allow(clippy::too_many_arguments)]
    fn arc(&mut self, cx: f64, cy: f64, rx: f64, ry: f64, a0: f64, a1: f64, mv: bool) {
        let sx = cx + rx * a0.cos();
        let sy = cy + ry * a0.sin();
        if mv || !self.has_point {
            self.move_to(sx, sy);
        } else {
            self.line(sx, sy);
        }
        let sweep = a1 - a0;
        let n = glib::c_int_of((sweep.abs() / (PI / 2.0) - 1e-9).ceil()).clamp(1, 16);
        let d = sweep / n as f64;
        let k = 4.0 / 3.0 * (d / 4.0).tan();
        let mut a = a0;
        for _ in 0..n {
            let b = a + d;
            let x1 = cx + rx * (a.cos() - k * a.sin());
            let y1 = cy + ry * (a.sin() + k * a.cos());
            let x2 = cx + rx * (b.cos() + k * b.sin());
            let y2 = cy + ry * (b.sin() - k * b.cos());
            self.curve(x1, y1, x2, y2, cx + rx * b.cos(), cy + ry * b.sin());
            a = b;
        }
    }

    fn result(self) -> *mut GArray {
        if self.steps.iter().all(|s| s.op == PATH_MOVE) {
            null_mut()
        } else {
            glib::array_from(&self.steps)
        }
    }
}

// ---- SVG paths ----

fn is_sep(c: u8) -> bool {
    matches!(c, b' ' | b',' | b'\t' | b'\n' | b'\r')
}

fn read_number(t: Text, p: &mut usize) -> Option<f64> {
    let mut s = *p;
    while is_sep(t.at(s)) {
        s += 1;
    }
    let c = t.at(s);
    if !(c.is_ascii_digit() || matches!(c, b'-' | b'+' | b'.')) {
        return None;
    }
    let (v, end) = t.strtod(s);
    if end == s || !v.is_finite() {
        return None;
    }
    *p = end;
    Some(v)
}

/// An arc flag: "0" or "1", maybe without a separator
fn read_flag(t: Text, p: &mut usize) -> Option<bool> {
    let mut s = *p;
    while matches!(t.at(s), b' ' | b',') {
        s += 1;
    }
    let c = t.at(s);
    if c != b'0' && c != b'1' {
        return None;
    }
    *p = s + 1;
    Some(c == b'1')
}

/// SVG arc by its end point (SVG 1.1 appendix F.6)
#[allow(clippy::too_many_arguments)]
fn svg_arc(pen: &mut Pen, rx: f64, ry: f64, rot_deg: f64, large: bool, sweep: bool, x: f64, y: f64) {
    let (x0, y0) = (pen.x, pen.y);
    let mut rx = rx.abs();
    let mut ry = ry.abs();
    if rx < 1e-9 || ry < 1e-9 || (x0 == x && y0 == y) {
        pen.line(x, y);
        return;
    }
    let phi = rot_deg * PI / 180.0;
    let (cp, sp) = (phi.cos(), phi.sin());
    let dx = (x0 - x) / 2.0;
    let dy = (y0 - y) / 2.0;
    let x1 = cp * dx + sp * dy;
    let y1 = -sp * dx + cp * dy;
    let lambda = x1 * x1 / (rx * rx) + y1 * y1 / (ry * ry);
    if lambda > 1.0 {
        rx *= lambda.sqrt();
        ry *= lambda.sqrt();
    }
    let num = rx * rx * ry * ry - rx * rx * y1 * y1 - ry * ry * x1 * x1;
    let den = rx * rx * y1 * y1 + ry * ry * x1 * x1;
    // MAX(num / den, 0) of C: 0 when the quotient is NaN
    let q = num / den;
    let mut coef = if den > 0.0 { (if q > 0.0 { q } else { 0.0 }).sqrt() } else { 0.0 };
    if large == sweep {
        coef = -coef;
    }
    let cx1 = coef * rx * y1 / ry;
    let cy1 = -coef * ry * x1 / rx;
    let cx = cp * cx1 - sp * cy1 + (x0 + x) / 2.0;
    let cy = sp * cx1 + cp * cy1 + (y0 + y) / 2.0;
    let a0 = ((y1 - cy1) / ry).atan2((x1 - cx1) / rx);
    let a1 = ((-y1 - cy1) / ry).atan2((-x1 - cx1) / rx);
    let mut d = a1 - a0;
    if sweep && d < 0.0 {
        d += 2.0 * PI;
    }
    if !sweep && d > 0.0 {
        d -= 2.0 * PI;
    }
    // Drawn unrotated around the centre, then rotated point by point
    let first = pen.steps.len();
    pen.arc(0.0, 0.0, rx, ry, a0, a0 + d, false);
    // arc() started with a line to the start point: drop it
    if pen.steps.len() > first {
        pen.steps.remove(first);
    }
    let (ox, oy) = (pen.ox, pen.oy);
    for st in &mut pen.steps[first..] {
        for k in 0..3 {
            let ux = st.x[k] + ox;
            let uy = st.y[k] + oy;
            st.x[k] = cp * ux - sp * uy + cx - ox;
            st.y[k] = sp * ux + cp * uy + cy - oy;
        }
    }
    pen.x = x;
    pen.y = y;
}

fn svg_path(t: Text, min_x: f64, min_y: f64) -> *mut GArray {
    let mut pen = Pen::new(min_x, min_y);
    let mut p = 0;
    let mut cmd = 0u8;
    let (mut last_cx, mut last_cy) = (0.0, 0.0); // last control point (S, T)
    let mut last_cmd = 0u8;
    while t.at(p) != 0 && pen.steps.len() < MAX_STEPS {
        while is_sep(t.at(p)) {
            p += 1;
        }
        if t.at(p) == 0 {
            break;
        }
        if t.at(p).is_ascii_alphabetic() {
            cmd = t.at(p);
            p += 1;
            if cmd == b'Z' || cmd == b'z' {
                pen.close();
                last_cmd = cmd;
                continue;
            }
        } else if cmd == 0 {
            break;
        }
        let rel = cmd.is_ascii_lowercase();
        let bx = if rel { pen.x } else { 0.0 };
        let by = if rel { pen.y } else { 0.0 };
        let mut v = [0.0f64; 7];
        let read = |n: usize, v: &mut [f64; 7], p: &mut usize| (0..n).all(|i| read_number(t, p).map(|x| v[i] = x).is_some());
        let ok = match cmd.to_ascii_uppercase() {
            b'M' => {
                let ok = read(2, &mut v, &mut p);
                if ok {
                    pen.move_to(bx + v[0], by + v[1]);
                    cmd = if rel { b'l' } else { b'L' }; // further pairs are lines
                }
                ok
            }
            b'L' => {
                let ok = read(2, &mut v, &mut p);
                if ok {
                    pen.line(bx + v[0], by + v[1]);
                }
                ok
            }
            b'H' => {
                let ok = read(1, &mut v, &mut p);
                if ok {
                    pen.line(bx + v[0], pen.y);
                }
                ok
            }
            b'V' => {
                let ok = read(1, &mut v, &mut p);
                if ok {
                    pen.line(pen.x, by + v[0]);
                }
                ok
            }
            b'C' => {
                let ok = read(6, &mut v, &mut p);
                if ok {
                    pen.curve(bx + v[0], by + v[1], bx + v[2], by + v[3], bx + v[4], by + v[5]);
                    last_cx = bx + v[2];
                    last_cy = by + v[3];
                }
                ok
            }
            b'S' => {
                let ok = read(4, &mut v, &mut p);
                if ok {
                    let smooth = matches!(last_cmd, b'C' | b'c' | b'S' | b's');
                    let x1 = if smooth { 2.0 * pen.x - last_cx } else { pen.x };
                    let y1 = if smooth { 2.0 * pen.y - last_cy } else { pen.y };
                    pen.curve(x1, y1, bx + v[0], by + v[1], bx + v[2], by + v[3]);
                    last_cx = bx + v[0];
                    last_cy = by + v[1];
                }
                ok
            }
            b'Q' => {
                let ok = read(4, &mut v, &mut p);
                if ok {
                    pen.quad(bx + v[0], by + v[1], bx + v[2], by + v[3]);
                    last_cx = bx + v[0];
                    last_cy = by + v[1];
                }
                ok
            }
            b'T' => {
                let ok = read(2, &mut v, &mut p);
                if ok {
                    let smooth = matches!(last_cmd, b'Q' | b'q' | b'T' | b't');
                    let qx = if smooth { 2.0 * pen.x - last_cx } else { pen.x };
                    let qy = if smooth { 2.0 * pen.y - last_cy } else { pen.y };
                    pen.quad(qx, qy, bx + v[0], by + v[1]);
                    last_cx = qx;
                    last_cy = qy;
                }
                ok
            }
            b'A' => {
                let r = (|| {
                    let rx = read_number(t, &mut p)?;
                    let ry = read_number(t, &mut p)?;
                    let rot = read_number(t, &mut p)?;
                    let large = read_flag(t, &mut p)?;
                    let sweep = read_flag(t, &mut p)?;
                    let x = read_number(t, &mut p)?;
                    let y = read_number(t, &mut p)?;
                    Some((rx, ry, rot, large, sweep, x, y))
                })();
                match r {
                    Some((rx, ry, rot, large, sweep, x, y)) => {
                        svg_arc(&mut pen, rx, ry, rot, large, sweep, bx + x, by + y);
                        true
                    }
                    None => false,
                }
            }
            _ => false,
        };
        if !ok {
            break;
        }
        last_cmd = cmd;
    }
    pen.result()
}

/// # Safety
/// `d` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_geometry_svg_path(d: *const c_char, min_x: f64, min_y: f64) -> *mut GArray {
    if d.is_null() {
        return null_mut();
    }
    svg_path(Text::of(d), min_x, min_y)
}

/// # Safety
/// `points` is NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_geometry_points(points: *const c_char, min_x: f64, min_y: f64, close: Gboolean) -> *mut GArray {
    if points.is_null() {
        return null_mut();
    }
    let t = Text::of(points);
    let mut pen = Pen::new(min_x, min_y);
    let mut p = 0;
    let mut n = 0u32;
    loop {
        let Some(x) = read_number(t, &mut p) else { break };
        let Some(y) = read_number(t, &mut p) else { break };
        if pen.steps.len() >= MAX_STEPS {
            break;
        }
        if n == 0 {
            pen.move_to(x, y);
        } else {
            pen.line(x, y);
        }
        n += 1;
    }
    if n < 2 {
        return null_mut();
    }
    if close != 0 {
        pen.close();
    }
    glib::array_from(&pen.steps)
}

// ---- Formulas ----

struct Eval<'a> {
    names: Vec<Option<&'a [u8]>>,
    formulas: Vec<Option<Text<'a>>>,
    box_: [f64; 4],
    width: f64,
    height: f64,
    mods: Vec<f64>,
    values: Vec<f64>,
    /// 0 not computed, 1 computing, 2 done
    state: Vec<u8>,
}

impl<'a> Eval<'a> {
    /// # Safety
    /// `g` is an OdpEnhanced with its strings
    unsafe fn new(g: &'a OdpEnhanced) -> Eval<'a> {
        let n = g.n_equations as usize;
        let item = |a: *const *const c_char, i: usize| -> *const c_char { *a.add(i) };
        let names = (0..n).map(|i| glib::cstr(item(g.eq_names, i))).collect();
        let formulas = (0..n).map(|i| Some(item(g.eq_formulas, i)).filter(|p| !p.is_null()).map(|p| Text::of(p))).collect();
        let mut mods = Vec::new();
        if !g.modifiers.is_null() {
            let t = Text::of(g.modifiers);
            let mut p = 0;
            while mods.len() < MAX_MODIFIERS {
                match read_number(t, &mut p) {
                    Some(v) => mods.push(v),
                    None => break,
                }
            }
        }
        Eval { names, formulas, box_: g.box_, width: g.width, height: g.height, mods, values: vec![0.0; n], state: vec![0; n] }
    }

    fn equation(&mut self, i: usize) -> f64 {
        if i >= self.names.len() || self.state[i] == 1 {
            return 0.0; // unknown or a cycle
        }
        if self.state[i] == 0 {
            self.state[i] = 1;
            let t = self.formulas[i].unwrap_or(Text(b"0\0"));
            let mut sub = Expr { t, p: 0, depth: 0 };
            let v = sub.expr(self);
            self.values[i] = if v.is_finite() { v } else { 0.0 };
            self.state[i] = 2;
        }
        self.values[i]
    }

    fn named(&mut self, name: &[u8]) -> f64 {
        match self.names.iter().position(|n| *n == Some(name)) {
            Some(i) => self.equation(i),
            None => 0.0,
        }
    }

    fn constant(&self, id: &[u8]) -> f64 {
        let b = &self.box_;
        match id {
            b"pi" => PI,
            b"left" => b[0],
            b"top" => b[1],
            b"right" => b[0] + b[2],
            b"bottom" => b[1] + b[3],
            b"width" => b[2],
            b"height" => b[3],
            // Logical size: 1/100 mm
            b"logwidth" => self.width * 2540.0 / 72.0,
            b"logheight" => self.height * 2540.0 / 72.0,
            b"hasstroke" | b"hasfill" => 1.0,
            _ => 0.0, // xstretch, ystretch and unknown names
        }
    }
}

/// MIN() and MAX() of C: the second when the comparison fails
fn c_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn c_max(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

fn call(f: &[u8], a: &[f64; 3], n: usize) -> f64 {
    match f {
        b"abs" if n >= 1 => a[0].abs(),
        b"sqrt" if n >= 1 => {
            if a[0] >= 0.0 {
                a[0].sqrt()
            } else {
                0.0
            }
        }
        b"sin" if n >= 1 => a[0].sin(),
        b"cos" if n >= 1 => a[0].cos(),
        b"tan" if n >= 1 => a[0].tan(),
        b"atan" if n >= 1 => a[0].atan(),
        b"atan2" if n >= 2 => a[0].atan2(a[1]),
        b"min" if n >= 2 => c_min(a[0], a[1]),
        b"max" if n >= 2 => c_max(a[0], a[1]),
        b"if" if n >= 3 => {
            if a[0] > 0.0 {
                a[1]
            } else {
                a[2]
            }
        }
        _ => 0.0,
    }
}

struct Expr<'a> {
    t: Text<'a>,
    p: usize,
    depth: c_int,
}

impl Expr<'_> {
    fn c(&self) -> u8 {
        self.t.at(self.p)
    }

    fn skip_spaces(&mut self) {
        while matches!(self.c(), b' ' | b'\t') {
            self.p += 1;
        }
    }

    fn factor(&mut self, ev: &mut Eval) -> f64 {
        self.skip_spaces();
        self.depth += 1;
        if self.depth > MAX_EXPR_DEPTH {
            self.p = self.t.end_from(self.p);
            return 0.0;
        }
        let mut v = 0.0;
        let s = self.p;
        let c = self.c();
        if c == b'-' {
            self.p += 1;
            v = -self.factor(ev);
        } else if c == b'+' {
            self.p += 1;
            v = self.factor(ev);
        } else if c == b'(' {
            self.p += 1;
            v = self.expr(ev);
            self.skip_spaces();
            if self.c() == b')' {
                self.p += 1;
            }
        } else if c == b'?' {
            self.p += 1;
            let name = self.p;
            while self.c().is_ascii_alphanumeric() || self.c() == b'_' {
                self.p += 1;
            }
            v = ev.named(&self.t.0[name..self.p]);
        } else if c == b'$' {
            self.p += 1;
            let (i, end) = self.t.strtoull(self.p);
            if end != self.p {
                self.p = end;
                v = if i < ev.mods.len() as u64 { ev.mods[i as usize] } else { 0.0 };
            }
        } else if c.is_ascii_digit() || c == b'.' {
            let (x, end) = self.t.strtod(s);
            v = x;
            self.p = if end != s { end } else { s + 1 };
        } else if c.is_ascii_alphabetic() {
            while self.c().is_ascii_alphanumeric() {
                self.p += 1;
            }
            let id = &self.t.0[s..self.p];
            self.skip_spaces();
            if self.c() == b'(' {
                self.p += 1;
                let mut args = [0.0; 3];
                let mut n = 0usize;
                loop {
                    let a = self.expr(ev);
                    if n < 3 {
                        args[n] = a;
                    }
                    n += 1;
                    self.skip_spaces();
                    if self.c() == b',' {
                        self.p += 1;
                        continue;
                    }
                    if self.c() == b')' {
                        self.p += 1;
                    }
                    break;
                }
                v = call(id, &args, n.min(3));
            } else {
                v = ev.constant(id);
            }
        } else if c != 0 {
            self.p += 1;
        }
        self.depth -= 1;
        v
    }

    fn term(&mut self, ev: &mut Eval) -> f64 {
        let mut v = self.factor(ev);
        loop {
            self.skip_spaces();
            if self.c() == b'*' {
                self.p += 1;
                v *= self.factor(ev);
            } else if self.c() == b'/' {
                self.p += 1;
                let d = self.factor(ev);
                v = if d != 0.0 { v / d } else { 0.0 };
            } else {
                return v;
            }
        }
    }

    fn expr(&mut self, ev: &mut Eval) -> f64 {
        self.depth += 1;
        if self.depth > MAX_EXPR_DEPTH {
            self.p = self.t.end_from(self.p);
            return 0.0;
        }
        let mut v = self.term(ev);
        loop {
            self.skip_spaces();
            if self.c() == b'+' {
                self.p += 1;
                v += self.term(ev);
            } else if self.c() == b'-' {
                self.p += 1;
                v -= self.term(ev);
            } else {
                break;
            }
        }
        self.depth -= 1;
        v
    }
}

/// # Safety
/// `g` is an OdpEnhanced; `formula` NULL or a C string
#[no_mangle]
pub unsafe extern "C" fn odp_geometry_formula(g: *const OdpEnhanced, formula: *const c_char) -> f64 {
    let mut ev = Eval::new(&*g);
    let t = if formula.is_null() { Text(b"0\0") } else { Text::of(formula) };
    let v = Expr { t, p: 0, depth: 0 }.expr(&mut ev);
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

// ---- Enhanced paths ----

/// Next parameter of a path command: a number, ?equation or $modifier
fn path_param(t: Text, p: &mut usize, ev: &mut Eval) -> Option<f64> {
    let mut s = *p;
    while is_sep(t.at(s)) {
        s += 1;
    }
    if matches!(t.at(s), b'?' | b'$') {
        let start = s;
        s += 1;
        while t.at(s).is_ascii_alphanumeric() || t.at(s) == b'_' {
            s += 1;
        }
        let mut token = t.0[start..s].to_vec();
        token.push(0);
        let v = Expr { t: Text(&token), p: 0, depth: 0 }.factor(ev);
        *p = s;
        return Some(v);
    }
    *p = s;
    read_number(t, p)
}

/// Screen angle (radians) of a point seen from the centre of an ellipse
fn ellipse_angle(cx: f64, cy: f64, rx: f64, ry: f64, x: f64, y: f64) -> f64 {
    ((y - cy) / if ry != 0.0 { ry } else { 1.0 }).atan2((x - cx) / if rx != 0.0 { rx } else { 1.0 })
}

/// # Safety
/// `g` is NULL or an OdpEnhanced with its strings
#[no_mangle]
pub unsafe extern "C" fn odp_geometry_enhanced(g: *const OdpEnhanced) -> *mut GArray {
    let Some(g) = g.as_ref().filter(|g| !g.path.is_null()) else { return null_mut() };
    let mut ev = Eval::new(g);
    let mut pen = Pen::new(g.box_[0], g.box_[1]);
    let t = Text::of(g.path);
    let mut p = 0;
    let mut cmd = 0u8;
    let mut quadrant_x = true; // X / Y alternate
    while t.at(p) != 0 && pen.steps.len() < MAX_STEPS {
        while is_sep(t.at(p)) {
            p += 1;
        }
        if t.at(p) == 0 {
            break;
        }
        if t.at(p).is_ascii_alphabetic() {
            cmd = t.at(p);
            p += 1;
            match cmd {
                b'X' => quadrant_x = true,
                b'Y' => quadrant_x = false,
                b'Z' => pen.close(),
                _ => {}
            }
            if matches!(cmd, b'Z' | b'N' | b'F' | b'S') {
                if cmd == b'N' {
                    pen.has_point = false;
                }
                cmd = 0;
            }
            continue;
        }
        if cmd == 0 {
            break;
        }
        let need = match cmd {
            b'M' | b'L' | b'X' | b'Y' => 2,
            b'C' | b'T' | b'U' => 6,
            b'Q' | b'G' => 4,
            b'A' | b'B' | b'W' | b'V' => 8,
            _ => 0,
        };
        let mut v = [0.0f64; 8];
        let mut ok = need > 0;
        for x in v.iter_mut().take(need) {
            if !ok {
                break;
            }
            match path_param(t, &mut p, &mut ev) {
                Some(n) => *x = n,
                None => ok = false,
            }
        }
        if !ok {
            break;
        }
        match cmd {
            b'M' => {
                pen.move_to(v[0], v[1]);
                cmd = b'L';
            }
            b'L' => pen.line(v[0], v[1]),
            b'C' => pen.curve(v[0], v[1], v[2], v[3], v[4], v[5]),
            b'Q' => pen.quad(v[0], v[1], v[2], v[3]),
            b'T' | b'U' => {
                // Centre, radii, angles in degrees counter-clockwise
                let t0 = v[4];
                let mut t1 = v[5];
                while t1 <= t0 {
                    t1 += 360.0;
                }
                pen.arc(v[0], v[1], v[2], v[3], -t0 * PI / 180.0, -t1 * PI / 180.0, cmd == b'U');
            }
            b'A' | b'B' | b'W' | b'V' => {
                // Bounding box, start and end rays; A, B counter-clockwise
                let cx = (v[0] + v[2]) / 2.0;
                let cy = (v[1] + v[3]) / 2.0;
                let rx = (v[2] - v[0]).abs() / 2.0;
                let ry = (v[3] - v[1]).abs() / 2.0;
                let a0 = ellipse_angle(cx, cy, rx, ry, v[4], v[5]);
                let mut a1 = ellipse_angle(cx, cy, rx, ry, v[6], v[7]);
                if cmd == b'W' || cmd == b'V' {
                    while a1 <= a0 {
                        a1 += 2.0 * PI;
                    }
                } else {
                    while a1 >= a0 {
                        a1 -= 2.0 * PI;
                    }
                }
                pen.arc(cx, cy, rx, ry, a0, a1, cmd == b'B' || cmd == b'V');
            }
            b'X' | b'Y' => {
                let (x0, y0, x, y) = (pen.x, pen.y, v[0], v[1]);
                if quadrant_x {
                    pen.curve(x0 + KAPPA * (x - x0), y0, x, y - KAPPA * (y - y0), x, y);
                } else {
                    pen.curve(x0, y0 + KAPPA * (y - y0), x - KAPPA * (x - x0), y, x, y);
                }
                quadrant_x = !quadrant_x;
            }
            b'G' => {
                // Radii, start and sweep angles in degrees, clockwise
                let a0 = v[2] * PI / 180.0;
                let a1 = (v[2] + v[3]) * PI / 180.0;
                let cx = pen.x - v[0] * a0.cos();
                let cy = pen.y - v[1] * a0.sin();
                pen.arc(cx, cy, v[0], v[1], a0, a1, false);
            }
            _ => {}
        }
    }
    pen.result()
}

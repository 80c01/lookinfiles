//! Terminal screen model (src/terminal/vt_screen.h): parser of xterm
//! output (UTF-8 text, C0 controls, ESC / CSI / OSC sequences) and grid of
//! cells, with a scrollback ring, the alternate screen and the replies the
//! program asks for.

use crate::glib::{self, Gboolean};
use std::collections::VecDeque;
use std::ffi::{c_char, c_int, c_uint, CString};
use std::ptr::null;

pub const VT_ATTR_BOLD: u16 = 1 << 0;
pub const VT_ATTR_DIM: u16 = 1 << 1;
pub const VT_ATTR_ITALIC: u16 = 1 << 2;
pub const VT_ATTR_UNDERLINE: u16 = 1 << 3;
pub const VT_ATTR_INVERSE: u16 = 1 << 5;
pub const VT_ATTR_HIDDEN: u16 = 1 << 6;
pub const VT_ATTR_STRIKE: u16 = 1 << 7;
pub const VT_ATTR_WIDE_TAIL: u16 = 1 << 8;
pub const VT_MODE_APP_CURSOR: c_uint = 1 << 0;
pub const VT_MODE_BRACKETED_PASTE: c_uint = 1 << 1;
pub const VT_MODE_ALT_SCREEN: c_uint = 1 << 2;
pub const VT_MODE_CURSOR_HIDDEN: c_uint = 1 << 3;
pub const VT_MODE_FOCUS_EVENTS: c_uint = 1 << 4;
pub const VT_CHANGE_TITLE: c_uint = 1 << 0;
pub const VT_CHANGE_BELL: c_uint = 1 << 1;

const MAX_PARAMS: usize = 16;
const MAX_STRING: usize = 4096; // OSC text kept (titles)

const COLOR_DEFAULT: u32 = 0;
const fn indexed(i: u32) -> u32 {
    0x0100_0000 | i
}
const fn rgb(r: u32, g: u32, b: u32) -> u32 {
    0x0200_0000 | (r << 16) | (g << 8) | b
}

const ATTR_BOLD: u16 = 1 << 0;
const ATTR_DIM: u16 = 1 << 1;
const ATTR_ITALIC: u16 = 1 << 2;
const ATTR_UNDERLINE: u16 = 1 << 3;
const ATTR_BLINK: u16 = 1 << 4;
const ATTR_INVERSE: u16 = 1 << 5;
const ATTR_HIDDEN: u16 = 1 << 6;
const ATTR_STRIKE: u16 = 1 << 7;
const ATTR_WIDE_TAIL: u16 = 1 << 8; // right half of a double-width character

const MODE_APP_CURSOR: c_uint = 1 << 0;
const MODE_BRACKETED_PASTE: c_uint = 1 << 1;
const MODE_ALT_SCREEN: c_uint = 1 << 2;
const MODE_CURSOR_HIDDEN: c_uint = 1 << 3;
const MODE_FOCUS_EVENTS: c_uint = 1 << 4;

const CHANGE_TITLE: c_uint = 1 << 0;
const CHANGE_BELL: c_uint = 1 << 1;

/// VtCell (vt_screen.h)
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct VtCell {
    ch: u32, // 0: blank
    fg: u32,
    bg: u32,
    attrs: u16,
}

const BLANK: VtCell = VtCell { ch: 0, fg: COLOR_DEFAULT, bg: COLOR_DEFAULT, attrs: 0 };

#[derive(Clone)]
struct Line {
    wrapped: bool,
    cells: Vec<VtCell>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ground,
    Esc,
    EscCharset, // ESC ( x: charset of G0 / G1
    EscHash,    // ESC # x
    Csi,
    Osc,
    String,    // DCS, SOS, PM, APC: ignored up to ST
    StringEsc, // ESC seen in a string: ST if '\' follows
}

#[derive(Clone, Copy, Default)]
struct SavedCursor {
    x: c_int,
    y: c_int,
    pen: VtCell,
    graphics: [bool; 2],
    charset: usize,
    origin: bool,
}

pub struct VtScreen {
    cols: c_int,
    rows: c_int,
    lines: Vec<Line>,         // the screen shown (main or alternate)
    other: Option<Vec<Line>>, // the other one (None until the alternate screen is used)
    alt: bool,

    sb: VecDeque<Line>, // scrollback of the main screen
    sb_cap: usize,
    scrolled: i64,

    x: c_int,
    y: c_int,
    wrap_pending: bool,
    pen: VtCell,
    top: c_int,
    bottom: c_int, // scroll region, inclusive
    autowrap: bool,
    insert: bool,
    origin: bool,
    graphics: [bool; 2], // G0 / G1 hold the DEC line-drawing set
    charset: usize,      // 0: G0, 1: G1 (SO / SI)
    tabs: Vec<bool>,
    modes: c_uint,
    saved: SavedCursor,
    saved_alt: SavedCursor,
    last_char: u32,

    state: State,
    params: [c_int; MAX_PARAMS],
    nparams: usize,
    private: u8, // '?', '>', '=', '<' or 0
    inter: u8,   // intermediate byte or 0
    charset_slot: Option<usize>,
    osc: Vec<u8>,

    utf8_cp: u32,
    utf8_need: u32,

    title: CString,
    reply: Vec<u8>,
    changes: c_uint,
}

extern "C" {
    fn g_unichar_iswide(c: u32) -> Gboolean;
    fn g_unichar_iszerowidth(c: u32) -> Gboolean;
    fn g_unichar_to_utf8(c: u32, outbuf: *mut c_char) -> c_int;
}

fn is_wide(c: u32) -> bool {
    // SAFETY: a GLib table lookup
    unsafe { g_unichar_iswide(c) != 0 }
}

fn is_zero_width(c: u32) -> bool {
    // SAFETY: a GLib table lookup
    unsafe { g_unichar_iszerowidth(c) != 0 }
}

/// g_string_append_unichar()
fn push_char(out: &mut Vec<u8>, c: u32) {
    // SAFETY: GLib writes at most 6 bytes
    let mut buf = [0u8; 8];
    let n = unsafe { g_unichar_to_utf8(c, buf.as_mut_ptr().cast()) } as usize;
    out.extend_from_slice(&buf[..n]);
}

fn line_new(cols: c_int, fill: VtCell) -> Line {
    Line { wrapped: false, cells: vec![fill; cols as usize] }
}

/// A half of a wide character cut off at the end of the cells
fn cut_wide(cell: &VtCell) -> bool {
    cell.attrs & ATTR_WIDE_TAIL == 0 && cell.ch != 0 && is_wide(cell.ch)
}

fn line_resize(mut l: Line, cols: c_int) -> Line {
    let old = l.cells.len() as c_int;
    if old == cols {
        return l;
    }
    l.cells.resize(cols as usize, BLANK);
    if cols > 0 && cols < old && cut_wide(&l.cells[cols as usize - 1]) {
        l.cells[cols as usize - 1] = BLANK; // half of a wide character cut off
    }
    l
}

impl VtScreen {
    fn blank_cell(&self) -> VtCell {
        VtCell { ch: 0, fg: COLOR_DEFAULT, bg: self.pen.bg, attrs: 0 }
    }

    fn new_lines(&self) -> Vec<Line> {
        (0..self.rows).map(|_| line_new(self.cols, BLANK)).collect()
    }

    fn sb_push(&mut self, l: Line) {
        self.scrolled += 1;
        if self.sb_cap == 0 {
            return;
        }
        if self.sb.len() == self.sb_cap {
            self.sb.pop_front();
        }
        self.sb.push_back(l);
    }

    /// Newest scrollback line taken back
    fn sb_pop(&mut self) -> Option<Line> {
        let l = self.sb.pop_back()?;
        self.scrolled -= 1;
        Some(l)
    }

    fn reset_tabs(&mut self) {
        self.tabs = (0..self.cols).map(|i| i >= 8 && i % 8 == 0).collect();
    }

    // ---- Screen operations ----

    fn clamp_cursor(&mut self) {
        self.x = self.x.clamp(0, self.cols - 1);
        self.y = self.y.clamp(0, self.rows - 1);
    }

    fn move_to(&mut self, x: c_int, y: c_int) {
        self.wrap_pending = false;
        self.x = x;
        self.y = y;
        self.clamp_cursor();
    }

    /// Lines top..bottom moved up by n; blank lines enter at the bottom. The
    /// lines leaving the top of the main screen go to the scrollback (keep).
    fn scroll_up(&mut self, top: c_int, bottom: c_int, n: c_int, keep: bool) {
        let n = n.min(bottom - top + 1) as usize;
        let (top, bottom) = (top as usize, bottom as usize);
        let fill = line_new(self.cols, self.blank_cell());
        let gone: Vec<Line> = self.lines.splice(top..top + n, std::iter::empty()).collect();
        self.lines.splice(bottom + 1 - n..bottom + 1 - n, std::iter::repeat(fill).take(n));
        if keep && top == 0 && !self.alt {
            for l in gone {
                self.sb_push(l);
            }
        }
    }

    fn scroll_down(&mut self, top: c_int, bottom: c_int, n: c_int) {
        let n = n.min(bottom - top + 1) as usize;
        let (top, bottom) = (top as usize, bottom as usize);
        let fill = line_new(self.cols, self.blank_cell());
        self.lines.drain(bottom + 1 - n..=bottom);
        self.lines.splice(top..top, std::iter::repeat(fill).take(n));
    }

    fn linefeed(&mut self) {
        self.wrap_pending = false;
        if self.y == self.bottom {
            self.scroll_up(self.top, self.bottom, 1, true);
        } else if self.y < self.rows - 1 {
            self.y += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.wrap_pending = false;
        if self.y == self.top {
            self.scroll_down(self.top, self.bottom, 1);
        } else if self.y > 0 {
            self.y -= 1;
        }
    }

    /// Cells x0..x1 (excluded) of line y blanked with the current background
    fn erase_cells(&mut self, y: c_int, x0: c_int, x1: c_int) {
        let blank = self.blank_cell();
        let l = &mut self.lines[y as usize];
        let len = l.cells.len() as c_int;
        let x0 = x0.clamp(0, len) as usize;
        let x1 = x1.clamp(0, len) as usize;
        for c in &mut l.cells[x0..x1.max(x0)] {
            *c = blank;
        }
        // A wide character cut in half loses both halves
        if x0 > 0 && (x0 as c_int) < len && cut_wide(&l.cells[x0 - 1]) {
            l.cells[x0 - 1] = blank;
        }
        if (x1 as c_int) < len && l.cells[x1].attrs & ATTR_WIDE_TAIL != 0 {
            l.cells[x1] = blank;
        }
        if x1 as c_int >= len {
            l.wrapped = false;
        }
    }

    fn erase_lines(&mut self, y0: c_int, y1: c_int) {
        for y in y0.max(0)..y1.min(self.rows) {
            self.erase_cells(y, 0, self.cols);
        }
    }

    fn put_char(&mut self, mut c: u32) {
        if self.graphics[self.charset] {
            c = dec_graphics(c);
        }
        if is_zero_width(c) {
            return; // combining marks are not composed
        }
        let width = if is_wide(c) { 2 } else { 1 };
        if width > self.cols {
            return;
        }
        if self.wrap_pending && self.autowrap {
            self.lines[self.y as usize].wrapped = true;
            self.x = 0;
            self.linefeed();
        }
        self.wrap_pending = false;
        if width == 2 && self.x == self.cols - 1 {
            if !self.autowrap {
                return;
            }
            self.erase_cells(self.y, self.x, self.cols);
            self.lines[self.y as usize].wrapped = true;
            self.x = 0;
            self.linefeed();
        }
        let blank = self.blank_cell();
        let x = self.x as usize;
        let w = width as usize;
        let l = &mut self.lines[self.y as usize];
        let len = l.cells.len();
        if self.insert {
            let count = len.saturating_sub(x + w);
            l.cells.copy_within(x..x + count, x + w);
        }
        // Overwriting half of a wide character blanks its other half
        if l.cells[x].attrs & ATTR_WIDE_TAIL != 0 && x > 0 {
            l.cells[x - 1] = blank;
        }
        if x + w < len && l.cells[x + w].attrs & ATTR_WIDE_TAIL != 0 {
            l.cells[x + w] = blank;
        }
        let mut cell = self.pen;
        cell.ch = c;
        cell.attrs &= !ATTR_WIDE_TAIL;
        l.cells[x] = cell;
        if width == 2 {
            cell.ch = 0;
            cell.attrs |= ATTR_WIDE_TAIL;
            l.cells[x + 1] = cell;
        }
        self.last_char = c;
        self.x += width;
        if self.x >= self.cols {
            self.x = self.cols - 1;
            self.wrap_pending = self.autowrap;
        }
    }

    fn save_cursor(&self) -> SavedCursor {
        SavedCursor { x: self.x, y: self.y, pen: self.pen, graphics: self.graphics, charset: self.charset, origin: self.origin }
    }

    fn restore_cursor(&mut self, from: SavedCursor) {
        self.pen = from.pen;
        self.graphics = from.graphics;
        self.charset = from.charset;
        self.origin = from.origin;
        self.move_to(from.x, from.y);
    }

    fn set_alt_screen(&mut self, on: bool) {
        if on == self.alt {
            return;
        }
        let other = self.other.take().unwrap_or_else(|| self.new_lines());
        self.other = Some(std::mem::replace(&mut self.lines, other));
        self.alt = on;
        if on {
            self.modes |= MODE_ALT_SCREEN;
            self.erase_lines(0, self.rows);
        } else {
            self.modes &= !MODE_ALT_SCREEN;
        }
        self.top = 0;
        self.bottom = self.rows - 1;
    }

    fn full_reset(&mut self) {
        self.set_alt_screen(false);
        self.pen = BLANK;
        self.autowrap = true;
        self.insert = false;
        self.origin = false;
        self.graphics = [false; 2];
        self.charset = 0;
        self.modes = 0;
        self.top = 0;
        self.bottom = self.rows - 1;
        self.erase_lines(0, self.rows);
        self.sb.clear();
        self.reset_tabs();
        self.move_to(0, 0);
        self.saved = self.save_cursor();
        self.saved_alt = self.save_cursor();
    }

    // ---- Sequences ----

    /// Parameter i, def when missing or 0
    fn param(&self, i: usize, def: c_int) -> c_int {
        if i < self.nparams && self.params[i] > 0 {
            self.params[i]
        } else {
            def
        }
    }

    /// 38;5;n or 38;2;r;g;b (i points at 38 / 48)
    fn sgr_color(&self, i: &mut usize) -> u32 {
        let k = *i + 1;
        let p = |j: usize| self.params[j].clamp(0, 255) as u32;
        if k < self.nparams && self.params[k] == 5 && k + 1 < self.nparams {
            *i = k + 1;
            return indexed(p(k + 1));
        }
        if k < self.nparams && self.params[k] == 2 && k + 3 < self.nparams {
            *i = k + 3;
            return rgb(p(k + 1), p(k + 2), p(k + 3));
        }
        *i = self.nparams;
        COLOR_DEFAULT
    }

    fn do_sgr(&mut self) {
        if self.nparams == 0 {
            self.nparams = 1;
            self.params[0] = 0;
        }
        let mut i = 0;
        while i < self.nparams {
            let p = self.params[i];
            let a = &mut self.pen.attrs;
            match p {
                0 => {
                    *a = 0;
                    self.pen.fg = COLOR_DEFAULT;
                    self.pen.bg = COLOR_DEFAULT;
                }
                1 => *a |= ATTR_BOLD,
                2 => *a |= ATTR_DIM,
                3 => *a |= ATTR_ITALIC,
                4 | 21 => *a |= ATTR_UNDERLINE,
                5 | 6 => *a |= ATTR_BLINK,
                7 => *a |= ATTR_INVERSE,
                8 => *a |= ATTR_HIDDEN,
                9 => *a |= ATTR_STRIKE,
                22 => *a &= !(ATTR_BOLD | ATTR_DIM),
                23 => *a &= !ATTR_ITALIC,
                24 => *a &= !ATTR_UNDERLINE,
                25 => *a &= !ATTR_BLINK,
                27 => *a &= !ATTR_INVERSE,
                28 => *a &= !ATTR_HIDDEN,
                29 => *a &= !ATTR_STRIKE,
                38 => self.pen.fg = self.sgr_color(&mut i),
                39 => self.pen.fg = COLOR_DEFAULT,
                48 => self.pen.bg = self.sgr_color(&mut i),
                49 => self.pen.bg = COLOR_DEFAULT,
                30..=37 => self.pen.fg = indexed((p - 30) as u32),
                40..=47 => self.pen.bg = indexed((p - 40) as u32),
                90..=97 => self.pen.fg = indexed((p - 90 + 8) as u32),
                100..=107 => self.pen.bg = indexed((p - 100 + 8) as u32),
                _ => {}
            }
            i += 1;
        }
    }

    fn set_mode(&mut self, on: bool) {
        let flag = |modes: c_uint, bit: c_uint, set: bool| if set { modes | bit } else { modes & !bit };
        for i in 0..self.nparams.max(1) {
            let p = if i < self.nparams { self.params[i] } else { 0 };
            if self.private == 0 {
                if p == 4 {
                    self.insert = on;
                }
                continue;
            }
            if self.private_is(b'?') {
                match p {
                    1 => self.modes = flag(self.modes, MODE_APP_CURSOR, on),
                    6 => {
                        self.origin = on;
                        self.move_to(0, if on { self.top } else { 0 });
                    }
                    7 => self.autowrap = on,
                    25 => self.modes = flag(self.modes, MODE_CURSOR_HIDDEN, !on),
                    47 | 1047 => self.set_alt_screen(on),
                    1048 => {
                        if on {
                            self.saved = self.save_cursor();
                        } else {
                            self.restore_cursor(self.saved);
                        }
                    }
                    1049 => {
                        if on {
                            self.saved_alt = self.save_cursor();
                            self.set_alt_screen(true);
                        } else {
                            self.set_alt_screen(false);
                            self.restore_cursor(self.saved_alt);
                        }
                    }
                    1004 => self.modes = flag(self.modes, MODE_FOCUS_EVENTS, on),
                    2004 => self.modes = flag(self.modes, MODE_BRACKETED_PASTE, on),
                    _ => {} // mouse reporting, win32-input-mode...: not supported
                }
            }
        }
    }

    fn private_is(&self, c: u8) -> bool {
        self.private == c
    }

    /// Cells of line y moved by n from x (right when insert), the gap blanked
    fn shift_cells(&mut self, n: c_int, insert: bool) {
        let n = n.min(self.cols - self.x);
        let (x, cols, nn) = (self.x as usize, self.cols as usize, n as usize);
        let cells = &mut self.lines[self.y as usize].cells;
        if insert {
            cells.copy_within(x..cols - nn, x + nn);
            self.erase_cells(self.y, self.x, self.x + n);
        } else {
            cells.copy_within(x + nn..cols, x);
            self.erase_cells(self.y, self.cols - n, self.cols);
        }
        self.wrap_pending = false;
    }

    fn do_csi(&mut self, fin: u8) {
        let n = self.param(0, 1);
        if self.inter != 0 {
            return; // DECSCUSR (cursor shape), DECSTR...: ignored
        }
        if self.private != 0 && !matches!(fin, b'h' | b'l' | b'c' | b'n') {
            return;
        }
        let origin_top = if self.origin { self.top } else { 0 };
        match fin {
            b'A' => self.move_to(self.x, (self.y - n).max(if self.y >= self.top { self.top } else { 0 })),
            b'B' | b'e' => self.move_to(self.x, (self.y + n).min(if self.y <= self.bottom { self.bottom } else { self.rows - 1 })),
            b'C' | b'a' => self.move_to(self.x + n, self.y),
            b'D' => self.move_to(self.x - n, self.y),
            b'E' => self.move_to(0, (self.y + n).min(self.bottom)),
            b'F' => self.move_to(0, (self.y - n).max(self.top)),
            b'G' | b'`' => self.move_to(n - 1, self.y),
            b'd' => self.move_to(self.x, origin_top + n - 1),
            b'H' | b'f' => self.move_to(self.param(1, 1) - 1, origin_top + n - 1),
            b'J' => match self.param(0, 0) {
                0 => {
                    self.erase_cells(self.y, self.x, self.cols);
                    self.erase_lines(self.y + 1, self.rows);
                }
                1 => {
                    self.erase_lines(0, self.y);
                    self.erase_cells(self.y, 0, self.x + 1);
                }
                2 => self.erase_lines(0, self.rows),
                3 => self.sb.clear(),
                _ => {}
            },
            b'K' => match self.param(0, 0) {
                0 => self.erase_cells(self.y, self.x, self.cols),
                1 => self.erase_cells(self.y, 0, self.x + 1),
                2 => self.erase_cells(self.y, 0, self.cols),
                _ => {}
            },
            b'X' => {
                self.erase_cells(self.y, self.x, self.x + n);
                self.wrap_pending = false;
            }
            b'L' | b'M' => {
                if self.y >= self.top && self.y <= self.bottom {
                    if fin == b'L' {
                        self.scroll_down(self.y, self.bottom, n);
                    } else {
                        self.scroll_up(self.y, self.bottom, n, false); // deleted: not to the scrollback
                    }
                    self.x = 0;
                    self.wrap_pending = false;
                }
            }
            b'@' => self.shift_cells(n, true),
            b'P' => self.shift_cells(n, false),
            b'S' => self.scroll_up(self.top, self.bottom, n, true),
            b'T' => self.scroll_down(self.top, self.bottom, n),
            b'b' => {
                for _ in 0..n.min(65535) {
                    if self.last_char == 0 {
                        break;
                    }
                    self.put_char(self.last_char);
                }
            }
            b'm' => self.do_sgr(),
            b'r' => {
                let top = self.param(0, 1) - 1;
                let bottom = self.param(1, self.rows) - 1;
                if top < bottom && bottom < self.rows {
                    self.top = top;
                    self.bottom = bottom;
                    self.move_to(0, if self.origin { self.top } else { 0 });
                }
            }
            b's' => self.saved = self.save_cursor(),
            b'u' => self.restore_cursor(self.saved),
            b'h' => self.set_mode(true),
            b'l' => self.set_mode(false),
            b'g' => match self.param(0, 0) {
                0 => self.tabs[self.x as usize] = false,
                3 => self.tabs.iter_mut().for_each(|t| *t = false),
                _ => {}
            },
            b'I' | b'Z' => {
                for _ in 0..n {
                    let mut x = self.x;
                    if fin == b'I' {
                        loop {
                            x += 1;
                            if !(x < self.cols - 1 && !self.tabs[x as usize]) {
                                break;
                            }
                        }
                    } else {
                        loop {
                            x -= 1;
                            if !(x > 0 && !self.tabs[x as usize]) {
                                break;
                            }
                        }
                    }
                    self.move_to(x, self.y);
                }
            }
            b'n' => {
                if self.private == 0 && self.param(0, 0) == 5 {
                    self.reply.extend_from_slice(b"\x1b[0n");
                } else if self.param(0, 0) == 6 {
                    let row = self.y + 1 - origin_top;
                    let q = if self.private_is(b'?') { "?" } else { "" };
                    self.reply.extend_from_slice(format!("\x1b[{q}{row};{}R", self.x + 1).as_bytes());
                }
            }
            b'c' => {
                if self.param(0, 0) != 0 {
                    return;
                }
                if self.private == 0 {
                    self.reply.extend_from_slice(b"\x1b[?62;22c"); // VT220 with ANSI colour
                } else if self.private_is(b'>') {
                    self.reply.extend_from_slice(b"\x1b[>1;10;0c");
                }
            }
            _ => {}
        }
    }

    fn do_osc(&mut self) {
        let text = glib::until_nul(&self.osc);
        let Some(semi) = text.iter().position(|&c| c == b';') else {
            return;
        };
        let code = atoi(text);
        if code == 0 || code == 2 {
            let title = &text[semi + 1..];
            if self.title.as_bytes() != title {
                self.title = CString::new(glib::make_valid(title)).unwrap_or_default();
                self.changes |= CHANGE_TITLE;
            }
        }
    }

    fn do_esc(&mut self, c: u32) {
        self.state = State::Ground;
        let Ok(c) = u8::try_from(c) else {
            return;
        };
        match c {
            b'[' => {
                self.state = State::Csi;
                self.nparams = 0;
                self.private = 0;
                self.inter = 0;
                self.params = [0; MAX_PARAMS];
            }
            b']' => {
                self.state = State::Osc;
                self.osc.clear();
            }
            b'P' | b'X' | b'^' | b'_' => self.state = State::String,
            b'(' | b')' => {
                self.charset_slot = Some(if c == b'(' { 0 } else { 1 });
                self.state = State::EscCharset;
            }
            b'*' | b'+' | b'-' | b'.' | b'/' => {
                self.charset_slot = None; // G2 / G3: not used
                self.state = State::EscCharset;
            }
            b'#' => self.state = State::EscHash,
            b'7' => self.saved = self.save_cursor(),
            b'8' => self.restore_cursor(self.saved),
            b'D' => self.linefeed(),
            b'E' => {
                self.x = 0;
                self.linefeed();
            }
            b'M' => self.reverse_index(),
            b'H' => self.tabs[self.x as usize] = true,
            b'c' => self.full_reset(),
            _ => {} // ESC = / ESC > (keypad modes), ESC \ ...
        }
    }

    fn csi_byte(&mut self, c: u32) {
        match c {
            0x30..=0x39 => {
                if self.nparams == 0 {
                    self.nparams = 1;
                }
                let p = &mut self.params[self.nparams - 1];
                if *p < 100_000 {
                    *p = *p * 10 + (c - 0x30) as c_int;
                }
            }
            0x3a | 0x3b => {
                if self.nparams == 0 {
                    self.nparams = 1;
                }
                if self.nparams < MAX_PARAMS {
                    self.nparams += 1;
                }
            }
            0x3c..=0x3f => self.private = c as u8,
            0x20..=0x2f => self.inter = c as u8,
            0x40..=0x7e => {
                self.do_csi(c as u8);
                self.state = State::Ground;
            }
            _ => self.state = State::Ground, // malformed
        }
    }

    fn control(&mut self, c: u32) {
        match c {
            0x07 => self.changes |= CHANGE_BELL,
            0x08 => {
                if self.x > 0 {
                    self.x -= 1;
                }
                self.wrap_pending = false;
            }
            0x09 => {
                let mut x = self.x;
                loop {
                    x += 1;
                    if !(x < self.cols - 1 && !self.tabs[x as usize]) {
                        break;
                    }
                }
                self.move_to(x, self.y);
            }
            0x0a..=0x0c => self.linefeed(),
            0x0d => {
                self.x = 0;
                self.wrap_pending = false;
            }
            0x0e => self.charset = 1,
            0x0f => self.charset = 0,
            _ => {}
        }
    }

    fn process(&mut self, c: u32) {
        // Strings run up to BEL (OSC) or ST
        match self.state {
            State::Osc => {
                if c == 0x07 {
                    self.do_osc();
                    self.state = State::Ground;
                } else if c == 0x1b {
                    self.state = State::StringEsc;
                    self.osc.push(0); // marks an OSC ending
                } else if self.osc.len() < MAX_STRING {
                    push_char(&mut self.osc, c);
                }
                return;
            }
            State::String => {
                if c == 0x1b {
                    self.state = State::StringEsc;
                    self.osc.clear();
                } else if c == 0x07 {
                    self.state = State::Ground;
                }
                return;
            }
            State::StringEsc => {
                if self.osc.last() == Some(&0) {
                    self.osc.pop();
                    self.do_osc();
                }
                self.state = State::Ground;
                if c != u32::from(b'\\') {
                    if c == 0x1b {
                        self.state = State::Esc;
                    } else {
                        self.process(c);
                    }
                }
                return;
            }
            _ => {}
        }
        if c == 0x18 || c == 0x1a {
            self.state = State::Ground; // CAN / SUB cancel a sequence
            return;
        }
        if c == 0x1b {
            self.state = State::Esc;
            return;
        }
        if c < 0x20 || c == 0x7f {
            if c != 0x7f {
                self.control(c); // also inside sequences, as xterm does
            }
            return;
        }
        match self.state {
            State::Ground => {
                if !(0x80..0xa0).contains(&c) {
                    self.put_char(c); // (C1 controls written as UTF-8 dropped)
                }
            }
            State::Esc => self.do_esc(c),
            State::EscCharset => {
                if let Some(slot) = self.charset_slot {
                    self.graphics[slot] = c == u32::from(b'0');
                }
                self.state = State::Ground;
            }
            State::Csi => self.csi_byte(c),
            _ => self.state = State::Ground,
        }
    }
}

/// atoi() as glibc does it: (int) strtol(s, NULL, 10)
fn atoi(s: &[u8]) -> c_int {
    let mut i = s.iter().position(|&c| !matches!(c, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')).unwrap_or(s.len());
    let neg = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let mut v: i64 = 0;
    let mut overflow = false;
    while let Some(&d) = s.get(i).filter(|d| d.is_ascii_digit()) {
        match v.checked_mul(10).and_then(|v| v.checked_add(i64::from(d - b'0'))) {
            Some(n) => v = n,
            None => overflow = true,
        }
        i += 1;
    }
    let v = match (overflow, neg) {
        (true, false) => i64::MAX,
        (true, true) => i64::MIN,
        (false, true) => -v,
        (false, false) => v,
    };
    v as c_int
}

/// DEC special graphics, 0x60-0x7e: diamond, checkerboard, ..., box drawing
fn dec_graphics(c: u32) -> u32 {
    const MAP: [u32; 31] = [
        0x25c6, 0x2592, 0x2409, 0x240c, 0x240d, 0x240a, 0x00b0, 0x00b1, 0x2424, 0x240b, 0x2518, 0x2510, 0x250c, 0x2514, 0x253c, 0x23ba, 0x23bb, 0x2500, 0x23bc, 0x23bd, 0x251c, 0x2524,
        0x2534, 0x252c, 0x2502, 0x2264, 0x2265, 0x03c0, 0x2260, 0x00a3, 0x00b7,
    ];
    if (0x60..=0x7e).contains(&c) {
        MAP[(c - 0x60) as usize]
    } else {
        c
    }
}

/// g_unichar_validate()
fn valid_char(c: u32) -> bool {
    c < 0xd800 || (0xe000..0x110000).contains(&c)
}

/// # Safety
/// `s` is a VtScreen; `data` holds len bytes.
pub unsafe extern "C" fn vt_screen_feed(s: *mut VtScreen, data: *const c_char, len: usize) -> c_uint {
    let s = &mut *s;
    s.changes = 0;
    let bytes = if len == 0 { &[][..] } else { std::slice::from_raw_parts(data.cast::<u8>(), len) };
    for &b in bytes {
        if s.utf8_need > 0 {
            if b & 0xc0 == 0x80 {
                s.utf8_cp = (s.utf8_cp << 6) | u32::from(b & 0x3f);
                s.utf8_need -= 1;
                if s.utf8_need == 0 {
                    let c = s.utf8_cp;
                    s.process(if valid_char(c) { c } else { 0xfffd });
                }
                continue;
            }
            s.utf8_need = 0;
            s.process(0xfffd); // truncated sequence; b is read again below
        }
        if b < 0x80 {
            s.process(u32::from(b));
        } else if b & 0xe0 == 0xc0 {
            s.utf8_cp = u32::from(b & 0x1f);
            s.utf8_need = 1;
        } else if b & 0xf0 == 0xe0 {
            s.utf8_cp = u32::from(b & 0x0f);
            s.utf8_need = 2;
        } else if b & 0xf8 == 0xf0 {
            s.utf8_cp = u32::from(b & 0x07);
            s.utf8_need = 3;
        } else {
            s.process(0xfffd);
        }
    }
    s.changes
}

// ---- Life cycle, size, queries ----

pub extern "C" fn vt_screen_new(cols: c_int, rows: c_int, max_scrollback: c_int) -> *mut VtScreen {
    let sb_cap = max_scrollback.max(0) as usize;
    let mut s = VtScreen {
        cols: cols.max(1),
        rows: rows.max(1),
        lines: Vec::new(),
        other: None,
        alt: false,
        sb: VecDeque::new(),
        sb_cap,
        scrolled: 0,
        x: 0,
        y: 0,
        wrap_pending: false,
        pen: BLANK,
        top: 0,
        bottom: 0,
        autowrap: false,
        insert: false,
        origin: false,
        graphics: [false; 2],
        charset: 0,
        tabs: Vec::new(),
        modes: 0,
        saved: SavedCursor::default(),
        saved_alt: SavedCursor::default(),
        last_char: 0,
        state: State::Ground,
        params: [0; MAX_PARAMS],
        nparams: 0,
        private: 0,
        inter: 0,
        charset_slot: None,
        osc: Vec::new(),
        utf8_cp: 0,
        utf8_need: 0,
        title: CString::default(),
        reply: Vec::new(),
        changes: 0,
    };
    s.lines = s.new_lines();
    s.full_reset();
    Box::into_raw(Box::new(s))
}

/// # Safety
/// `s` is NULL or a VtScreen.
pub unsafe extern "C" fn vt_screen_free(s: *mut VtScreen) {
    if !s.is_null() {
        drop(Box::from_raw(s));
    }
}

impl VtScreen {
    /// Lines of one screen to rows x cols; main: lines move to and from the
    /// scrollback, keeping *cy on its line
    fn resize_lines(&mut self, lines: Option<Vec<Line>>, cols: c_int, rows: c_int, main: bool, cy: &mut c_int) -> Option<Vec<Line>> {
        let lines = lines?;
        let mut out: Vec<Line> = Vec::with_capacity(rows as usize);
        let drop_top = (*cy + 1 - rows).max(0);
        for (i, l) in lines.into_iter().enumerate() {
            if (i as c_int) < drop_top {
                if main {
                    self.sb_push(l);
                }
            } else if (out.len() as c_int) < rows {
                out.push(line_resize(l, cols));
            }
        }
        *cy -= drop_top;
        // Growing: the main screen takes its lines back from the scrollback
        while main && (out.len() as c_int) < rows && drop_top == 0 {
            let Some(l) = self.sb_pop() else {
                break;
            };
            out.insert(0, line_resize(l, cols));
            *cy += 1;
        }
        while (out.len() as c_int) < rows {
            out.push(line_new(cols, BLANK));
        }
        Some(out)
    }
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_resize(s: *mut VtScreen, cols: c_int, rows: c_int) {
    let s = &mut *s;
    let cols = cols.max(1);
    let rows = rows.max(1);
    if cols == s.cols && rows == s.rows {
        return;
    }
    let shown = Some(std::mem::take(&mut s.lines));
    let other = s.other.take();
    let (main_lines, alt_lines) = if s.alt { (other, shown) } else { (shown, other) };
    let mut main_y = if s.alt { s.saved_alt.y } else { s.y };
    let mut alt_y = if s.alt { s.y } else { 0 };
    let main_lines = s.resize_lines(main_lines, cols, rows, true, &mut main_y);
    let alt_lines = s.resize_lines(alt_lines, cols, rows, false, &mut alt_y);
    s.cols = cols;
    s.rows = rows;
    if s.alt {
        s.lines = alt_lines.unwrap_or_default();
        s.other = main_lines;
        s.y = alt_y;
        s.saved_alt.y = main_y.clamp(0, rows - 1);
    } else {
        s.lines = main_lines.unwrap_or_default();
        s.other = alt_lines;
        s.y = main_y;
    }
    s.top = 0;
    s.bottom = rows - 1;
    s.wrap_pending = false;
    s.reset_tabs();
    s.clamp_cursor();
    s.saved.x = s.saved.x.clamp(0, cols - 1);
    s.saved.y = s.saved.y.clamp(0, rows - 1);
    s.saved_alt.x = s.saved_alt.x.clamp(0, cols - 1);
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_cols(s: *const VtScreen) -> c_int {
    (*s).cols
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_rows(s: *const VtScreen) -> c_int {
    (*s).rows
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_scrollback(s: *const VtScreen) -> c_int {
    if (*s).alt {
        0
    } else {
        (*s).sb.len() as c_int
    }
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_scrolled(s: *const VtScreen) -> i64 {
    (*s).scrolled
}

fn get_line(s: &VtScreen, row: c_int) -> Option<&Line> {
    if row >= 0 {
        return s.lines.get(row as usize).filter(|_| row < s.rows);
    }
    if s.alt || row.unsigned_abs() as usize > s.sb.len() {
        return None;
    }
    s.sb.get((s.sb.len() as c_int + row) as usize)
}

/// # Safety
/// `s` is a VtScreen; `len` NULL or an int location.
pub unsafe extern "C" fn vt_screen_line(s: *const VtScreen, row: c_int, len: *mut c_int) -> *const VtCell {
    let l = get_line(&*s, row);
    if !len.is_null() {
        *len = l.map_or(0, |l| l.cells.len() as c_int);
    }
    l.map_or(null(), |l| l.cells.as_ptr())
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_line_wrapped(s: *const VtScreen, row: c_int) -> Gboolean {
    get_line(&*s, row).is_some_and(|l| l.wrapped) as Gboolean
}

/// # Safety
/// `s` is a VtScreen; `row` and `col` NULL or int locations.
pub unsafe extern "C" fn vt_screen_cursor(s: *const VtScreen, row: *mut c_int, col: *mut c_int) {
    if !row.is_null() {
        *row = (*s).y;
    }
    if !col.is_null() {
        *col = (*s).x;
    }
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_modes(s: *const VtScreen) -> c_uint {
    (*s).modes
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_title(s: *const VtScreen) -> *const c_char {
    (*s).title.as_ptr()
}

/// # Safety
/// `s` is a VtScreen; `len` NULL or a size location.
pub unsafe extern "C" fn vt_screen_take_reply(s: *mut VtScreen, len: *mut usize) -> *mut c_char {
    let s = &mut *s;
    if !len.is_null() {
        *len = s.reply.len();
    }
    if s.reply.is_empty() {
        return std::ptr::null_mut();
    }
    let out = glib::strdup(&s.reply);
    s.reply.clear();
    out
}

/// # Safety
/// `s` is a VtScreen.
pub unsafe extern "C" fn vt_screen_text(s: *const VtScreen, row0: c_int, col0: c_int, row1: c_int, col1: c_int) -> *mut c_char {
    let s = &*s;
    let mut out = Vec::new();
    for row in row0..=row1 {
        let line = get_line(s, row);
        let len = line.map_or(0, |l| l.cells.len() as c_int);
        let from = if row == row0 { col0.max(0) } else { 0 };
        let to = if row == row1 { col1.min(len) } else { len };
        let line_start = out.len();
        if let Some(l) = line {
            for cell in l.cells.iter().take(to.max(0) as usize).skip(from as usize) {
                if cell.attrs & ATTR_WIDE_TAIL == 0 {
                    push_char(&mut out, if cell.ch != 0 { cell.ch } else { u32::from(b' ') });
                }
            }
        }
        let wrapped = line.is_some_and(|l| l.wrapped) && to >= len;
        if !wrapped {
            while out.len() > line_start && out.last() == Some(&b' ') {
                out.pop();
            }
            if row < row1 {
                out.push(b'\n');
            }
        }
    }
    glib::strdup(&out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn atoi_graphics_validity() {
        assert_eq!((atoi(b"2;title"), atoi(b"  -7x"), atoi(b"abc")), (2, -7, 0));
        assert_eq!((atoi(b"99999999999999999999"), atoi(b"4294967298")), (-1, 2));
        assert_eq!((dec_graphics(0x71), dec_graphics(0x41)), (0x2500, 0x41));
        assert!(!valid_char(0xd800) && !valid_char(0x110000) && valid_char(0x10ffff));
    }
}

//! Org-mode tables: alignment, cell navigation, row and column editing
//! (src/org/org_table.h)

use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use std::ffi::{c_char, c_int};

/// OrgPos (org_doc.h)
#[repr(C)]
pub struct OrgPos {
    line: c_int,
    col: c_int,
}

extern "C" {
    fn org_line(lines: *mut GPtrArray, i: c_int) -> *const c_char;
    fn org_utf8_width(s: *const c_char) -> c_int;
    fn org_col_to_byte(s: *const c_char, col: c_int) -> c_int;
    fn org_byte_to_col(s: *const c_char, byte: c_int) -> c_int;
    fn g_ptr_array_remove_index(array: *mut GPtrArray, index: u32) -> *mut std::ffi::c_void;
    fn g_ptr_array_insert(array: *mut GPtrArray, index: c_int, data: *mut std::ffi::c_void);
}

fn width(s: &[u8]) -> c_int {
    let c = glib::cstring(s);
    // SAFETY: a C string
    unsafe { org_utf8_width(c.as_ptr()) }
}

/// A row: its cells (trimmed), None for a rule
type Row = Option<Vec<Vec<u8>>>;

struct Table {
    indent: Vec<u8>,
    rows: Vec<Row>,
    ncols: usize,
    /// First line of the table
    start: c_int,
}

fn skip_indent(line: &[u8]) -> usize {
    line.iter().take_while(|&&c| c == b' ' || c == b'\t').count()
}

fn is_line(line: &[u8]) -> bool {
    line.get(skip_indent(line)) == Some(&b'|')
}

/// # Safety
/// `line` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn org_table_is_line(line: *const c_char) -> Gboolean {
    cstr(line).is_some_and(is_line) as Gboolean
}

unsafe fn line_at<'a>(lines: *mut GPtrArray, i: c_int) -> &'a [u8] {
    cstr(org_line(lines, i)).unwrap_or_default()
}

/// # Safety
/// `lines` is an array of C strings; `start` and `end` NULL or locations.
#[no_mangle]
pub unsafe extern "C" fn org_table_bounds(lines: *mut GPtrArray, line: c_int, start: *mut c_int, end: *mut c_int) -> Gboolean {
    if !is_line(line_at(lines, line)) {
        return 0;
    }
    let (mut s, mut e) = (line, line + 1);
    while s > 0 && is_line(line_at(lines, s - 1)) {
        s -= 1;
    }
    while e < (*lines).len as c_int && is_line(line_at(lines, e)) {
        e += 1;
    }
    if !start.is_null() {
        *start = s;
    }
    if !end.is_null() {
        *end = e;
    }
    1
}

/// Offset of the text after the indentation and the leading '|'
fn body_offset(line: &[u8]) -> usize {
    let i = skip_indent(line);
    if line.get(i) == Some(&b'|') {
        i + 1
    } else {
        i
    }
}

fn row_parse(line: &[u8]) -> Row {
    let b = &line[body_offset(line)..];
    if b.first() == Some(&b'-') {
        return None;
    }
    if b.is_empty() {
        return Some(Vec::new());
    }
    let mut parts: Vec<&[u8]> = b.split(|&c| c == b'|').collect();
    // "| a | b |": the text after the last '|' is not a cell when blank
    if parts.len() > 1 && glib::strip(parts[parts.len() - 1]).is_empty() {
        parts.pop();
    }
    Some(parts.into_iter().map(|p| glib::strip(p).to_vec()).collect())
}

unsafe fn table_parse(lines: *mut GPtrArray, start: c_int, end: c_int) -> Table {
    let first = line_at(lines, start);
    let mut rows: Vec<Row> = (start..end).map(|i| row_parse(line_at(lines, i))).collect();
    let ncols = rows.iter().flatten().map(Vec::len).max().unwrap_or(0).max(1);
    for cells in rows.iter_mut().flatten() {
        cells.resize(ncols.max(cells.len()), Vec::new());
    }
    Table { indent: first[..skip_indent(first)].to_vec(), rows, ncols, start }
}

impl Table {
    fn cell(&self, r: usize, c: usize) -> &[u8] {
        match &self.rows[r] {
            Some(cells) if c < cells.len() => &cells[c],
            _ => b"",
        }
    }

    /// Column widths and alignment (numbers right-aligned)
    fn layout(&self) -> (Vec<c_int>, Vec<bool>) {
        let mut widths = Vec::with_capacity(self.ncols);
        let mut right = Vec::with_capacity(self.ncols);
        for c in 0..self.ncols {
            let (mut w, mut nonempty, mut numbers) = (1, 0, 0);
            for r in 0..self.rows.len() {
                let s = self.cell(r, c);
                w = w.max(width(s));
                if !s.is_empty() {
                    nonempty += 1;
                    if is_number(s) {
                        numbers += 1;
                    }
                }
            }
            widths.push(w);
            right.push(nonempty > 0 && numbers * 2 > nonempty);
        }
        (widths, right)
    }

    /// Column where the text of cell c of row r starts
    fn cell_col(&self, widths: &[c_int], right: &[bool], r: usize, c: usize) -> c_int {
        let mut col = width(&self.indent) + 2;
        for w in &widths[..c] {
            col += w + 3;
        }
        if right[c] {
            col += widths[c] - width(self.cell(r, c));
        }
        col
    }

    /// Write the aligned table back over its old lines
    unsafe fn write(&self, lines: *mut GPtrArray, old_end: c_int, widths: &[c_int], right: &[bool]) {
        for i in (self.start..old_end).rev() {
            g_ptr_array_remove_index(lines, i as u32);
        }
        for (r, row) in self.rows.iter().enumerate() {
            let mut out = self.indent.clone();
            out.push(b'|');
            for c in 0..self.ncols {
                if row.is_none() {
                    out.extend(std::iter::repeat(b'-').take((widths[c] + 2).max(0) as usize));
                    out.push(if c == self.ncols - 1 { b'|' } else { b'+' });
                    continue;
                }
                let s = self.cell(r, c);
                let pad = std::iter::repeat(b' ').take((widths[c] - width(s)).max(0) as usize);
                out.push(b' ');
                if right[c] {
                    out.extend(pad.clone());
                }
                out.extend_from_slice(s);
                if !right[c] {
                    out.extend(pad);
                }
                out.extend_from_slice(b" |");
            }
            g_ptr_array_insert(lines, self.start + r as c_int, strdup(&out).cast());
        }
    }
}

fn is_number(s: &[u8]) -> bool {
    let s = match s.first() {
        Some(b'-') | Some(b'+') => &s[1..],
        _ => s,
    };
    s.iter().all(|&c| c.is_ascii_digit() || b".,%eE".contains(&c)) && s.iter().any(u8::is_ascii_digit)
}

/// Cursor cell: row index, column index and offset in the cell text
#[derive(Clone, Copy)]
struct CellPos {
    row: usize,
    col: usize,
    offset: c_int,
}

unsafe fn cursor_cell(lines: *mut GPtrArray, t: &Table, pos: &OrgPos) -> CellPos {
    let mut cp = CellPos { row: (pos.line - t.start) as usize, col: 0, offset: 0 };
    let lp = org_line(lines, pos.line);
    let l = cstr(lp).unwrap_or_default();
    let byte = org_col_to_byte(lp, pos.col);
    let body_off = body_offset(l) as c_int;
    if byte < body_off {
        return cp;
    }
    let mut bars = 0;
    let mut seg_start = body_off as usize;
    for i in body_off as usize..(byte.max(0) as usize).min(l.len()) {
        if l[i] == b'|' {
            bars += 1;
            seg_start = i + 1;
        }
    }
    cp.col = bars.min(t.ncols - 1);
    if bars >= t.ncols {
        return cp;
    }
    // Offset inside the trimmed cell text
    let lead = l[seg_start.min(l.len())..].iter().take_while(|&&c| c == b' ').count();
    let txt = t.cell(cp.row, cp.col);
    let off_bytes = (byte - seg_start as c_int - lead as c_int).clamp(0, txt.len() as c_int);
    cp.offset = org_byte_to_col(glib::cstring(txt).as_ptr(), off_bytes);
    cp
}

struct Ctx {
    t: Table,
    start: c_int,
    end: c_int,
    cp: CellPos,
}

unsafe fn ctx_open(lines: *mut GPtrArray, pos: &OrgPos) -> Option<Ctx> {
    let (mut start, mut end) = (0, 0);
    if org_table_bounds(lines, pos.line, &mut start, &mut end) == 0 {
        return None;
    }
    let t = table_parse(lines, start, end);
    let cp = cursor_cell(lines, &t, pos);
    Some(Ctx { t, start, end, cp })
}

/// Write the table and put the cursor in cell (row, col) at offset
unsafe fn ctx_close(lines: *mut GPtrArray, pos: &mut OrgPos, ctx: Ctx, row: c_int, col: c_int, offset: c_int) {
    let t = &ctx.t;
    if t.rows.is_empty() {
        for i in (ctx.start..ctx.end).rev() {
            g_ptr_array_remove_index(lines, i as u32);
        }
        if (*lines).len == 0 {
            glib::g_ptr_array_add(lines, strdup(b"").cast());
        }
        pos.line = ctx.start.min((*lines).len as c_int - 1);
        pos.col = 0;
        return;
    }
    let (widths, right) = t.layout();
    t.write(lines, ctx.end, &widths, &right);
    let row = row.clamp(0, t.rows.len() as c_int - 1) as usize;
    let col = col.clamp(0, t.ncols as c_int - 1) as usize;
    pos.line = t.start + row as c_int;
    if t.rows[row].is_none() {
        pos.col = width(&t.indent) + 1;
    } else {
        let offset = offset.clamp(0, width(t.cell(row, col)));
        pos.col = t.cell_col(&widths, &right, row, col) + offset;
    }
}

/// Open the table under pos, change it with f (which gives the cell for the
/// cursor, or None to leave the lines as they were), write it back
unsafe fn edit(lines: *mut GPtrArray, pos: *mut OrgPos, f: impl FnOnce(&mut Table, CellPos) -> Option<(c_int, c_int, c_int)>) -> Gboolean {
    let Some(mut ctx) = ctx_open(lines, &*pos) else { return 0 };
    let Some((row, col, offset)) = f(&mut ctx.t, ctx.cp) else { return 0 };
    ctx_close(lines, &mut *pos, ctx, row, col, offset);
    1
}

fn here(cp: CellPos) -> (c_int, c_int) {
    (cp.row as c_int, cp.col as c_int)
}

/// # Safety
/// `lines` is an array of C strings freed with g_free(); `pos` an OrgPos.
#[no_mangle]
pub unsafe extern "C" fn org_table_align(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |_, cp| Some((cp.row as c_int, cp.col as c_int, cp.offset)))
}

/// # Safety
/// As org_table_align().
#[no_mangle]
pub unsafe extern "C" fn org_table_next_field(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |t, cp| {
        let (mut r, mut c) = (cp.row, cp.col + 1);
        if t.rows[r].is_none() {
            c = t.ncols;
        }
        if c >= t.ncols {
            c = 0;
            r += 1;
            while r < t.rows.len() && t.rows[r].is_none() {
                r += 1;
            }
            if r >= t.rows.len() {
                t.rows.push(Some(vec![Vec::new(); t.ncols]));
                r = t.rows.len() - 1;
            }
        }
        Some((r as c_int, c as c_int, 0))
    })
}

/// # Safety
/// As org_table_align().
#[no_mangle]
pub unsafe extern "C" fn org_table_prev_field(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |t, cp| {
        let (mut r, mut c) = (cp.row as c_int, cp.col as c_int - 1);
        if t.rows[r as usize].is_none() {
            c = -1;
        }
        if c < 0 {
            let mut pr = r - 1;
            while pr >= 0 && t.rows[pr as usize].is_none() {
                pr -= 1;
            }
            if pr < 0 {
                // First cell: stay
                c = 0;
                if t.rows[r as usize].is_none() {
                    r = 0;
                }
            } else {
                r = pr;
                c = t.ncols as c_int - 1;
            }
        }
        Some((r, c, 0))
    })
}

/// # Safety
/// As org_table_align().
#[no_mangle]
pub unsafe extern "C" fn org_table_next_row(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |t, cp| {
        let r = cp.row + 1;
        if r >= t.rows.len() || t.rows[r].is_none() {
            t.rows.insert(r, Some(vec![Vec::new(); t.ncols]));
        }
        Some((r as c_int, cp.col as c_int, 0))
    })
}

/// # Safety
/// As org_table_align(); `msg` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn org_table_move_row(lines: *mut GPtrArray, pos: *mut OrgPos, dir: c_int, msg: *mut *mut c_char) -> Gboolean {
    edit(lines, pos, |t, cp| {
        let o = cp.row as c_int + dir;
        if o < 0 || o >= t.rows.len() as c_int {
            if !msg.is_null() {
                *msg = strdup(b"Cannot move row further");
            }
            return None;
        }
        t.rows.swap(cp.row, o as usize);
        Some((o, cp.col as c_int, cp.offset))
    })
}

/// # Safety
/// As org_table_align(); `msg` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn org_table_move_column(lines: *mut GPtrArray, pos: *mut OrgPos, dir: c_int, msg: *mut *mut c_char) -> Gboolean {
    edit(lines, pos, |t, cp| {
        let o = cp.col as c_int + dir;
        if o < 0 || o >= t.ncols as c_int {
            if !msg.is_null() {
                *msg = strdup(b"Cannot move column further");
            }
            return None;
        }
        for cells in t.rows.iter_mut().flatten() {
            cells.swap(cp.col, o as usize);
        }
        Some((cp.row as c_int, o, cp.offset))
    })
}

/// # Safety
/// As org_table_align().
#[no_mangle]
pub unsafe extern "C" fn org_table_insert_row(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |t, cp| {
        t.rows.insert(cp.row, Some(vec![Vec::new(); t.ncols]));
        let (r, c) = here(cp);
        Some((r, c, 0))
    })
}

/// # Safety
/// As org_table_align().
#[no_mangle]
pub unsafe extern "C" fn org_table_delete_row(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |t, cp| {
        t.rows.remove(cp.row);
        let (r, c) = here(cp);
        Some((r, c, 0))
    })
}

/// # Safety
/// As org_table_align().
#[no_mangle]
pub unsafe extern "C" fn org_table_insert_column(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |t, cp| {
        for cells in t.rows.iter_mut().flatten() {
            cells.insert(cp.col, Vec::new());
        }
        t.ncols += 1;
        let (r, c) = here(cp);
        Some((r, c, 0))
    })
}

/// # Safety
/// As org_table_align().
#[no_mangle]
pub unsafe extern "C" fn org_table_delete_column(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |t, cp| {
        if t.ncols <= 1 {
            // The last column: the table goes away
            t.rows.clear();
        } else {
            for cells in t.rows.iter_mut().flatten() {
                if cp.col < cells.len() {
                    cells.remove(cp.col);
                }
            }
            t.ncols -= 1;
        }
        let (r, c) = here(cp);
        Some((r, c, 0))
    })
}

/// # Safety
/// As org_table_align().
#[no_mangle]
pub unsafe extern "C" fn org_table_insert_hline(lines: *mut GPtrArray, pos: *mut OrgPos) -> Gboolean {
    edit(lines, pos, |t, cp| {
        t.rows.insert(cp.row + 1, None);
        Some((cp.row as c_int, cp.col as c_int, cp.offset))
    })
}

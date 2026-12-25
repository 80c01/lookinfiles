//! Org-mode tables: alignment, cell navigation, row and column editing
//! (org/org_table.rs)

#![forbid(unsafe_code)]

use crate::glib;
use crate::org::org_doc::{byte_to_col, col_to_byte, width, Lines, OrgPos};
use std::ffi::c_int;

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

/// Whether line is a table line (a '|' after the indentation)
pub fn org_table_is_line(line: &[u8]) -> bool {
    is_line(line)
}

/// Line i, "" out of range (org_line())
fn line_at(lines: &[Vec<u8>], i: c_int) -> &[u8] {
    if i < 0 {
        return b"";
    }
    lines.get(i as usize).map_or(b"", |l| l.as_slice())
}

/// The lines [start, end) of the table at line, None when it is no table line
pub fn org_table_bounds(lines: &[Vec<u8>], line: c_int) -> Option<(c_int, c_int)> {
    if !is_line(line_at(lines, line)) {
        return None;
    }
    let (mut s, mut e) = (line, line + 1);
    while s > 0 && is_line(line_at(lines, s - 1)) {
        s -= 1;
    }
    while e < lines.len() as c_int && is_line(line_at(lines, e)) {
        e += 1;
    }
    Some((s, e))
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

fn table_parse(lines: &[Vec<u8>], start: c_int, end: c_int) -> Table {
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
    fn write(&self, lines: &mut Lines, old_end: c_int, widths: &[c_int], right: &[bool]) {
        lines.drain(self.start as usize..old_end as usize);
        for (r, row) in self.rows.iter().enumerate() {
            let mut out = self.indent.clone();
            out.push(b'|');
            for c in 0..self.ncols {
                if row.is_none() {
                    out.extend(std::iter::repeat_n(b'-', (widths[c] + 2).max(0) as usize));
                    out.push(if c == self.ncols - 1 { b'|' } else { b'+' });
                    continue;
                }
                let s = self.cell(r, c);
                let pad = std::iter::repeat_n(b' ', (widths[c] - width(s)).max(0) as usize);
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
            lines.insert(self.start as usize + r, glib::until_nul(&out).to_vec());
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

fn cursor_cell(lines: &[Vec<u8>], t: &Table, pos: &OrgPos) -> CellPos {
    let mut cp = CellPos { row: (pos.line - t.start) as usize, col: 0, offset: 0 };
    let l = line_at(lines, pos.line);
    // org_col_to_byte()
    let byte = if pos.col > 0 { col_to_byte(l, pos.col) as c_int } else { 0 };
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
    cp.offset = byte_to_col(glib::until_nul(txt), off_bytes);
    cp
}

struct Ctx {
    t: Table,
    start: c_int,
    end: c_int,
    cp: CellPos,
}

fn ctx_open(lines: &[Vec<u8>], pos: &OrgPos) -> Option<Ctx> {
    let (start, end) = org_table_bounds(lines, pos.line)?;
    let t = table_parse(lines, start, end);
    let cp = cursor_cell(lines, &t, pos);
    Some(Ctx { t, start, end, cp })
}

/// Write the table and put the cursor in cell (row, col) at offset
fn ctx_close(lines: &mut Lines, pos: &mut OrgPos, ctx: Ctx, row: c_int, col: c_int, offset: c_int) {
    let t = &ctx.t;
    if t.rows.is_empty() {
        lines.drain(ctx.start as usize..ctx.end as usize);
        if lines.is_empty() {
            lines.push(Vec::new());
        }
        pos.line = ctx.start.min(lines.len() as c_int - 1);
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
fn edit(
    lines: &mut Lines,
    pos: &mut OrgPos,
    f: impl FnOnce(&mut Table, CellPos) -> Option<(c_int, c_int, c_int)>,
) -> bool {
    let Some(mut ctx) = ctx_open(lines, pos) else { return false };
    let Some((row, col, offset)) = f(&mut ctx.t, ctx.cp) else { return false };
    ctx_close(lines, pos, ctx, row, col, offset);
    true
}

fn here(cp: CellPos) -> (c_int, c_int) {
    (cp.row as c_int, cp.col as c_int)
}

pub fn org_table_align(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    edit(lines, pos, |_, cp| Some((cp.row as c_int, cp.col as c_int, cp.offset)))
}

pub fn org_table_next_field(lines: &mut Lines, pos: &mut OrgPos) -> bool {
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

pub fn org_table_prev_field(lines: &mut Lines, pos: &mut OrgPos) -> bool {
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

pub fn org_table_next_row(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    edit(lines, pos, |t, cp| {
        let r = cp.row + 1;
        if r >= t.rows.len() || t.rows[r].is_none() {
            t.rows.insert(r, Some(vec![Vec::new(); t.ncols]));
        }
        Some((r as c_int, cp.col as c_int, 0))
    })
}

pub fn org_table_move_row(lines: &mut Lines, pos: &mut OrgPos, dir: c_int, msg: &mut Option<Vec<u8>>) -> bool {
    edit(lines, pos, |t, cp| {
        let o = cp.row as c_int + dir;
        if o < 0 || o >= t.rows.len() as c_int {
            *msg = Some(b"Cannot move row further".to_vec());
            return None;
        }
        t.rows.swap(cp.row, o as usize);
        Some((o, cp.col as c_int, cp.offset))
    })
}

pub fn org_table_move_column(lines: &mut Lines, pos: &mut OrgPos, dir: c_int, msg: &mut Option<Vec<u8>>) -> bool {
    edit(lines, pos, |t, cp| {
        let o = cp.col as c_int + dir;
        if o < 0 || o >= t.ncols as c_int {
            *msg = Some(b"Cannot move column further".to_vec());
            return None;
        }
        for cells in t.rows.iter_mut().flatten() {
            cells.swap(cp.col, o as usize);
        }
        Some((cp.row as c_int, o, cp.offset))
    })
}

pub fn org_table_insert_row(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    edit(lines, pos, |t, cp| {
        t.rows.insert(cp.row, Some(vec![Vec::new(); t.ncols]));
        let (r, c) = here(cp);
        Some((r, c, 0))
    })
}

pub fn org_table_delete_row(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    edit(lines, pos, |t, cp| {
        t.rows.remove(cp.row);
        let (r, c) = here(cp);
        Some((r, c, 0))
    })
}

pub fn org_table_insert_column(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    edit(lines, pos, |t, cp| {
        for cells in t.rows.iter_mut().flatten() {
            cells.insert(cp.col, Vec::new());
        }
        t.ncols += 1;
        let (r, c) = here(cp);
        Some((r, c, 0))
    })
}

pub fn org_table_delete_column(lines: &mut Lines, pos: &mut OrgPos) -> bool {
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

pub fn org_table_insert_hline(lines: &mut Lines, pos: &mut OrgPos) -> bool {
    edit(lines, pos, |t, cp| {
        t.rows.insert(cp.row + 1, None);
        Some((cp.row as c_int, cp.col as c_int, cp.offset))
    })
}

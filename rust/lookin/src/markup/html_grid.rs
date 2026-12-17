//! HTML tables as grids (src/markup/html_grid.h)

use crate::gettext::ntr;
use crate::glib::{self, cstr, strdup, Gboolean, GPtrArray};
use crate::markup::html_text;
use std::ffi::{c_char, c_void};
use std::ptr::null_mut;

/// A rowspan or colspan larger than this is taken as 1
const MAX_SPAN: u64 = 1000;

/// HtmlGridCell
#[repr(C)]
pub struct HtmlGridCell {
    pub text: *mut c_char,
    pub row: u32,
    pub col: u32,
    pub rows: u32,
    pub cols: u32,
    pub header: Gboolean,
}

/// HtmlGrid
#[repr(C)]
pub struct HtmlGrid {
    pub cells: *mut GPtrArray,
    pub n_rows: u32,
    pub n_cols: u32,
    pub n_head: u32,
    pub more_rows: u32,
    pub caption: *mut c_char,
}

/// HtmlGridPart
#[repr(C)]
pub struct HtmlGridPart {
    pub html: *mut c_char,
    pub table: *mut HtmlGrid,
}

struct Cell {
    text: Vec<u8>,
    row: u32,
    col: u32,
    rows: u32,
    cols: u32,
    header: bool,
}

#[derive(Default)]
struct Grid {
    cells: Vec<Cell>,
    n_rows: u32,
    n_cols: u32,
    n_head: u32,
    more_rows: u32,
    caption: Option<Vec<u8>>,
}

enum Part {
    Html(Vec<u8>),
    Table(Grid),
}

/// The byte at i, NUL past the end (as C reads its string)
fn at(h: &[u8], i: usize) -> u8 {
    h.get(i).copied().unwrap_or(0)
}

/// strchr(h + from, c)
fn find(h: &[u8], from: usize, c: u8) -> Option<usize> {
    h.get(from..)?.iter().position(|&b| b == c).map(|k| from + k)
}

/// The name of the tag at p ('<'), lower case, at most 15 bytes, and
/// whether it is a closing tag; "" when p does not start a tag
fn tag_name(h: &[u8], p: usize) -> (Vec<u8>, bool) {
    let mut s = p + 1;
    let closing = at(h, s) == b'/';
    if closing {
        s += 1;
    }
    let mut name = Vec::new();
    while at(h, s).is_ascii_alphanumeric() && name.len() + 1 < 16 {
        name.push(at(h, s).to_ascii_lowercase());
        s += 1;
    }
    // A longer name is another tag ("<theadx>")
    if at(h, s).is_ascii_alphanumeric() {
        name.clear();
    }
    (name, closing)
}

/// Past the element at p whose content is not HTML (a comment, a style or
/// a script), or None when p is not one
fn skip_raw(h: &[u8], p: usize) -> Option<usize> {
    if h[p..].starts_with(b"<!--") {
        return Some(h[p + 4..].windows(3).position(|w| w == b"-->").map_or(h.len(), |k| p + 4 + k + 3));
    }
    let (name, closing) = tag_name(h, p);
    if closing || (name != b"style" && name != b"script") {
        return None;
    }
    let close = [b"</".as_slice(), &name].concat();
    let Some(end) = html_text::find_case(&h[p..], &close, None).map(|k| p + k) else { return Some(h.len()) };
    Some(find(h, end, b'>').map_or(h.len(), |gt| gt + 1))
}

/// Whether the HTML from start to end shows something: text, or a picture
fn shows_something(h: &[u8], start: usize, end: usize) -> bool {
    let mut kept = Vec::new();
    let mut p = start;
    while p < end {
        if h[p] == b'<' {
            if let Some(past) = skip_raw(h, p) {
                p = past.min(end);
                continue;
            }
        }
        kept.push(h[p]);
        p += 1;
    }
    html_text::find_case(&kept, b"<img", None).is_some() || html_text::find_case(&kept, b"<svg", None).is_some() || !html_text::strip(&kept).is_empty()
}

/// A span attribute of the tag from p to gt: 1 when absent or invalid
fn span_attr(h: &[u8], p: usize, gt: usize, attr: &[u8]) -> u32 {
    let n = html_text::attr(&h[p..=gt], attr).map_or(1, |v| glib::ascii_strtoull(&v, 10).0);
    if (1..=MAX_SPAN).contains(&n) {
        n as u32
    } else {
        1
    }
}

/// Reading a table
struct TableReader {
    table: Grid,
    max_rows: u32,
    /// The cells of the row being read
    row: Vec<Cell>,
    row_open: bool,
    /// The row is in thead
    row_head: bool,
    /// Where the content of the cell being read starts
    cell: usize,
    pending: Option<Cell>,
    /// Per column: the rows a rowspan above still takes
    busy: Vec<u32>,
    body_rows: u32,
}

impl TableReader {
    fn end_cell(&mut self, h: &[u8], end: usize) {
        let Some(mut c) = self.pending.take() else { return };
        c.text = html_text::strip(&h[self.cell..end]);
        self.row_open = true; // also for a cell without its <tr>
        self.row.push(c);
    }

    /// Place the cells of the row read in the grid
    fn end_row(&mut self, h: &[u8], end: usize) {
        self.end_cell(h, end);
        if !self.row_open {
            return;
        }
        self.row_open = false;
        if self.row.is_empty() {
            return;
        }
        let t = &mut self.table;
        // Without a thead, a first row of th cells is the head
        if t.n_rows == 0 && self.row.iter().all(|c| c.header) {
            self.row_head = true;
        }
        if !self.row_head {
            self.body_rows += 1;
            if self.max_rows > 0 && self.body_rows > self.max_rows {
                t.more_rows += 1;
                self.row.clear();
                return;
            }
        }
        let row = t.n_rows;
        let mut col = 0u32;
        for mut c in self.row.drain(..) {
            while (col as usize) < self.busy.len() && self.busy[col as usize] > 0 {
                col += 1;
            }
            c.row = row;
            c.col = col;
            let end = (col + c.cols) as usize;
            if self.busy.len() < end {
                self.busy.resize(end, 0);
            }
            for k in col as usize..end {
                self.busy[k] = c.rows;
            }
            col += c.cols;
            if self.row_head {
                c.header = true;
            }
            t.cells.push(c);
        }
        for left in self.busy.iter_mut() {
            if *left > 0 {
                *left -= 1;
            }
        }
        t.n_rows += 1;
        if self.row_head {
            t.n_head = t.n_rows;
        }
        t.n_cols = t.n_cols.max(col.max(self.busy.len() as u32));
    }
}

/// The table at p ("<table"), and where reading stopped (past its
/// "</table>")
fn read_table(h: &[u8], mut p: usize, max_rows: u32) -> (Grid, usize) {
    let mut r = TableReader { table: Grid::default(), max_rows, row: Vec::new(), row_open: false, row_head: false, cell: 0, pending: None, busy: Vec::new(), body_rows: 0 };
    let mut depth = 0;
    let mut in_head = false;
    while p < h.len() {
        if h[p] != b'<' {
            p += 1;
            continue;
        }
        if let Some(past) = skip_raw(h, p) {
            p = past;
            continue;
        }
        let (name, closing) = tag_name(h, p);
        let Some(mut gt) = find(h, p, b'>') else { break };
        let name = name.as_slice();
        if name == b"table" {
            depth += if closing { -1 } else { 1 };
            if depth == 0 {
                r.end_row(h, p);
                p = gt + 1;
                break;
            }
        } else if depth == 1 {
            if name == b"thead" || name == b"tbody" || name == b"tfoot" {
                r.end_row(h, p);
                in_head = !closing && name == b"thead";
            } else if name == b"tr" {
                r.end_row(h, p);
                if !closing {
                    r.row_open = true;
                    r.row_head = in_head;
                }
            } else if name == b"th" || name == b"td" {
                r.end_cell(h, p);
                if !closing {
                    if !r.row_open {
                        r.row_open = true;
                        r.row_head = in_head;
                    }
                    r.pending = Some(Cell { text: Vec::new(), row: 0, col: 0, rows: span_attr(h, p, gt, b"rowspan"), cols: span_attr(h, p, gt, b"colspan"), header: name[1] == b'h' });
                    r.cell = gt + 1;
                }
            } else if name == b"caption" && !closing {
                if let Some(close) = html_text::find_case(&h[gt..], b"</caption", None).map(|k| gt + k) {
                    let text = html_text::strip(&h[gt + 1..close.max(gt + 1)]);
                    if !text.is_empty() && r.table.caption.is_none() {
                        r.table.caption = Some(text);
                    }
                    match find(h, close, b'>') {
                        Some(g) => gt = g,
                        None => break,
                    }
                }
            }
        }
        p = gt + 1;
    }
    r.end_row(h, p.min(h.len()));
    (r.table, p)
}

/// The next "<table" at depth 0 from p (comments, styles and scripts left
/// out)
fn next_table(h: &[u8], mut p: usize) -> Option<usize> {
    while p < h.len() {
        if h[p] != b'<' {
            p += 1;
            continue;
        }
        if let Some(past) = skip_raw(h, p) {
            p = past;
            continue;
        }
        let (name, closing) = tag_name(h, p);
        if !closing && name == b"table" {
            return Some(p);
        }
        p += 1;
    }
    None
}

fn add_html(parts: &mut Vec<Part>, h: &[u8], start: usize, end: usize) {
    if end > start && shows_something(h, start, end) {
        parts.push(Part::Html(h[start..end].to_vec()));
    }
}

fn split(h: &[u8], max_rows: u32) -> Vec<Part> {
    let mut parts = Vec::new();
    let mut p = 0;
    while let Some(table) = next_table(h, p) {
        let (t, end) = read_table(h, table, max_rows);
        if end == table {
            // "<table" without its '>' at the end: the C version looped
            // here for ever; the rest is HTML
            break;
        }
        add_html(&mut parts, h, p, table);
        if !t.cells.is_empty() {
            parts.push(Part::Table(t));
        }
        p = end;
    }
    add_html(&mut parts, h, p, h.len());
    parts
}

unsafe extern "C" fn cell_free(data: *mut c_void) {
    let c = data as *mut HtmlGridCell;
    glib::g_free((*c).text.cast());
    glib::g_free(data);
}

unsafe extern "C" fn part_free(data: *mut c_void) {
    let part = data as *mut HtmlGridPart;
    glib::g_free((*part).html.cast());
    let t = (*part).table;
    if !t.is_null() {
        glib::g_ptr_array_unref((*t).cells);
        glib::g_free((*t).caption.cast());
        glib::g_free(t.cast());
    }
    glib::g_free(data);
}

/// A new zeroed C structure
unsafe fn new0<T>() -> *mut T {
    glib::g_malloc0(std::mem::size_of::<T>()) as *mut T
}

unsafe fn grid_to_c(t: Grid) -> *mut HtmlGrid {
    let g = new0::<HtmlGrid>();
    let cells = glib::g_ptr_array_new_with_free_func(Some(cell_free));
    for c in t.cells {
        let cell = new0::<HtmlGridCell>();
        *cell = HtmlGridCell { text: strdup(&c.text), row: c.row, col: c.col, rows: c.rows, cols: c.cols, header: c.header as Gboolean };
        glib::g_ptr_array_add(cells, cell.cast());
    }
    *g = HtmlGrid { cells, n_rows: t.n_rows, n_cols: t.n_cols, n_head: t.n_head, more_rows: t.more_rows, caption: t.caption.map_or(null_mut(), |c| strdup(&c)) };
    g
}

/// # Safety
/// `html` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn html_grid_split(html: *const c_char, max_rows: u32) -> *mut GPtrArray {
    let parts = glib::g_ptr_array_new_with_free_func(Some(part_free));
    let Some(h) = cstr(html) else { return parts };
    for part in split(h, max_rows) {
        let p = new0::<HtmlGridPart>();
        match part {
            Part::Html(s) => (*p).html = strdup(&s),
            Part::Table(t) => (*p).table = grid_to_c(t),
        }
        glib::g_ptr_array_add(parts, p.cast());
    }
    parts
}

/// # Safety
/// `html` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn html_grid_is_static(html: *const c_char) -> Gboolean {
    const LIVE: [&[u8]; 5] = [b"script", b"iframe", b"canvas", b"object", b"embed"];
    let Some(h) = cstr(html) else { return 1 };
    for (p, _) in h.iter().enumerate().filter(|(_, &c)| c == b'<') {
        let (name, closing) = tag_name(h, p);
        if !closing && LIVE.contains(&name.as_slice()) {
            return 0;
        }
    }
    1
}

// --- As Markdown ---

/// Append text with its Markdown characters escaped (and the pipes in a
/// table cell)
fn append_escaped(out: &mut Vec<u8>, text: &[u8], cell: bool) {
    for &c in text {
        if b"\\*_`$[]<>#".contains(&c) || (cell && c == b'|') {
            out.push(b'\\');
        }
        out.push(c);
    }
}

fn append_table(md: &mut Vec<u8>, t: &Grid) {
    if let Some(caption) = &t.caption {
        md.push(b'*');
        append_escaped(md, caption, false);
        md.extend_from_slice(b"*\n\n");
    }
    let n_cols = t.n_cols as usize;
    let mut places: Vec<Option<&Cell>> = vec![None; t.n_rows as usize * n_cols];
    for c in &t.cells {
        places[c.row as usize * n_cols + c.col as usize] = Some(c);
    }
    for r in 0..t.n_rows {
        md.push(b'|');
        for k in 0..n_cols {
            let c = places[r as usize * n_cols + k];
            // The header row is in bold already; the other th cells (the
            // index, a second head row) are made so
            let bold = c.is_some_and(|c| !c.text.is_empty() && r > 0 && (c.header || r < t.n_head));
            md.push(b' ');
            if bold {
                md.extend_from_slice(b"**");
            }
            if let Some(c) = c {
                append_escaped(md, &c.text, true);
            }
            if bold {
                md.extend_from_slice(b"**");
            }
            md.extend_from_slice(b" |");
        }
        md.push(b'\n');
        if r == 0 {
            // Right-aligned, as JupyterLab shows a DataFrame
            md.push(b'|');
            for _ in 0..n_cols {
                md.extend_from_slice(b" ---: |");
            }
            md.push(b'\n');
        }
    }
    md.push(b'\n');
    if t.more_rows > 0 {
        md.push(b'*');
        let more = glib::printf_u(&ntr("… (%u more row not shown)", "… (%u more rows not shown)", t.more_rows as u64), &[t.more_rows]);
        append_escaped(md, &more, false);
        md.extend_from_slice(b"*\n\n");
    }
}

/// out ends a paragraph (blank line)
fn end_paragraph(out: &mut Vec<u8>) {
    if out.is_empty() {
        return;
    }
    while out.last() == Some(&b' ') {
        out.pop();
    }
    // (All spaces gone: C read the byte before its buffer, taken as not '\n')
    if out.last() != Some(&b'\n') {
        out.push(b'\n');
    }
    if out.len() < 2 || out[out.len() - 2] != b'\n' {
        out.push(b'\n');
    }
}

/// out ends a line
fn end_line(out: &mut Vec<u8>) {
    if out.last().is_some_and(|&c| c != b'\n') {
        out.push(b'\n');
    }
}

/// A space is due before what follows, unless at the start of a line
fn put_space(out: &mut Vec<u8>, space: bool) {
    if space && out.last().is_some_and(|&c| c != b'\n') {
        out.push(b' ');
    }
}

/// The HTML between tables as Markdown
fn append_text(md: &mut Vec<u8>, h: &[u8]) {
    const BLOCKS: [&[u8]; 15] = [b"p", b"div", b"br", b"ul", b"ol", b"dl", b"pre", b"blockquote", b"hr", b"section", b"article", b"header", b"footer", b"figure", b"table"];
    let mut out = Vec::new();
    let mut space = false;
    let mut p = 0;
    while p < h.len() {
        if h[p] == b'<' {
            if let Some(past) = skip_raw(h, p) {
                p = past;
                continue;
            }
            let (name, closing) = tag_name(h, p);
            let Some(gt) = find(h, p, b'>') else { break };
            p = gt + 1;
            let name = name.as_slice();
            if name.len() == 2 && name[0] == b'h' && (b'1'..=b'6').contains(&name[1]) {
                end_paragraph(&mut out);
                if !closing {
                    out.extend(std::iter::repeat(b'#').take((name[1] - b'0') as usize));
                    out.push(b' ');
                }
                space = false;
            } else if name == b"li" {
                end_line(&mut out);
                if !closing {
                    out.extend_from_slice(b"- ");
                }
                space = false;
            } else if name == b"b" || name == b"strong" || name == b"i" || name == b"em" || name == b"code" {
                if !closing {
                    put_space(&mut out, space);
                    space = false;
                }
                out.extend_from_slice(match name {
                    b"b" | b"strong" => b"**",
                    b"i" | b"em" => b"*",
                    _ => b"`",
                });
            } else if BLOCKS.contains(&name) {
                end_paragraph(&mut out);
                space = false;
            }
            continue;
        }
        if glib::is_space(h[p]) {
            space = true;
            p += 1;
            continue;
        }
        put_space(&mut out, space);
        space = false;
        if h[p] == b'&' {
            let (text, n) = html_text::entity(&h[p..]);
            append_escaped(&mut out, &text, false);
            p += n;
            continue;
        }
        append_escaped(&mut out, &h[p..p + 1], false);
        p += 1;
    }
    let text = glib::strip(&out);
    if !text.is_empty() {
        md.extend_from_slice(text);
        md.extend_from_slice(b"\n\n");
    }
}

/// # Safety
/// `html` is NULL or a C string.
#[no_mangle]
pub unsafe extern "C" fn html_grid_markdown(html: *const c_char, max_rows: u32) -> *mut c_char {
    let mut md = Vec::new();
    for part in split(cstr(html).unwrap_or_default(), max_rows) {
        match part {
            Part::Table(t) => append_table(&mut md, &t),
            Part::Html(s) => append_text(&mut md, &s),
        }
    }
    while md.last() == Some(&b'\n') {
        md.pop();
    }
    strdup(&md)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unclosed_table_tag() {
        let parts = split(b"<p>a</p><table", 0);
        assert!(matches!(parts.as_slice(), [Part::Html(h)] if h == b"<p>a</p><table"));
    }

    #[test]
    fn tags() {
        assert_eq!(tag_name(b"<TD x>", 0), (b"td".to_vec(), false));
        assert_eq!(tag_name(b"</theadx>", 0), (b"theadx".to_vec(), true));
        assert_eq!(tag_name(b"<abcdefghijklmnop>", 0), (Vec::new(), false));
        assert_eq!(skip_raw(b"<!-- a --> b", 0), Some(10));
        assert_eq!(skip_raw(b"<style>x</STYLE >y", 0), Some(17));
        assert_eq!(skip_raw(b"<td>", 0), None);
    }
}

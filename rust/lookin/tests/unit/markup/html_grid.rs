//! html_grid: HTML tables as grids.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::glib::ptr_array_items;
use lookin::markup::html_grid::{html_grid_is_static, html_grid_markdown, html_grid_split, HtmlGrid, HtmlGridCell, HtmlGridPart};
use std::ffi::c_char;

pub const SUITE: Suite = Suite {
    name: "html_grid",
    display: false,
    cases: &[
        ("dataframe", dataframe),
        ("spans", spans),
        ("limit_and_parts", limit_and_parts),
        ("markdown", markdown),
        ("is_static", is_static),
    ],
    ..Suite::BASE
};

/// The parts of html_grid_split(), unreferenced when dropped
struct Parts(*mut lookin::glib::GPtrArray);

impl Drop for Parts {
    fn drop(&mut self) {
        // SAFETY: the array html_grid_split() handed over
        unsafe { glib::ffi::g_ptr_array_unref(self.0.cast()) };
    }
}

impl Parts {
    fn len(&self) -> usize {
        // SAFETY: a live array of HtmlGridPart
        unsafe { ptr_array_items::<HtmlGridPart>(self.0) }.len()
    }
    fn part(&self, i: usize) -> &HtmlGridPart {
        // SAFETY: an item of a live array of HtmlGridPart
        unsafe { &*ptr_array_items::<HtmlGridPart>(self.0)[i] }
    }
    fn html(&self, i: usize) -> Option<&str> {
        s(self.part(i).html)
    }
    fn table(&self, i: usize) -> &HtmlGrid {
        let t = self.part(i).table;
        assert!(!t.is_null());
        // SAFETY: the table of a live part
        unsafe { &*t }
    }
}

fn split(html: &str, max_rows: u32) -> Parts {
    let h = cstr(html);
    // SAFETY: a C string; the array is unreferenced by Parts
    Parts(unsafe { html_grid_split(h.as_ptr(), max_rows) })
}

fn s(p: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of the parts, alive while compared
    unsafe { borrowed(p) }
}

fn cell_at(t: &HtmlGrid, row: u32, col: u32) -> Option<&HtmlGridCell> {
    // SAFETY: the cells of a live table
    let cells = unsafe { ptr_array_items::<HtmlGridCell>(t.cells) };
    // SAFETY: cells of the table
    cells.iter().map(|&c| unsafe { &*c }).find(|c| c.row == row && c.col == col)
}

fn text_at(t: &HtmlGrid, row: u32, col: u32) -> Option<&'static str> {
    s(cell_at(t, row, col).expect("a cell").text)
}

/// A DataFrame as pandas writes it: a style, the table with a named index
/// (two head rows), then its shape
fn dataframe() {
    let html = concat!(
        "<div>\n<style scoped>\n    .dataframe tbody tr th:only-of-type {\n        vertical-align: middle;\n    }\n",
        "</style>\n<table border=\"1\" class=\"dataframe\">\n  <thead>\n",
        "    <tr style=\"text-align: right;\">\n      <th></th>\n      <th>name</th>\n      <th>x</th>\n    </tr>\n",
        "    <tr>\n      <th>id</th>\n      <th></th>\n      <th></th>\n    </tr>\n  </thead>\n  <tbody>\n",
        "    <tr>\n      <th>0</th>\n      <td>caf&#233; &amp; co</td>\n      <td>1.5</td>\n    </tr>\n",
        "    <tr>\n      <th>1</th>\n      <td>b</td>\n      <td>NaN</td>\n    </tr>\n  </tbody>\n</table>\n",
        "<p>2 rows × 2 columns</p>\n</div>"
    );
    let parts = split(html, 0);
    assert_eq!(parts.len(), 2); // the style before the table shows nothing
    assert_eq!(parts.html(0), None);
    let t = parts.table(0);
    assert_eq!(t.n_rows, 4);
    assert_eq!(t.n_cols, 3);
    assert_eq!(t.n_head, 2);
    assert_eq!(t.more_rows, 0);
    // SAFETY: the cells of a live table
    assert_eq!(unsafe { ptr_array_items::<HtmlGridCell>(t.cells) }.len(), 12);
    assert_eq!(text_at(t, 0, 1), Some("name"));
    assert_eq!(text_at(t, 1, 0), Some("id"));
    assert!(cell_at(t, 2, 0).unwrap().header != 0); // the index
    assert_eq!(text_at(t, 2, 0), Some("0"));
    assert!(cell_at(t, 2, 1).unwrap().header == 0);
    assert_eq!(text_at(t, 2, 1), Some("café & co"));
    assert_eq!(text_at(t, 3, 2), Some("NaN"));
    assert!(parts.html(1).expect("html").contains("2 rows × 2 columns"));
}

/// A MultiIndex: rowspan and colspan placed in the grid
fn spans() {
    let html = concat!(
        "<table><thead><tr><th></th><th></th><th colspan=\"2\">v</th></tr></thead><tbody>",
        "<tr><th rowspan=\"2\">a</th><th>x</th><td>1</td><td>2</td></tr>",
        "<tr><th>y</th><td>3</td><td>4</td></tr>",
        "<tr><th>b</th><th>x</th><td>5</td><td>6</td></tr></tbody></table>"
    );
    let parts = split(html, 0);
    assert_eq!(parts.len(), 1);
    let t = parts.table(0);
    assert_eq!(t.n_rows, 4);
    assert_eq!(t.n_cols, 4);
    assert_eq!(t.n_head, 1);
    let v = cell_at(t, 0, 2).unwrap();
    assert_eq!(s(v.text), Some("v"));
    assert_eq!(v.cols, 2);
    assert_eq!(cell_at(t, 1, 0).unwrap().rows, 2);
    // The row under the rowspan starts at the second column
    assert!(cell_at(t, 2, 0).is_none());
    assert_eq!(text_at(t, 2, 1), Some("y"));
    assert_eq!(text_at(t, 2, 3), Some("4"));
    assert_eq!(text_at(t, 3, 0), Some("b"));
}

/// Rows over the limit are counted, not kept; a first row of th cells
/// without thead is the head; HTML around tables is kept in order
fn limit_and_parts() {
    let mut html = String::from("<h3>Title</h3><table><tr><th>a</th><th>b</th></tr>");
    for i in 0..10 {
        html += &format!("<tr><td>{i}</td><td>x</td></tr>");
    }
    html += "</table><!-- <table> --><b>between</b><table><tr><td>z</td></tr></table>";
    let parts = split(&html, 3);
    assert_eq!(parts.len(), 4);
    assert_eq!(parts.html(0), Some("<h3>Title</h3>"));
    let t = parts.table(1);
    assert_eq!(t.n_head, 1);
    assert_eq!(t.n_rows, 4);
    assert_eq!(t.more_rows, 7);
    assert_eq!(text_at(t, 3, 0), Some("2"));
    assert!(parts.html(2).expect("html").contains("between"));
    let t = parts.table(3);
    assert_eq!(t.n_head, 0);
    assert_eq!(text_at(t, 0, 0), Some("z"));
    drop(parts);

    // An unclosed table ends with the text
    let parts = split("<table><tr><td>1<td>2", 0);
    assert_eq!(parts.len(), 1);
    let t = parts.table(0);
    assert_eq!(t.n_cols, 2);
    assert_eq!(text_at(t, 0, 1), Some("2"));
    drop(parts);

    let parts = split("<style>p {}</style>  <!-- x -->", 0);
    assert_eq!(parts.len(), 0);
}

fn markdown_of(html: &str, max_rows: u32) -> Option<String> {
    let h = cstr(html);
    // SAFETY: a C string; the result is g_malloc'd
    unsafe { owned(html_grid_markdown(h.as_ptr(), max_rows)) }
}

/// As Markdown: pipe tables (index and second head row in bold, spans in
/// their first place, cells escaped), the HTML around as Markdown
fn markdown() {
    let html = concat!(
        "<style>.x {}</style><h3>Sales &amp; co</h3><p>Some <b>bold</b> and <code>a_b</code> text</p>",
        "<ul><li>one</li><li>two</li></ul>",
        "<table><thead><tr><th></th><th colspan=\"2\">v</th></tr><tr><th>id</th><th></th><th></th></tr></thead>",
        "<tbody><tr><th>0</th><td>a|b</td><td>$5*</td></tr><tr><th>1</th><td>c</td><td>d</td></tr>",
        "<tr><th>2</th><td>e</td><td>f</td></tr></tbody></table><p>3 rows × 2 columns</p>"
    );
    assert_eq!(
        markdown_of(html, 2).as_deref(),
        Some(concat!(
            "### Sales & co\n\n",
            "Some **bold** and `a\\_b` text\n\n",
            "- one\n- two\n\n",
            "|  | v |  |\n",
            "| ---: | ---: | ---: |\n",
            "| **id** |  |  |\n",
            "| **0** | a\\|b | \\$5\\* |\n",
            "| **1** | c | d |\n\n",
            "*… (1 more row not shown)*\n\n",
            "3 rows × 2 columns"
        ))
    );
    assert_eq!(markdown_of("<style>p {}</style>", 0).as_deref(), Some(""));
}

fn static_html(html: Option<&str>) -> bool {
    let h = html.map(cstr);
    // SAFETY: NULL or a C string
    unsafe { html_grid_is_static(h.as_ref().map_or(std::ptr::null(), |h| h.as_ptr())) != 0 }
}

fn is_static() {
    assert!(static_html(Some("<table><tr><td>1</td></tr></table>")));
    assert!(static_html(Some("<p>scripts are <b>fine</b> in text</p><thead>")));
    assert!(!static_html(Some("<div></div><SCRIPT type=\"text/javascript\">x()</SCRIPT>")));
    assert!(!static_html(Some("<iframe src=\"x\"></iframe>")));
    assert!(static_html(None));
}

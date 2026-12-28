//! The preview of a file of records (formats/data_table.rs): the first rows,
//! the columns with their types, what the file says of itself. Shared by
//! Avro, Arrow and ORC.

#![forbid(unsafe_code)]

use super::cell_text::CELL_MAX_CHARS;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter, PreviewStyle};

/// Rows read
pub const ROWS: usize = 100;
/// Columns shown
pub const COLUMNS: usize = 64;
/// Columns named with their type at most
const COLUMNS_NAMED: usize = 1000;
/// Characters of a value of the metadata
const VALUE_MAX: usize = 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DataTable {
    /// The name and the type of each column
    pub columns: Vec<(String, String)>,
    /// None: null
    pub rows: Vec<Vec<Option<Vec<u8>>>>,
    /// None: not known
    pub total: Option<u64>,
    /// More of the first line: "3 stripes", "ZSTD"
    pub notes: Vec<Vec<u8>>,
    pub keys: Vec<(Vec<u8>, Vec<u8>)>,
    /// Why the rows stop
    pub problem: Option<String>,
}

/// The text of a cell being written, cut when it is long
#[derive(Default)]
pub struct CellText {
    text: Vec<u8>,
    cut: bool,
}

impl CellText {
    pub fn push(&mut self, text: &[u8]) {
        if self.cut {
            return;
        }
        if self.text.len() >= CELL_MAX_CHARS {
            self.text.extend_from_slice("…".as_bytes());
            self.cut = true;
            return;
        }
        self.text.extend_from_slice(text);
    }

    /// Nothing more is written
    pub fn is_cut(&self) -> bool {
        self.cut
    }

    pub fn finish(self) -> Vec<u8> {
        self.text
    }
}

pub fn data_table_append(doc: &mut DocWriter, t: &DataTable) {
    let n_columns = t.columns.len() as u64;
    let columns = glib::printf_s(&ntr("%s column", "%s columns", n_columns), &count_text(n_columns));
    let size = match t.total {
        Some(n) => {
            let rows = glib::printf_s(&ntr("%s row", "%s rows", n), &count_text(n));
            [&rows[..], " × ".as_bytes(), &columns].concat()
        }
        None => columns,
    };
    let parts: Vec<&[u8]> = std::iter::once(&size[..]).chain(t.notes.iter().map(|n| &n[..])).collect();
    doc.append_styled(PreviewStyle::Dim, &parts.join(" · ".as_bytes()));
    doc.append(b"\n\n");
    let shown = t.columns.len().min(COLUMNS);
    if shown > 0 && !t.rows.is_empty() {
        let mut table = DocTable::new(shown as u32);
        table.set_header(&t.columns[..shown].iter().map(|c| &c.0).collect::<Vec<_>>());
        table.set_row_numbers(true);
        for row in &t.rows {
            let cell = |c: usize| row.get(c).and_then(|v| v.as_deref()).unwrap_or(b"null");
            table.add_row(&(0..shown).map(cell).collect::<Vec<_>>());
        }
        doc.add_table(&table);
    }
    if let Some(problem) = &t.problem {
        doc.note(problem.as_bytes());
    }
    let n_rows = t.rows.len() as u64;
    match t.total {
        Some(total) if n_rows < total && n_rows > 0 => {
            doc.note(&glib::printf_strs(&tr("First %1$s of %2$s rows."), &[&count_text(n_rows), &count_text(total)]));
        }
        _ => {}
    }
    if (shown as u64) < n_columns {
        let counts = [&count_text(shown as u64)[..], &count_text(n_columns)];
        doc.note(&glib::printf_strs(&tr("First %1$s of %2$s columns."), &counts));
    }
    doc.section(tr("Schema").as_bytes());
    let mut table = DocTable::new(2);
    table.set_header(&[tr("Column"), tr("Type")]);
    table.set_max_cell_width(100);
    for (name, kind) in t.columns.iter().take(COLUMNS_NAMED) {
        table.add_row(&[name, kind]);
    }
    doc.add_table(&table);
    if t.keys.is_empty() {
        return;
    }
    doc.section(tr("Metadata").as_bytes());
    let mut table = DocTable::new(2);
    table.set_header(&[tr("Key"), tr("Value")]);
    table.set_max_cell_width(100);
    for (key, value) in &t.keys {
        let text = glib::make_valid(&value[..value.len().min(VALUE_MAX)]);
        let text: Vec<u8> = text.iter().map(|&b| if b < 0x20 { b' ' } else { b }).collect();
        table.add_row(&[&glib::make_valid(key), &text]);
    }
    doc.add_table(&table);
}

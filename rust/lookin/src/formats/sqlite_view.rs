//! SQLite database preview (formats/sqlite_view.rs): the file header, and
//! with SQLite (`have_sqlite`) the tables and views, their row counts and
//! columns and their first rows, in the order and through the filter of a
//! TableView: all of them, or one.

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::{DocWriter, TableView};

/// The header of an SQLite file
pub struct SqliteHeader {
    pub page_size: u32,
    pub page_count: u64,
    pub encoding: &'static str,
    pub user_version: u32,
    pub application_id: u32,
    pub sqlite_version: u32,
    pub wal: bool,
}

fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

/// The header of an SQLite file (its first 100 bytes at least), or none
pub fn sqlite_view_read_header(head: &[u8]) -> Option<SqliteHeader> {
    if head.len() < 100 || &head[..16] != b"SQLite format 3\0" {
        return None;
    }
    let page = ((head[16] as u32) << 8) | head[17] as u32;
    let encoding: &str = match be32(&head[56..]) {
        2 => "UTF-16le",
        3 => "UTF-16be",
        _ => "UTF-8",
    };
    Some(SqliteHeader {
        page_size: if page == 1 { 65536 } else { page },
        page_count: be32(&head[28..]) as u64,
        encoding,
        user_version: be32(&head[60..]),
        application_id: be32(&head[68..]),
        sqlite_version: be32(&head[96..]),
        wal: head[18] == 2 && head[19] == 2,
    })
}

fn field(doc: &mut DocWriter, label: String, value: &[u8]) {
    doc.field(label.as_bytes(), value);
}

fn append_header(doc: &mut DocWriter, h: &SqliteHeader) {
    let pages = glib::printf(
        &tr("%1$s × %2$u bytes"),
        &[glib::Arg::S(h.page_count.to_string().as_bytes()), glib::Arg::U(h.page_size)],
    );
    field(doc, tr("Pages"), &pages);
    field(doc, tr("Encoding"), h.encoding.as_bytes());
    let journal: &[u8] = if h.wal { b"write-ahead log (WAL)" } else { b"rollback journal" };
    field(doc, tr("Journal"), journal);
    if h.sqlite_version > 0 {
        let v = h.sqlite_version;
        field(doc, tr("Written by"), format!("{}.{}.{}", v / 1000000, (v / 1000) % 1000, v % 1000).as_bytes());
    }
    if h.user_version != 0 {
        field(doc, tr("User version"), h.user_version.to_string().as_bytes());
    }
    if h.application_id != 0 {
        field(doc, tr("Application ID"), format!("0x{:08X}", h.application_id).as_bytes());
    }
}

/// The text SQLite gives a REAL value (as sqlite3_column_text())
#[cfg(have_sqlite)]
pub use sqlite::real_text as sqlite_real_text;

/// The SQLite library (rusqlite), behind the small interface the preview uses
#[cfg(have_sqlite)]
mod sqlite {
    use crate::core::parse_error::ParseError;
    use gtk4::gio;
    use gtk4::prelude::CancellableExt;
    use rusqlite::types::ValueRef;
    use rusqlite::{Connection, OpenFlags};

    use std::sync::atomic::{AtomicI64, Ordering};
    use std::sync::Arc;

    pub const SQLITE_BLOB: i32 = 4;
    pub const SQLITE_NULL: i32 = 5;
    const SQLITE_INTEGER: i32 = 1;
    const SQLITE_FLOAT: i32 = 2;
    const SQLITE_TEXT: i32 = 3;

    /// The monotonic clock of GLib, in microseconds
    pub fn monotonic_time() -> i64 {
        gtk4::glib::monotonic_time()
    }

    /// The message of an SQLite error, as sqlite3_errmsg() gives it
    fn message(e: &rusqlite::Error) -> ParseError {
        match e {
            rusqlite::Error::SqliteFailure(_, Some(m)) => m.clone().into(),
            other => other.to_string().into(),
        }
    }

    /// An open database, closed when dropped; its queries stop at the
    /// deadline
    pub struct Db {
        conn: Connection,
        deadline: Arc<AtomicI64>,
    }

    /// A prepared statement
    pub struct Statement<'db> {
        st: rusqlite::Statement<'db>,
    }

    /// Why the rows ended before the last one
    pub enum Stop {
        /// The deadline passed (or cancelled)
        Late,
        Error(ParseError),
    }

    impl Stop {
        fn of(e: &rusqlite::Error) -> Stop {
            match e {
                rusqlite::Error::SqliteFailure(f, _) if f.code == rusqlite::ErrorCode::OperationInterrupted => {
                    Stop::Late
                }
                e => Stop::Error(message(e)),
            }
        }
    }

    /// The memory of all that SQLite holds at most, 512 MB: a query that needs
    /// more fails
    const HEAP_LIMIT: &str = "PRAGMA hard_heap_limit=536870912";

    /// The current row of a statement
    pub struct Row<'r>(&'r rusqlite::Row<'r>);

    impl Db {
        /// Opens a database URI read-only, or says why it cannot (None: no
        /// message); its queries stop too when cancel is cancelled
        pub fn open(uri: &str, cancel: Option<&gio::Cancellable>) -> Result<Db, Option<ParseError>> {
            let conn = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)
                .map_err(|e| match e {
                    rusqlite::Error::SqliteFailure(_, Some(m)) => Some(m.into()),
                    _ => None,
                })?;
            // A view may ask for values of any size
            let _ = conn.query_row(HEAP_LIMIT, [], |_| Ok(()));
            let deadline = Arc::new(AtomicI64::new(0));
            let d = Arc::clone(&deadline);
            let cancel = cancel.cloned();
            conn.progress_handler(
                1000,
                Some(move || {
                    monotonic_time() > d.load(Ordering::Relaxed) || cancel.as_ref().is_some_and(|c| c.is_cancelled())
                }),
            );
            Ok(Db { conn, deadline })
        }

        /// The queries from now on stop at this time
        pub fn set_deadline(&self, deadline: i64) {
            self.deadline.store(deadline, Ordering::Relaxed);
        }

        /// A statement of SQL (up to a NUL), or the error message
        pub fn prepare(&self, sql: &[u8]) -> Result<Statement<'_>, ParseError> {
            let sql = String::from_utf8_lossy(crate::glib::until_nul(sql));
            self.conn.prepare(&sql).map(|st| Statement { st }).map_err(|e| message(&e))
        }
    }

    impl Statement<'_> {
        pub fn column_count(&self) -> i32 {
            self.st.column_count() as i32
        }

        /// Each row in turn, until the last one or an error
        pub fn each_row(&mut self, mut f: impl FnMut(&Row)) -> Result<(), Stop> {
            let mut rows = self.st.query([]).map_err(|e| Stop::of(&e))?;
            while let Some(row) = rows.next().map_err(|e| Stop::of(&e))? {
                f(&Row(row));
            }
            Ok(())
        }
    }

    /// The text SQLite gives a REAL ("%!.15g": always a '.' in the
    /// mantissa; Inf, -Inf)
    pub fn real_text(v: f64) -> Vec<u8> {
        if v.is_infinite() {
            return if v > 0.0 { b"Inf".to_vec() } else { b"-Inf".to_vec() };
        }
        let s = crate::glib::ascii_format_number("%.15g", v);
        let (mantissa, exponent) = match s.iter().position(|&c| c == b'e') {
            Some(e) => s.split_at(e),
            None => (&s[..], &[][..]),
        };
        if mantissa.contains(&b'.') {
            return s.clone();
        }
        [mantissa, b".0", exponent].concat()
    }

    impl Row<'_> {
        fn value(&self, col: i32) -> Option<ValueRef<'_>> {
            self.0.get_ref(col as usize).ok()
        }

        pub fn column_type(&self, col: i32) -> i32 {
            match self.value(col) {
                Some(ValueRef::Integer(_)) => SQLITE_INTEGER,
                Some(ValueRef::Real(_)) => SQLITE_FLOAT,
                Some(ValueRef::Text(_)) => SQLITE_TEXT,
                Some(ValueRef::Blob(_)) => SQLITE_BLOB,
                _ => SQLITE_NULL,
            }
        }

        pub fn column_bytes(&self, col: i32) -> i32 {
            match self.value(col) {
                Some(ValueRef::Text(b) | ValueRef::Blob(b)) => b.len() as i32,
                Some(ValueRef::Integer(i)) => i.to_string().len() as i32,
                Some(ValueRef::Real(r)) => real_text(r).len() as i32,
                _ => 0,
            }
        }

        /// The value of a number
        pub fn number(&self, col: i32) -> Option<f64> {
            match self.value(col)? {
                ValueRef::Integer(i) => Some(i as f64),
                ValueRef::Real(r) => Some(r),
                _ => None,
            }
        }

        /// The first max bytes of a text
        pub fn text_start(&self, col: i32, max: usize) -> Option<Vec<u8>> {
            match self.value(col)? {
                ValueRef::Text(b) => Some(crate::glib::until_nul(&b[..b.len().min(max)]).to_vec()),
                _ => self.text(col),
            }
        }

        /// The text of a cell as sqlite3_column_text() gives it, up to a
        /// NUL (None for NULL)
        pub fn text(&self, col: i32) -> Option<Vec<u8>> {
            let t = match self.value(col)? {
                ValueRef::Null => return None,
                ValueRef::Integer(i) => i.to_string().into_bytes(),
                ValueRef::Real(r) => real_text(r),
                ValueRef::Text(b) | ValueRef::Blob(b) => b.to_vec(),
            };
            Some(crate::glib::until_nul(&t).to_vec())
        }

        pub fn int64(&self, col: i32) -> i64 {
            match self.value(col) {
                Some(ValueRef::Integer(i)) => i,
                Some(ValueRef::Real(r)) => r as i64,
                Some(ValueRef::Text(t)) => crate::glib::ascii_strtoll(t).0,
                _ => 0,
            }
        }
    }
}

#[cfg(have_sqlite)]
mod database {
    use super::sqlite::{monotonic_time, Db, Row, Stop, SQLITE_BLOB, SQLITE_NULL};
    use crate::core::parse_error::ParseError;
    use crate::formats::table_order::{matches_text, shown_rows, FirstRows, RowOrder, SortKey, SHOWN_ROWS};
    use crate::gettext::tr;
    use crate::glib;
    use crate::preview::preview_doc::PreviewStyle;
    use crate::preview::preview_doc::{count_text, DocTable, DocWriter, TableView};
    use gtk4::gio::{self, IOErrorEnum};

    /// Queries stop after this long (a count(*) on a huge table)
    const QUERY_BUDGET_US: i64 = 60 * 1000;
    /// All the tables together, read whole to sort or filter them
    const WHOLE_BUDGET_US: i64 = 5 * 1000 * 1000;
    const MAX_COLS: i32 = 100;
    /// Bytes kept of a cell, more than the table shows
    const CELL_BYTES: usize = 400;

    /// The columns SELECT * gives of a table. Statement::column_name() of
    /// rusqlite panics on a name that is not UTF-8 (a damaged file).
    fn column_names(db: &Db, table: &[u8]) -> Vec<Vec<u8>> {
        let name = String::from_utf8_lossy(table).replace('\'', "''");
        let sql = format!("SELECT name FROM pragma_table_xinfo('{name}') WHERE hidden <> 1 ORDER BY cid");
        let mut names = Vec::new();
        if let Ok(mut st) = db.prepare(sql.as_bytes()) {
            let _ = st.each_row(|row| names.push(glib::make_valid(&row.text(0).unwrap_or_default())));
        }
        names
    }

    fn quote_ident(name: &[u8]) -> Vec<u8> {
        let mut s = b"\"".to_vec();
        for &c in name {
            if c == b'"' {
                s.push(b'"');
            }
            s.push(c);
        }
        s.push(b'"');
        s
    }

    /// g_uri_escape_string(path, "/", FALSE): every byte but the unreserved
    /// ones and '/' as %XX
    fn uri_escape_path(path: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(path.len());
        for &c in path {
            if c.is_ascii_alphanumeric() || matches!(c, b'-' | b'.' | b'_' | b'~' | b'/') {
                out.push(c);
            } else {
                out.extend_from_slice(format!("%{c:02X}").as_bytes());
            }
        }
        out
    }

    /// Text of a result cell, its first max bytes: blobs and NULLs named, long
    /// text cut by the table
    fn cell_text(row: &Row, col: i32, max: usize) -> Vec<u8> {
        match row.column_type(col) {
            SQLITE_NULL => b"NULL".to_vec(),
            SQLITE_BLOB => [&b"<blob "[..], &glib::format_size(row.column_bytes(col) as u64), b">"].concat(),
            _ => glib::make_valid(&row.text_start(col, max).unwrap_or_default()),
        }
    }

    struct SchemaItem {
        name: Option<Vec<u8>>,
        kind: Option<Vec<u8>>, // "table" / "view"
        sql: Option<Vec<u8>>,
    }

    /// Row count of a table, or -1 if it takes too long
    fn count_rows(db: &Db, table: &[u8]) -> i64 {
        let sql = [&b"SELECT count(*) FROM "[..], &quote_ident(table)].concat();
        db.set_deadline(monotonic_time() + QUERY_BUDGET_US);
        let mut n = -1;
        if let Ok(mut st) = db.prepare(&sql) {
            let mut first = true;
            let _ = st.each_row(|row| {
                if first {
                    n = row.int64(0);
                    first = false;
                }
            });
        }
        n
    }

    /// The rows of a table to show
    struct TableRows {
        columns: Vec<Vec<u8>>,
        rows: Vec<Vec<Vec<u8>>>,
        /// Those that passed the filter
        found: u64,
        /// Those read
        read: u64,
        /// Not all of them were
        stop: Option<Stop>,
    }

    /// The first limit rows of a table, in its order and through the filter
    /// of view: all its rows are read for them, until whole_deadline
    fn read_rows(
        db: &Db,
        table: &[u8],
        index: u32,
        view: Option<&TableView>,
        limit: usize,
        whole_deadline: i64,
    ) -> Result<TableRows, ParseError> {
        let filtered = view.is_some_and(|v| !v.filter.trim().is_empty());
        let sort = view.and_then(|v| v.sort(index)).map(|s| s.column as i32);
        let mut sql = [&b"SELECT * FROM "[..], &quote_ident(table)].concat();
        let mut deadline = monotonic_time() + QUERY_BUDGET_US;
        if filtered || sort.is_some() {
            deadline = deadline.max(whole_deadline);
        } else {
            sql.extend_from_slice(format!(" LIMIT {}", limit + 1).as_bytes()); // (one more: whether there are)
        }
        db.set_deadline(deadline);
        let mut st = db.prepare(&sql)?;
        let n_cols = st.column_count();
        let mut columns = column_names(db, table);
        columns.resize(n_cols as usize, Vec::new());
        let plain = TableView::default();
        let order = RowOrder::new(view.unwrap_or(&plain), index, b',');
        let mut first = FirstRows::new(&order, limit);
        let mut read = 0;
        let stop = st.each_row(|row| {
            read += 1;
            // The filter looks at whole cells, the order at one
            let cells: Vec<Vec<u8>> = if filtered {
                (0..n_cols).map(|c| cell_text(row, c, usize::MAX)).collect()
            } else {
                (0..n_cols).map(|c| if sort == Some(c) { cell_text(row, c, CELL_BYTES) } else { Vec::new() }).collect()
            };
            let Some(mut key) = order.key(&cells, sort.and_then(|c| row.number(c))) else { return };
            if sort.is_some_and(|c| row.column_type(c) == SQLITE_NULL) {
                key = SortKey::Empty; // not the text "NULL"
            }
            first.add(key, || (0..n_cols.min(MAX_COLS)).map(|c| cell_text(row, c, CELL_BYTES)).collect());
        });
        Ok(TableRows { columns, found: first.seen, rows: first.finish(), read, stop: stop.err() })
    }

    fn append_rows(doc: &mut DocWriter, t: &TableRows, index: u32, view: Option<&TableView>, limit: usize) {
        let filtered = view.is_some_and(|v| !v.filter.trim().is_empty());
        let sort = view.and_then(|v| v.sort(index));
        if filtered {
            doc.note(&matches_text(t.found));
        }
        match &t.stop {
            Some(Stop::Late) => {
                doc.note(&glib::printf_s(
                    &tr("Stopped after %s rows: reading them all takes too long."),
                    &count_text(t.read),
                ));
                if filtered || sort.is_some() {
                    doc.note(tr("The rest of the table is neither sorted nor filtered.").as_bytes());
                }
            }
            Some(Stop::Error(e)) => doc.note(e.message().as_bytes()),
            None => {}
        }
        if t.rows.is_empty() && !filtered {
            if t.stop.is_none() {
                doc.note(tr("(empty)").as_bytes());
            }
            return;
        }
        let n_cols = t.columns.len().min(MAX_COLS as usize);
        let mut table = DocTable::new(n_cols.max(1) as u32);
        table.set_header(&t.columns[..n_cols]);
        table.set_sortable(index, sort);
        for cells in &t.rows {
            table.add_row(cells);
        }
        doc.add_table(&table);
        if t.found > limit as u64 {
            doc.note(&glib::printf_u(&tr("Showing the first %u rows."), &[limit as u32]));
        }
        if t.columns.len() > n_cols {
            doc.note(tr("Showing the first 100 columns.").as_bytes());
        }
    }

    /// Column names of a table, comma separated
    fn table_columns(db: &Db, table: &[u8]) -> Vec<u8> {
        let sql = [&b"PRAGMA table_info("[..], &quote_ident(table), b")"].concat();
        let mut cols = Vec::new();
        if let Ok(mut st) = db.prepare(&sql) {
            let _ = st.each_row(|row| {
                if !cols.is_empty() {
                    cols.extend_from_slice(b", ");
                }
                cols.extend_from_slice(&row.text(1).unwrap_or_default());
            });
        }
        cols
    }

    /// The SQL of a table on one line, cut after 160 characters
    fn append_sql(doc: &mut DocWriter, sql: &[u8]) {
        let one_line: Vec<u8> =
            glib::until_nul(sql).iter().map(|&c| if matches!(c, b'\n' | b'\r' | b'\t') { b' ' } else { c }).collect();
        if glib::utf8_strlen(&one_line) > 160 {
            doc.append_styled(PreviewStyle::Comment, &glib::utf8_substring(&one_line, 0, 160));
            doc.append_styled(PreviewStyle::Comment, "…\n".as_bytes());
        } else {
            doc.append_styled(PreviewStyle::Comment, &one_line);
            doc.append_styled(PreviewStyle::Comment, b"\n");
        }
    }

    /// The tables shown: their type, row count and columns
    fn append_list(doc: &mut DocWriter, db: &Db, items: &[(u32, &SchemaItem)]) {
        let mut list = DocTable::new(4);
        list.set_header(&[tr("Name"), tr("Type"), tr("Rows"), tr("Columns")].map(|h| h.into_bytes()));
        list.set_right_aligned(2);
        list.set_max_cell_width(60);
        for (_, it) in items {
            let name = it.name.as_deref().unwrap_or_default();
            let n = count_rows(db, name);
            let rows = if n >= 0 { n.to_string().into_bytes() } else { b"many".to_vec() };
            let cols = table_columns(db, name);
            list.add_row(&[name, it.kind.as_deref().unwrap_or_default(), &rows, &cols]);
        }
        doc.add_table(&list);
    }

    pub(super) fn append_database(
        doc: &mut DocWriter,
        path: &[u8],
        view: Option<&TableView>,
        cancel: Option<&gio::Cancellable>,
    ) -> Result<(), gtk4::glib::Error> {
        let uri =
            glib::lossy(&[&b"file:"[..], &uri_escape_path(glib::until_nul(path)), b"?mode=ro&immutable=1"].concat());
        let db = match Db::open(&uri, cancel) {
            Ok(db) => db,
            Err(message) => {
                return Err(glib::io_error(
                    IOErrorEnum::Failed,
                    message.unwrap_or_else(|| tr("cannot open").into()).message().as_bytes(),
                ))
            }
        };
        db.set_deadline(monotonic_time() + QUERY_BUDGET_US);

        let mut st = db
            .prepare(b"SELECT type, name, sql FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY type, name")
            ?;
        let mut items = Vec::new();
        let read = st.each_row(|row| items.push(SchemaItem { kind: row.text(0), name: row.text(1), sql: row.text(2) }));
        drop(st);
        if let (true, Err(Stop::Error(message))) = (items.is_empty(), read) {
            return Err(message.into());
        }

        if items.is_empty() {
            doc.note(tr("\nNo tables yet.").as_bytes());
            return Ok(());
        }
        doc.append(b"\n");
        let shown = if items.len() > 1 { view.and_then(|v| v.sheet) } else { Some(0) };
        doc.set_sheets(
            items.iter().map(|it| it.name.clone().unwrap_or_default()).collect(),
            shown,
            tr("All Tables").as_bytes(),
        );
        let filtered = view.is_some_and(|v| !v.filter.trim().is_empty());
        let items: Vec<(u32, &SchemaItem)> = (0..).zip(&items).filter(|(i, _)| shown.is_none_or(|s| s == *i)).collect();
        if !filtered {
            append_list(doc, &db, &items);
        }
        let limit = if shown.is_some() { SHOWN_ROWS } else { shown_rows(items.len()) };
        let whole_deadline = monotonic_time() + WHOLE_BUDGET_US;
        let mut any = false;
        for (i, it) in items {
            let name = it.name.as_deref().unwrap_or_default();
            let rows = read_rows(&db, name, i, view, limit, whole_deadline);
            // On the page of all the tables, only those with a row found
            if shown.is_none() && filtered && rows.as_ref().map_or(true, |r| r.found == 0 && r.stop.is_none()) {
                continue;
            }
            any = true;
            doc.section(name);
            if let Some(sql) = &it.sql {
                append_sql(doc, sql);
            }
            match rows {
                Ok(rows) => append_rows(doc, &rows, i, view, limit),
                Err(e) => doc.note(e.message().as_bytes()),
            }
        }
        if filtered && !any {
            doc.note(&matches_text(0));
        }
        Ok(())
    }
}

/// The header fields, and with SQLite the tables, their row counts and
/// columns and their first rows as view asks; or why there are none
pub fn sqlite_view_append(
    doc: &mut DocWriter,
    path: &[u8],
    head: &[u8],
    view: Option<&TableView>,
    cancel: Option<&gtk4::gio::Cancellable>,
) -> Result<(), gtk4::glib::Error> {
    let Some(header) = sqlite_view_read_header(head) else {
        return Err(glib::io_error(gtk4::gio::IOErrorEnum::InvalidData, tr("not an SQLite database").as_bytes()));
    };
    append_header(doc, &header);
    #[cfg(have_sqlite)]
    {
        database::append_database(doc, path, view, cancel)
    }
    #[cfg(not(have_sqlite))]
    {
        let _ = (path, view, cancel);
        doc.note(tr("\nTables are listed when LookinFiles is built with SQLite (libsqlite3-dev).").as_bytes());
        Ok(())
    }
}

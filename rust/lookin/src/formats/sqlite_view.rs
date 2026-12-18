//! SQLite database preview (formats/sqlite_view.rs): the file header, and
//! with SQLite (`have_sqlite`) the tables, their row counts and columns and
//! the first rows of the first tables.

use crate::preview::preview_doc::DocWriter;
use crate::gettext::tr;
use crate::glib;
use std::ffi::{c_uint, CStr};

/// The header of an SQLite file
pub struct SqliteHeader {
    pub page_size: c_uint,
    pub page_count: u64,
    pub encoding: &'static CStr,
    pub user_version: u32,
    pub application_id: u32,
    pub sqlite_version: u32,
    pub wal: bool,
}

/// SQLITE_VIEW_ROWS, SQLITE_VIEW_TABLES (sqlite_view.rs)
#[cfg(have_sqlite)]
const VIEW_ROWS: std::ffi::c_int = 50;
#[cfg(have_sqlite)]
const VIEW_TABLES: usize = 3;

fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

/// The header of an SQLite file (its first 100 bytes at least), or none
pub fn sqlite_view_read_header(head: &[u8]) -> Option<SqliteHeader> {
    if head.len() < 100 || &head[..16] != b"SQLite format 3\0" {
        return None;
    }
    let page = ((head[16] as c_uint) << 8) | head[17] as c_uint;
    let encoding: &CStr = match be32(&head[56..]) {
        2 => c"UTF-16le",
        3 => c"UTF-16be",
        _ => c"UTF-8",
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

fn field(doc: &mut DocWriter, label: std::ffi::CString, value: &[u8]) {
    doc.field(label.as_bytes(), value);
}

fn append_header(doc: &mut DocWriter, h: &SqliteHeader) {
    let pages = glib::printf(&tr("%1$s × %2$u bytes"), &[glib::Arg::S(h.page_count.to_string().as_bytes()), glib::Arg::U(h.page_size)]);
    field(doc, tr("Pages"), &pages);
    field(doc, tr("Encoding"), h.encoding.to_bytes());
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

/// The SQLite library, behind a small safe interface
#[cfg(have_sqlite)]
mod sqlite {
    use std::cell::Cell;
    use std::ffi::{c_char, c_int, c_void, CStr};
    use std::ptr::{null, null_mut};

    pub const SQLITE_OK: c_int = 0;
    pub const SQLITE_ROW: c_int = 100;
    pub const SQLITE_BLOB: c_int = 4;
    pub const SQLITE_NULL: c_int = 5;
    const SQLITE_OPEN_READONLY: c_int = 0x1;
    const SQLITE_OPEN_URI: c_int = 0x40;

    #[repr(C)]
    struct Sqlite3 {
        _private: [u8; 0],
    }

    #[repr(C)]
    struct Stmt {
        _private: [u8; 0],
    }

    type Progress = unsafe extern "C" fn(*mut c_void) -> c_int;

    extern "C" {
        fn sqlite3_open_v2(filename: *const c_char, db: *mut *mut Sqlite3, flags: c_int, vfs: *const c_char) -> c_int;
        fn sqlite3_close(db: *mut Sqlite3) -> c_int;
        fn sqlite3_errmsg(db: *mut Sqlite3) -> *const c_char;
        fn sqlite3_progress_handler(db: *mut Sqlite3, n: c_int, handler: Option<Progress>, data: *mut c_void);
        fn sqlite3_prepare_v2(db: *mut Sqlite3, sql: *const c_char, n: c_int, stmt: *mut *mut Stmt, tail: *mut *const c_char) -> c_int;
        fn sqlite3_step(stmt: *mut Stmt) -> c_int;
        fn sqlite3_finalize(stmt: *mut Stmt) -> c_int;
        fn sqlite3_column_count(stmt: *mut Stmt) -> c_int;
        fn sqlite3_column_name(stmt: *mut Stmt, col: c_int) -> *const c_char;
        fn sqlite3_column_type(stmt: *mut Stmt, col: c_int) -> c_int;
        fn sqlite3_column_bytes(stmt: *mut Stmt, col: c_int) -> c_int;
        fn sqlite3_column_text(stmt: *mut Stmt, col: c_int) -> *const u8;
        fn sqlite3_column_int64(stmt: *mut Stmt, col: c_int) -> i64;
    }

    /// The monotonic clock of GLib, in microseconds
    pub fn monotonic_time() -> i64 {
        gtk4::glib::monotonic_time()
    }

    /// Stops a query once the clock passed the deadline (a Cell<i64>)
    unsafe extern "C" fn progress(data: *mut c_void) -> c_int {
        (monotonic_time() > (*(data as *const Cell<i64>)).get()) as c_int
    }

    /// An open database, closed when dropped; its queries stop at the
    /// deadline
    pub struct Db {
        handle: *mut Sqlite3,
        /// Boxed: the progress handler reads it until the database is closed
        deadline: Box<Cell<i64>>,
    }

    /// A prepared statement, finalized when dropped
    pub struct Statement<'db> {
        stmt: *mut Stmt,
        _db: std::marker::PhantomData<&'db Db>,
    }

    impl Db {
        /// Opens a database URI read-only, or says why it cannot (None: no
        /// handle to ask)
        pub fn open(uri: &CStr) -> Result<Db, Option<Vec<u8>>> {
            let mut handle = null_mut();
            // SAFETY: a C string and a handle location
            let rc = unsafe { sqlite3_open_v2(uri.as_ptr(), &mut handle, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, null()) };
            let db = Db { handle, deadline: Box::new(Cell::new(0)) };
            if rc != SQLITE_OK {
                return Err((!db.handle.is_null()).then(|| db.errmsg()));
            }
            // SAFETY: an open database; the deadline lives as long as it
            unsafe { sqlite3_progress_handler(db.handle, 1000, Some(progress), (&*db.deadline as *const Cell<i64>).cast_mut().cast()) };
            Ok(db)
        }

        /// The queries from now on stop at this time
        pub fn set_deadline(&self, deadline: i64) {
            self.deadline.set(deadline);
        }

        /// The message of the last error
        pub fn errmsg(&self) -> Vec<u8> {
            // SAFETY: a database (or NULL: "out of memory"); a C string it keeps
            unsafe { CStr::from_ptr(sqlite3_errmsg(self.handle)) }.to_bytes().to_vec()
        }

        /// A statement of SQL (up to a NUL), or the error code
        pub fn prepare(&self, sql: &[u8]) -> Result<Statement<'_>, c_int> {
            let sql = crate::glib::cstring(sql);
            let mut stmt = null_mut();
            // SAFETY: an open database, a C string, a statement location
            let rc = unsafe { sqlite3_prepare_v2(self.handle, sql.as_ptr(), -1, &mut stmt, null_mut()) };
            let st = Statement { stmt, _db: std::marker::PhantomData };
            if rc == SQLITE_OK {
                Ok(st)
            } else {
                Err(rc)
            }
        }
    }

    impl Drop for Db {
        fn drop(&mut self) {
            // SAFETY: NULL or a database of sqlite3_open_v2(), closed once
            // (its statements, borrowing it, are gone)
            unsafe { sqlite3_close(self.handle) };
        }
    }

    impl Statement<'_> {
        /// The next row: true while there is one (&mut: the texts of the
        /// row before are gone)
        pub fn step(&mut self) -> bool {
            // SAFETY: a statement (NULL for an empty SQL: SQLITE_MISUSE)
            unsafe { sqlite3_step(self.stmt) == SQLITE_ROW }
        }

        pub fn column_count(&self) -> c_int {
            // SAFETY: a statement
            unsafe { sqlite3_column_count(self.stmt) }
        }

        pub fn column_name(&self, col: c_int) -> Option<Vec<u8>> {
            // SAFETY: a statement; NULL or a C string it keeps
            unsafe { crate::glib::cstr(sqlite3_column_name(self.stmt, col)).map(<[u8]>::to_vec) }
        }

        pub fn column_type(&self, col: c_int) -> c_int {
            // SAFETY: a statement on a row
            unsafe { sqlite3_column_type(self.stmt, col) }
        }

        pub fn column_bytes(&self, col: c_int) -> c_int {
            // SAFETY: a statement on a row
            unsafe { sqlite3_column_bytes(self.stmt, col) }
        }

        /// The text of a cell, up to a NUL (None for NULL)
        pub fn text(&self, col: c_int) -> Option<&[u8]> {
            // SAFETY: a statement on a row; NULL or a C string kept until
            // the next step or the end of the statement, which both need
            // the statement unborrowed
            unsafe { crate::glib::cstr(sqlite3_column_text(self.stmt, col).cast()) }
        }

        pub fn int64(&self, col: c_int) -> i64 {
            // SAFETY: a statement on a row
            unsafe { sqlite3_column_int64(self.stmt, col) }
        }
    }

    impl Drop for Statement<'_> {
        fn drop(&mut self) {
            // SAFETY: NULL or a statement of sqlite3_prepare_v2(), finalized once
            unsafe { sqlite3_finalize(self.stmt) };
        }
    }
}

#[cfg(have_sqlite)]
mod database {
    use super::sqlite::{monotonic_time, Db, Statement, SQLITE_BLOB, SQLITE_NULL};
    use super::{VIEW_ROWS, VIEW_TABLES};
    use crate::preview::preview_doc::{DocTable, DocWriter};
    use crate::gettext::tr;
    use crate::glib;
    use gtk4::gio::IOErrorEnum;
    use std::ffi::{c_int, c_uint};

    /// Queries stop after this long (a count(*) on a huge table)
    const QUERY_BUDGET_US: i64 = 60 * 1000;
    /// PREVIEW_STYLE_COMMENT
    const STYLE_COMMENT: c_int = 15;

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

    /// Text of a result cell: blobs and NULLs named, long text cut by the table
    fn cell_text(st: &Statement, col: c_int) -> Vec<u8> {
        match st.column_type(col) {
            SQLITE_NULL => b"NULL".to_vec(),
            SQLITE_BLOB => [&b"<blob "[..], &glib::format_size(st.column_bytes(col) as u64), b">"].concat(),
            _ => glib::make_valid(st.text(col).unwrap_or_default()),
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
        match db.prepare(&sql) {
            Ok(mut st) => {
                if st.step() {
                    st.int64(0)
                } else {
                    -1
                }
            }
            Err(_) => -1,
        }
    }

    fn append_rows(doc: &mut DocWriter, db: &Db, table: &[u8]) {
        let sql = [&b"SELECT * FROM "[..], &quote_ident(table), format!(" LIMIT {VIEW_ROWS}").as_bytes()].concat();
        db.set_deadline(monotonic_time() + QUERY_BUDGET_US);
        let Ok(mut st) = db.prepare(&sql) else {
            doc.note(&db.errmsg());
            return;
        };
        let n_cols = st.column_count();
        let mut t = DocTable::new(n_cols.max(1) as c_uint);
        let names: Vec<Vec<u8>> = (0..n_cols).map(|c| st.column_name(c).unwrap_or_default()).collect();
        t.set_header(&names);
        while st.step() {
            let cells: Vec<Vec<u8>> = (0..n_cols).map(|c| cell_text(&st, c)).collect();
            t.add_row(&cells);
        }
        drop(st);
        if t.n_rows() == 0 {
            doc.note(tr("(empty)").as_bytes());
        } else {
            doc.add_table(&t);
        }
    }

    /// Column names of a table, comma separated
    fn table_columns(db: &Db, table: &[u8]) -> Vec<u8> {
        let sql = [&b"PRAGMA table_info("[..], &quote_ident(table), b")"].concat();
        let mut cols = Vec::new();
        if let Ok(mut st) = db.prepare(&sql) {
            while st.step() {
                if !cols.is_empty() {
                    cols.extend_from_slice(b", ");
                }
                cols.extend_from_slice(st.text(1).unwrap_or_default());
            }
        }
        cols
    }

    /// The SQL of a table on one line, cut after 160 characters
    fn append_sql(doc: &mut DocWriter, sql: &[u8]) {
        let one_line: Vec<u8> = glib::until_nul(sql).iter().map(|&c| if matches!(c, b'\n' | b'\r' | b'\t') { b' ' } else { c }).collect();
        if glib::utf8_strlen(&one_line) > 160 {
            doc.append_styled(STYLE_COMMENT, &glib::utf8_substring(&one_line, 0, 160));
            doc.append_styled(STYLE_COMMENT, "…\n".as_bytes());
        } else {
            doc.append_styled(STYLE_COMMENT, &one_line);
            doc.append_styled(STYLE_COMMENT, b"\n");
        }
    }

    pub(super) fn append_database(doc: &mut DocWriter, path: &[u8]) -> Result<(), gtk4::glib::Error> {
        let uri = glib::cstring(&[&b"file:"[..], &uri_escape_path(glib::until_nul(path)), b"?mode=ro&immutable=1"].concat());
        let db = match Db::open(&uri) {
            Ok(db) => db,
            Err(message) => return Err(glib::io_error(IOErrorEnum::Failed, &message.unwrap_or_else(|| tr("cannot open").into_bytes()))),
        };
        db.set_deadline(monotonic_time() + QUERY_BUDGET_US);

        let mut st = db
            .prepare(b"SELECT type, name, sql FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY type, name")
            .map_err(|_| glib::io_error(IOErrorEnum::InvalidData, &db.errmsg()))?;
        let mut items = Vec::new();
        while st.step() {
            let owned = |b: Option<&[u8]>| b.map(<[u8]>::to_vec);
            items.push(SchemaItem { kind: owned(st.text(0)), name: owned(st.text(1)), sql: owned(st.text(2)) });
        }
        drop(st);

        if items.is_empty() {
            doc.note(tr("\nNo tables yet.").as_bytes());
            return Ok(());
        }
        doc.append(b"\n");
        let mut list = DocTable::new(4);
        list.set_header(&[tr("Name"), tr("Type"), tr("Rows"), tr("Columns")].map(|h| h.into_bytes()));
        list.set_right_aligned(2);
        list.set_max_cell_width(60);
        for it in &items {
            let name = it.name.as_deref().unwrap_or_default();
            let n = count_rows(&db, name);
            let rows = if n >= 0 { n.to_string().into_bytes() } else { b"many".to_vec() };
            let cols = table_columns(&db, name);
            list.add_row(&[name, it.kind.as_deref().unwrap_or_default(), &rows, &cols]);
        }
        doc.add_table(&list);
        for it in items.iter().filter(|it| it.kind.as_deref() == Some(b"table")).take(VIEW_TABLES) {
            let name = it.name.as_deref().unwrap_or_default();
            doc.section(name);
            if let Some(sql) = &it.sql {
                append_sql(doc, sql);
            }
            append_rows(doc, &db, name);
        }
        Ok(())
    }
}

/// The header fields, and with SQLite the tables, their row counts and
/// columns and the first rows of the first tables; or why there are none
pub fn sqlite_view_append(doc: &mut DocWriter, path: &[u8], head: &[u8]) -> Result<(), gtk4::glib::Error> {
    let Some(header) = sqlite_view_read_header(head) else {
        return Err(glib::io_error(gtk4::gio::IOErrorEnum::InvalidData, tr("not an SQLite database").as_bytes()));
    };
    append_header(doc, &header);
    #[cfg(have_sqlite)]
    {
        database::append_database(doc, path)
    }
    #[cfg(not(have_sqlite))]
    {
        let _ = path;
        doc.note(tr("\nTables are listed when LookinFiles is built with SQLite (libsqlite3-dev).").as_bytes());
        Ok(())
    }
}

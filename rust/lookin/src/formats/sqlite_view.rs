//! SQLite database preview (src/formats/sqlite_view.h): the file header, and
//! with SQLite (`have_sqlite`) the tables, their row counts and columns and
//! the first rows of the first tables.

use crate::capi::preview_doc::{self as pd, PreviewDoc};
use crate::gettext::tr;
use crate::glib::{self, Gboolean};
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};

/// SqliteHeader (sqlite_view.h)
#[repr(C)]
pub struct SqliteHeader {
    pub page_size: c_uint,
    pub page_count: u64,
    pub encoding: *const c_char,
    pub user_version: u32,
    pub application_id: u32,
    pub sqlite_version: u32,
    pub wal: Gboolean,
}

/// SQLITE_VIEW_ROWS, SQLITE_VIEW_TABLES (sqlite_view.h)
#[cfg(have_sqlite)]
const VIEW_ROWS: c_int = 50;
#[cfg(have_sqlite)]
const VIEW_TABLES: usize = 3;

/// G_IO_ERROR_FAILED, G_IO_ERROR_INVALID_DATA
#[cfg(have_sqlite)]
const IO_ERROR_FAILED: c_int = 0;
const IO_ERROR_INVALID_DATA: c_int = 35;

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
}

unsafe fn set_error(error: *mut *mut c_void, code: c_int, message: *const c_char) {
    g_set_error_literal(error, g_io_error_quark(), code, message);
}

fn be32(p: &[u8]) -> u32 {
    u32::from_be_bytes([p[0], p[1], p[2], p[3]])
}

/// The header of an SQLite file, or none
fn read_header(head: &[u8]) -> Option<SqliteHeader> {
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
        encoding: encoding.as_ptr(),
        user_version: be32(&head[60..]),
        application_id: be32(&head[68..]),
        sqlite_version: be32(&head[96..]),
        wal: (head[18] == 2 && head[19] == 2) as Gboolean,
    })
}

/// The bytes of a head (none for NULL)
unsafe fn head_bytes<'a>(head: *const u8, len: usize) -> &'a [u8] {
    if head.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(head, len)
    }
}

/// # Safety
/// `head` holds `len` bytes (or is NULL with 0); `header` is a SqliteHeader
/// to fill.
#[no_mangle]
pub unsafe extern "C" fn sqlite_view_read_header(head: *const u8, len: usize, header: *mut SqliteHeader) -> Gboolean {
    match read_header(head_bytes(head, len)) {
        Some(h) => {
            *header = h;
            1
        }
        None => 0,
    }
}

unsafe fn field(doc: *mut PreviewDoc, label: std::ffi::CString, value: &[u8]) {
    pd::preview_doc_field(doc, label.as_ptr(), glib::cstring(value).as_ptr());
}

unsafe fn append_header(doc: *mut PreviewDoc, h: &SqliteHeader) {
    let count = glib::cstring(h.page_count.to_string().as_bytes());
    let pages = glib::take(glib::g_strdup_printf(tr("%1$s × %2$u bytes").as_ptr(), count.as_ptr(), h.page_size)).unwrap_or_default();
    field(doc, tr("Pages"), &pages);
    pd::preview_doc_field(doc, tr("Encoding").as_ptr(), h.encoding);
    let journal: &[u8] = if h.wal != 0 { b"write-ahead log (WAL)" } else { b"rollback journal" };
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

#[cfg(have_sqlite)]
mod database {
    use super::{set_error, IO_ERROR_FAILED, IO_ERROR_INVALID_DATA, VIEW_ROWS, VIEW_TABLES};
    use crate::capi::preview_doc::{self as pd, PreviewDoc};
    use crate::gettext::tr;
    use crate::glib;
    use std::ffi::{c_char, c_int, c_uint, c_void};
    use std::ptr::{null, null_mut};

    /// Queries stop after this long (a count(*) on a huge table)
    const QUERY_BUDGET_US: i64 = 60 * 1000;

    const SQLITE_OK: c_int = 0;
    const SQLITE_ROW: c_int = 100;
    const SQLITE_BLOB: c_int = 4;
    const SQLITE_NULL: c_int = 5;
    const SQLITE_OPEN_READONLY: c_int = 0x1;
    const SQLITE_OPEN_URI: c_int = 0x40;
    /// PREVIEW_STYLE_COMMENT
    const STYLE_COMMENT: c_int = 15;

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

        fn g_get_monotonic_time() -> i64;
        fn g_format_size(size: u64) -> *mut c_char;
        fn g_utf8_substring(s: *const c_char, start: std::ffi::c_long, end: std::ffi::c_long) -> *mut c_char;
        fn preview_table_get_n_rows(table: *const pd::PreviewTable) -> c_uint;
    }

    unsafe extern "C" fn progress(data: *mut c_void) -> c_int {
        (g_get_monotonic_time() > *(data as *const i64)) as c_int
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

    /// A prepared statement, finalized when dropped
    struct Statement(*mut Stmt);

    impl Statement {
        unsafe fn prepare(db: *mut Sqlite3, sql: &[u8]) -> (c_int, Statement) {
            let sql = glib::cstring(sql);
            let mut st = null_mut();
            let rc = sqlite3_prepare_v2(db, sql.as_ptr(), -1, &mut st, null_mut());
            (rc, Statement(st))
        }

        unsafe fn text(&self, col: c_int) -> Option<&[u8]> {
            glib::cstr(sqlite3_column_text(self.0, col).cast())
        }
    }

    impl Drop for Statement {
        fn drop(&mut self) {
            // SAFETY: NULL or a statement of sqlite3_prepare_v2(), finalized once
            unsafe { sqlite3_finalize(self.0) };
        }
    }

    /// Text of a result cell: blobs and NULLs named, long text cut by the table
    unsafe fn cell_text(st: &Statement, col: c_int) -> Vec<u8> {
        match sqlite3_column_type(st.0, col) {
            SQLITE_NULL => b"NULL".to_vec(),
            SQLITE_BLOB => {
                let size = glib::take(g_format_size(sqlite3_column_bytes(st.0, col) as u64)).unwrap_or_default();
                [&b"<blob "[..], &size, b">"].concat()
            }
            _ => {
                let text = sqlite3_column_text(st.0, col).cast::<c_char>();
                glib::take(glib::g_utf8_make_valid(if text.is_null() { c"".as_ptr() } else { text }, -1)).unwrap_or_default()
            }
        }
    }

    struct SchemaItem {
        name: Option<Vec<u8>>,
        kind: Option<Vec<u8>>, // "table" / "view"
        sql: Option<Vec<u8>>,
    }

    /// Row count of a table, or -1 if it takes too long
    unsafe fn count_rows(db: *mut Sqlite3, table: &[u8], deadline: &mut i64) -> i64 {
        let sql = [&b"SELECT count(*) FROM "[..], &quote_ident(table)].concat();
        *deadline = g_get_monotonic_time() + QUERY_BUDGET_US;
        let (rc, st) = Statement::prepare(db, &sql);
        if rc == SQLITE_OK && sqlite3_step(st.0) == SQLITE_ROW {
            sqlite3_column_int64(st.0, 0)
        } else {
            -1
        }
    }

    unsafe fn append_rows(doc: *mut PreviewDoc, db: *mut Sqlite3, table: &[u8], deadline: &mut i64) {
        let sql = [&b"SELECT * FROM "[..], &quote_ident(table), format!(" LIMIT {VIEW_ROWS}").as_bytes()].concat();
        *deadline = g_get_monotonic_time() + QUERY_BUDGET_US;
        let (rc, st) = Statement::prepare(db, &sql);
        if rc != SQLITE_OK {
            pd::preview_doc_note(doc, sqlite3_errmsg(db));
            return;
        }
        let n_cols = sqlite3_column_count(st.0);
        let table = pd::preview_table_new(n_cols.max(1) as c_uint);
        let names: Vec<*mut c_char> = (0..n_cols).map(|c| glib::g_strdup(sqlite3_column_name(st.0, c))).collect();
        let mut header: Vec<*const c_char> = names.iter().map(|&p| p as *const c_char).collect();
        header.push(null());
        pd::preview_table_set_header(table, header.as_ptr());
        for p in names {
            glib::g_free(p.cast());
        }
        while sqlite3_step(st.0) == SQLITE_ROW {
            let cells: Vec<std::ffi::CString> = (0..n_cols).map(|c| glib::cstring(&cell_text(&st, c))).collect();
            let mut row: Vec<*const c_char> = cells.iter().map(|c| c.as_ptr()).collect();
            row.push(null());
            pd::preview_table_add_row(table, row.as_ptr(), n_cols as c_uint);
        }
        drop(st);
        if preview_table_get_n_rows(table) == 0 {
            pd::preview_doc_note(doc, tr("(empty)").as_ptr());
        } else {
            pd::preview_doc_add_table(doc, table);
        }
        pd::preview_table_free(table);
    }

    /// Column names of a table, comma separated
    unsafe fn table_columns(db: *mut Sqlite3, table: &[u8]) -> Vec<u8> {
        let sql = [&b"PRAGMA table_info("[..], &quote_ident(table), b")"].concat();
        let (rc, st) = Statement::prepare(db, &sql);
        let mut cols = Vec::new();
        if rc == SQLITE_OK {
            while sqlite3_step(st.0) == SQLITE_ROW {
                if !cols.is_empty() {
                    cols.extend_from_slice(b", ");
                }
                cols.extend_from_slice(st.text(1).unwrap_or_default());
            }
        }
        cols
    }

    /// The SQL of a table on one line, cut after 160 characters
    unsafe fn append_sql(doc: *mut PreviewDoc, sql: &[u8]) {
        let one_line: Vec<u8> = sql.iter().map(|&c| if matches!(c, b'\n' | b'\r' | b'\t') { b' ' } else { c }).collect();
        let one_line = glib::cstring(&one_line);
        if glib::g_utf8_strlen(one_line.as_ptr(), -1) > 160 {
            let cut = g_utf8_substring(one_line.as_ptr(), 0, 160);
            pd::preview_doc_append(doc, STYLE_COMMENT, cut);
            glib::g_free(cut.cast());
            pd::preview_doc_append(doc, STYLE_COMMENT, c"…\n".as_ptr());
        } else {
            pd::preview_doc_append(doc, STYLE_COMMENT, one_line.as_ptr());
            pd::preview_doc_append(doc, STYLE_COMMENT, c"\n".as_ptr());
        }
    }

    /// The database closed when dropped
    struct Db(*mut Sqlite3);

    impl Drop for Db {
        fn drop(&mut self) {
            // SAFETY: NULL or a database of sqlite3_open_v2(), closed once
            unsafe { sqlite3_close(self.0) };
        }
    }

    pub(super) unsafe fn append_database(doc: *mut PreviewDoc, path: *const c_char, error: *mut *mut c_void) -> bool {
        let uri_path = glib::take(glib::g_uri_escape_string(path, c"/".as_ptr(), 0)).unwrap_or_default();
        let uri = glib::cstring(&[&b"file:"[..], &uri_path, b"?mode=ro&immutable=1"].concat());
        let mut handle = null_mut();
        let rc = sqlite3_open_v2(uri.as_ptr(), &mut handle, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, null());
        let db = Db(handle);
        if rc != SQLITE_OK {
            let cannot_open = tr("cannot open");
            set_error(error, IO_ERROR_FAILED, if db.0.is_null() { cannot_open.as_ptr() } else { sqlite3_errmsg(db.0) });
            return false;
        }
        // Boxed: the handler reads it until the database is closed
        let mut deadline = Box::new(g_get_monotonic_time() + QUERY_BUDGET_US);
        sqlite3_progress_handler(db.0, 1000, Some(progress), (&mut *deadline as *mut i64).cast());

        let (rc, st) = Statement::prepare(
            db.0,
            b"SELECT type, name, sql FROM sqlite_master WHERE type IN ('table', 'view') AND name NOT LIKE 'sqlite_%' ORDER BY type, name",
        );
        if rc != SQLITE_OK {
            set_error(error, IO_ERROR_INVALID_DATA, sqlite3_errmsg(db.0));
            return false;
        }
        let mut items = Vec::new();
        while sqlite3_step(st.0) == SQLITE_ROW {
            let owned = |b: Option<&[u8]>| b.map(<[u8]>::to_vec);
            items.push(SchemaItem { kind: owned(st.text(0)), name: owned(st.text(1)), sql: owned(st.text(2)) });
        }
        drop(st);

        if items.is_empty() {
            pd::preview_doc_note(doc, tr("\nNo tables yet.").as_ptr());
            return true;
        }
        pd::append(doc, b"\n");
        let list = pd::preview_table_new(4);
        let header = [tr("Name"), tr("Type"), tr("Rows"), tr("Columns")];
        let header: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
        pd::preview_table_set_header(list, header.as_ptr());
        pd::preview_table_set_right_aligned(list, 2);
        pd::preview_table_set_max_cell_width(list, 60);
        for it in &items {
            let name = it.name.as_deref().unwrap_or_default();
            let n = count_rows(db.0, name, &mut deadline);
            let rows = if n >= 0 { n.to_string().into_bytes() } else { b"many".to_vec() };
            let cols = table_columns(db.0, name);
            let cells = [it.name.as_deref().map(glib::cstring), it.kind.as_deref().map(glib::cstring), Some(glib::cstring(&rows)), Some(glib::cstring(&cols))];
            let row: Vec<*const c_char> = cells.iter().map(|c| c.as_ref().map_or(null(), |c| c.as_ptr())).collect();
            pd::preview_table_add_row(list, row.as_ptr(), 4);
        }
        pd::preview_doc_add_table(doc, list);
        pd::preview_table_free(list);
        for it in items.iter().filter(|it| it.kind.as_deref() == Some(b"table")).take(VIEW_TABLES) {
            let name = it.name.as_deref().unwrap_or_default();
            pd::preview_doc_section(doc, it.name.as_deref().map(glib::cstring).as_ref().map_or(null(), |c| c.as_ptr()));
            if let Some(sql) = &it.sql {
                append_sql(doc, sql);
            }
            append_rows(doc, db.0, name, &mut deadline);
        }
        drop(db);
        true
    }
}

/// # Safety
/// `doc` is a PreviewDoc; `path` a C string; `head` holds `head_len` bytes;
/// `error` NULL or a GError** to fill.
#[no_mangle]
pub unsafe extern "C" fn sqlite_view_append(doc: *mut PreviewDoc, path: *const c_char, head: *const u8, head_len: usize, error: *mut *mut c_void) -> Gboolean {
    let Some(header) = read_header(head_bytes(head, head_len)) else {
        set_error(error, IO_ERROR_INVALID_DATA, tr("not an SQLite database").as_ptr());
        return 0;
    };
    append_header(doc, &header);
    #[cfg(have_sqlite)]
    {
        database::append_database(doc, path, error) as Gboolean
    }
    #[cfg(not(have_sqlite))]
    {
        let _ = path;
        pd::preview_doc_note(doc, tr("\nTables are listed when LookinFiles is built with SQLite (libsqlite3-dev).").as_ptr());
        1
    }
}

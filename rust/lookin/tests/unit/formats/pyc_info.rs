//! pyc_info: Python bytecode preview.

use crate::support::garray::{ptr_item, ptr_len, ptr_str};
use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use glib::ffi::{g_clear_error, GError, GPtrArray};
use lookin::formats::pyc_info::{pyc_info_append, pyc_info_free, pyc_info_parse, PycInfo as RPycInfo};
use std::ffi::{c_char, c_void};

pub const SUITE: Suite = Suite {
    name: "pyc_info",
    display: false,
    cases: &[("synthetic", pyc_synthetic), ("doc_append", pyc_doc_append), ("invalid", pyc_invalid)],
    ..Suite::BASE
};

/// PycFunction of src/formats/pyc_info.h (its Rust fields are private)
#[repr(C)]
struct PycFunction {
    name: *mut c_char,
    qualname: *mut c_char,
    firstlineno: u32,
    argcount: u32,
    flags: u32,
}

/// PycInfo of src/formats/pyc_info.h
#[repr(C)]
struct PycInfo {
    magic: u16,
    python_version: *const c_char,
    flags: u32,
    hash_based: i32,
    check_hash: i32,
    source_mtime: i64,
    source_size: u32,
    hash_hex: *mut c_char,
    filename: *mut c_char,
    main_name: *mut c_char,
    main_firstlineno: u32,
    main_argcount: u32,
    main_flags: u32,
    functions: *mut GPtrArray, // PycFunction*
    names: *mut GPtrArray,     // gchar*
    varnames: *mut GPtrArray,  // gchar*
}

fn append_int32(b: &mut Vec<u8>, val: i32) {
    b.extend_from_slice(&val.to_le_bytes());
}

fn append_short_ascii(b: &mut Vec<u8>, s: &str) {
    b.push(b'z');
    b.push(s.len() as u8);
    b.extend_from_slice(s.as_bytes());
}

fn build_synthetic_pyc() -> Vec<u8> {
    let mut b = Vec::new();

    // Header: magic 3495 (Python 3.11), \r\n, flags=0, mtime=1700000000, size=123
    b.extend_from_slice(&[0xA7, 0x0D, b'\r', b'\n']);
    append_int32(&mut b, 0); // flags (timestamp-based)
    append_int32(&mut b, 1700000000); // mtime
    append_int32(&mut b, 123); // size

    // Inner code object for function 'add'
    let mut inner = Vec::new();
    inner.push(b'c' | 0x80);
    append_int32(&mut inner, 2); // argcount
    append_int32(&mut inner, 0); // posonly
    append_int32(&mut inner, 0); // kwonly
    append_int32(&mut inner, 2); // stacksize
    append_int32(&mut inner, 0); // flags

    let code_str = [b's', 1, 0, 0, 0, 0];
    inner.extend_from_slice(&code_str);

    let empty_tuple = [b')', 0];
    inner.extend_from_slice(&empty_tuple); // consts
    inner.extend_from_slice(&empty_tuple); // names

    inner.extend_from_slice(&[b')', 2]); // localsplusnames
    append_short_ascii(&mut inner, "a");
    append_short_ascii(&mut inner, "b");

    let empty_str = [b's', 0, 0, 0, 0];
    inner.extend_from_slice(&empty_str); // localspluskinds

    append_short_ascii(&mut inner, "math_app.py"); // filename
    append_short_ascii(&mut inner, "add"); // name
    append_short_ascii(&mut inner, "Calculator.add"); // qualname
    append_int32(&mut inner, 10); // firstlineno
    inner.extend_from_slice(&empty_str); // linetable
    inner.extend_from_slice(&empty_str); // exceptiontable

    // Root module code object
    b.push(b'c' | 0x80);
    append_int32(&mut b, 0); // argcount
    append_int32(&mut b, 0); // posonly
    append_int32(&mut b, 0); // kwonly
    append_int32(&mut b, 2); // stacksize
    append_int32(&mut b, 0); // flags

    b.extend_from_slice(&code_str);

    // consts tuple containing inner code
    b.extend_from_slice(&[b')', 1]);
    b.extend_from_slice(&inner);

    // names tuple: ('os', 'sys')
    b.extend_from_slice(&[b')', 2]);
    append_short_ascii(&mut b, "os");
    append_short_ascii(&mut b, "sys");

    b.extend_from_slice(&empty_tuple); // localsplusnames
    b.extend_from_slice(&empty_str); // localspluskinds
    append_short_ascii(&mut b, "math_app.py"); // filename
    append_short_ascii(&mut b, "<module>"); // name
    append_short_ascii(&mut b, "<module>"); // qualname
    append_int32(&mut b, 1); // firstlineno
    b.extend_from_slice(&empty_str); // linetable
    b.extend_from_slice(&empty_str); // exceptiontable

    b
}

fn parse(data: Option<&[u8]>, error: &mut *mut GError) -> *mut RPycInfo {
    let (p, n) = data.map_or((std::ptr::null(), 0), |d| (d.as_ptr(), d.len()));
    // SAFETY: NULL or len bytes; error a GError* to fill
    unsafe { pyc_info_parse(p, n, error as *mut *mut GError as *mut *mut c_void) }
}

fn pyc_synthetic() {
    let b = build_synthetic_pyc();
    let mut error: *mut GError = std::ptr::null_mut();
    let info = parse(Some(&b), &mut error);
    assert!(error.is_null());
    assert!(!info.is_null());
    // SAFETY: the info parsed (laid out as PycInfo), freed at the end
    unsafe {
        let i = &*(info as *const PycInfo);
        assert_eq!(i.magic, 3495);
        assert_eq!(borrowed(i.python_version), Some("Python 3.11"));
        assert!(i.hash_based == 0);
        assert_eq!(i.source_mtime, 1700000000);
        assert_eq!(i.source_size, 123);
        assert_eq!(borrowed(i.filename), Some("math_app.py"));
        assert_eq!(borrowed(i.main_name), Some("<module>"));
        assert_eq!(i.main_firstlineno, 1);

        assert_eq!(ptr_len(i.functions), 1);
        let f: &PycFunction = ptr_item(i.functions, 0);
        assert_eq!(borrowed(f.name), Some("add"));
        assert_eq!(borrowed(f.qualname), Some("Calculator.add"));
        assert_eq!(f.firstlineno, 10);
        assert_eq!(f.argcount, 2);

        assert_eq!(ptr_len(i.names), 2);
        assert_eq!(ptr_str(i.names, 0), "os");
        assert_eq!(ptr_str(i.names, 1), "sys");

        pyc_info_free(info);
    }
}

fn pyc_doc_append() {
    let b = build_synthetic_pyc();
    let doc = Doc::new();
    let mut error: *mut GError = std::ptr::null_mut();
    // SAFETY: a live document; b.len() bytes; error a GError* to fill
    let ok = unsafe { pyc_info_append(doc.ptr(), b.as_ptr(), b.len(), &mut error as *mut *mut GError as *mut *mut c_void) };
    assert!(error.is_null());
    assert!(ok != 0);

    let text = doc.text();
    assert!(text.contains("Python 3.11"));
    assert!(text.contains("math_app.py"));
    assert!(text.contains("123 bytes") || text.contains("123"));
    assert!(text.contains("Calculator.add"));
    assert!(text.contains("os, sys") || text.contains("os"));
}

fn pyc_invalid() {
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(parse(None, &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };

    let bad_magic = [b'P', b'Y', b'C', b'0', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(parse(Some(&bad_magic), &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };

    let truncated = [0xA7, 0x0D, b'\r', b'\n'];
    assert!(parse(Some(&truncated), &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };
}

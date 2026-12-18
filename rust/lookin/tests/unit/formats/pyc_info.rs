//! pyc_info: Python bytecode preview.

use crate::support::Suite;
use lookin::formats::pyc_info::{pyc_info_append, pyc_info_parse};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "pyc_info",
    display: false,
    cases: &[("synthetic", pyc_synthetic), ("doc_append", pyc_doc_append), ("invalid", pyc_invalid)],
    ..Suite::BASE
};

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

fn pyc_synthetic() {
    let b = build_synthetic_pyc();
    let i = pyc_info_parse(&b).unwrap();
    assert_eq!(i.magic, 3495);
    assert_eq!(i.python_version, c"Python 3.11");
    assert!(!i.hash_based);
    assert_eq!(i.source_mtime, 1700000000);
    assert_eq!(i.source_size, 123);
    assert_eq!(i.filename.as_deref(), Some(&b"math_app.py"[..]));
    assert_eq!(i.main_name.as_deref(), Some(&b"<module>"[..]));
    assert_eq!(i.main_firstlineno, 1);

    assert_eq!(i.functions.len(), 1);
    let f = &i.functions[0];
    assert_eq!(f.name, b"add");
    assert_eq!(f.qualname.as_deref(), Some(&b"Calculator.add"[..]));
    assert_eq!(f.firstlineno, 10);
    assert_eq!(f.argcount, 2);

    assert_eq!(i.names, [b"os".to_vec(), b"sys".to_vec()]);
}

fn pyc_doc_append() {
    let b = build_synthetic_pyc();
    let mut doc = OwnedDoc::new();
    assert!(pyc_info_append(&mut doc.writer(), &b).is_ok());

    let text = std::str::from_utf8(doc.text()).unwrap();
    assert!(text.contains("Python 3.11"));
    assert!(text.contains("math_app.py"));
    assert!(text.contains("123 bytes") || text.contains("123"));
    assert!(text.contains("Calculator.add"));
    assert!(text.contains("os, sys") || text.contains("os"));
}

fn pyc_invalid() {
    assert!(pyc_info_parse(&[]).is_err());

    let bad_magic = [b'P', b'Y', b'C', b'0', 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(pyc_info_parse(&bad_magic).is_err());

    let truncated = [0xA7, 0x0D, b'\r', b'\n'];
    assert!(pyc_info_parse(&truncated).is_err());
}

//! wasm_info: WebAssembly preview.

use crate::support::Suite;
use lookin::formats::wasm_info::{wasm_info_append, wasm_info_parse};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "wasm_info",
    display: false,
    cases: &[("valid", wasm_valid), ("doc_append", wasm_doc_append), ("invalid", wasm_invalid)],
    ..Suite::BASE
};

/// Helper to append LEB128 unsigned
fn append_leb128(b: &mut Vec<u8>, mut val: u32) {
    loop {
        let mut byte = (val & 0x7F) as u8;
        val >>= 7;
        if val != 0 {
            byte |= 0x80;
        }
        b.push(byte);
        if val == 0 {
            break;
        }
    }
}

fn append_wasm_string(b: &mut Vec<u8>, s: &str) {
    append_leb128(b, s.len() as u32);
    b.extend_from_slice(s.as_bytes());
}

fn append_section(b: &mut Vec<u8>, id: u8, sec: &[u8]) {
    b.push(id);
    append_leb128(b, sec.len() as u32);
    b.extend_from_slice(sec);
}

fn build_synthetic_wasm() -> Vec<u8> {
    // Header: \0asm, version 1
    let mut b = vec![0x00, 0x61, 0x73, 0x6D, 0x01, 0x00, 0x00, 0x00];

    // Section 1: Type section (1 func type: (i32, i32) -> i32)
    let mut sec1 = Vec::new();
    append_leb128(&mut sec1, 1); // 1 type
    sec1.extend_from_slice(&[0x60, 0x02, 0x7F, 0x7F, 0x01, 0x7F]);
    append_section(&mut b, 1, &sec1);

    // Section 2: Import section (1 import: env.print (func 0))
    let mut sec2 = Vec::new();
    append_leb128(&mut sec2, 1); // 1 import
    append_wasm_string(&mut sec2, "env");
    append_wasm_string(&mut sec2, "print");
    sec2.extend_from_slice(&[0x00, 0x00]); // func, type 0
    append_section(&mut b, 2, &sec2);

    // Section 3: Function section (1 defined function of type 0)
    let mut sec3 = Vec::new();
    append_leb128(&mut sec3, 1); // 1 func
    append_leb128(&mut sec3, 0); // type 0
    append_section(&mut b, 3, &sec3);

    // Section 5: Memory section (1 memory: initial 2 pages, max 10 pages)
    let mut sec5 = Vec::new();
    append_leb128(&mut sec5, 1); // 1 mem
    sec5.extend_from_slice(&[0x01, 0x02, 0x0A]); // flags=1, min=2, max=10
    append_section(&mut b, 5, &sec5);

    // Section 7: Export section (2 exports: memory, add)
    let mut sec7 = Vec::new();
    append_leb128(&mut sec7, 2); // 2 exports
    append_wasm_string(&mut sec7, "memory");
    sec7.extend_from_slice(&[0x02, 0x00]); // mem #0
    append_wasm_string(&mut sec7, "add");
    sec7.extend_from_slice(&[0x00, 0x01]); // func #1
    append_section(&mut b, 7, &sec7);

    b
}

fn wasm_valid() {
    let b = build_synthetic_wasm();
    let i = wasm_info_parse(&b).unwrap();
    assert_eq!(i.version, 1);
    assert_eq!(i.n_types, 1);
    assert_eq!(i.n_imported_funcs, 1);
    assert_eq!(i.n_defined_funcs, 1);
    assert_eq!(i.n_mems, 1);
    assert_eq!(i.mem_initial_pages, 2);
    assert_eq!(i.mem_max_pages, 10);
    assert!(i.has_mem_max);
    assert_eq!(i.imports, [b"env.print (func)".to_vec()]);
    assert_eq!(i.exports, [b"memory (memory)".to_vec(), b"add (func #1)".to_vec()]);
}

fn wasm_doc_append() {
    let b = build_synthetic_wasm();
    let mut doc = OwnedDoc::new();
    assert!(wasm_info_append(&mut doc.writer(), &b).is_ok());

    let text = std::str::from_utf8(doc.text()).unwrap();
    assert!(text.contains("Version 1"));
    assert!(text.contains("1 defined, 1 imported"));
    assert!(text.contains("2 pages (128 KB)"));
    assert!(text.contains("env.print"));
    assert!(text.contains("add (func #1)"));
}

fn wasm_invalid() {
    assert!(wasm_info_parse(&[]).is_err());

    let bad_magic = [b'W', b'A', b'S', b'M', 1, 0, 0, 0];
    assert!(wasm_info_parse(&bad_magic).is_err());

    let truncated = [0, b'a', b's', b'm'];
    assert!(wasm_info_parse(&truncated).is_err());
}

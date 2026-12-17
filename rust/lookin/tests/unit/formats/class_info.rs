//! class_info: Java class file preview.

use crate::support::garray::{ptr_len, ptr_str};
use crate::support::preview_doc::Doc;
use crate::support::{borrowed, Suite};
use glib::ffi::{g_clear_error, GError, GPtrArray};
use lookin::formats::class_info::{class_info_append, class_info_free, class_info_parse, ClassInfo as RClassInfo};
use std::ffi::{c_char, c_void};

pub const SUITE: Suite = Suite {
    name: "class_info",
    display: false,
    cases: &[("valid", class_valid), ("doc_append", class_doc_append), ("invalid", class_invalid)],
    ..Suite::BASE
};

/// ClassInfo of src/formats/class_info.h (its Rust fields are private)
#[repr(C)]
struct ClassInfo {
    major: u16,
    minor: u16,
    access_flags: u16,
    this_class: *mut c_char,
    super_class: *mut c_char,
    interfaces: *mut GPtrArray,
    source_file: *mut c_char,
    fields: *mut GPtrArray,
    methods: *mut GPtrArray,
}

/// Minimal Java .class builder in memory
fn cb_new(major: u16, minor: u16) -> Vec<u8> {
    let mut b = vec![0xCA, 0xFE, 0xBA, 0xBE];
    b.extend_from_slice(&minor.to_be_bytes());
    b.extend_from_slice(&major.to_be_bytes());
    b
}

/// Builds a synthetic class:
/// public class com.example.TestClass extends java.lang.Object implements java.io.Serializable
/// Fields: public static final int MAX_COUNT
/// Methods: public void <init>()
///          public int getCount()
fn build_synthetic_class() -> Vec<u8> {
    let mut b = cb_new(61, 0); // Java 17

    // Constant pool entries:
    // 1: Utf8 "com/example/TestClass"
    // 2: Class #1
    // 3: Utf8 "java/lang/Object"
    // 4: Class #3
    // 5: Utf8 "java/io/Serializable"
    // 6: Class #5
    // 7: Utf8 "MAX_COUNT"
    // 8: Utf8 "I"
    // 9: Utf8 "<init>"
    // 10: Utf8 "()V"
    // 11: Utf8 "getCount"
    // 12: Utf8 "()I"
    // 13: Utf8 "SourceFile"
    // 14: Utf8 "TestClass.java"
    // cp_count = 15
    let cp_count: u16 = 15;
    b.extend_from_slice(&cp_count.to_be_bytes());

    let utf8_entries: [Option<&str>; 14] = [
        Some("com/example/TestClass"), // 1
        None,                          // 2: Class
        Some("java/lang/Object"),      // 3
        None,                          // 4: Class
        Some("java/io/Serializable"),  // 5
        None,                          // 6: Class
        Some("MAX_COUNT"),             // 7
        Some("I"),                     // 8
        Some("<init>"),                // 9
        Some("()V"),                   // 10
        Some("getCount"),              // 11
        Some("()I"),                   // 12
        Some("SourceFile"),            // 13
        Some("TestClass.java"),        // 14
    ];

    for i in 1..cp_count as usize {
        if i == 2 {
            b.extend_from_slice(&[7, 0, 1]);
        } else if i == 4 {
            b.extend_from_slice(&[7, 0, 3]);
        } else if i == 6 {
            b.extend_from_slice(&[7, 0, 5]);
        } else {
            let s = utf8_entries[i - 1].unwrap();
            b.push(1);
            b.extend_from_slice(&(s.len() as u16).to_be_bytes());
            b.extend_from_slice(s.as_bytes());
        }
    }

    // Access flags: public (0x0001) | super (0x0020) = 0x0021
    b.extend_from_slice(&[
        0x00, 0x21, // flags
        0x00, 0x02, // this_class (#2)
        0x00, 0x04, // super_class (#4)
        0x00, 0x01, // interfaces_count = 1
        0x00, 0x06, // interface #6
    ]);

    // Fields: 1 field
    b.extend_from_slice(&[
        0x00, 0x01, // fields_count = 1
        0x00, 0x19, // public (1) | static (8) | final (16)
        0x00, 0x07, // name_index (#7 "MAX_COUNT")
        0x00, 0x08, // descriptor_index (#8 "I")
        0x00, 0x00, // attributes_count = 0
    ]);

    // Methods: 2 methods
    b.extend_from_slice(&[
        0x00, 0x02, // methods_count = 2
        // Method 1: <init>
        0x00, 0x01, // public
        0x00, 0x09, // name_index (#9 "<init>")
        0x00, 0x0A, // desc_index (#10 "()V")
        0x00, 0x00, // attrs = 0
        // Method 2: getCount
        0x00, 0x01, // public
        0x00, 0x0B, // name_index (#11 "getCount")
        0x00, 0x0C, // desc_index (#12 "()I")
        0x00, 0x00, // attrs = 0
    ]);

    // Attributes: SourceFile attribute
    b.extend_from_slice(&[
        0x00, 0x01, // attributes_count = 1
        0x00, 0x0D, // attribute_name_index (#13 "SourceFile")
        0x00, 0x00, 0x00, 0x02, // attribute_length = 2
        0x00, 0x0E, // sourcefile_index (#14 "TestClass.java")
    ]);

    b
}

fn parse(data: Option<&[u8]>, error: &mut *mut GError) -> *mut RClassInfo {
    let (p, n) = data.map_or((std::ptr::null(), 0), |d| (d.as_ptr(), d.len()));
    // SAFETY: NULL or len bytes; error a GError* to fill
    unsafe { class_info_parse(p, n, error as *mut *mut GError as *mut *mut c_void) }
}

fn class_valid() {
    let bytes = build_synthetic_class();
    let mut error: *mut GError = std::ptr::null_mut();
    let info = parse(Some(&bytes), &mut error);
    assert!(error.is_null());
    assert!(!info.is_null());
    // SAFETY: the info parsed (laid out as ClassInfo), freed at the end
    unsafe {
        let i = &*(info as *const ClassInfo);
        assert_eq!(i.major, 61);
        assert_eq!(borrowed(i.this_class), Some("com.example.TestClass"));
        assert!(i.super_class.is_null()); // java.lang.Object is omitted
        assert_eq!(ptr_len(i.interfaces), 1);
        assert_eq!(ptr_str(i.interfaces, 0), "java.io.Serializable");
        assert_eq!(borrowed(i.source_file), Some("TestClass.java"));

        assert_eq!(ptr_len(i.fields), 1);
        assert!(ptr_str(i.fields, 0).contains("MAX_COUNT"));
        assert!(ptr_str(i.fields, 0).contains("int"));

        assert_eq!(ptr_len(i.methods), 2);
        assert!(ptr_str(i.methods, 0).contains("new ()"));
        assert!(ptr_str(i.methods, 1).contains("int getCount()"));

        class_info_free(info);
    }
}

fn class_doc_append() {
    let bytes = build_synthetic_class();
    let doc = Doc::new();
    let mut error: *mut GError = std::ptr::null_mut();
    // SAFETY: a live document; bytes.len() bytes; error a GError* to fill
    let ok = unsafe { class_info_append(doc.ptr(), bytes.as_ptr(), bytes.len(), &mut error as *mut *mut GError as *mut *mut c_void) };
    assert!(error.is_null());
    assert!(ok != 0);

    let text = doc.text();
    assert!(text.contains("com.example.TestClass"));
    assert!(text.contains("Java 17"));
    assert!(text.contains("java.io.Serializable"));
    assert!(text.contains("TestClass.java"));
    assert!(text.contains("MAX_COUNT"));
    assert!(text.contains("getCount"));
}

fn class_invalid() {
    let mut error: *mut GError = std::ptr::null_mut();
    assert!(parse(None, &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };

    let bad_magic = [0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x3D];
    assert!(parse(Some(&bad_magic), &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };

    let truncated = [0xCA, 0xFE, 0xBA, 0xBE, 0x00, 0x00];
    assert!(parse(Some(&truncated), &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };

    let truncated_cp = [0xCA, 0xFE, 0xBA, 0xBE, 0x00, 0x00, 0x00, 0x3D, 0x00, 0x05, 0x01];
    assert!(parse(Some(&truncated_cp), &mut error).is_null());
    // SAFETY: NULL or the error set
    unsafe { g_clear_error(&mut error) };
}

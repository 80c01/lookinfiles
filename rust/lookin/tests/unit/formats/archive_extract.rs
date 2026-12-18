//! archive_extract: entry paths, ZIP extraction.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{cstr, owned, tmp_dir, Suite};
use glib::ffi::{g_clear_error, GError};
use lookin::formats::archive_extract::{archive_extract_cache_path, archive_extract_can_browse, archive_extract_clean_path, archive_extract_entry};
use std::ffi::c_void;
use std::path::Path;
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "archive_extract",
    display: false,
    cases: &[("clean_path", clean_path), ("can_browse", can_browse), ("zip", extract_zip)],
    ..Suite::BASE
};

fn clean(p: Option<&str>) -> Option<String> {
    let c = p.map(cstr);
    // SAFETY: NULL or a C string; the result handed over
    unsafe { owned(archive_extract_clean_path(c.as_ref().map_or(null(), |c| c.as_ptr()))) }
}

fn clean_path() {
    assert_eq!(clean(Some("./dir//file.txt")).as_deref(), Some("dir/file.txt"));
    assert_eq!(clean(Some("/abs/dir/")).as_deref(), Some("abs/dir"));
    assert_eq!(clean(Some("../evil")), None);
    assert_eq!(clean(Some("a/../../evil")), None);
    assert_eq!(clean(Some("./")), None);
    assert_eq!(clean(None), None);
    #[cfg(windows)]
    {
        assert_eq!(clean(Some("a\\..\\..\\evil")), None);
        assert_eq!(clean(Some("C:/Windows/evil")), None);
        assert_eq!(clean(Some("dir\\file.txt")).as_deref(), Some("dir/file.txt"));
    }
}

fn browse(name: &str) -> bool {
    let n = cstr(name);
    // SAFETY: a C string
    unsafe { archive_extract_can_browse(n.as_ptr()) != 0 }
}

fn can_browse() {
    assert!(browse("a.zip"));
    assert!(browse("LIB.JAR"));
    assert!(!browse("a.txt"));
    assert!(!browse("zip"));
    assert!(!browse("report.docx"));
}

fn extract(archive: &Path, entry: &str, dest: &Path, max: u64, error: &mut *mut GError) -> bool {
    let (a, e, d) = (cstr(archive.to_str().unwrap()), cstr(entry), cstr(dest.to_str().unwrap()));
    // SAFETY: C strings; an error location of ours
    unsafe { archive_extract_entry(a.as_ptr(), e.as_ptr(), d.as_ptr(), max, null_mut(), (error as *mut *mut GError).cast::<*mut c_void>()) != 0 }
}

fn cache_path(archive: &Path, entry: &str) -> Option<String> {
    let (a, e) = (cstr(archive.to_str().unwrap()), cstr(entry));
    // SAFETY: C strings; the result handed over
    unsafe { owned(archive_extract_cache_path(a.as_ptr(), e.as_ptr())) }
}

fn extract_zip() {
    let dir = tmp_dir("lookinfiles-extract-XXXXXX");
    let mut zb = ZipBuilder::new(false);
    zb.add("docs/readme.txt", "hello archive\n", true);
    zb.add("big.bin", "0123456789", false);
    let zip = zb.finish_vec();
    let archive = dir.join("sample.zip");
    std::fs::write(&archive, &zip).unwrap();

    let dest = dir.join("out").join("docs").join("readme.txt");
    let mut error: *mut GError = null_mut();
    assert!(extract(&archive, "docs/readme.txt", &dest, 1024, &mut error));
    assert!(error.is_null());
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "hello archive\n");

    // Too large and missing entries fail without creating the file
    let dest2 = dir.join("out").join("big.bin");
    assert!(!extract(&archive, "big.bin", &dest2, 4, &mut error));
    assert!(!error.is_null());
    // SAFETY: the error of ours
    unsafe { g_clear_error(&mut error) };
    assert!(!extract(&archive, "nope", &dest2, 1024, &mut error));
    // SAFETY: the error of ours
    unsafe { g_clear_error(&mut error) };
    assert!(!dest2.exists());

    let cache = cache_path(&archive, "docs/readme.txt").unwrap();
    let sep = std::path::MAIN_SEPARATOR;
    assert!(cache.ends_with(&format!("{sep}docs{sep}readme.txt")));
    assert_eq!(cache_path(&archive, "../x"), None);

    std::fs::remove_file(&dest).unwrap();
}

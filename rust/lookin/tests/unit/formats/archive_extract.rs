//! archive_extract: entry paths, ZIP extraction.

use crate::support::zip_builder::ZipBuilder;
use crate::support::{tmp_dir, Suite};
use lookin::formats::archive_extract::{
    archive_extract_cache_path, archive_extract_can_browse, archive_extract_clean_path, archive_extract_entry,
};
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "archive_extract",
    display: false,
    cases: &[("clean_path", clean_path), ("can_browse", can_browse), ("zip", extract_zip)],
    ..Suite::BASE
};

fn clean(p: Option<&str>) -> Option<String> {
    archive_extract_clean_path(p?.as_bytes()).map(|c| String::from_utf8(c).unwrap())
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
    archive_extract_can_browse(name.as_bytes())
}

fn can_browse() {
    assert!(browse("a.zip"));
    assert!(browse("LIB.JAR"));
    assert!(!browse("a.txt"));
    assert!(!browse("zip"));
    assert!(!browse("report.docx"));
}

fn bytes(p: &Path) -> &[u8] {
    p.to_str().unwrap().as_bytes()
}

fn extract(archive: &Path, entry: &str, dest: &Path, max: u64) -> Result<(), glib::Error> {
    archive_extract_entry(bytes(archive), entry.as_bytes(), bytes(dest), max, gio::Cancellable::NONE)
}

fn cache_path(archive: &Path, entry: &str) -> Option<String> {
    archive_extract_cache_path(bytes(archive), entry.as_bytes()).map(|c| String::from_utf8(c).unwrap())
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
    assert!(extract(&archive, "docs/readme.txt", &dest, 1024).is_ok());
    assert_eq!(std::fs::read_to_string(&dest).unwrap(), "hello archive\n");

    // Too large and missing entries fail without creating the file
    let dest2 = dir.join("out").join("big.bin");
    assert!(extract(&archive, "big.bin", &dest2, 4).unwrap_err().message().starts_with("entry too large"));
    assert_eq!(extract(&archive, "nope", &dest2, 1024).unwrap_err().message(), "no such entry: nope");
    assert!(!dest2.exists());

    let cache = cache_path(&archive, "docs/readme.txt").unwrap();
    let sep = std::path::MAIN_SEPARATOR;
    assert!(cache.ends_with(&format!("{sep}docs{sep}readme.txt")));
    assert_eq!(cache_path(&archive, "../x"), None);

    std::fs::remove_file(&dest).unwrap();
}

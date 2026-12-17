//! path_globs: path patterns.

use crate::support::{cstr, Suite};
use lookin::core::path_globs::{path_globs_free, path_globs_match, path_globs_new};

pub const SUITE: Suite = Suite {
    name: "path_globs",
    display: false,
    cases: &[("empty", empty), ("names", names), ("anchored", anchored), ("dir_only", dir_only)],
    ..Suite::BASE
};

fn matches(list: &str, rel: &str) -> bool {
    let (list, rel) = (cstr(list), cstr(rel));
    // SAFETY: C strings; the globs freed once
    unsafe {
        let g = path_globs_new(list.as_ptr());
        let hit = path_globs_match(g, rel.as_ptr()) != 0;
        path_globs_free(g);
        hit
    }
}

fn empty() {
    // SAFETY: NULL or C strings
    unsafe {
        assert!(path_globs_new(std::ptr::null()).is_null());
        assert!(path_globs_new(c"".as_ptr()).is_null());
        assert!(path_globs_new(c" , ,/ ".as_ptr()).is_null());
        assert!(path_globs_match(std::ptr::null(), c"a.c".as_ptr()) == 0);
    }
}

fn names() {
    // No slash: a file or folder name at any depth
    assert!(matches("*.c", "a.c"));
    assert!(matches("*.c", "src/ui/a.c"));
    assert!(!matches("*.c", "a.h"));
    assert!(matches("tests", "tests/ui/run.sh"));
    assert!(matches("tests", "src/tests/x.c"));
    assert!(!matches("tests", "src/tests_x.c"));
    assert!(matches("Makefile", "Makefile"));
    assert!(matches("a?.c", "src/ab.c"));
    // Several patterns, spaces around them
    assert!(matches(" *.h , *.c ", "x/y.c"));
    assert!(matches(" *.h , *.c ", "y.h"));
    assert!(!matches(" *.h , *.c ", "y.md"));
}

fn anchored() {
    // A slash: from the root, the path or one of its folders
    assert!(matches("src/ui", "src/ui/a.c"));
    assert!(!matches("src/ui", "lib/src/ui/a.c"));
    assert!(matches("src/*.c", "src/a.c"));
    assert!(matches("docs/user-guide/search.md", "docs/user-guide/search.md"));
    assert!(matches("/build", "build/x.o"));
    assert!(!matches("/build", "src/build/x.o"));
    assert!(matches("/README.md", "README.md"));
    assert!(!matches("/README.md", "docs/README.md"));
}

fn dir_only() {
    // Trailing slash: folders only
    assert!(matches("build/", "build/x.o"));
    assert!(matches("build/", "src/build/x.o"));
    assert!(!matches("build/", "build"));
    assert!(!matches("build/", "src/build"));
    assert!(matches("src/", "src/a.c"));
    assert!(matches("src/ui/", "src/ui/a.c"));
    assert!(!matches("src/ui/", "src/ui"));
}

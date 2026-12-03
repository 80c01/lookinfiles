//! Links the program with the C modules not ported yet and their libraries.
//! The Makefile sets LOOKIN_C_LIB_DIR (the folder of liblookin_c.a) and
//! LOOKIN_LINK (the linker flags of pkg-config: GTK, libgit2...).

use std::env;
use std::path::Path;

fn main() {
    println!("cargo:rerun-if-env-changed=LOOKIN_C_LIB_DIR");
    println!("cargo:rerun-if-env-changed=LOOKIN_LINK");
    let Ok(dir) = env::var("LOOKIN_C_LIB_DIR") else {
        panic!("LOOKIN_C_LIB_DIR is not set: build the program with make, not cargo alone");
    };
    let lib = Path::new(&dir).join("liblookin_c.a");
    println!("cargo:rerun-if-changed={}", lib.display());
    println!("cargo:rustc-link-search=native={dir}");
    // Every C object, as the C build linked them all: the modules are wired
    // by the entry point and by events, not all reached from main
    println!("cargo:rustc-link-lib=static:+whole-archive=lookin_c");
    for flag in env::var("LOOKIN_LINK").unwrap_or_default().split_whitespace() {
        if let Some(path) = flag.strip_prefix("-L") {
            println!("cargo:rustc-link-search=native={path}");
        } else {
            println!("cargo:rustc-link-arg-bins={flag}");
        }
    }
}

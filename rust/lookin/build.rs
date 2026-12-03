//! The ported modules call GLib (rust/lookin/src/glib.rs): `cargo test`
//! links it (the program and the C tests link it already).

fn main() {
    println!("cargo:rustc-link-lib=glib-2.0");
}

//! The ported modules call GLib and GDK: `cargo test` links them (the
//! program and the C tests link them already).

fn main() {
    println!("cargo:rustc-link-lib=glib-2.0");
    println!("cargo:rustc-link-lib=gtk-4");
}

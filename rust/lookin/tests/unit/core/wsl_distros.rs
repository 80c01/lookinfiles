//! wsl_distros: the output of wsl.exe, the distributions, their paths.

use crate::support::garray::{ptr_item, ptr_len};
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::GPtrArray;
use lookin::core::wsl_distros::{
    wsl_distro_of_path, wsl_distro_path, wsl_distros_find, wsl_distros_mark_running, wsl_distros_parse, wsl_output_to_utf8, wsl_unc_root,
    WslDistro,
};
use std::ffi::c_char;

pub const SUITE: Suite =
    Suite { name: "wsl_distros", display: false, cases: &[("decode", decode_case), ("parse", parse), ("paths", paths)], ..Suite::BASE };

/// text as wsl.exe writes it: UTF-16LE, "\r\n", with a byte order mark when bom
fn utf16(text: &str, bom: bool) -> Vec<u8> {
    let mut b = Vec::new();
    if bom {
        b.extend_from_slice(&[0xFF, 0xFE]);
    }
    for u in text.encode_utf16() {
        b.extend_from_slice(&u.to_le_bytes());
    }
    b
}

fn decode(b: &[u8]) -> Option<String> {
    // SAFETY: b holds len bytes; the result handed over
    unsafe { owned(wsl_output_to_utf8(b.as_ptr().cast(), b.len())) }
}

fn decode_case() {
    assert_eq!(
        decode(&utf16("  NAME   STATE   VERSION\r\n* Ubuntu Running 2\r\n", false)).as_deref(),
        Some("  NAME   STATE   VERSION\n* Ubuntu Running 2\n")
    );
    assert_eq!(decode(&utf16("Débian\r\n", true)).as_deref(), Some("Débian\n"));
    assert_eq!(decode(b"Ubuntu\r\nDebian\r\n").as_deref(), Some("Ubuntu\nDebian\n")); // WSL_UTF8=1
    // SAFETY: NULL, 0
    assert_eq!(unsafe { owned(wsl_output_to_utf8(std::ptr::null(), 0)) }.as_deref(), Some(""));
}

/// The distributions parsed, freed with it
struct Distros(*mut GPtrArray);

impl Drop for Distros {
    fn drop(&mut self) {
        // SAFETY: the array of wsl_distros_parse(), unreferenced once
        unsafe { glib::ffi::g_ptr_array_unref(self.0) };
    }
}

impl Distros {
    fn parse(text: Option<&str>) -> Distros {
        let t = text.map(cstr);
        // SAFETY: NULL or a C string; the array handed over
        Distros(unsafe { wsl_distros_parse(t.as_ref().map_or(std::ptr::null(), |t| t.as_ptr())).cast() })
    }
    fn len(&self) -> usize {
        // SAFETY: a live array
        unsafe { ptr_len(self.0) }
    }
    fn at(&self, i: usize) -> &WslDistro {
        // SAFETY: a live array of WslDistro
        unsafe { ptr_item(self.0, i) }
    }
    fn find(&self, name: &str) -> Option<&WslDistro> {
        let n = cstr(name);
        // SAFETY: a live array, a C string; the result one of its items
        unsafe { wsl_distros_find(self.0.cast(), n.as_ptr()).as_ref() }
    }
}

fn name(d: &WslDistro) -> Option<&str> {
    // SAFETY: a string of a live distribution
    unsafe { borrowed(d.name) }
}

fn parse() {
    // A French Windows: translated header and states
    let verbose = "  NOM                    ÉTAT                    VERSION\n\
                   * Ubuntu-24.04           En cours d'exécution    2\n  \
                   docker-desktop         Arrêté                  2\n  \
                   Alpine                 Arrêté                  1\n  \
                   debian                 Arrêté                  2\n";
    let d = Distros::parse(Some(verbose));
    assert_eq!(d.len(), 3);
    let first = d.at(0);
    assert_eq!(name(first), Some("Ubuntu-24.04"));
    assert!(first.is_default != 0);
    assert_eq!(first.version, 2);
    assert_eq!(name(d.at(1)), Some("Alpine"));
    assert_eq!(d.at(1).version, 1);
    assert_eq!(name(d.at(2)), Some("debian"));
    // SAFETY: a live array, a C string
    unsafe { wsl_distros_mark_running(d.0.cast(), c"Ubuntu-24.04\ndocker-desktop\n".as_ptr()) };
    assert!(d.at(0).running != 0);
    assert!(d.find("debian").expect("debian").running == 0);
    assert!(d.find("docker-desktop").is_none());

    // No distribution: wsl prints a sentence
    assert_eq!(Distros::parse(Some("Windows Subsystem for Linux has no installed distributions.\n")).len(), 0);
    assert_eq!(Distros::parse(None).len(), 0);
}

fn unc_root(path: Option<&str>) -> usize {
    let p = path.map(cstr);
    // SAFETY: NULL or a C string, no outputs
    unsafe { wsl_unc_root(p.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()), std::ptr::null_mut(), std::ptr::null_mut()) }
}

fn distro_of(path: &str) -> Option<String> {
    let p = cstr(path);
    // SAFETY: a C string; the result handed over
    unsafe { owned(wsl_distro_of_path(p.as_ptr())) }
}

fn paths() {
    // SAFETY: a C string; strings handed over
    unsafe {
        let p = wsl_distro_path(c"Ubuntu".as_ptr());
        assert_eq!(borrowed(p), Some("\\\\wsl.localhost\\Ubuntu\\"));
        let (mut host, mut share): (*mut c_char, *mut c_char) = (std::ptr::null_mut(), std::ptr::null_mut());
        assert_eq!(wsl_unc_root(p, &mut host, &mut share), "\\\\wsl.localhost\\Ubuntu".len());
        assert_eq!(owned(host).as_deref(), Some("wsl.localhost"));
        assert_eq!(owned(share).as_deref(), Some("Ubuntu"));
        glib::ffi::g_free(p.cast());
    }
    assert_eq!(unc_root(Some("//nas/films/2024")), "//nas/films".len());
    assert_eq!(unc_root(Some("\\\\nas")), 0);
    assert_eq!(unc_root(Some("C:\\Users")), 0);
    assert_eq!(unc_root(Some("/home/a")), 0);
    assert_eq!(unc_root(None), 0);

    assert_eq!(distro_of("\\\\wsl.localhost\\Debian\\home\\ann").as_deref(), Some("Debian"));
    assert_eq!(distro_of("\\\\WSL$\\Ubuntu").as_deref(), Some("Ubuntu"));
    assert!(distro_of("\\\\nas\\films").is_none());
    assert!(distro_of("C:\\").is_none());
}

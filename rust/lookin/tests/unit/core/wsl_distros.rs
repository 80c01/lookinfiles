//! wsl_distros: the output of wsl.exe, the distributions, their paths.

use crate::support::Suite;
use lookin::core::wsl_distros;

pub const SUITE: Suite = Suite {
    name: "wsl_distros",
    display: false,
    cases: &[("decode", decode_case), ("parse", parse), ("paths", paths)],
    ..Suite::BASE
};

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
    String::from_utf8(wsl_distros::output_to_utf8(b)).ok()
}

fn decode_case() {
    assert_eq!(
        decode(&utf16("  NAME   STATE   VERSION\r\n* Ubuntu Running 2\r\n", false)).as_deref(),
        Some("  NAME   STATE   VERSION\n* Ubuntu Running 2\n")
    );
    assert_eq!(decode(&utf16("Débian\r\n", true)).as_deref(), Some("Débian\n"));
    assert_eq!(decode(b"Ubuntu\r\nDebian\r\n").as_deref(), Some("Ubuntu\nDebian\n")); // WSL_UTF8=1
    assert_eq!(decode(b"").as_deref(), Some(""));
}

fn parse() {
    // A French Windows: translated header and states
    let verbose = "  NOM                    ÉTAT                    VERSION\n\
                   * Ubuntu-24.04           En cours d'exécution    2\n  \
                   docker-desktop         Arrêté                  2\n  \
                   Alpine                 Arrêté                  1\n  \
                   debian                 Arrêté                  2\n";
    let want = [("Ubuntu-24.04", 2, true), ("Alpine", 1, false), ("debian", 2, false)];
    assert_eq!(wsl_distros::parse(verbose.as_bytes()), want.map(|(n, v, d)| (n.as_bytes().to_vec(), v, d)));

    // No distribution: wsl prints a sentence
    assert!(wsl_distros::parse(b"Windows Subsystem for Linux has no installed distributions.\n").is_empty());
    assert!(wsl_distros::parse(b"").is_empty());
}

fn unc_root(path: Option<&str>) -> usize {
    path.and_then(|p| wsl_distros::unc_root(p.as_bytes())).map_or(0, |root| root.0)
}

fn distro_of(path: &str) -> Option<String> {
    wsl_distros::distro_of_path(path.as_bytes()).map(|d| String::from_utf8(d.to_vec()).unwrap())
}

fn paths() {
    let p = wsl_distros::distro_path(b"Ubuntu");
    assert_eq!(p, b"\\\\wsl.localhost\\Ubuntu\\");
    let (n, host, share) = wsl_distros::unc_root(&p).unwrap();
    assert_eq!(n, "\\\\wsl.localhost\\Ubuntu".len());
    assert_eq!(host, b"wsl.localhost");
    assert_eq!(share, b"Ubuntu");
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

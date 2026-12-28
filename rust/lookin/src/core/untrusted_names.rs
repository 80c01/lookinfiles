//! What a document or a machine nobody vouched for names (core/untrusted_names.rs):
//! which of its paths, addresses and files may be read or opened without
//! asking.

#![forbid(unsafe_code)]

/// Whether path is on another machine by its name alone (\\host\share, //host,
/// \\?\...): Windows signs in there as soon as it looks at the file, which
/// gives the server the user's name and a proof of the password
fn is_share(path: &[u8]) -> bool {
    matches!(path, [b'\\' | b'/', b'\\' | b'/', ..])
}

/// A path written in a document that must not even be looked at
pub fn names_server(path: &[u8]) -> bool {
    cfg!(windows) && is_share(path)
}

/// A link that the browser or the mail program opens; another one could
/// start any program of the computer
pub fn address_is_web(uri: &[u8]) -> bool {
    [&b"http://"[..], b"https://", b"mailto:"]
        .iter()
        .any(|scheme| uri.get(..scheme.len()).is_some_and(|s| s.eq_ignore_ascii_case(scheme)))
}

/// A file of this MIME type is shown by its application, never run
pub fn type_is_shown(mime: &str) -> bool {
    ["image/", "audio/", "video/"].iter().any(|kind| mime.starts_with(kind)) || mime == "application/pdf"
}

/// The name under which a file of a machine is copied here: Windows reads
/// "a:b" as a part of the file a, and CON, NUL... as devices
pub fn local_name(name: &[u8], windows: bool) -> Vec<u8> {
    if !windows {
        return name.to_vec();
    }
    let mut out: Vec<u8> = name.iter().map(|&c| if c < 32 || b"<>:\"/\\|?*".contains(&c) { b'_' } else { c }).collect();
    let stem = out.split(|&c| c == b'.').next().unwrap_or_default().trim_ascii_end().to_ascii_uppercase();
    let numbered = |s: &[u8]| s.len() == 4 && (s.starts_with(b"COM") || s.starts_with(b"LPT")) && s[3].is_ascii_digit();
    if matches!(&stem[..], b"CON" | b"PRN" | b"AUX" | b"NUL") || numbered(&stem) {
        out.insert(0, b'_');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::is_share;

    #[test]
    fn shares() {
        for path in [&b"\\\\host\\share\\a.png"[..], b"//host/a.png", b"/\\host/a", b"\\\\?\\UNC\\host\\a"] {
            assert!(is_share(path));
        }
        for path in [&b"a.png"[..], b"/a.png", b"\\a.png", b"C:\\a.png", b"a//b", b""] {
            assert!(!is_share(path));
        }
    }
}

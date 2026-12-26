//! XML parts of ZIP-based documents (formats/zip_xml.rs)

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::glib;
use std::collections::HashMap;

/// The local part of an element or attribute name ("w:p" -> "p")
pub fn xml_local(name: &[u8]) -> &[u8] {
    match name.iter().rposition(|&c| c == b':') {
        Some(i) => &name[i + 1..],
        None => name,
    }
}

/// A target relative to a directory of the archive, "." and ".." resolved
/// and %-escapes decoded
pub fn xml_resolve(base_dir: &[u8], target: &[u8]) -> Vec<u8> {
    let joined = if target.first() == Some(&b'/') {
        target[1..].to_vec()
    } else if base_dir.is_empty() {
        target.to_vec()
    } else {
        [base_dir, b"/", target].concat()
    };
    let mut stack: Vec<&[u8]> = Vec::new();
    for p in joined.split(|&c| c == b'/') {
        match p {
            b"" | b"." => {}
            b".." => {
                stack.pop();
            }
            _ => stack.push(p),
        }
    }
    let out = stack.join(&b'/');
    // %20 and other escapes in targets
    uri_unescape(&out).unwrap_or(out)
}

/// g_uri_unescape_string() with no illegal character: None for a bad
/// escape or an escaped NUL
fn uri_unescape(s: &[u8]) -> Option<Vec<u8>> {
    let hex = |c: Option<&u8>| c.and_then(|&c| (c as char).to_digit(16));
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if s[i] == b'%' {
            let (Some(hi), Some(lo)) = (hex(s.get(i + 1)), hex(s.get(i + 2))) else { return None };
            let c = (hi * 16 + lo) as u8;
            if c == 0 {
                return None;
            }
            out.push(c);
            i += 3;
        } else {
            out.push(s[i]);
            i += 1;
        }
    }
    Some(out)
}

/// The directory of a part ("" at the top)
pub fn xml_dirname(part: &[u8]) -> &[u8] {
    match part.iter().rposition(|&c| c == b'/') {
        Some(i) => &part[..i],
        None => b"",
    }
}

/// The value of the attribute whose local name is want
pub fn xml_attr<'a>(attrs: &[(&'a [u8], &'a [u8])], want: &[u8]) -> Option<&'a [u8]> {
    attrs.iter().find(|(n, _)| xml_local(n) == want).map(|&(_, v)| v)
}

impl ZipReader {
    /// Parses an XML part of an archive (a UTF-8 BOM skipped) through a
    /// handler: Ok(false) when the part is optional and absent
    pub fn read_xml(
        &self,
        part: &[u8],
        max_size: usize,
        optional: bool,
        handler: &mut dyn glib::MarkupHandler,
    ) -> Result<bool, ::glib::Error> {
        if optional && !self.has(part) {
            return Ok(false);
        }
        let data = self.read(part, max_size)?;
        let xml = data.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&data);
        glib::markup_parse(xml, 0, handler)?;
        Ok(true)
    }

    /// The relationships of a part (its _rels/<file>.rels): Id -> target part,
    /// the external ones left out
    pub fn read_rels(&self, part: &[u8]) -> HashMap<Vec<u8>, Vec<u8>> {
        struct Rels<'a> {
            rels: HashMap<Vec<u8>, Vec<u8>>,
            dir: &'a [u8],
        }
        impl glib::MarkupHandler for Rels<'_> {
            fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> glib::MarkupFlow {
                if xml_local(name) == b"Relationship" {
                    if let (Some(id), Some(target)) = (xml_attr(attrs, b"Id"), xml_attr(attrs, b"Target")) {
                        if xml_attr(attrs, b"TargetMode") != Some(b"External") {
                            self.rels.insert(id.to_vec(), xml_resolve(self.dir, target));
                        }
                    }
                }
                glib::MarkupFlow::Go
            }
        }
        let dir = xml_dirname(part);
        let file = &part[dir.len() + !dir.is_empty() as usize..];
        let rels_part = if dir.is_empty() {
            [b"_rels/", file, b".rels"].concat()
        } else {
            [dir, b"/_rels/", file, b".rels"].concat()
        };
        let mut r = Rels { rels: HashMap::new(), dir };
        let _ = self.read_xml(&rels_part, 4 * 1024 * 1024, true, &mut r);
        r.rels
    }
}

//! What a software package says of itself (formats/package_info.rs): Debian
//! (.deb), RPM (.rpm), Python (.whl) and Android (.apk) packages. Shown
//! above the list of their files.

#![forbid(unsafe_code)]

use crate::formats::archive_extract::{archive_extract_cache_path, archive_extract_entry};
use crate::formats::byte_source::{ByteSource, Fields};
use crate::formats::zip_reader::ZipReader;
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::DocWriter;
use gtk4::gio;

/// The text of a package at most
const MAX_CONTROL: usize = 4 * 1024 * 1024;
const MAX_HEADER: usize = 32 * 1024 * 1024;
/// Dependencies and permissions named at most
const MAX_NAMED: usize = 60;
/// Bytes of a string of an Android manifest at most, and of all of them: many
/// may be the same bytes of the file
const MAX_STRING: usize = 4096;
const MAX_STRINGS: usize = 4 * 1024 * 1024;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PackageInfo {
    pub name: String,
    pub version: String,
    pub architecture: String,
    pub summary: String,
    pub license: String,
    pub maintainer: String,
    pub homepage: String,
    /// The system it needs ("Python >=3.8", "Android 8.0 (API 26)")
    pub needs: String,
    /// Bytes once installed
    pub installed: Option<u64>,
    pub depends: Vec<String>,
    pub permissions: Vec<String>,
}

/// The start of an RPM package
const RPM_MAGIC: &[u8] = b"\xED\xAB\xEE\xDB";

/// The fields of a control file: "Name: value", the next lines indented
fn control_fields(text: &str) -> Vec<(String, String)> {
    let mut fields: Vec<(String, String)> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            break; // the description of a wheel is below
        }
        if line.starts_with([' ', '\t']) {
            if let Some(last) = fields.last_mut() {
                last.1.push('\n');
                last.1.push_str(line.trim());
            }
        } else if let Some((name, value)) = line.split_once(':') {
            fields.push((name.trim().to_ascii_lowercase(), value.trim().to_owned()));
        }
    }
    fields
}

/// The control file of a Debian package
pub fn deb_parse(control: &str) -> PackageInfo {
    let fields = control_fields(control);
    let get = |name: &str| fields.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str());
    let depends = [get("pre-depends"), get("depends")].into_iter().flat_map(|d| d.split(','));
    PackageInfo {
        name: get("package").to_owned(),
        version: get("version").to_owned(),
        architecture: get("architecture").to_owned(),
        summary: get("description").lines().next().unwrap_or("").to_owned(),
        maintainer: get("maintainer").to_owned(),
        homepage: get("homepage").to_owned(),
        installed: get("installed-size").parse::<u64>().ok().and_then(|k| k.checked_mul(1024)),
        depends: depends.map(|d| d.trim().replace('\n', " ")).filter(|d| !d.is_empty()).collect(),
        ..Default::default()
    }
}

/// The METADATA file of a Python package
pub fn wheel_parse(metadata: &str) -> PackageInfo {
    let fields = control_fields(metadata);
    let get = |name: &str| fields.iter().find(|f| f.0 == name).map_or("", |f| f.1.as_str());
    let or = |a: &str, b: &str| if get(a).is_empty() { get(b).to_owned() } else { get(a).to_owned() };
    let python = get("requires-python");
    // Those of an "extra" are not needed
    let depends = fields.iter().filter(|f| f.0 == "requires-dist" && !f.1.contains("extra ==")).map(|f| f.1.clone());
    let site = fields.iter().find(|f| f.0 == "project-url").and_then(|f| f.1.split_once(',')).map(|p| p.1.trim());
    PackageInfo {
        name: get("name").to_owned(),
        version: get("version").to_owned(),
        summary: get("summary").to_owned(),
        license: or("license-expression", "license").lines().next().unwrap_or("").to_owned(),
        maintainer: [or("author", "maintainer"), or("author-email", "maintainer-email")].join(" ").trim().to_owned(),
        homepage: if get("home-page").is_empty() { site.unwrap_or("").to_owned() } else { get("home-page").to_owned() },
        needs: if python.is_empty() { String::new() } else { format!("Python {python}") },
        depends: depends.collect(),
        ..Default::default()
    }
}

/// The header of an RPM package
pub fn rpm_parse(src: &mut ByteSource) -> Option<PackageInfo> {
    src.read(0, 4).filter(|m| m == RPM_MAGIC)?;
    // The signature, aligned to 8 bytes, then the header
    let mut at = 96u64;
    let mut index = Vec::new();
    let mut store = Vec::new();
    for pass in 0..2 {
        let head = src.read(at, 16).filter(|h| h.starts_with(b"\x8E\xAD\xE8"))?;
        let f = Fields::be(&head);
        let (entries, size) = (f.u32(8)? as usize, f.u32(12)? as usize);
        if entries > 1 << 16 || size > MAX_HEADER {
            return None;
        }
        if pass == 1 {
            index = src.read(at + 16, entries * 16)?;
            store = src.read(at + 16 + (entries * 16) as u64, size)?;
        }
        at = (at + 16 + (entries * 16 + size) as u64).next_multiple_of(8);
    }
    let text_at = |at: usize| -> Option<&[u8]> {
        let rest = store.get(at..)?;
        Some(&rest[..rest.iter().position(|&b| b == 0)?])
    };
    // The values of a tag: texts, or numbers
    let entry = |tag: u32| index.chunks_exact(16).map(Fields::be).find(|f| f.u32(0) == Some(tag));
    let texts = |tag: u32| -> Vec<String> {
        let Some((at, n)) = entry(tag).and_then(|f| Some((f.u32(8)? as usize, f.u32(12)? as usize))) else {
            return Vec::new();
        };
        let mut at = at;
        let mut all = Vec::new();
        while all.len() < n.min(10_000) {
            let Some(text) = text_at(at) else { break };
            all.push(String::from_utf8_lossy(text).into_owned());
            at += text.len() + 1;
        }
        all
    };
    let text = |tag: u32| texts(tag).into_iter().next().unwrap_or_default();
    let number = |tag: u32, i: usize| {
        entry(tag).and_then(|f| f.u32(8)).and_then(|at| Fields::be(&store).u32(at as usize + i * 4))
    };
    let (names, versions) = (texts(1049), texts(1050));
    let mut depends: Vec<String> = Vec::new();
    for (i, name) in names.iter().enumerate() {
        // Not what rpm itself must know, nor the libraries by their file
        if name.starts_with("rpmlib(") || name.starts_with('/') || name.contains(".so") {
            continue;
        }
        let flags = number(1048, i).unwrap_or(0);
        let sign = [(2, "<"), (4, ">"), (8, "=")].iter().filter(|s| flags & s.0 != 0).map(|s| s.1).collect::<String>();
        let version = versions.get(i).filter(|v| !v.is_empty() && !sign.is_empty());
        let shown = version.map_or(name.clone(), |v| format!("{name} {sign} {v}"));
        if !depends.contains(&shown) {
            depends.push(shown);
        }
        if depends.len() >= 1000 {
            break;
        }
    }
    let release = text(1002);
    let info = PackageInfo {
        name: text(1000),
        version: if release.is_empty() { text(1001) } else { format!("{}-{release}", text(1001)) },
        architecture: text(1022),
        summary: text(1004),
        license: text(1014),
        maintainer: text(1015),
        homepage: text(1020),
        installed: number(1009, 0).map(u64::from),
        depends,
        ..Default::default()
    };
    (!info.name.is_empty()).then_some(info)
}

/// The strings of a binary XML of Android
fn axml_strings(chunk: &[u8]) -> Option<Vec<String>> {
    let f = Fields::le(chunk);
    let (n, flags, start) = (f.u32(8)? as usize, f.u32(16)?, f.u32(20)? as usize);
    let utf8 = flags & 0x100 != 0;
    let mut all = Vec::new();
    let mut left = MAX_STRINGS;
    for i in 0..n.min(1 << 16) {
        let at = start.checked_add(f.u32(28 + i * 4)? as usize)?;
        let text = if utf8 {
            // Its length in characters, then in bytes: one or two bytes each
            let wide = |at: usize| Some(if f.u8(at)? & 0x80 != 0 { 2 } else { 1 });
            let bytes_at = at + wide(at)?;
            let first = f.u8(bytes_at)? as usize;
            let two = wide(bytes_at)? == 2;
            let len = if two { ((first & 0x7f) << 8) | f.u8(bytes_at + 1)? as usize } else { first };
            let from = bytes_at + if two { 2 } else { 1 };
            String::from_utf8_lossy(chunk.get(from..from.checked_add(len.min(MAX_STRING))?)?).into_owned()
        } else {
            let first = f.u16(at)? as usize;
            let two = first & 0x8000 != 0;
            let len = if two { ((first & 0x7fff) << 16) | f.u16(at + 2)? as usize } else { first };
            let from = at + if two { 4 } else { 2 };
            let units = chunk.get(from..from.checked_add(len.min(MAX_STRING) * 2)?)?;
            char::decode_utf16(units.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])))
                .map(|c| c.unwrap_or('\u{fffd}'))
                .collect()
        };
        left = left.checked_sub(text.len())?;
        all.push(text);
    }
    Some(all)
}

/// The name of a version of Android by its API level
fn android_name(api: u32) -> String {
    let name = match api {
        21 => "5.0",
        22 => "5.1",
        23 => "6.0",
        24 => "7.0",
        25 => "7.1",
        26 => "8.0",
        27 => "8.1",
        28 => "9",
        29 => "10",
        30 => "11",
        31 => "12",
        32 => "12L",
        33..=36 => return format!("Android {} (API {api})", api - 20),
        _ => return format!("Android API {api}"),
    };
    format!("Android {name} (API {api})")
}

/// The manifest of an Android package, a binary XML
pub fn apk_parse(manifest: &[u8]) -> Option<PackageInfo> {
    let f = Fields::le(manifest);
    if f.u16(0)? != 3 {
        return None;
    }
    let mut info = PackageInfo::default();
    let mut strings = Vec::new();
    let mut code = String::new();
    let mut at = 8;
    while let (Some(kind), Some(size)) = (f.u16(at), f.u32(at + 4)) {
        let chunk = manifest.get(at..at.checked_add(size as usize)?.min(manifest.len()))?;
        if size < 8 {
            break;
        }
        at += size as usize;
        if kind == 1 {
            strings = axml_strings(chunk)?;
        }
        if kind != 0x102 {
            continue; // only the starts of elements
        }
        let c = Fields::le(chunk);
        let string = |i: u32| strings.get(i as usize).map_or("", String::as_str);
        let element = c.u32(20).map_or("", string);
        let (from, step, n) = (c.u16(24)? as usize, c.u16(26)? as usize, c.u16(28)? as usize);
        for a in 0..n {
            let base = 16 + from + a * step;
            let (Some(name), Some(raw), Some(kind), Some(data)) =
                (c.u32(base + 4), c.u32(base + 8), c.u8(base + 15), c.u32(base + 16))
            else {
                break;
            };
            let value = if kind == 3 {
                string(data).to_owned()
            } else if raw != u32::MAX {
                string(raw).to_owned()
            } else {
                data.to_string()
            };
            match (element, string(name)) {
                ("manifest", "package") => info.name = value,
                ("manifest", "versionName") => info.version = value,
                ("manifest", "versionCode") => code = value,
                ("uses-sdk", "minSdkVersion") => info.needs = value.parse().map_or(value, android_name),
                ("uses-permission", "name") if info.permissions.len() < 1000 => {
                    info.permissions.push(value.strip_prefix("android.permission.").unwrap_or(&value).to_owned());
                }
                _ => {}
            }
        }
    }
    if !code.is_empty() {
        info.version = if info.version.is_empty() { code } else { format!("{} ({code})", info.version) };
    }
    (!info.name.is_empty()).then_some(info)
}

/// The control file inside the archive inside a .deb
fn deb_control(path: &[u8], entries: &[&[u8]], cancellable: Option<&gio::Cancellable>) -> Option<String> {
    let inner = entries.iter().find(|e| e.starts_with(b"control.tar"))?;
    let extract = |archive: &[u8], entry: &[u8]| {
        let cached = archive_extract_cache_path(archive, entry)?;
        let file = glib::path_from_bytes(&cached);
        if !file.is_file() {
            archive_extract_entry(archive, entry, &cached, MAX_CONTROL as u64, cancellable).ok()?;
        }
        Some(cached)
    };
    let tar = extract(path, inner)?;
    let control = extract(&tar, b"./control").or_else(|| extract(&tar, b"control"))?;
    let data = std::fs::read(glib::path_from_bytes(&control)).ok()?;
    Some(String::from_utf8_lossy(&data).into_owned())
}

/// What the package at path says of itself; entries: the names of its
/// files. None when it is no package, or says nothing that can be read.
pub fn package_info(
    path: &[u8],
    head: &[u8],
    entries: &[&[u8]],
    cancellable: Option<&gio::Cancellable>,
) -> Option<PackageInfo> {
    if head.starts_with(RPM_MAGIC) {
        return rpm_parse(&mut ByteSource::open(path).ok()?);
    }
    if head.starts_with(b"!<arch>\ndebian-binary") {
        return Some(deb_parse(&deb_control(path, entries, cancellable)?)).filter(|i| !i.name.is_empty());
    }
    if !head.starts_with(b"PK") {
        return None;
    }
    const MANIFEST: &[u8] = b"AndroidManifest.xml";
    let is_metadata = |e: &[u8]| e.ends_with(b".dist-info/METADATA") && e.iter().filter(|&&b| b == b'/').count() == 1;
    // The names given may stop before those of a large package
    let name = path.to_ascii_lowercase();
    let known = name.ends_with(b".whl") || name.ends_with(b".apk");
    if !known && !entries.iter().any(|e| *e == MANIFEST || is_metadata(e)) {
        return None;
    }
    let zip = ZipReader::open(path).ok()?;
    if let Some(entry) = (0..zip.n_entries()).filter_map(|i| zip.name(i)).find(|e| is_metadata(e)) {
        let text = zip.read(entry, MAX_CONTROL).ok()?;
        return Some(wheel_parse(&String::from_utf8_lossy(&text))).filter(|i| !i.name.is_empty());
    }
    if zip.has(MANIFEST) {
        return apk_parse(&zip.read(MANIFEST, MAX_CONTROL).ok()?);
    }
    None
}

/// Names on a line, the last ones counted
fn named(all: &[String]) -> String {
    let mut text = all.iter().take(MAX_NAMED).cloned().collect::<Vec<_>>().join(", ");
    if all.len() > MAX_NAMED {
        text.push_str(", …");
    }
    text
}

pub fn package_info_append(doc: &mut DocWriter, info: &PackageInfo) {
    let mut field = |label: String, value: &str| {
        if !value.is_empty() {
            doc.field(label.as_bytes(), value.as_bytes());
        }
    };
    field(tr("Package"), &info.name);
    field(tr("Version"), &info.version);
    field(tr("Architecture"), &info.architecture);
    field(tr("Summary"), &info.summary);
    field(tr("License"), &info.license);
    field(tr("Maintainer"), &info.maintainer);
    field(tr("Website"), &info.homepage);
    field(tr("Needs"), &info.needs);
    if let Some(size) = info.installed {
        field(tr("Installed size"), &glib::lossy(&glib::format_size(size)));
    }
    field(tr("Depends on"), &named(&info.depends));
    field(tr("Permissions"), &named(&info.permissions));
    doc.append(b"\n");
}

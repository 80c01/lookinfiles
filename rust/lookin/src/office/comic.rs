//! Comic books (.cbz, .cbr, .cb7, .cbt): archives of pictures, one per page,
//! read like a book (office/comic.rs). One page is decoded at a time.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::archive_extract::{archive_extract_cache_path, archive_extract_entry};
use crate::formats::archive_listing::{archive_list, EntryKind};
use crate::formats::picture_pixels::picture_decode;
use crate::formats::zip_reader::ZipReader;
use crate::gettext::tr;
use crate::glib::{self, Arg};
use crate::preview::preview_doc::OwnedDoc;
use gtk4::gio;
use std::cmp::Ordering;

const MAX_ENTRIES: u32 = 10_000;
/// A picture larger than this is not read
const MAX_PICTURE: usize = 64 * 1024 * 1024;
/// Width of a page at a zoom of 1, and the largest zoom (that of the slides)
const PAGE_WIDTH: f64 = 960.0;
const ZOOM_MAX: f64 = 3.0;

/// The order of two names as people number their pages: "page2" before
/// "page10"
pub fn natural_cmp(a: &[u8], b: &[u8]) -> Ordering {
    let (mut i, mut j) = (0, 0);
    while i < a.len() && j < b.len() {
        if a[i].is_ascii_digit() && b[j].is_ascii_digit() {
            let number = |s: &[u8]| {
                let end = s.iter().position(|c| !c.is_ascii_digit()).unwrap_or(s.len());
                let zeros = s[..end].iter().take_while(|&&c| c == b'0').count();
                (zeros, end)
            };
            let ((za, ea), (zb, eb)) = (number(&a[i..]), number(&b[j..]));
            let (na, nb) = (&a[i + za..i + ea], &b[j + zb..j + eb]);
            let order = na.len().cmp(&nb.len()).then_with(|| na.cmp(nb));
            if order != Ordering::Equal {
                return order;
            }
            (i, j) = (i + ea, j + eb);
        } else {
            let order = a[i].to_ascii_lowercase().cmp(&b[j].to_ascii_lowercase());
            if order != Ordering::Equal {
                return order;
            }
            (i, j) = (i + 1, j + 1);
        }
    }
    (a.len() - i).cmp(&(b.len() - j)).then_with(|| a.cmp(b))
}

/// Whether an entry of the archive is a page: a picture, not a hidden file
/// nor one macOS adds
fn is_page(path: &[u8]) -> bool {
    const PICTURES: [&str; 9] = ["jpg", "jpeg", "png", "webp", "gif", "avif", "bmp", "jxl", "tiff"];
    let name = glib::basename(path);
    let ext = name.rsplit(|&c| c == b'.').next().unwrap_or_default();
    !name.starts_with(b".")
        && !path.starts_with(b"__MACOSX/")
        && ext.len() < name.len()
        && PICTURES.iter().any(|p| ext.eq_ignore_ascii_case(p.as_bytes()))
}

/// The pages of a comic book, in the order they are read
pub fn comic_pages(path: &[u8], cancellable: Option<&gio::Cancellable>) -> Result<Vec<Vec<u8>>, gtk4::glib::Error> {
    let listing = archive_list(path, MAX_ENTRIES, cancellable)?;
    let files = listing.entries.into_iter().filter(|e| matches!(e.kind, EntryKind::File));
    let mut pages: Vec<Vec<u8>> = files.map(|e| e.path).filter(|p| is_page(p)).collect();
    pages.sort_by(|a, b| natural_cmp(a, b));
    Ok(pages)
}

/// The bytes of a page. Archives other than ZIP are read from their start
/// each time: their pages are kept in the cache
fn read_page(path: &[u8], entry: &[u8], cancellable: Option<&gio::Cancellable>) -> Result<Vec<u8>, gtk4::glib::Error> {
    if let Ok(zip) = ZipReader::open(path) {
        return zip.read(entry, MAX_PICTURE);
    }
    let outside = || ParseError::from(tr("This page cannot be read."));
    let cached = archive_extract_cache_path(path, entry).ok_or_else(outside)?;
    let file = glib::path_from_bytes(&cached);
    if !file.is_file() {
        archive_extract_entry(path, entry, &cached, MAX_PICTURE as u64, cancellable)?;
    }
    std::fs::read(file).map_err(|_| outside().into())
}

/// The page number page (from 0) of a comic book, as a document; PgDn and
/// PgUp ask for the others
pub fn comic_preview(
    path: &[u8],
    name: &[u8],
    page: u32,
    zoom: f64,
    cancellable: Option<&gio::Cancellable>,
) -> Result<OwnedDoc, gtk4::glib::Error> {
    let pages = comic_pages(path, cancellable)?;
    if pages.is_empty() {
        return Err(ParseError::from(tr("no page found in this comic book")).into());
    }
    let n = pages.len() as u32;
    let page = page.min(n - 1);
    let mut out = OwnedDoc::new();
    let mut doc = out.writer();
    doc.set_paged(true);
    let zoom = if zoom > 0.0 { zoom.min(ZOOM_MAX) } else { 1.0 };
    doc.set_image_zoom(zoom);
    let subtitle = glib::printf(&tr("Page %1$u of %2$u · PgUp / PgDn"), &[Arg::U(page + 1), Arg::U(n)]);
    doc.title(name, Some(&subtitle));
    let width = (PAGE_WIDTH * zoom).round() as i32;
    match read_page(path, &pages[page as usize], cancellable) {
        Ok(data) => match picture_decode(&data, width) {
            Some(p) => {
                doc.add_pixels(&p.data, p.width, p.height, p.stride, width);
                doc.append(b"\n");
            }
            None => doc.note(tr("This page cannot be decoded.").as_bytes()),
        },
        // One bad page does not hide the others
        Err(e) => doc.note(e.message().as_bytes()),
    }
    doc.set_pages(n - 1);
    drop(doc);
    Ok(out)
}

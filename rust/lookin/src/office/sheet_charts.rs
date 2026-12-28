//! The charts of an Excel workbook, below its tables: the drawings of each
//! sheet lead to them (office/sheet_charts.rs).

#![forbid(unsafe_code)]

use crate::formats::zip_reader::ZipReader;
use crate::formats::zip_xml::xml_local;
use crate::gettext::tr;
use crate::glib::{MarkupFlow, MarkupHandler};
use crate::office::chart_svg::chart_read;
use crate::office::pptx_theme::pptx_theme_read;
use crate::preview::preview_doc::DocWriter;

const MAX_PART: usize = 32 * 1024 * 1024;
/// Charts drawn at most
const MAX_CHARTS: usize = 30;
const WIDTH: f64 = 640.0;
const HEIGHT: f64 = 360.0;

/// The relationship ids of the elements of a name, in their order
struct Ids {
    element: &'static [u8],
    ids: Vec<Vec<u8>>,
}

impl MarkupHandler for Ids {
    fn start(&mut self, name: &[u8], attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        if xml_local(name) == self.element {
            // r:id, not the sheetId or the id of something else
            let id = attrs.iter().rfind(|(n, _)| n.ends_with(b":id")).map(|(_, v)| v.to_vec());
            self.ids.push(id.unwrap_or_default());
        }
        MarkupFlow::Go
    }
}

/// The parts that the elements of a part lead to; empty for a broken link
fn targets(zip: &ZipReader, part: &[u8], element: &'static [u8]) -> Vec<Vec<u8>> {
    let mut found = Ids { element, ids: Vec::new() };
    let _ = zip.read_xml(part, MAX_PART, false, &mut found);
    if found.ids.is_empty() {
        return Vec::new();
    }
    let rels = zip.read_rels(part);
    found.ids.iter().map(|id| rels.get(id).cloned().unwrap_or_default()).collect()
}

/// The parts of the charts of a sheet
fn charts_of(zip: &ZipReader, sheet: &[u8]) -> Vec<Vec<u8>> {
    // The relationships tell without reading the cells
    let mut drawings: Vec<Vec<u8>> =
        zip.read_rels(sheet).into_values().filter(|p| p.starts_with(b"xl/drawings/") && p.ends_with(b".xml")).collect();
    drawings.sort();
    drawings.iter().flat_map(|d| targets(zip, d, b"chart")).filter(|p| !p.is_empty()).collect()
}

/// The charts of the sheet shown (None: of all of them)
pub fn sheet_charts_append(doc: &mut DocWriter, path: &[u8], shown: Option<u32>) {
    let Ok(zip) = ZipReader::open(path) else { return };
    let mut n = 0;
    let mut theme = None;
    for (i, sheet) in targets(&zip, b"xl/workbook.xml", b"sheet").iter().enumerate() {
        if shown.is_some_and(|s| s as usize != i) || sheet.is_empty() {
            continue;
        }
        for part in charts_of(&zip, sheet) {
            let theme = theme.get_or_insert_with(|| pptx_theme_read(&zip, Some(b"xl/theme/theme1.xml")));
            let Some(chart) = chart_read(&zip, &part, theme) else { continue };
            if n == MAX_CHARTS {
                return;
            }
            if n == 0 {
                doc.section(tr("Charts").as_bytes());
            }
            n += 1;
            doc.append(b"\n");
            doc.add_image(&::glib::Bytes::from_owned(chart.to_svg(theme, WIDTH, HEIGHT, 1.0)), 0);
            doc.append(b"\n");
        }
    }
}

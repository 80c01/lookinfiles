//! Recordings of a browser's network (.har) as a table of the requests
//! (formats/har_view.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::json_view::JsonValue;
use crate::formats::table_order::{matches_text, FirstRows, RowOrder, SHOWN_ROWS};
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter, PreviewStyle, TableView};

const MAX_REQUESTS: usize = 100_000;

/// A request and its answer
#[derive(Clone, Debug, Default, PartialEq)]
pub struct HarEntry {
    pub method: String,
    pub url: String,
    /// 0: no answer
    pub status: u32,
    /// "text/html", without its parameters
    pub mime: String,
    /// Bytes of the content
    pub size: Option<u64>,
    /// Milliseconds
    pub time: Option<f64>,
}

fn text(v: Option<&JsonValue>) -> String {
    v.and_then(JsonValue::string).map(|t| glib::lossy(&t)).unwrap_or_default()
}

/// A number of the file; -1 stands for unknown
fn number(v: Option<&JsonValue>) -> Option<f64> {
    v.map(JsonValue::number).filter(|n| n.is_finite() && *n >= 0.0)
}

/// The requests of a recording, in their order
pub fn har_parse(json: &[u8]) -> Result<Vec<HarEntry>, ParseError> {
    let root = JsonValue::parse(json.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(json))?;
    let entries = root.get(b"log").and_then(|l| l.get(b"entries"));
    let entries = entries.ok_or_else(|| ParseError::from(tr("no request found")))?;
    let one = |e: &JsonValue| {
        let (request, answer) = (e.get(b"request"), e.get(b"response"));
        let of = |v: Option<&JsonValue>, key: &[u8]| text(v.and_then(|v| v.get(key)));
        let content = answer.and_then(|a| a.get(b"content"));
        HarEntry {
            method: of(request, b"method"),
            url: of(request, b"url"),
            status: number(answer.and_then(|a| a.get(b"status"))).unwrap_or(0.0) as u32,
            mime: of(content, b"mimeType").split(';').next().unwrap_or("").trim().to_owned(),
            size: number(content.and_then(|c| c.get(b"size"))).map(|n| n as u64),
            time: number(e.get(b"time")),
        }
    };
    let found: Vec<HarEntry> = (0..entries.len().min(MAX_REQUESTS)).filter_map(|i| entries.item(i)).map(one).collect();
    if found.is_empty() {
        return Err(tr("no request found").into());
    }
    Ok(found)
}

pub fn har_view_append(doc: &mut DocWriter, json: &[u8], view: Option<&TableView>) -> Result<(), ParseError> {
    let entries = har_parse(json)?;
    let n = entries.len() as u64;
    doc.set_layout(true, false);
    let failed = entries.iter().filter(|e| e.status == 0 || e.status >= 400).count() as u64;
    let mut parts = vec![
        glib::printf_s(&ntr("Network recording · %s request", "Network recording · %s requests", n), &count_text(n)),
        glib::format_size(entries.iter().filter_map(|e| e.size).fold(0, u64::saturating_add)),
    ];
    if failed > 0 {
        parts.push(glib::printf_s(&ntr("%s failed", "%s failed", failed), &count_text(failed)));
    }
    doc.append_styled(PreviewStyle::Dim, &parts.join(" · ".as_bytes()));
    doc.append(b"\n");
    let view = view.filter(|v| !v.is_plain());
    let plain = TableView::default();
    let order = RowOrder::new(view.unwrap_or(&plain), 0, b',');
    let mut rows = FirstRows::new(&order, SHOWN_ROWS);
    for (i, e) in entries.iter().enumerate() {
        let status = if e.status == 0 { "–".to_owned() } else { e.status.to_string() };
        let size = e.size.map_or(String::new(), |s| s.to_string());
        let time = e.time.map_or(String::new(), |t| format!("{t:.0}"));
        let cells = [e.method.clone(), status, e.mime.clone(), size, time, e.url.clone()];
        let cells = cells.map(String::into_bytes).to_vec();
        if let Some(key) = order.key(&cells, None) {
            rows.add(key, || (i as u32 + 1, cells));
        }
    }
    let matched = rows.seen;
    if view.is_some_and(|v| !v.filter.trim().is_empty()) {
        doc.note(&matches_text(matched));
    }
    doc.append(b"\n");
    let mut table = DocTable::new(6);
    table.set_row_numbers(true);
    table.set_max_cell_width(120);
    table.set_sortable(0, view.and_then(|v| v.sort(0)));
    table.set_header(&[tr("Method"), tr("Status"), tr("Type"), tr("Bytes"), tr("Time (ms)"), tr("Address")]);
    for (number, cells) in rows.finish() {
        table.add_numbered_row(number, &cells);
    }
    doc.add_table(&table);
    if matched > SHOWN_ROWS as u64 {
        doc.note(&glib::printf_s(&tr("\nShowing the first %s rows."), &count_text(SHOWN_ROWS as u64)));
    }
    Ok(())
}

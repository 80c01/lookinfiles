//! preview_formats (registry, ELF, documents, hex dump).

use crate::support::zip_builder::ZipBuilder;
use crate::support::{cstr, Suite};
use lookin::preview::preview_doc::PreviewDoc;
use lookin::preview::preview_formats::*;
use std::ffi::{c_int, CStr};
use std::path::Path;

pub const SUITE: Suite = Suite {
    name: "preview_formats",
    display: false,
    cases: &[
        ("registry", registry),
        ("hex_dump", hex_dump),
        ("elf", elf),
        ("word_document", word_document),
        ("damaged_document", damaged_document),
        ("csv", csv),
        ("csv_table", csv_table),
        ("json", json),
        ("diff", diff),
        ("archives", archives),
        ("certificates", certificates),
        ("cards", cards),
        ("log", log),
        ("manpage", manpage),
        ("notebook", notebook),
        ("spreadsheets", spreadsheets),
        ("sheet_table", sheet_table),
        ("office", office),
        ("database", database),
        ("parquet", parquet),
        ("translations", translations),
    ],
    ..Suite::BASE
};

// FileKind (core/file_types.rs)
use lookin::core::file_types::{FILE_KIND_BINARY, FILE_KIND_IMAGE, FILE_KIND_TEXT};
const FILE_KIND_EXECUTABLE: c_int = 9;
const FILE_KIND_DOCUMENT: c_int = 10;
const FILE_KIND_SPREADSHEET: c_int = 11;
use lookin::core::file_types::FILE_KIND_PRESENTATION;
const FILE_KIND_EBOOK: c_int = 13;
const FILE_KIND_ARCHIVE: c_int = 14;
const FILE_KIND_DATABASE: c_int = 16;
const FILE_KIND_CERTIFICATE: c_int = 17;
const FILE_KIND_CSV: c_int = 18;
const FILE_KIND_JSON: c_int = 19;
const FILE_KIND_XML: c_int = 20;
const FILE_KIND_TOML: c_int = 21;
const FILE_KIND_YAML: c_int = 22;
const FILE_KIND_NOTEBOOK: c_int = 23;
const FILE_KIND_DIFF: c_int = 24;
const FILE_KIND_LOG: c_int = 25;
const FILE_KIND_OLE: c_int = 31;
const FILE_KIND_CALENDAR: c_int = 26;
const FILE_KIND_CONTACT: c_int = 27;
const FILE_KIND_DESKTOP: c_int = 28;
const FILE_KIND_MANPAGE: c_int = 29;
const FILE_KIND_RTF: c_int = 30;
const FILE_KIND_TRANSLATION: c_int = 33;
const FILE_KIND_PARQUET: c_int = 40;
// PreviewDocFormat (preview/preview_doc.rs)
const PREVIEW_DOC_TEXT: c_int = 0;
use lookin::preview::preview_doc::{TableSort, TableView, PREVIEW_DOC_HTML, PREVIEW_DOC_MARKDOWN};

/// A built document, or none
struct Doc(Option<PreviewDoc>);

impl Doc {
    fn d(&self) -> &PreviewDoc {
        self.0.as_ref().expect("a document")
    }
    /// doc->text->str
    fn text(&self) -> &str {
        &self.d().text
    }
    /// doc->images->len
    fn n_images(&self) -> u32 {
        self.d().images.len() as u32
    }
    fn fold_find(&self, id: &str) -> bool {
        self.d().fold_find(id.as_bytes()).is_some()
    }
}

fn has_builder(kind: c_int) -> bool {
    preview_format_has_builder(kind)
}

fn has_raw_builder(kind: c_int) -> bool {
    preview_format_has_raw_builder(kind)
}

/// An input of path, name and kind, the rest zero ({...} designated
/// initializers)
fn input<'a>(path: &'a CStr, name: &'a CStr, kind: c_int) -> PreviewInput<'a> {
    PreviewInput {
        path,
        name,
        size: 0,
        kind,
        head: &[],
        text: None,
        text_truncated: false,
        page: 0,
        fold: None,
        table: None,
        raw: false,
        zoom: 0.0,
        whole: false,
    }
}

/// A built document, NULL on failure
fn doc_of(
    result: Result<lookin::preview::preview_doc::OwnedDoc, Option<glib::Error>>,
    error: Option<&mut Option<glib::Error>>,
) -> Doc {
    match result {
        Ok(doc) => Doc(Some(doc.into_inner())),
        Err(e) => {
            if let Some(error) = error {
                *error = e;
            }
            Doc(None)
        }
    }
}

fn registry() {
    assert!(has_builder(FILE_KIND_EXECUTABLE));
    assert!(has_builder(FILE_KIND_DOCUMENT));
    assert!(!has_builder(FILE_KIND_TEXT));
    assert!(!has_builder(FILE_KIND_IMAGE));
    let inp = input(c"/nonexistent", c"x", FILE_KIND_TEXT);
    let error = preview_format_build(&inp, None).err().flatten().expect("an error");
    assert!(error.matches(gio::IOErrorEnum::NotSupported));
}

fn hex(name: &str, kind: c_int, size: i64, data: &[u8], reason: Option<&str>) -> Doc {
    Doc(Some(preview_format_hex_dump(name.as_bytes(), kind, size, data, reason.map(str::as_bytes)).into_inner()))
}

fn hex_dump() {
    let data: Vec<u8> = (0..20).map(|i| b'A' + i).collect();
    let doc = hex("blob", FILE_KIND_BINARY, 100, &data, None);
    assert!(doc.d().monospace);
    assert!(doc
        .text()
        .starts_with("[ Binary file ] blob (100 bytes)\nShowing the first 20 bytes.\n\n00000000  41 42 43"));
    let doc2 = hex("a.zip", FILE_KIND_ARCHIVE, 20, &data, Some("damaged"));
    assert!(doc2.text().starts_with("[ Archive file ] a.zip (20 bytes)\nCannot show the content: damaged.\n\n"));
    let empty = hex("e", FILE_KIND_BINARY, 0, &[], None);
    assert_eq!(empty.text(), "[ Binary file ] e (0 bytes)\n\n");
}

/// preview_format_build_file(); kind and error filled when given
fn build_file(
    path: &str,
    name: &str,
    limit: usize,
    raw: bool,
    kind: Option<&mut c_int>,
    error: Option<&mut Option<glib::Error>>,
) -> Doc {
    doc_of(preview_format_build_file(path.as_bytes(), name.as_bytes(), limit, raw, None, kind), error)
}

#[track_caller]
fn no_error(error: &Option<glib::Error>) {
    assert!(error.is_none(), "{:?}", error.as_ref().map(|e| e.message().to_owned()));
}

fn elf() {
    if !Path::new("/bin/true").exists() {
        crate::support::skip("no /bin/true");
        return;
    }
    let mut kind = FILE_KIND_TEXT;
    let mut error = None;
    let doc = build_file("/bin/true", "true", 0, false, Some(&mut kind), Some(&mut error));
    no_error(&error);
    assert_eq!(kind, FILE_KIND_EXECUTABLE);
    assert!(doc.text().starts_with("true\n"));
    assert!(doc.text().contains("Architecture"));
}

fn word_document() {
    let path = "tests/ui/fixtures/report.docx";
    let mut kind = FILE_KIND_TEXT;
    let mut error = None;
    // The text view (m)
    let doc = build_file(path, "report.docx", 0, true, Some(&mut kind), Some(&mut error));
    no_error(&error);
    assert_eq!(kind, FILE_KIND_DOCUMENT);
    assert_eq!(doc.d().format, PREVIEW_DOC_TEXT);
    assert!(!doc.d().paged);
    assert!(doc.text().starts_with("Quarterly Report\nWord document · Lookin UI test · "));
    assert!(doc.text().contains("│ Q1      │ 1 204 │ 3.2 GB │"));
    assert_eq!(doc.n_images(), 1);
    assert!(has_raw_builder(FILE_KIND_DOCUMENT));
    // The default view: its pages
    let pages = build_file(path, "report.docx", 0, false, None, Some(&mut error));
    no_error(&error);
    assert!(pages.d().paged);
    assert!(pages.text().starts_with("Quarterly Report\nWord document · Lookin UI test · "));
    assert!(pages.text().contains("Page 1 of "));
    assert!(!pages.text().contains("Q1"));
    assert!(pages.n_images() >= 1);
    // OpenDocument text: pages, and its HTML as text view
    let odt = build_file("tests/fixtures/preview/report.odt", "report.odt", 0, false, None, Some(&mut error));
    no_error(&error);
    assert!(odt.d().paged);
    let odt_text = build_file("tests/fixtures/preview/report.odt", "report.odt", 0, true, None, Some(&mut error));
    no_error(&error);
    assert_eq!(odt_text.d().format, PREVIEW_DOC_HTML);
    assert!(odt_text.text().contains("<h1>Quarterly report</h1>"));
}

/// Built preview of a fixture of tests/fixtures/preview
fn build_fixture(name: &str, expected: c_int) -> Doc {
    let path = Path::new("tests").join("fixtures").join("preview").join(name);
    let mut kind = FILE_KIND_TEXT;
    let mut error = None;
    let doc = build_file(path.to_str().unwrap(), name, 512 * 1024, false, Some(&mut kind), Some(&mut error));
    no_error(&error);
    assert_eq!(kind, expected);
    assert!(doc.0.is_some());
    doc
}

fn csv() {
    let doc = build_fixture("sample.csv", FILE_KIND_CSV);
    assert!(doc.text().starts_with("8 rows × 7 columns · comma-separated\n"));
    assert!(doc.text().contains("id │ product"));
    assert!(doc.text().contains("Model \"Pro\""));
    assert!(doc.d().monospace);
}

/// The preview of a CSV text in an order and with a filter
fn csv_view(text: &str, cut: bool, view: &TableView) -> Doc {
    let t = cstr(text);
    let mut inp = input(c"/nonexistent", c"x.csv", FILE_KIND_CSV);
    inp.size = text.len() as i64;
    inp.text = Some(&t);
    inp.text_truncated = cut;
    inp.table = Some(view);
    doc_of(preview_format_build(&inp, None), None)
}

fn csv_table() {
    let text = "name,qty\nbob,10\neve,9\nann,100\n";
    let mut view = TableView::default();
    assert!(view.is_plain() && view.signature().is_empty());
    let doc = csv_view(text, false, &view);
    let names: Vec<&[u8]> = doc.d().columns.iter().map(|c| c.name.as_slice()).collect();
    assert_eq!(names, [b"name".as_slice(), b"qty"]);
    // Where the header cells are in the text
    let chars: Vec<char> = doc.text().chars().collect();
    let cell =
        |i: usize| chars[doc.d().columns[i].start as usize..doc.d().columns[i].end as usize].iter().collect::<String>();
    assert_eq!((cell(0).as_str(), cell(1).as_str()), ("name", "qty"));

    view.cycle(0, 1);
    let up = csv_view(text, false, &view);
    assert!(up.text().contains("name │ ▲ qty\n"), "{}", up.text());
    assert!(up.text().ends_with("2 │ eve  │     9\n1 │ bob  │    10\n3 │ ann  │   100\n"), "{}", up.text());
    view.cycle(0, 1);
    let down = csv_view(text, true, &view);
    assert!(down.text().contains("▼ qty\n"));
    assert!(down.text().contains("The rest of the file is neither sorted nor filtered."));
    let signature = view.signature();
    view.filter = "e".to_string();
    assert_ne!(view.signature(), signature);
    let one = csv_view(text, false, &view);
    assert!(one.text().contains("1 row matches the filter."));
    assert!(one.text().contains("2 │ eve") && !one.text().contains("bob"));
    view.cycle(0, 1);
    assert_eq!(view.sort(0), None);
    view.filter = "nothing".to_string();
    let none = csv_view(text, false, &view);
    assert!(none.text().contains("0 rows match the filter."));
    assert_eq!(none.d().columns.len(), 2); // the header still there to click
                                           // No header row: letters
    let letters = csv_view("1,2\n3,4\n", false, &TableView::default());
    assert!(letters.text().contains("A │ B\n"), "{}", letters.text());
}

fn tmp_dir() -> std::path::PathBuf {
    crate::support::tmp_dir("pf-XXXXXX")
}

fn json() {
    let doc = build_fixture("sample.json", FILE_KIND_JSON);
    assert!(doc.text().starts_with("Object · 10 keys\n\n  name          \"lookin-demo\"\n"));
    assert!(doc.text().contains("\n  ▾ 0           2 keys\n      name      \"Ada\"\n"));
    assert!(doc.fold_find("$.contributors[1]"));
    assert!(has_raw_builder(FILE_KIND_JSON));
    assert!(!has_raw_builder(FILE_KIND_CSV));
    let json_path = Path::new("tests").join("fixtures").join("preview").join("sample.json");
    let mut json_text = std::fs::read(&json_path).unwrap();
    let json_len = json_text.len();
    json_text.push(0); // NUL-terminated, as g_file_get_contents() gives it
    let jp = cstr(json_path.to_str().unwrap());
    let mut raw_in = input(&jp, c"sample.json", FILE_KIND_JSON);
    raw_in.size = json_len as i64;
    raw_in.head = &json_text[..json_len];
    raw_in.text = Some(CStr::from_bytes_with_nul(&json_text).unwrap());
    raw_in.raw = true;
    let raw = doc_of(preview_format_build(&raw_in, None), None);
    assert!(raw.text().starts_with("Object · 10 keys\n\n{\n  \"name\": \"lookin-demo\",\n"));
    drop(raw);
    let lines = build_fixture("events.jsonl", FILE_KIND_JSON);
    assert!(lines.text().starts_with("JSON Lines · 3 records\n"));
    let xml = build_fixture("sample.xml", FILE_KIND_XML);
    assert!(xml.text().starts_with("XML · <feed> · 12 elements\n\n  @xmlns   "));
    assert!(xml.text().contains("\n    title            Paths in the status bar\n"));
    assert!(has_raw_builder(FILE_KIND_XML));
    assert!(xml.fold_find("/feed/entry[2]"));
    let toml = build_fixture("sample.toml", FILE_KIND_TOML);
    assert!(toml.text().starts_with("TOML · 7 tables\n\n  title           \"LookinFiles demo\"\n"));
    assert!(has_raw_builder(FILE_KIND_TOML));
    assert!(toml.fold_find("plugins[1].options"));
    let yaml = build_fixture("sample.yaml", FILE_KIND_YAML);
    assert!(yaml.text().starts_with("YAML · 5 keys\n\n  name          build & test\n"));
    assert!(has_raw_builder(FILE_KIND_YAML));
    assert!(yaml.fold_find("jobs.build.steps[1]"));

    // Larger than what the viewer reads: shown up to the cut, foldable
    let dir = tmp_dir();
    let path = dir.join("big.json");
    let mut text = String::from("{\"items\": [");
    for i in 0..20000u32 {
        text.push_str(&format!("{}{{\"id\": {i}, \"name\": \"item {i}\"}}", if i > 0 { ", " } else { "" }));
    }
    text.push_str("]}");
    std::fs::write(&path, &text).unwrap();
    let big = build_file(path.to_str().unwrap(), "big.json", 64 * 1024, false, None, None);
    assert!(big.0.is_some());
    assert!(big.text().starts_with("Object · 1 key\nOnly the first "));
    assert!(big.text().contains("\n      id    100\n"));
    assert!(big.text().ends_with("…\n"));
    assert!(big.fold_find("$.items[100]"));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

fn diff() {
    let doc = build_fixture("fix-parser.patch", FILE_KIND_DIFF);
    assert!(doc.text().contains("2 files changed, +4 −2"));
}

fn archives() {
    let zip = build_fixture("sample.zip", FILE_KIND_ARCHIVE);
    assert!(zip.text().starts_with("sample.zip\nZIP archive · "));
    assert!(zip.text().contains("4 files, 3 folders"));
    assert!(zip.text().contains("demo/src/main.c"));
    assert!(zip.text().contains("2026-10-29 10:30"));
    let tgz = build_fixture("sample.tar.gz", FILE_KIND_ARCHIVE);
    assert!(tgz.text().contains("Gzip-compressed tar archive"));
    assert!(tgz.text().contains("demo/latest → README.md"));
    let gz = build_fixture("server.log.gz", FILE_KIND_ARCHIVE);
    assert!(gz.text().contains("Original name  server.log"));
    assert!(gz.text().contains("INFO request 49 served"));
}

fn certificates() {
    let pem = build_fixture("server.crt", FILE_KIND_CERTIFICATE);
    assert!(pem.text().starts_with("server.crt\nPEM · 782 bytes\n"));
    let der = build_fixture("server.der", FILE_KIND_CERTIFICATE);
    assert!(der.text().starts_with("server.der\nDER · 537 bytes\n"));
    assert!(der.text().contains("EC P-256"));
}

fn cards() {
    let ics = build_fixture("meetings.ics", FILE_KIND_CALENDAR);
    assert!(ics.text().contains("Weekly sync"));
    let vcf = build_fixture("contacts.vcf", FILE_KIND_CONTACT);
    assert!(vcf.text().contains("Ada Lovelace"));
    let desktop = build_fixture("editor.desktop", FILE_KIND_DESKTOP);
    assert!(desktop.text().contains("lookin %F"));
}

fn log() {
    let doc = build_fixture("app.log", FILE_KIND_LOG);
    assert!(doc.text().starts_with("9 lines · 2 errors · 1 warning\n\n2026-10-29"));
    // A log larger than what the viewer reads: its end is shown
    let dir = tmp_dir();
    let path = dir.join("big.log");
    let mut text = String::new();
    for i in 1..=20000u32 {
        text.push_str(&format!("2026-10-29 10:00:00 INFO line {i}\n"));
    }
    std::fs::write(&path, &text).unwrap();
    let big = build_file(path.to_str().unwrap(), "big.log", 64 * 1024, false, None, None);
    assert!(big.0.is_some());
    assert!(big.text().starts_with("last 5,000 lines\nShowing the end of the file"));
    assert!(big.text().ends_with("INFO line 20000\n"));
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

fn manpage() {
    let doc = build_fixture("lookin.1", FILE_KIND_MANPAGE);
    assert!(doc.text().starts_with("LOOKIN(1)"));
}

fn notebook() {
    let doc = build_fixture("analysis.ipynb", FILE_KIND_NOTEBOOK);
    assert_eq!(doc.d().format, PREVIEW_DOC_MARKDOWN);
    assert!(doc.text().starts_with("*Jupyter notebook · 5 cells (4 code) · Python 3*"));
}

fn spreadsheets() {
    let xlsx = build_fixture("budget.xlsx", FILE_KIND_SPREADSHEET);
    assert!(xlsx.text().starts_with("budget.xlsx\nExcel workbook · 2 sheets · "));
    assert!(xlsx.text().contains("Budget 2026"));
    assert!(xlsx.text().contains("$12,500.00"));
    let ods = build_fixture("stock.ods", FILE_KIND_SPREADSHEET);
    assert!(ods.text().contains("Bolt M6"));
    assert_eq!(ods.d().sheets, [b"Inventory".to_vec(), b"Empty".to_vec()]);
    assert!(ods.text().contains("(empty)")); // all the sheets
}

/// The preview of the spreadsheet at path in a view
fn sheet_view(path: &Path, kind: c_int, view: &TableView) -> Doc {
    let p = cstr(path.to_str().unwrap());
    let mut inp = input(&p, c"book", kind);
    inp.size = std::fs::metadata(path).unwrap().len() as i64;
    let head = std::fs::read(path).unwrap();
    inp.head = &head[..head.len().min(4096)];
    inp.table = Some(view);
    doc_of(preview_format_build(&inp, None), None)
}

/// The numbers of the rows of its table, in order
fn row_numbers(doc: &Doc) -> Vec<u32> {
    doc.text().lines().filter_map(|l| l.split('│').next()?.trim().parse().ok()).collect()
}

fn sort_by(sheet: u32, column: u32, descending: bool) -> TableView {
    TableView { sheet: Some(sheet), sorts: [(sheet, TableSort { column, descending })].into(), filter: String::new() }
}

fn sheet_table() {
    let fixtures = Path::new("tests").join("fixtures").join("preview");
    let xlsx = fixtures.join("budget.xlsx");
    // All the sheets, each with its columns and its own order
    let mut all = sort_by(1, 0, true);
    all.sheet = None;
    all.cycle(0, 1);
    let page = sheet_view(&xlsx, FILE_KIND_SPREADSHEET, &all);
    assert_eq!((page.d().sheet, page.d().sheets.len()), (None, 2));
    assert!(row_numbers(&page).starts_with(&[1, 3, 2, 5]) && page.text().contains("Approved"));
    let second = page.d().columns.iter().find(|c| c.sheet == 1).expect("its columns");
    assert!(second.column == 0 && second.start > page.d().columns[3].end);
    // Filtered: only the sheets with a row found
    let filter = |text: &str| {
        sheet_view(&xlsx, FILE_KIND_SPREADSHEET, &TableView { filter: text.to_string(), ..TableView::default() })
    };
    let found = filter("office");
    assert!(found.text().contains("1 row matches the filter.") && !found.d().columns.iter().any(|c| c.sheet == 1));
    let nothing = filter("nowhere");
    assert_eq!(nothing.text().matches("0 rows match the filter.").count(), 1);
    let plain = sheet_view(&xlsx, FILE_KIND_SPREADSHEET, &TableView { sheet: Some(0), ..TableView::default() });
    // Named by the first row, clicked on the letter or on the name
    let item = &plain.d().columns[0];
    assert_eq!(item.name, b"Item");
    let (start, end) = item.label.expect("its name");
    assert_eq!(plain.text().chars().skip(start as usize).take(4).collect::<String>(), "Item");
    assert!(item.holds(item.start) && item.holds(start) && !item.holds(end));
    assert_eq!(row_numbers(&plain), [1, 2, 3, 4, 5]);
    // The names stay first, the empty row goes, a cell without a value is last
    assert_eq!(row_numbers(&sheet_view(&xlsx, FILE_KIND_SPREADSHEET, &sort_by(0, 1, false))), [1, 3, 2, 5]);
    assert_eq!(row_numbers(&sheet_view(&xlsx, FILE_KIND_SPREADSHEET, &sort_by(0, 2, true))), [1, 3, 2, 5]);
    // Another sheet
    let notes = sheet_view(&xlsx, FILE_KIND_SPREADSHEET, &TableView { sheet: Some(1), ..TableView::default() });
    assert!(notes.text().contains("Approved") && !notes.text().contains("Office rent"));
    assert_eq!(notes.d().sheet, Some(1));
    let empty = sheet_view(
        &fixtures.join("stock.ods"),
        FILE_KIND_SPREADSHEET,
        &TableView { sheet: Some(1), ..TableView::default() },
    );
    assert!(empty.text().contains("(empty)"));
    assert_eq!((empty.d().columns.len(), empty.d().sheets.len()), (0, 2));
    // .xls
    let xls = fixtures.join("budget.xls");
    let income = sheet_view(&xls, FILE_KIND_OLE, &TableView { sheet: Some(1), ..TableView::default() });
    assert_eq!((income.d().sheet, income.d().sheets.len()), (Some(1), 2));

    // French texts: the values of the file order them; a title above, no
    // names; more rows than shown, the last ones found too
    let cell = |kind: &str, value: &str, text: &str| {
        format!("<table:table-cell office:value-type=\"{kind}\" {value}><text:p>{text}</text:p></table:table-cell>")
    };
    let mut rows = format!("<table:table-row>{}</table:table-row>", cell("string", "", "Ventes"));
    for (date, shown, amount) in
        [("2026-10-29", "29/10/2026", "1250.5"), ("2025-12-31", "31/12/2025", "9"), ("2026-02-01", "01/02/2026", "80")]
    {
        rows += &format!(
            "<table:table-row>{}{}</table:table-row>",
            cell("date", &format!("office:date-value=\"{date}\""), shown),
            cell("currency", &format!("office:value=\"{amount}\""), &format!("{} €", amount.replace('.', ",")))
        );
    }
    rows += &format!(
        "<table:table-row table:number-rows-repeated=\"2000\">{}{}</table:table-row>",
        cell("string", "", "x"),
        cell("float", "office:value=\"100\"", "100")
    );
    rows += &format!(
        "<table:table-row>{}{}</table:table-row>",
        cell("string", "", "dernier"),
        cell("float", "office:value=\"1\"", "1")
    );
    let content = format!("<office:document-content xmlns:office=\"o\" xmlns:table=\"t\" xmlns:text=\"x\"><office:body><office:spreadsheet>\
<table:table table:name=\"A\">{rows}</table:table><table:table table:name=\"B\"/></office:spreadsheet></office:body></office:document-content>");
    let mut zip = ZipBuilder::new(false);
    zip.add("mimetype", "application/vnd.oasis.opendocument.spreadsheet", false);
    zip.add("content.xml", &content, true);
    let path = tmp_dir().join("ventes.ods");
    std::fs::write(&path, zip.finish_vec()).unwrap();
    let dates = sheet_view(&path, FILE_KIND_SPREADSHEET, &sort_by(0, 0, false));
    assert_eq!(dates.d().columns[0].name, b"A");
    assert_eq!(row_numbers(&dates)[..3], [3, 4, 2]);
    assert!(dates.text().contains("Showing the first 1000 rows."));
    let amounts = sheet_view(&path, FILE_KIND_SPREADSHEET, &sort_by(0, 1, false));
    assert_eq!(row_numbers(&amounts)[..4], [2005, 3, 4, 5]);
    assert_eq!(row_numbers(&sheet_view(&path, FILE_KIND_SPREADSHEET, &sort_by(0, 1, true)))[..2], [2, 5]);
    let one =
        sheet_view(&path, FILE_KIND_SPREADSHEET, &TableView { filter: "DERNIER".to_string(), ..TableView::default() });
    assert_eq!(row_numbers(&one), [2005]);
    assert!(one.text().contains("1 row matches the filter."));
    // Cut at the first rows: the next sheets still named
    let first = sheet_view(&path, FILE_KIND_SPREADSHEET, &TableView::default());
    assert_eq!(first.d().sheets, [b"A".to_vec(), b"B".to_vec()]);
    assert_eq!(row_numbers(&first).len(), 1000);
}

fn office() {
    let odt = build_fixture("report.odt", FILE_KIND_DOCUMENT);
    assert!(odt.d().paged); // its pages; the HTML is its text view (word_document)
    assert!(odt.text().contains("Q3 report\nOpenDocument text · Ada Lovelace"));
    let pptx = build_fixture("roadmap.pptx", FILE_KIND_PRESENTATION);
    assert!(pptx.text().contains("PowerPoint presentation · 2 slides"));
    assert_eq!(pptx.n_images(), 2);
    let epub = build_fixture("story.epub", FILE_KIND_EBOOK);
    assert!(epub.text().contains("Chapter 2. Morning"));
    let rtf = build_fixture("notes.rtf", FILE_KIND_RTF);
    assert!(rtf.text().contains("<b>Meeting notes</b>"));
    let odp = build_fixture("roadmap.odp", FILE_KIND_PRESENTATION);
    assert!(odp.text().contains("OpenDocument presentation · 2 slides"));
    assert_eq!(odp.n_images(), 2);
}

fn database() {
    let doc = build_fixture("library.sqlite", FILE_KIND_DATABASE);
    assert!(doc.text().starts_with("library.sqlite\nSQLite database · "));
}

fn parquet() {
    assert!(has_builder(FILE_KIND_PARQUET));
    let doc = build_fixture("trips.parquet", FILE_KIND_PARQUET);
    assert!(doc.text().starts_with("trips.parquet\nApache Parquet · "));
    assert!(doc.text().contains("250 rows × 9 columns"));
    assert!(doc.d().monospace);
    assert!(!doc.d().wrap);
}

fn translations() {
    let po = build_fixture("fr.po", FILE_KIND_TRANSLATION);
    assert!(po.text().contains("gettext translations (.po)"));
    let mo = build_fixture("fr.mo", FILE_KIND_TRANSLATION);
    assert!(mo.text().contains("Fichier"));
}

fn damaged_document() {
    let dir = tmp_dir();
    let path = dir.join("broken.docx");
    std::fs::write(&path, b"PK\x03\x04garbage").unwrap();
    let mut error = None;
    let doc = build_file(path.to_str().unwrap(), "broken.docx", 0, false, None, Some(&mut error));
    assert!(doc.0.is_none());
    assert!(error.is_some());
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

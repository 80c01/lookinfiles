//! rtf_reader: RTF documents as pages, and as text.

use crate::support::preview_doc::Doc;
use crate::support::Suite;
use lookin::office::rtf_reader::rtf_to_preview;
use lookin::preview::preview_doc::{PreviewSpan, PreviewStyle};

pub const SUITE: Suite = Suite {
    name: "rtf_reader",
    display: false,
    cases: &[
        ("fixture", fixture),
        ("characters", characters),
        ("styles", styles),
        ("lists_and_fields", lists_and_fields),
        ("tables", tables),
        ("stories", stories),
        ("pictures", pictures),
        ("damaged", damaged),
    ],
    ..Suite::BASE
};

/// The text view of a document
fn view(rtf: &str) -> Doc {
    Doc::from(rtf_to_preview(rtf.as_bytes(), b"a.rtf", None, 1 << 16, false, 1.0).unwrap())
}

/// Its body, after the title
fn text(rtf: &str) -> String {
    let doc = view(rtf);
    doc.text().split_once("Rich Text document").unwrap().1.trim_start_matches('\n').to_owned()
}

fn fixture() {
    let rtf = std::fs::read("tests/fixtures/preview/notes.rtf").unwrap();
    let doc = Doc::from(rtf_to_preview(&rtf, b"notes.rtf", Some(b"2 kB"), 1 << 16, false, 1.0).unwrap());
    let shown = doc.text();
    assert!(shown.starts_with("Meeting notes\nRich Text document · Ada Lovelace · 2 kB\n"), "{shown}");
    for part in ["Café crème — “quoted”", "next line", "Laptop", "After the table."] {
        assert!(shown.contains(part), "{part} in {shown}");
    }
    for part in ["hidden", "Riched20", "Hidden Corp", "Helvetica"] {
        assert!(!shown.contains(part), "{part} in {shown}");
    }
    assert_eq!(doc.get().images.len(), 1);
    // As pages: one picture each
    let pages = Doc::from(rtf_to_preview(&rtf, b"notes.rtf", None, 1 << 16, true, 1.0).unwrap());
    assert!(pages.get().paged && pages.get().images.len() == 1 && pages.text().contains("1 page"));
}

fn characters() {
    // Code pages: the document's, a font's (two bytes for a character), symbols
    let fonts = "{\\fonttbl{\\f0 Arial;}{\\f1\\fcharset128 Gothic{\\*\\falt x};}{\\f2\\fcharset2 Wingdings;}{\\f3\\fcharset204 A;}}";
    let rtf = format!("{{\\rtf1\\ansi\\ansicpg1250{fonts}\\'b9 \\f1\\'93\\'fa\\'96\\'7b \\f3\\'c6 \\f2\\'fc\\par}}");
    assert_eq!(text(&rtf), "ą 日本 Ж ✓\n");
    // \u, its stand-in skipped, two halves of a character
    assert_eq!(text("{\\rtf1 a\\u233?b\\uc2\\u8364 xyc\\uc1\\u-10179?\\u-8704?\\uc0\\u233 d\\par}"), "aéb€c😀éd\n");
    assert_eq!(text("{\\rtf1 1\\{2\\}\\\\3\\~4\\_5\\-6{\\v no}{\\*\\other no}\\\n7}"), "1{2}\\3\u{a0}4\u{2011}56\n7\n");
}

fn styles() {
    let sheet = "{\\stylesheet{\\s0\\fs22 Normal;}{\\s1\\outlinelevel0\\b\\fs32 heading 1;}{\\s2\\sbasedon1\\i Two;}{\\s3\\fs40\\sbasedon1 Three;}}";
    let colors = "{\\colortbl;\\red255\\green0\\blue16;}";
    let doc = view(&format!(
        "{{\\rtf1{colors}{sheet}\\pard\\plain\\s1 Head\\par\\pard\\plain\\s2 Two\\par\\pard\\s0 a \\cf1 red\\par}}"
    ));
    assert_eq!(doc.styled(PreviewStyle::Outline1), "Head\n|Two\n");
    // The colour of the table, not the automatic one
    let colored = |s: &&PreviewSpan| s.arg.as_deref().is_some_and(|a| a.to_ascii_lowercase().ends_with(b"ff0010"));
    let red = doc.spans().iter().find(colored).unwrap();
    assert_eq!(doc.styled_text(red.style, 0).unwrap(), "red");
}

fn lists_and_fields() {
    let item = |n: &str, t: &str| format!("\\pard{{\\listtext\\pard\\plain {n}\\tab}}\\ls1\\fi-360\\li720 {t}\\par");
    assert_eq!(
        text(&format!("{{\\rtf1 {}{}\\pard end\\par}}", item("1.", "one"), item("\\u-3913\\'3f", "two"))),
        "1.\u{2002}one\n•\u{2002}two\nend\n"
    );
    let field = "{\\field{\\*\\fldinst{HYPERLINK \"https://a.org\"}}{\\fldrslt{the site}}}";
    assert_eq!(text(&format!("{{\\rtf1 See {field}.\\par}}")), "See the site.\n");
}

fn tables() {
    // The first row has one cell as wide as the two of the second
    let rows = "\\trowd\\cellx4000\\pard\\intbl wide\\cell\\row\\trowd\\cellx2000\\cellx4000\\pard\\intbl a\\cell b\\cell\\row";
    let shown = text(&format!("{{\\rtf1 {rows}\\pard after\\par}}"));
    let lines: Vec<&str> = shown.lines().filter(|l| l.contains(|c: char| c.is_alphanumeric())).collect();
    assert_eq!(lines.len(), 3, "{shown}");
    assert!(lines[0].contains("wide") && lines[1].contains('a') && lines[1].contains('b') && lines[2] == "after");
    // Cells merged by hand, a row without its end
    let shown = text("{\\rtf1 \\trowd\\clmgf\\cellx100\\clmrg\\cellx2000\\cellx4000\\intbl x\\cell\\cell y\\cell\\row\\trowd\\intbl z\\cell}");
    assert!(shown.contains('x') && shown.contains('y') && shown.contains('z'), "{shown}");
}

fn stories() {
    let rtf = "{\\rtf1\\paperw8000\\paperh6000{\\header Top\\par}{\\footerf First\\par}{\\footer Bottom}Body\\par\\page Two\\par\\sect\\sectd{\\header Other\\par}Three\\par}";
    let shown = text(rtf);
    for part in ["Top", "Body", "Two", "Three", "Bottom"] {
        assert!(shown.contains(part), "{part} in {shown}");
    }
    assert!(!shown.contains("First") && !shown.contains("Other"), "{shown}");
    let pages = Doc::from(rtf_to_preview(rtf.as_bytes(), b"a.rtf", None, 1 << 16, true, 1.0).unwrap());
    assert_eq!(pages.get().images.len(), 3);
}

fn pictures() {
    // A picture written as bytes, braces in it
    let mut rtf = b"{\\rtf1 a{\\*\\shppict{\\pict\\pngblip\\picwgoal1000\\bin5 }{\\\\x}}{\\nonshppict{\\pict\\wmetafile8 00}}b\\par}".to_vec();
    let doc = Doc::from(rtf_to_preview(&rtf, b"a", None, 1 << 16, false, 1.0).unwrap());
    assert_eq!(doc.get().images.len(), 1);
    assert!(doc.text().contains('a') && doc.text().ends_with("b\n"), "{}", doc.text());
    rtf.truncate(50);
    rtf_to_preview(&rtf, b"a", None, 1 << 16, false, 1.0).unwrap();
}

fn damaged() {
    assert!(rtf_to_preview(b"text", b"a", None, 100, true, 1.0).is_err());
    let cut = Doc::from(
        rtf_to_preview(b"{\\rtf1 0123456789\\par 0123456789\\par 01234}", b"a", None, 15, false, 1.0).unwrap(),
    );
    assert!(cut.text().contains("truncated"));
    view(&("{\\rtf1".to_owned() + &"{".repeat(50_000)));
    for rtf in [
        "{\\rtf1",
        "{\\rtf1}",
        "{\\rtf1\\",
        "{\\rtf1\\'",
        "{\\rtf1\\'f",
        "{\\rtf1\\u",
        "{\\rtf1 a\\cell\\row\\row\\cell",
        "{\\rtf1\\bin-5 a}",
        "{\\rtf1\\bin999999999999999999 a}",
        "{\\rtf1\\li-99999999999\\fs-3\\cf-1\\paperw-1\\paperh0 a\\par}",
        "{\\rtf1}}}}a",
        "{\\rtf1{\\header{\\header a}}\\intbl{\\footer\\intbl x\\cell}",
    ] {
        view(rtf);
        rtf_to_preview(rtf.as_bytes(), b"a", None, 1 << 16, true, 1.0).unwrap();
    }
}

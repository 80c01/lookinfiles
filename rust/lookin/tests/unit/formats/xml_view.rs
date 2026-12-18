//! xml_view: XML pretty-printing.

use crate::support::preview_doc::{fold_id, Doc, Fold};
use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{g_error_free, GError};
use lookin::formats::xml_view::{xml_view_append, xml_view_build, xml_view_build_tree, XmlViewInfo};
use lookin::preview::preview_doc::{preview_doc_path_at, PreviewFold, STYLE_COMMENT, STYLE_KEY, STYLE_OUTLINE1};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

pub const SUITE: Suite = Suite {
    name: "xml_view",
    display: false,
    cases: &[
        ("pretty", pretty_case),
        ("sections", sections),
        ("styles", styles),
        ("errors", errors),
        ("paths_and_folds", paths_and_folds),
        ("cut", cut),
        ("auto_level", auto_level),
        ("build", build),
        ("tree", tree),
    ],
    ..Suite::BASE
};

// src/formats/xml_view.h, PreviewStyle of src/preview/preview_doc.h
const XML_VIEW_MAX_LINES: usize = 10000;
const PREVIEW_STYLE_STRING: c_int = 12;
const PREVIEW_STYLE_KEYWORD: c_int = 14;

fn new_info() -> XmlViewInfo {
    XmlViewInfo { n_elements: 0, root: [0; 64], level: 0, cut: 0 }
}

fn err_ptr(error: Option<&mut *mut GError>) -> *mut *mut c_void {
    error.map_or(null_mut(), |e| (e as *mut *mut GError).cast())
}

/// The message of an error, freed
fn take_error(error: *mut GError) -> Option<String> {
    if error.is_null() {
        return None;
    }
    // SAFETY: an error handed over, read then freed
    unsafe {
        let m = borrowed((*error).message).unwrap_or("").to_string();
        g_error_free(error);
        Some(m)
    }
}

fn append(doc: &Doc, xml: &[u8], cut: bool, fold: *const PreviewFold, info: Option<&mut XmlViewInfo>, error: Option<&mut *mut GError>) -> bool {
    let info = info.map_or(null_mut(), |i| i as *mut XmlViewInfo);
    // SAFETY: a live document; len bytes; fold NULL or live
    unsafe { xml_view_append(doc.ptr(), xml.as_ptr().cast(), xml.len(), cut.into(), fold, info, err_ptr(error)) != 0 }
}

fn pretty_with(xml: &str, cut: bool, fold: *const PreviewFold, info: Option<&mut XmlViewInfo>) -> String {
    let doc = Doc::new();
    let mut error = null_mut();
    let ok = append(&doc, xml.as_bytes(), cut, fold, info, Some(&mut error));
    assert_eq!(take_error(error), None);
    assert!(ok);
    doc.text().to_string()
}

fn pretty(xml: &str, info: Option<&mut XmlViewInfo>) -> String {
    pretty_with(xml, false, null(), info)
}

fn pretty_case() {
    let mut info = new_info();
    let out = pretty(
        "<?xml version=\"1.0\"?>\n<!-- feed -->\n<feed xmlns=\"http://www.w3.org/2005/Atom\">\
         <title type='text'>News &amp; notes</title><entry id=\"1\"><empty/><none></none>\
         <p>Hello <b>you</b>\n  there</p></entry></feed>",
        Some(&mut info),
    );
    assert_eq!(
        out,
        "<?xml version=\"1.0\"?>\n\
         <!-- feed -->\n\
         <feed xmlns=\"http://www.w3.org/2005/Atom\">\n\
         \x20 <title type='text'>News &amp; notes</title>\n\
         \x20 <entry id=\"1\">\n\
         \x20   <empty/>\n\
         \x20   <none></none>\n\
         \x20   <p>\n\
         \x20     Hello\n\
         \x20     <b>you</b>\n\
         \x20     there\n\
         \x20   </p>\n\
         \x20 </entry>\n\
         </feed>\n"
    );
    assert_eq!(info.n_elements, 7);
    // SAFETY: a NUL-terminated name in the array
    assert_eq!(unsafe { CStr::from_ptr(info.root.as_ptr()) }.to_str(), Ok("feed"));
    assert!(info.cut == 0);
}

fn sections() {
    // DOCTYPE with an internal subset, CDATA kept as written, attributes on several lines
    let out = pretty(
        "<!DOCTYPE note [ <!ENTITY a \"x>y\"> ]>\n<note\n   a=\"1\"\tb='2'>\
         <![CDATA[if (a < b) {\n    go();\n}]]><?php echo 1; ?></note>",
        None,
    );
    assert_eq!(
        out,
        "<!DOCTYPE note [ <!ENTITY a \"x>y\"> ]>\n\
         <note a=\"1\" b='2'>\n\
         \x20 <![CDATA[if (a < b) {\n\
         \x20   go();\n\
         }]]>\n\
         \x20 <?php echo 1; ?>\n\
         </note>\n"
    );
}

fn styles() {
    let doc = Doc::new();
    assert!(append(&doc, &b"<a k=\"v\"><!--c--></a>"[..21], false, null(), None, None));
    let (mut tag, mut key, mut value, mut comment) = (false, false, false, false);
    for s in doc.spans() {
        tag |= s.style == PREVIEW_STYLE_KEYWORD && s.end - s.start == 1;
        key |= s.style == STYLE_KEY && s.end - s.start == 1;
        value |= s.style == PREVIEW_STYLE_STRING && s.end - s.start == 3;
        comment |= s.style == STYLE_COMMENT && s.end - s.start == 8;
    }
    assert!(tag && key && value && comment);
}

fn errors() {
    const BAD: &[&str] = &[
        "", "plain text", "<a>", "<a></b>", "</a>", "<a b></a>", "<a b=1></a>", "<a b=\"1\"c=\"2\"/>",
        "<a>x</a> trailing", "<a><!-- open</a>", "<![CDATA[x]]>", "<a>1 < 2</a>", "<!-- only a comment -->",
    ];
    for bad in BAD {
        let doc = Doc::new();
        let mut error = null_mut();
        assert!(!append(&doc, bad.as_bytes(), false, null(), None, Some(&mut error)), "{bad}");
        assert!(take_error(error).is_some());
        assert_eq!(doc.text().len(), 0);
    }
    let doc = Doc::new();
    let mut error = null_mut();
    assert!(!append(&doc, &b"<a>\n  <b></c>\n</a>"[..18], false, null(), None, Some(&mut error)));
    assert_eq!(take_error(error).as_deref(), Some("line 2, column 6: expected </b>"));
}

fn paths_and_folds() {
    let xml = "<?xml version=\"1.0\"?><r><s:item n=\"é\"><v>1</v>text\nmore</s:item><s:item><v>2</v>\
               <w><x/></w></s:item><one><v>3</v><v>4</v></one></r>";
    let doc = Doc::new();
    assert!(append(&doc, xml.as_bytes(), false, null(), None, None));
    assert_eq!(doc.path_of("<?xml"), None);
    assert_eq!(doc.path_of("<r>"), Some("/r"));
    assert_eq!(doc.path_of("<s:item n"), Some("/r/s:item[1]"));
    assert_eq!(doc.path_of("<v>1"), Some("/r/s:item[1]/v"));
    assert_eq!(doc.path_of("more"), Some("/r/s:item[1]"));
    assert_eq!(doc.path_of("<x/>"), Some("/r/s:item[2]/w/x"));
    assert_eq!(doc.path_of("<v>4"), Some("/r/one/v[2]"));
    assert_eq!(doc.path_of("</r>"), Some("/r"));
    // Blocks only: not <v>1</v> or <w><x/></w> on its own line...
    let ids = ["/r/s:item[1]", "/r/s:item[2]/w", "/r/s:item[2]", "/r/one", "/r"];
    assert_eq!(doc.folds().len(), ids.len());
    for (p, id) in doc.folds().iter().zip(ids) {
        assert_eq!(fold_id(p), Some(id));
    }
    // The children of the outer element go to the tagbar: name and attributes
    let chars: Vec<char> = doc.text().chars().collect();
    let mut outline = 0;
    for span in doc.spans() {
        if span.style == STYLE_OUTLINE1 {
            outline += 1;
            assert_eq!(chars[span.start as usize - 1], '<');
        }
    }
    assert_eq!(outline, 3);

    let fold = Fold::new(1);
    fold.toggle("/r/one");
    let folded = pretty_with(xml, false, fold.ptr(), None);
    assert_eq!(
        folded,
        "<?xml version=\"1.0\"?>\n\
         <r>\n\
         \x20 <s:item n=\"é\">…</s:item>  1 element\n\
         \x20 <s:item>…</s:item>  2 elements\n\
         \x20 <one>\n\
         \x20   <v>3</v>\n\
         \x20   <v>4</v>\n\
         \x20 </one>\n\
         </r>\n"
    );
}

fn cut() {
    let mut info = new_info();
    // In a tag, an attribute value, a comment, after some text
    assert_eq!(pretty_with("<a><b>1</b><c x=\"lo", true, null(), Some(&mut info)), "<a>\n  <b>1</b>\n…\n");
    assert!(info.cut != 0);
    assert_eq!(pretty_with("<a><b>1</b><!-- long", true, null(), None), "<a>\n  <b>1</b>\n…\n");
    assert_eq!(pretty_with("<a><b>some te", true, null(), None), "<a>\n  <b>\n    some te\n  …\n…\n");
    assert_eq!(pretty_with("<a><b>1</b", true, null(), None), "<a>\n  <b>\n    1\n  …\n…\n");
    assert_eq!(pretty_with("<a>", true, null(), None), "<a>…\n");
    // A whole document read: nothing cut; a real error is still one
    assert_eq!(pretty_with("<a>x</a>", true, null(), Some(&mut info)), "<a>x</a>\n");
    assert!(info.cut == 0);
    let bad = Doc::new();
    assert!(!append(&bad, &b"<a></b><c>"[..10], true, null(), None, None));
    let nothing = Doc::new();
    assert!(!append(&nothing, &b"<?xml version=\"1.0\"?><a"[..23], true, null(), None, None));
}

fn auto_level() {
    // 2,000 items of 3 levels: 12,002 lines open, 8,002 with two levels open
    let mut big = String::from("<list>");
    for i in 0..XML_VIEW_MAX_LINES / 5 {
        big.push_str(&format!("<item id=\"{i}\"><a>1</a><b><c>2</c></b></item>"));
    }
    big.push_str("</list>");
    let mut info = new_info();
    let doc = Doc::new();
    assert!(append(&doc, big.as_bytes(), false, null(), Some(&mut info), None));
    assert_eq!(info.level, 2);
    assert!(doc.text().starts_with("Long document"));
    assert!(doc.fold_find("/list/item[7]").unwrap().folded == 0);
    assert!(doc.fold_find("/list/item[7]/b").unwrap().folded != 0);
}

type BuildFn = unsafe extern "C" fn(
    *mut lookin::preview::preview_doc::PreviewDoc,
    *const c_char,
    usize,
    lookin::glib::Gboolean,
    *const PreviewFold,
    *const c_char,
    *mut *mut c_void,
) -> lookin::glib::Gboolean;

fn build_with(f: BuildFn, doc: &Doc, text: &[u8], cut: bool, note: Option<&str>, error: Option<&mut *mut GError>) -> bool {
    let n = note.map(cstr);
    // SAFETY: a live document; len bytes; NULL or a C string
    unsafe { f(doc.ptr(), text.as_ptr().cast(), text.len(), cut.into(), null(), n.as_ref().map_or(null(), |n| n.as_ptr()), err_ptr(error)) != 0 }
}

fn path_at(doc: &Doc, offset: c_int) -> Option<&str> {
    // SAFETY: a live document; the path it keeps
    unsafe { borrowed(preview_doc_path_at(doc.ptr(), offset)) }
}

fn build() {
    let doc = Doc::new();
    assert!(build_with(xml_view_build, &doc, &b"<a><b/><b/></a>"[..15], false, Some("Note."), None));
    assert_eq!(doc.text(), "XML · <a> · 3 elements\nNote.\n\n<a>\n  <b/>\n  <b/>\n</a>\n");
    assert!(doc.get().monospace != 0);
    assert!(doc.fold_find("/a").is_some());
    assert_eq!(path_at(&doc, doc.text().chars().count() as c_int - 2), Some("/a"));
}

fn tree() {
    let text = "<?xml version=\"1.0\"?><a x=\"1\"><b>hi</b><b k='v'><![CDATA[<c>]]></b>t<!--n--><e/></a>";
    let doc = Doc::new();
    assert!(build_with(xml_view_build_tree, &doc, text.as_bytes(), false, None, None));
    assert_eq!(
        doc.text(),
        "XML · <a> · 4 elements\n\n\
         \x20 @x        \"1\"\n\
         \x20 b[1]      hi\n\
         ▾ b[2]      1 attribute\n\
         \x20   @k      'v'\n\
         \x20   #cdata  <c>\n\
         \x20 #text     t\n\
         \x20 #comment  <!--n-->\n\
         \x20 e         \n"
    );
    assert!(doc.fold_find("/a/b[2]").is_some());
    assert_eq!(path_at(&doc, 30), Some("/a/@x"));

    let mut error = null_mut();
    let bad = Doc::new();
    assert!(!build_with(xml_view_build_tree, &bad, &b"<a>"[..3], false, None, Some(&mut error)));
    assert!(take_error(error).is_some());

    // Cut inside an element: shown up to there
    let part = Doc::new();
    assert!(build_with(xml_view_build_tree, &part, b"<a><b><c>1</c>", true, None, None));
    assert!(part.text().ends_with("▾ b    1 element …\n    c  1\n…\n"));
}

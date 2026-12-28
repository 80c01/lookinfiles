//! chart_svg: the charts of Office documents, alone, in a slide, a Word
//! document and a workbook (tests/fixtures/preview/charts.xlsx, made by
//! XlsxWriter).

use crate::support::zip_builder::ZipBuilder;
use crate::support::Suite;
use lookin::formats::zip_reader::ZipReader;
use lookin::office::chart_svg::{chart_read, nice_scale, Axis, Chart, ChartKind, Scale, Stacking};
use lookin::office::docx::docx_to_preview;
use lookin::office::pptx_shapes::pptx_tree_read;
use lookin::office::pptx_theme::pptx_theme_read;
use lookin::preview::preview_formats::preview_format_build_file;

pub const SUITE: Suite = Suite {
    name: "chart_svg",
    display: false,
    cases: &[
        ("scales", scales),
        ("bars", bars),
        ("stacked", stacked),
        ("round", round),
        ("scatter", scatter),
        ("in_documents", in_documents),
        ("workbook", workbook),
        ("damaged", damaged),
    ],
    ..Suite::BASE
};

const PART: &str = "word/charts/chart1.xml";

fn zip_of(parts: &[(&str, &str)]) -> ZipReader {
    let mut b = ZipBuilder::new(false);
    for (name, text) in parts {
        b.add(name, text, true);
    }
    ZipReader::from_bytes(&gtk4::glib::Bytes::from_owned(b.finish_vec())).unwrap()
}

fn xml_of(plot: &str, rest: &str) -> String {
    format!("<c:chartSpace xmlns:c=\"c\" xmlns:a=\"a\"><c:chart><c:plotArea>{plot}</c:plotArea>{rest}</c:chart></c:chartSpace>")
}

fn read(plot: &str, rest: &str) -> Option<Chart> {
    let zip = zip_of(&[(PART, &xml_of(plot, rest))]);
    chart_read(&zip, PART.as_bytes(), &pptx_theme_read(&zip, None))
}

fn svg(chart: &Chart) -> String {
    let zip = zip_of(&[("a", "")]);
    String::from_utf8(chart.to_svg(&pptx_theme_read(&zip, None), 400.0, 300.0, 1.0)).unwrap()
}

/// The values of a cache: an empty one has no point
fn cache(kind: &str, values: &[&str]) -> String {
    let points = values.iter().enumerate().filter(|(_, v)| !v.is_empty());
    let points: String = points.map(|(i, v)| format!("<c:pt idx=\"{i}\"><c:v>{v}</c:v></c:pt>")).collect();
    format!("<c:{kind}Ref><c:f>A1</c:f><c:{kind}Cache>{points}</c:{kind}Cache></c:{kind}Ref>")
}

fn series(name: &str, more: &str, categories: &[&str], values: &[&str]) -> String {
    format!(
        "<c:ser><c:tx>{}</c:tx>{more}<c:cat>{}</c:cat><c:val>{}</c:val></c:ser>",
        cache("str", &[name]),
        cache("str", categories),
        cache("num", values)
    )
}

fn scales() {
    let scale = |min, max, step| Scale { min, max, step };
    assert_eq!(nice_scale(0.0, 28.6, None, true), scale(0.0, 30.0, 10.0));
    assert_eq!(nice_scale(-4.0, 21.0, None, true), scale(-5.0, 25.0, 5.0));
    // Far from zero, a line does not start there
    assert_eq!(nice_scale(1000.0, 1010.0, None, false), scale(1000.0, 1010.0, 2.0));
    assert_eq!(nice_scale(0.0, 0.0, None, true), scale(0.0, 1.0, 0.2));
    let axis = Axis { min: Some(10.0), max: Some(20.0), ..Default::default() };
    assert_eq!(nice_scale(0.0, 50.0, Some(&axis), true), scale(10.0, 20.0, 2.0));
}

fn bars() {
    let own = "<c:spPr><a:solidFill><a:srgbClr val=\"112233\"/></a:solidFill><a:ln><a:solidFill><a:srgbClr val=\"ff0000\"/></a:solidFill></a:ln></c:spPr>";
    let plot = format!(
        "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/>{}{}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:barChart>\
         <c:catAx><c:axId val=\"1\"/></c:catAx><c:valAx><c:axId val=\"2\"/><c:numFmt formatCode=\"0.0\"/></c:valAx>",
        series("One", own, &["N&amp;S", "East"], &["10", "20"]),
        series("Two", "", &["N&amp;S", "East"], &["", "-5"])
    );
    let title = "<c:title><c:tx><c:rich><a:p><a:r><a:t>Sales </a:t></a:r><a:r><a:t>&lt;2026&gt;</a:t></a:r></a:p></c:rich></c:tx></c:title><c:legend><c:legendPos val=\"b\"/></c:legend>";
    let chart = read(&plot, title).unwrap();
    assert_eq!((chart.title.as_str(), chart.legend.as_deref()), ("Sales <2026>", Some("b")));
    assert_eq!(chart.series[0].color, Some(0x112233));
    assert_eq!(chart.series[1].values, [None, Some(-5.0)]);
    assert_eq!((chart.series[1].kind, chart.series[1].axis.as_str()), (ChartKind::Column, "2"));
    let s = svg(&chart);
    for part in [">Sales &lt;2026&gt;</text>", ">N&amp;S</text>", ">One</text>", ">20.0</text>", ">-5.0</text>"] {
        assert!(s.contains(part), "{part} in {s}");
    }
    // Two bars and a name; one bar and a name, in the second colour of the theme
    assert_eq!(s.matches("fill=\"#112233\"").count(), 3);
    assert_eq!(s.matches("fill=\"#ed7d31\"").count(), 2);
}

fn stacked() {
    let of = |kind: &str, grouping: &str| {
        let all = series("One", "", &["a", "b"], &["1", "3"]) + &series("Two", "", &["a", "b"], &["3", ""]);
        let axes = "<c:axId val=\"1\"/><c:axId val=\"2\"/>";
        read(&format!("<c:{kind}><c:barDir val=\"bar\"/><c:grouping val=\"{grouping}\"/>{all}{axes}</c:{kind}>"), "")
            .unwrap()
    };
    let chart = of("barChart", "percentStacked");
    assert_eq!((chart.series[0].kind, chart.series[0].stacking), (ChartKind::Bar, Stacking::Percent));
    assert!(svg(&chart).contains(">100%</text>"));
    let s = svg(&of("areaChart", "stacked"));
    // An area falls to zero where it has no value: one piece each
    assert_eq!(s.matches("Z\" fill=").count(), 2, "{s}");
    let s = svg(&of("lineChart", "standard"));
    assert_eq!((s.matches("stroke-width=\"2.25\"").count(), s.matches("<circle").count()), (1, 1), "{s}");
}

fn round() {
    let point =
        "<c:dPt><c:idx val=\"1\"/><c:spPr><a:solidFill><a:srgbClr val=\"abcdef\"/></a:solidFill></c:spPr></c:dPt>";
    let pie = series("Share", point, &["a", "b"], &["1", "3"]);
    let chart = read(&format!("<c:pieChart>{pie}</c:pieChart>"), "<c:legend/>").unwrap();
    assert_eq!(chart.series[0].points, [(1, 0xabcdef)]);
    let s = svg(&chart);
    assert_eq!(s.matches("<path").count(), 2);
    assert!(s.contains(">Share</text>") && s.contains(">b</text>"), "{s}");
    // One slice alone is a whole turn
    let one = series("", "", &["a"], &["5"]);
    assert!(svg(&read(&format!("<c:doughnutChart>{one}</c:doughnutChart>"), "").unwrap()).contains("<path d=\"M"));
}

fn scatter() {
    let ser = format!(
        "<c:ser><c:spPr><a:ln><a:noFill/></a:ln></c:spPr><c:xVal>{}</c:xVal><c:yVal>{}</c:yVal></c:ser>",
        cache("num", &["0", "50", "100"]),
        cache("num", &["1", "2", "3"])
    );
    let chart =
        read(&format!("<c:scatterChart>{ser}<c:axId val=\"1\"/><c:axId val=\"2\"/></c:scatterChart>"), "").unwrap();
    assert!(chart.series[0].no_line);
    let s = svg(&chart);
    assert_eq!((s.matches("<circle").count(), s.matches("stroke-width").count()), (3, 0), "{s}");
    assert!(s.contains(">100</text>"));
}

fn in_documents() {
    let chart = xml_of(&format!("<c:barChart>{}</c:barChart>", series("One", "", &["a"], &["1"])), "");
    let rels = "<Relationships><Relationship Id=\"r1\" Type=\"x/chart\" Target=\"charts/chart1.xml\"/>\
                <Relationship Id=\"r2\" Type=\"x/chart\" Target=\"charts/none.xml\"/></Relationships>";
    let frame = |id: &str| {
        format!("<a:graphic><a:graphicData uri=\"x/chart\"><c:chart r:id=\"{id}\"/></a:graphicData></a:graphic>")
    };
    let drawing = |id: &str| {
        let extent = "<wp:extent cx=\"2540000\" cy=\"1270000\"/><wp:docPr id=\"1\" name=\"Plan\"/>";
        format!("<w:p><w:r><w:drawing>{extent}{}</w:drawing></w:r></w:p>", frame(id))
    };
    let body = format!("<w:document><w:body>{}{}</w:body></w:document>", drawing("r1"), drawing("r2"));
    let zip = zip_of(&[("word/document.xml", &body), ("word/_rels/document.xml.rels", rels), (PART, &chart)]);
    let doc = docx_to_preview(&zip, b"a.docx", None, 1 << 20, false, 1.0).unwrap().into_inner();
    assert_eq!(doc.images.len(), 1);
    // 200 x 100 points, twice as many pixels
    assert!(doc.images[0].data.windows(24).any(|w| w == b"width=\"400\" height=\"200\""));
    assert!(doc.text.contains("[Plan]"), "{}", doc.text);

    let shape = |id: &str| {
        let place = "<p:xfrm><a:off x=\"0\" y=\"0\"/><a:ext cx=\"2540000\" cy=\"1270000\"/></p:xfrm>";
        format!("<p:graphicFrame>{place}{}</p:graphicFrame>", frame(id))
    };
    let slide = format!("<p:sld><p:cSld><p:spTree>{}{}</p:spTree></p:cSld></p:sld>", shape("r1"), shape("r2"));
    let zip = zip_of(&[("ppt/a.xml", &slide), ("ppt/_rels/a.xml.rels", rels), ("ppt/charts/chart1.xml", &chart)]);
    let tree = pptx_tree_read(&zip, b"ppt/a.xml", &pptx_theme_read(&zip, None), None);
    assert!(tree.shapes[0].shape.picture.is_some() && tree.shapes[0].label.is_none());
    assert!(tree.shapes[1].shape.picture.is_none() && tree.shapes[1].label.is_some());
}

fn workbook() {
    let path = "tests/fixtures/preview/charts.xlsx";
    let doc = preview_format_build_file(path.as_bytes(), b"charts.xlsx", 1 << 20, false, None, None).ok().unwrap();
    let doc = doc.into_inner();
    let pictures: Vec<String> = doc.images.iter().map(|i| String::from_utf8(i.data.to_vec()).unwrap()).collect();
    assert_eq!(pictures.len(), 2);
    // A second axis on the right, in percents
    for part in [">Sales and rate<", ">Euros<", ">2,500<", ">25%<", "stroke=\"#00aa00\"", ">Apr<"] {
        assert!(pictures[0].contains(part), "{part} in {}", pictures[0]);
    }
    assert!(pictures[1].contains(">Share<") && pictures[1].contains("#112233"));
}

fn damaged() {
    assert!(read("", "").is_none());
    assert!(read("<c:barChart><c:ser/></c:barChart>", "").is_none());
    assert!(read("<c:radarChart><c:ser><c:val><c:numRef/></c:val></c:ser></c:radarChart>", "").is_none());
    let zip = zip_of(&[(PART, "<c:chart>")]);
    assert!(chart_read(&zip, PART.as_bytes(), &pptx_theme_read(&zip, None)).is_none());
    assert!(chart_read(&zip, b"none", &pptx_theme_read(&zip, None)).is_none());
    // Numbers of any size, indexes out of range
    for values in [["1e308", "-1e308"], ["1e-320", "0"], ["nan", "3"], ["inf", "1"]] {
        for kind in ["barChart", "lineChart", "areaChart", "pieChart", "doughnutChart", "scatterChart"] {
            for grouping in ["standard", "stacked", "percentStacked"] {
                let far = "<c:dPt><c:idx val=\"99999999999\"/></c:dPt>";
                let all = series("", far, &["a"], &values) + &series("", "", &[], &values);
                if let Some(chart) =
                    read(&format!("<c:{kind}><c:grouping val=\"{grouping}\"/>{all}</c:{kind}>"), "<c:legend/>")
                {
                    let s = svg(&chart);
                    assert!(!s.contains("NaN") && !s.contains("inf"), "{kind} {grouping} {values:?}: {s}");
                }
            }
        }
    }
}

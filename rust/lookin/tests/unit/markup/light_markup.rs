//! light_markup: reStructuredText and AsciiDoc turned into Markdown, then
//! into the preview.

use crate::support::Suite;
use lookin::core::file_types::FileKind;
use lookin::markup::asciidoc::asciidoc_to_markdown;
use lookin::markup::light_markup::light_markup_parse;
use lookin::markup::md_lines::MdLines;
use lookin::markup::rst::rst_to_markdown;

pub const SUITE: Suite = Suite {
    name: "light_markup",
    display: false,
    cases: &[
        ("rst_blocks", rst_blocks),
        ("rst_lists", rst_lists),
        ("rst_inline", rst_inline),
        ("rst_directives", rst_directives),
        ("rst_tables", rst_tables),
        ("adoc_blocks", adoc_blocks),
        ("adoc_lists", adoc_lists),
        ("adoc_inline", adoc_inline),
        ("adoc_tables", adoc_tables),
        ("preview", preview),
        ("repeated", repeated),
        ("damaged", damaged),
    ],
    ..Suite::BASE
};

fn text(lines: MdLines) -> String {
    lines.0.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n").trim().to_owned()
}

#[track_caller]
fn rst(source: &str, markdown: &str) {
    assert_eq!(text(rst_to_markdown(source)), markdown);
}

#[track_caller]
fn adoc(source: &str, markdown: &str) {
    assert_eq!(text(asciidoc_to_markdown(source)), markdown);
}

fn rst_blocks() {
    // Levels: in the order of the underlines, an overline is another one
    rst(
        "=====\nTitle\n=====\n\nPart\n====\n\nSub\n---\n\nPart 2\n======\ntext\non two lines\n",
        "# Title\n\n## Part\n\n### Sub\n\n## Part 2\n\ntext on two lines",
    );
    rst("One\n\n-----\n\nTwo", "One\n\n---\n\nTwo");
    rst("Code::\n\n  a = `1`\n\n    b\n\nAfter", "Code:\n\n```\na = `1`\n\n  b\n```\n\nAfter");
    rst("::\n\n  ```\n", "````\n```\n````");
    rst("Said\n\n   Quoted *so*\n", "Said\n\n> Quoted *so*");
    rst("Said\n\n   * a\n", "Said\n\n- a");
    rst("1.2 is a version", "1.2 is a version");
    rst("| a\n| b\n", "a\\\nb");
    rst(">>> 1 + 1\n2\n\nx", "```python\n>>> 1 + 1\n2\n```\n\nx");
    rst(".. a comment\n   goes on\n\nText", "Text");
    rst("1984. was a year\nthat ended\n", "1984\\. was a year that ended");
}

fn rst_lists() {
    rst("* a\n  b\n* c\n\n  * d\n\n* e\n", "- a b\n- c\n\n  - d\n\n- e");
    rst("#. a\n#. b\n\n3) c\n", "1. a\n2. b\n\n3. c");
    rst("term : kind\n  Its text\nother\n  More\n", "- **term** : *kind*\n\n  Its text\n- **other**\n\n  More");
    rst(":Author: Me\n:Date: 2025\n", "- **Author**: Me\n- **Date**: 2025");
    rst("-a      All\n--file=X  Its file\n", "- `-a` All\n- `--file=X` Its file");
}

fn rst_inline() {
    rst("*a* **b** ``c*d`` 2*3*4 a\\ b \\*x*", "*a* **b** `c*d` 2\\*3\\*4 ab \\*x\\*");
    rst("`site <https://a.b/c>`_ and `site`_", "[site](https://a.b/c) and [site](https://a.b/c)");
    rst(
        "See Python_ and `two words`_.\n\n.. _Python: https://python.org\n.. _two words:\n   https://x.y\n",
        "See [Python](https://python.org) and [two words](https://x.y).",
    );
    rst("One__ and two__\n\n__ https://a.b\n.. __: https://c.d", "[One](https://a.b) and [two](https://c.d)");
    rst(
        ":func:`~os.path.join`, :ref:`Text <label>`, :math:`x^2`, :pep:`8`",
        "`join`, Text, $x^2$, [PEP 8](https://peps.python.org/pep-0008/)",
    );
    rst("|v| |c|\n\n.. |v| replace:: *1.0*\n.. |c| unicode:: 0xA9\n", "*1.0* ©");
    rst(
        "https://a.b/c_d. Note [1]_ my_name_x\n\n.. [1] Text",
        "[https://a.b/c\\_d](https://a.b/c_d). Note [1] my\\_name\\_x\n\n- [1] Text",
    );
}

fn rst_directives() {
    rst(".. code-block:: python\n   :linenos:\n\n   x = 1\n", "```python\nx = 1\n```");
    rst(".. note:: Be\n   careful\n\nText", "> [!NOTE]\n> Be careful\n\nText");
    rst(".. warning::\n\n   A\n\n   .. code::\n\n      b\n", "> [!WARNING]\n> A\n> \n```\nb\n```");
    rst(".. image:: a b.png\n   :alt: Alt\n   :target: https://x.y\n", "[![Alt](a%20b.png)](https://x.y)");
    rst(".. figure:: a.png\n\n   Caption\n", "![](a.png)\n\nCaption");
    rst(".. math::\n\n   a^2\n", "```math\na^2\n```");
    rst(".. py:function:: f(x)\n\n   Does it\n", "`f(x)`\n\nDoes it");
    rst(
        ".. contents::\n   :depth: 2\n\n.. toctree::\n   :maxdepth: 1\n\n   intro\n   Usage <use>\n",
        "- intro\n- Usage",
    );
}

fn rst_tables() {
    rst(
        "+----+-----+\n| a  | b|c |\n+====+=====+\n| 1  | two |\n|    | go  |\n+----+-----+\n| wide     |\n+----+-----+\n",
        "| a | b\\|c |\n|---|---|\n| 1 | two go |\n| wide |  |",
    );
    rst(
        "===  ===\nA    B\n===  ===\n1    long text\n     more\n2    3\n===  ===\n\nx",
        "| A | B |\n|---|---|\n| 1 | long text more |\n| 2 | 3 |\n\nx",
    );
    rst(
        ".. list-table:: T\n   :header-rows: 1\n\n   * - A\n     - B\n   * - 1\n     - 2\n",
        "**T**\n\n| A | B |\n|---|---|\n| 1 | 2 |",
    );
    rst(
        ".. csv-table::\n   :header: \"A, a\", B\n\n   1, \"x \"\"y\"\"\"\n",
        "| A, a | B |\n|---|---|\n| 1 | x \"y\" |",
    );
}

fn adoc_blocks() {
    adoc("[TIP]\n====\n* a\n====\n\n<1> Why\n\n* b\n", "> [!TIP]\n> • a\n\n1. Why\n\n- b");
    adoc(
        "= Title\nMe <me@x.y>\n:v: 2\n\n== Part {v}\ntext\non two lines\n",
        "# Title\n\n*Me \\<me@x.y>*\\\n\n## Part 2\n\ntext on two lines",
    );
    adoc("[source,rust]\n----\nlet a = *b;\n\n== no\n----\n", "```rust\nlet a = *b;\n\n== no\n```");
    adoc(
        "NOTE: Take *care*\n\n[WARNING]\n====\nHot\n\nToo\n====\n",
        "> [!NOTE]\n> Take **care**\n\n> [!WARNING]\n> Hot\n> \n> Too",
    );
    adoc("[quote, Someone, A book]\n____\nWise\n____\n", "> Wise\n> — Someone, A book");
    adoc(
        ".Shown\nimage::a.png[Alt, 200]\n\n'''\n\n// hidden\n////\nhidden\n////\nEnd",
        "![Alt](a.png)\n\n*Shown*\n\n---\n\nEnd",
    );
    adoc("one +\ntwo\n\n literal *a*\n", "one\\\ntwo\n\n```\nliteral *a*\n```");
    adoc("```sh\nls\n```\n\ninclude::a/b.adoc[]\n", "```sh\nls\n```\n\n`include: a/b.adoc`");
}

fn adoc_lists() {
    // Another marker makes a list inside the item, after a blank line too
    adoc("* a\ngoes on\n** b\n* c\n\n. x\n. y\n", "- a goes on\n  - b\n- c\n  1. x\n  2. y");
    adoc("* [x] done\n* [ ] not\n", "- [x] done\n- [ ] not");
    adoc("* a\n+\n----\ncode\n----\n* b\n", "- a\n```\ncode\n```\n\n- b");
    adoc("CPU:: The brain\nDisk::\n  Keeps\n", "- **CPU**\n\n  The brain\n- **Disk**\n\n  Keeps");
    adoc("----\nx <1>\n----\n<1> Why\n", "```\nx <1>\n```\n\n1. Why");
}

fn adoc_inline() {
    adoc("*b* _i_ `c_d` **x**y a*b*c snake_case_x", "**b** *i* `c_d` **x**y a\\*b\\*c snake\\_case\\_x");
    adoc(
        "https://a.b[Site^] link:doc.html[Doc] <<sec,Part>> xref:o.adoc[Other]",
        "[Site](https://a.b) [Doc](doc.html) Part Other",
    );
    adoc(
        "See https://a.b/c. \"`Hi`\" (C) a -- b -> kbd:[Ctrl+C]",
        "See [https://a.b/c](https://a.b/c). “Hi” © a — b → `Ctrl+C`",
    );
    adoc(
        ":dir: img\n:imagesdir: pics\n\n{dir} {unknown} image:x.png[X] \\*no*",
        "img {unknown} ![X](pics/x.png) \\*no\\*",
    );
    adoc("H~2~O footnote:[Water] stem:[x^2]", "H2O (Water) $x^2$");
}

fn adoc_tables() {
    adoc(
        "[cols=\"1,2\",options=\"header\"]\n|===\n|A |B\n\n|1\n|two\nlines\n|3 |a \\| b\n|===\n",
        "| A | B |\n|---|---|\n| 1 | two lines |\n| 3 | a \\| b |",
    );
    adoc("|===\n|A |B |C\n2+|wide |c\n|===\n", "| A | B | C |\n|---|---|---|\n| wide |  | c |");
    adoc(",===\nA,\"b, c\"\n1,2\n,===\n", "| A | b, c |\n|---|---|\n| 1 | 2 |");
}

fn preview() {
    let source = b"Title\n=====\n\n.. note:: Hey\n\nSee *this*.\n";
    let out = light_markup_parse(FileKind::Rst, source, None, false, None, 0).unwrap();
    let shown = String::from_utf8(out.text.clone()).unwrap();
    assert!(shown.starts_with("Title\n") && shown.contains("See this.\n"), "{shown}");
    assert!(out.spans.iter().any(|s| s.tag == "md_h1") && out.spans.iter().any(|s| s.tag == "md_italic"));
    // The lines are those of the file
    let at = shown[..shown.find("See").unwrap()].chars().count() as i32;
    assert_eq!(out.sources.iter().find(|s| s.offset == at).map(|s| s.line), Some(5));
    assert!(out.sources.windows(2).all(|w| w[0].line <= w[1].line));
    assert!(light_markup_parse(FileKind::AsciiDoc, b"= T", None, false, None, 0).is_some());
    assert!(light_markup_parse(FileKind::Text, b"= T", None, false, None, 0).is_none());
}

/// Spaces that are not ASCII, and small documents that stand for huge ones
fn repeated() {
    adoc(" a\n\u{a0}b\n", "```\n a\n\u{a0}b\n```");
    let long = "x".repeat(100_000);
    let size = |lines: MdLines| lines.0.iter().map(|l| l.text.len()).sum::<usize>();
    let images = format!(":imagesdir: {long}\n\n{}", "image::a.png[]\n\n".repeat(5_000));
    assert!(size(asciidoc_to_markdown(&images)) < 4 << 20);
    let links = format!(".. _t: https://{long}\n\n{}", "t_ ".repeat(50_000));
    assert!(size(rst_to_markdown(&links)) < 4 << 20);
    let pictures = format!(".. |t| image:: https://{long}\n\n{}", "|t| ".repeat(50_000));
    assert!(size(rst_to_markdown(&pictures)) < 4 << 20);
    let rows = [vec![String::new(); 100_000], vec!["b".to_owned()]].into_iter();
    let mut table = MdLines::default();
    table.table(0, &rows.chain((0..100_000).map(|_| vec![String::new()])).collect::<Vec<_>>());
    assert!(size(table) < 16 << 20);
}

/// Cut anywhere, repeated, deep: an answer, and soon
fn damaged() {
    let rst = "=====\nTé\n=====\n\n* a\n\n  1. b\n\n     .. note:: |x| `é <u>`_\n        :a: b\n\n        +--+\n        |é |\n        +--+\n\n.. |x| replace:: |x| x\n.. _a: b_\n.. _b: a_\n\na_ :r:`é` **é\n\n== ==\né  é\n== ==\n-a é\n";
    let adoc = "= Té\n:a: {a} \\\n b\n\n[cols=\"2*,é\"]\n|===\n2+|é |{a}\n|===\n* é\n+\n--\n. x\n+\n====\né:: f\n====\n--\n\"`é`\" link:é[é] \\é <<é>> [.é]#é# ~é~\n";
    for (text, convert) in [(rst, rst_to_markdown as fn(&str) -> MdLines), (adoc, asciidoc_to_markdown)] {
        for at in (0..text.len()).filter(|&i| text.is_char_boundary(i)) {
            convert(&text[..at]);
            convert(&text[at..]);
        }
        for piece in [
            "*a ",
            "`",
            "[[",
            "{a}",
            "_",
            "| ",
            "* a\n",
            "- ",
            "\n ",
            "  * a\n",
            "+\n",
            "a::\n",
            ".. a::\n ",
            "====\n",
            "|",
            "[a",
            ":a:`",
        ] {
            convert(&piece.repeat(20_000));
        }
        // Names that stand for themselves, or each for ten others
        for (define, name) in [(".. |{}| replace:: {}\n", "|{}| "), (":{}: {}\n", "{{}}")] {
            let name = |n: usize| name.replacen("{}", &format!("n{n}"), 1);
            let mut laughs = String::new();
            for n in 0..12usize {
                let line = define.replacen("{}", &format!("n{n}"), 1);
                laughs.push_str(&line.replacen("{}", &name(n.saturating_sub(1)).repeat(10), 1));
            }
            convert(&format!("{laughs}\n{}\n", format!("{}\n\n", name(11)).repeat(200)));
        }
        let deep: String = (0..200).map(|i| format!("{}* a\n\n", " ".repeat(i * 2))).collect();
        convert(&deep);
    }
}

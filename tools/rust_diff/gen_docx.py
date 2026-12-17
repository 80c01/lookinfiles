#!/usr/bin/env python3
"""Random Word documents for tools/rust_diff/diff_docx.c.

usage: gen_docx.py <out_dir> <count> <seed>

Each file mixes what docx.c reads: package and part relationships (several
of one type, external ones, missing targets), styles with basedOn chains,
numbering, paragraphs with direct properties, runs with rPr and styles,
text, tabs, breaks, symbols, math, hyperlinks, pictures (PNG, EMF, VML,
missing, oversized names), skipped elements (tracked deletions, field
codes, mc:Fallback), tables (nested, spans, header rows, cells without
paragraphs), sections with page size, margins, headers and footers, core
properties, and broken XML or missing parts now and then."""
import os
import random
import sys
import zipfile

W = 'xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"'
NS = (W + ' xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"'
      ' xmlns:wp="wp" xmlns:a="a" xmlns:v="v" xmlns:m="m" xmlns:mc="mc"')
REL = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/"
PNG = (b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89"
       b"\x00\x00\x00\rIDATx\x9cc\xf8\xcf\xc0\xf0\x1f\x00\x05\x00\x01\xff\x89\x99=\x1d\x00\x00\x00\x00IEND\xaeB`\x82")
WORDS = ["Hello", "world", "été", "日本語", "a&amp;b", "&lt;tag&gt;", "  spaced  ", "longwordwithoutanybreakatall" * 2,
         "x", "Ünïcödé", "tab\there", "ﬁn", "", " nbsp", "emoji 😀"]


def rnd(r, *xs):
    return r.choice(xs)


def rpr(r):
    if r.random() < 0.4:
        return ""
    parts = []
    for _ in range(r.randint(0, 5)):
        parts.append(r.choice([
            '<w:b/>', '<w:b w:val="0"/>', '<w:i/>', '<w:u w:val="single"/>', '<w:strike/>', '<w:caps/>',
            '<w:vanish/>', '<w:vertAlign w:val="superscript"/>', '<w:vertAlign w:val="subscript"/>',
            '<w:sz w:val="%d"/>' % r.choice([8, 20, 24, 48, 200]), '<w:color w:val="%s"/>' % rnd(r, "FF0000", "auto", "1F3864", "zz"),
            '<w:highlight w:val="%s"/>' % rnd(r, "yellow", "none", "green"),
            '<w:rFonts w:ascii="%s"/>' % rnd(r, "Arial", "Symbol", "Wingdings"), '<w:rFonts w:asciiTheme="majorHAnsi"/>',
            '<w:rStyle w:val="%s"/>' % rnd(r, "Emph", "Strong", "Missing")]))
    return "<w:rPr>%s</w:rPr>" % "".join(parts)


def ppr(r):
    if r.random() < 0.4:
        return ""
    parts = []
    for _ in range(r.randint(0, 5)):
        parts.append(r.choice([
            '<w:pStyle w:val="%s"/>' % rnd(r, "Heading1", "Heading2", "ListPara", "Title", "Nope"),
            '<w:jc w:val="%s"/>' % rnd(r, "center", "right", "both", "left", "end"),
            '<w:ind w:left="%d" w:hanging="%d"/>' % (r.choice([0, 360, 720, 99999]), r.choice([0, 360])),
            '<w:ind w:firstLine="360" w:right="200"/>', '<w:spacing w:before="240" w:after="%d"/>' % r.choice([0, 120, 9999]),
            '<w:numPr><w:ilvl w:val="%d"/><w:numId w:val="%d"/></w:numPr>' % (r.randint(0, 3), r.randint(0, 3)),
            '<w:pageBreakBefore/>', '<w:outlineLvl w:val="%d"/>' % r.randint(0, 9),
            '<w:rPr><w:b/><w:t>mark</w:t></w:rPr>', '<w:pPrChange><w:pPr><w:jc w:val="right"/></w:pPr></w:pPrChange>',
            '<w:sectPr><w:headerReference w:type="default" r:id="rIdH2"/><w:pgSz w:w="5000"/></w:sectPr>']))
    return "<w:pPr>%s</w:pPr>" % "".join(parts)


def drawing(r):
    rid = rnd(r, "rIdImg1", "rIdImg2", "rIdImg3", "rIdExt", "rIdNone")
    k = r.randint(0, 2)
    if k == 0:
        return ('<w:drawing><wp:inline><wp:extent cx="%d" cy="100"/><wp:docPr id="1" name="%s" descr="%s"/>'
                '<a:graphic><a:graphicData><a:blip r:embed="%s"/></a:graphicData></a:graphic></wp:inline></w:drawing>'
                % (r.choice([0, 914400, 12700000, 99999999999]), rnd(r, "Picture 1", ""), rnd(r, "", "A chart", "été"), rid))
    if k == 1:
        return ('<w:pict><v:shape style="%s"><v:imagedata r:id="%s"/></v:shape></w:pict>'
                % (rnd(r, "width:120pt;height:40pt", "width:2in", "width:100px", "max-width:3pt", "height:3pt", ""), rid))
    return '<w:object><v:shape style="width:50pt"/><w:t>hidden</w:t></w:object>'


def run(r):
    inner = rpr(r)
    for _ in range(r.randint(0, 4)):
        inner += r.choice([
            '<w:t xml:space="preserve">%s</w:t>' % r.choice(WORDS), '<w:t>%s</w:t>' % r.choice(WORDS), '<w:tab/>', '<w:br/>',
            '<w:br w:type="page"/>', '<w:br w:type="column"/>', '<w:cr/>', '<w:noBreakHyphen/>',
            '<w:sym w:font="%s" w:char="%s"/>' % (rnd(r, "Symbol", "Wingdings", "Arial"), rnd(r, "F0B7", "41", "263A", "110000", "zz", "")),
            '<w:sym w:font="Symbol"/>', drawing(r), '<w:instrText> HYPERLINK "x" </w:instrText>', '<w:fldData>abc</w:fldData>',
            '<w:footnoteReference w:id="1"/>', '<w:ptab/>'])
    return "<w:r>%s</w:r>" % inner


def math(r):
    return ('<m:oMath><m:sSup><m:e><m:r><m:t>x</m:t></m:r></m:e><m:sup><m:r><m:t>2</m:t></m:r></m:sup></m:sSup>'
            '<m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f>'
            '<m:sSub><m:e><m:r><m:t>y</m:t></m:r></m:e><m:sub><m:r><m:t>i</m:t></m:r></m:sub></m:sSub></m:oMath>')


def paragraph(r):
    inner = ppr(r)
    for _ in range(r.randint(0, 5)):
        k = r.random()
        if k < 0.6:
            inner += run(r)
        elif k < 0.7:
            inner += '<w:hyperlink r:id="%s">%s</w:hyperlink>' % (rnd(r, "rIdLink", "rIdImg1", "rIdNone"), run(r))
        elif k < 0.78:
            inner += math(r)
        elif k < 0.85:
            inner += '<w:del><w:r><w:delText>gone</w:delText><w:t>gone too</w:t></w:r></w:del>'
        elif k < 0.9:
            inner += '<mc:AlternateContent><mc:Choice>%s</mc:Choice><mc:Fallback>%s</mc:Fallback></mc:AlternateContent>' % (run(r), run(r))
        elif k < 0.95:
            inner += '<w:ins>%s</w:ins>' % run(r)
        else:
            inner += '<w:sdt><w:sdtPr><w:t>prop</w:t></w:sdtPr><w:sdtContent>%s</w:sdtContent></w:sdt>' % run(r)
    return "<w:p>%s</w:p>" % inner


def table(r, depth):
    rows = ""
    for _ in range(r.randint(0, 4)):
        cells = ""
        for _ in range(r.randint(0, 4)):
            tcpr = '<w:tcPr><w:gridSpan w:val="%s"/></w:tcPr>' % rnd(r, "2", "3", "0", "999", "x") if r.random() < 0.3 else ""
            body = "".join(block(r, depth + 1) for _ in range(r.randint(0, 3)))
            cells += "<w:tc>%s%s</w:tc>" % (tcpr, body)
        trpr = '<w:trPr><w:tblHeader%s/></w:trPr>' % rnd(r, "", ' w:val="0"', ' w:val="true"') if r.random() < 0.3 else ""
        rows += "<w:tr>%s%s</w:tr>" % (trpr, cells)
    return '<w:tbl><w:tblPr/><w:tblGrid/>%s</w:tbl>' % rows


def block(r, depth=0):
    if depth < 3 and r.random() < 0.15:
        return table(r, depth)
    return paragraph(r)


def sect(r):
    refs = ""
    for _ in range(r.randint(0, 3)):
        refs += '<w:%sReference w:type="%s" r:id="%s"/>' % (rnd(r, "header", "footer"), rnd(r, "default", "first", "even"),
                                                             rnd(r, "rIdH1", "rIdH2", "rIdF1", "rIdExt", "rIdNone"))
    return ('<w:sectPr>%s<w:pgSz w:w="%s" w:h="%s"/><w:pgMar w:top="%s" w:bottom="1440" w:left="-1800" w:right="1800"'
            ' w:header="720" w:footer="%s"/><w:cols/></w:sectPr>'
            % (refs, rnd(r, "11906", "12240", "100", "x"), rnd(r, "16838", "15840", "0"), rnd(r, "1440", "99999999"), rnd(r, "720", "")))


def styles(r):
    return ('<w:styles %s><w:docDefaults><w:rPrDefault><w:rPr><w:rFonts w:ascii="%s"/><w:sz w:val="%d"/></w:rPr></w:rPrDefault>'
            '<w:pPrDefault><w:pPr><w:spacing w:after="160"/></w:pPr></w:pPrDefault></w:docDefaults>'
            '<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:pPr><w:jc w:val="%s"/></w:pPr></w:style>'
            '<w:style w:type="paragraph" w:styleId="Heading1"><w:basedOn w:val="Normal"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr>'
            '<w:rPr><w:b/><w:sz w:val="32"/></w:rPr></w:style>'
            '<w:style w:type="paragraph" w:styleId="Heading2"><w:basedOn w:val="Heading1"/><w:rPr><w:i/></w:rPr></w:style>'
            '<w:style w:type="paragraph" w:styleId="ListPara"><w:pPr><w:numPr><w:numId w:val="1"/></w:numPr></w:pPr></w:style>'
            '<w:style w:type="paragraph" w:styleId="Title"><w:pPr><w:pageBreakBefore/></w:pPr><w:rPr><w:caps/></w:rPr></w:style>'
            '<w:style w:type="character" w:styleId="Emph"><w:rPr><w:i/><w:color w:val="00FF00"/></w:rPr></w:style>'
            '<w:style w:type="character" w:styleId="Strong"><w:basedOn w:val="Emph"/><w:rPr><w:b/><w:vanish w:val="%s"/></w:rPr></w:style>'
            '</w:styles>' % (W, rnd(r, "Calibri", "Times New Roman"), r.choice([0, 22, 24]), rnd(r, "left", "center"), rnd(r, "0", "1")))


NUMBERING = ('<w:numbering %s><w:abstractNum w:abstractNumId="0">'
             '<w:lvl w:ilvl="0"><w:start w:val="1"/><w:numFmt w:val="decimal"/><w:lvlText w:val="%%1."/>'
             '<w:pPr><w:ind w:left="720" w:hanging="360"/></w:pPr></w:lvl>'
             '<w:lvl w:ilvl="1"><w:numFmt w:val="lowerLetter"/><w:lvlText w:val="%%1.%%2)"/></w:lvl>'
             '<w:lvl w:ilvl="2"><w:numFmt w:val="bullet"/><w:lvlText w:val=""/><w:rPr><w:rFonts w:ascii="Symbol"/></w:rPr></w:lvl>'
             '</w:abstractNum><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="upperRoman"/>'
             '<w:lvlText w:val="%%1"/></w:lvl></w:abstractNum>'
             '<w:num w:numId="1"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="2"><w:abstractNumId w:val="1"/></w:num>'
             '<w:num w:numId="3"><w:abstractNumId w:val="7"/></w:num></w:numbering>' % W)


def rel(rid, kind, target, external=False):
    return '<Relationship Id="%s" Type="%s%s" Target="%s"%s/>' % (rid, REL, kind, target, ' TargetMode="External"' if external else "")


def make(path, r):
    z = zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED)
    main = rnd(r, "word/document.xml", "word/document.xml", "word/main2.xml", "doc.xml")
    pkg = [rel("rId1", "officeDocument", "/" + main if r.random() < 0.3 else main)]
    if r.random() < 0.2:
        pkg = [rel("rId1", "officeDocument", "missing.xml")]
    if r.random() < 0.1:
        pkg = []
    z.writestr("_rels/.rels", '<Relationships>%s</Relationships>' % "".join(pkg))
    blocks = "".join(block(r) for _ in range(r.randint(0, 30)))
    for _ in range(r.randint(0, 2)):
        blocks += "<w:p>%s</w:p>" % "<w:pPr>%s</w:pPr>" % sect(r)
    body = '<w:document %s><w:body>%s%s</w:body></w:document>' % (NS, blocks, sect(r) if r.random() < 0.8 else "")
    if r.random() < 0.05:
        body = body[: r.randint(0, len(body))]
    z.writestr(main, body)
    d = os.path.dirname(main)
    pre = d + "/" if d else ""
    rels = [rel("rIdImg1", "image", "media/a.png"), rel("rIdImg2", "image", "media/b.emf"), rel("rIdImg3", "image", "media/missing.jpg"),
            rel("rIdExt", "image", "http://example.com/x.png", True), rel("rIdLink", "hyperlink", "http://example.com", True),
            rel("rIdH1", "header", "header1.xml"), rel("rIdH2", "header", "header2.xml"), rel("rIdF1", "footer", "footer1.xml")]
    if r.random() < 0.8:
        rels.append(rel("rIdS", "styles", rnd(r, "styles.xml", "styles2.xml")))
    if r.random() < 0.3:
        rels.append(rel("rIdS2", "styles", "styles2.xml"))
    if r.random() < 0.7:
        rels.append(rel("rIdN", "numbering", "numbering.xml"))
    if r.random() < 0.3:
        rels.append(rel("rIdT", "theme", "theme/theme1.xml"))
    r.shuffle(rels)
    z.writestr(pre + "_rels/" + os.path.basename(main) + ".rels", '<Relationships>%s</Relationships>' % "".join(rels))
    if r.random() < 0.9:
        z.writestr(pre + "styles.xml", styles(r))
    if r.random() < 0.3:
        z.writestr(pre + "styles2.xml", styles(r))
    if r.random() < 0.8:
        z.writestr(pre + "numbering.xml", NUMBERING)
    z.writestr(pre + "theme/theme1.xml", '<a:theme xmlns:a="a"><a:themeElements><a:fontScheme><a:majorFont><a:latin typeface="Cambria"/>'
               '</a:majorFont><a:minorFont><a:latin typeface="Calibri"/></a:minorFont></a:fontScheme></a:themeElements></a:theme>')
    z.writestr(pre + "media/a.png", PNG)
    z.writestr(pre + "media/b.emf", b"EMF data")
    for name in ["header1.xml", "header2.xml", "footer1.xml"]:
        if r.random() < 0.8:
            paras = "".join(paragraph(r) for _ in range(r.randint(0, 4)))
            z.writestr(pre + name, '<w:hdr %s>%s</w:hdr>' % (NS, paras))
    if r.random() < 0.3:
        z.writestr(pre + "_rels/header1.xml.rels", '<Relationships>%s</Relationships>' % rel("rIdImg1", "image", "media/a.png"))
    if r.random() < 0.7:
        z.writestr("docProps/core.xml", '<cp:coreProperties xmlns:cp="cp" xmlns:dc="dc"><dc:title>%s</dc:title>'
                   '<dc:creator>%s</dc:creator></cp:coreProperties>' % (rnd(r, "  A title ", "", "Été"), rnd(r, "Ann", "  ", "")))
    z.close()


def main():
    out, count, seed = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    os.makedirs(out, exist_ok=True)
    r = random.Random(seed)
    for i in range(count):
        make(os.path.join(out, "doc%05d.docx" % i), r)


if __name__ == "__main__":
    main()

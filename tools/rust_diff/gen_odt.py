#!/usr/bin/env python3
"""Random OpenDocument texts for tools/rust_diff/diff_odt_reader.c.

usage: gen_odt.py <out_dir> <count> <seed>

Each file mixes what odt_reader.c reads: paragraph and text styles with
parents and defaults (fonts, font faces, sizes in points and percent,
weights, styles, underline, strike, capitals, positions, colours,
backgrounds, alignment, margins, indents, page breaks), headings, spans,
links, spaces, tabs, line breaks, pictures (inside the archive, missing,
external), text boxes, notes and annotations, lists (bullets, numbers,
label alignment, start values, continued numbering, list headers, nesting),
tables (header rows, row groups, repeated and spanned cells, covered
cells), sections and indexes, master pages with page layouts, headers and
footers, meta.xml, and broken or missing parts now and then."""
import os
import random
import sys
import zipfile

NS = ('xmlns:office="o" xmlns:style="s" xmlns:text="t" xmlns:table="tb" xmlns:draw="d" xmlns:fo="f" '
      'xmlns:svg="sv" xmlns:xlink="x" xmlns:dc="dc" xmlns:meta="m"')
WORDS = ["Hello", "world", "  spaced   out ", "été", "日本語", "a&amp;b", "&lt;x&gt;", "tab\tin", "line\nfeed", "",
         "longwordwithoutanybreak" * 3, "emoji 😀", " nbsp"]


def unique(props):
    """One value per attribute name (a repeated name is not XML)"""
    return " ".join({p.split("=", 1)[0]: p for p in props}.values())


def text_props(r):
    props = []
    for _ in range(r.randint(0, 6)):
        props.append(r.choice([
            'style:font-name="%s"' % r.choice(["Liberation Serif", "DejaVu", "Missing", "OpenSymbol"]),
            'fo:font-family="%s"' % r.choice(["'Noto Sans', Arial", "Courier", "&quot;Quoted&quot;"]),
            'fo:font-size="%s"' % r.choice(["12pt", "150%", "8pt", "0.5in", "bad", "40%"]),
            'fo:font-weight="%s"' % r.choice(["bold", "normal", "700", "500", "x"]),
            'fo:font-style="%s"' % r.choice(["italic", "oblique", "normal"]),
            'style:text-underline-style="%s"' % r.choice(["solid", "none"]),
            'style:text-line-through-style="%s"' % r.choice(["solid", "none"]),
            'fo:text-transform="uppercase"', 'fo:font-variant="small-caps"',
            'style:text-position="%s"' % r.choice(["super 58%", "sub 58%", "33% 58%", "-33% 58%", "0% 100%"]),
            'fo:color="%s"' % r.choice(["#ff0000", "#1F3864", "red", "#abc"]), 'style:use-window-font-color="true"',
            'fo:background-color="%s"' % r.choice(["#ffff00", "transparent", "bad"])]))
    return unique(props)


def para_props(r):
    props = []
    for _ in range(r.randint(0, 5)):
        props.append(r.choice([
            'fo:text-align="%s"' % r.choice(["center", "end", "right", "justify", "start", "left"]),
            'fo:margin-left="%s"' % r.choice(["1cm", "0.5in", "-1cm", "x"]), 'fo:margin-right="2mm"',
            'fo:text-indent="%s"' % r.choice(["-0.5cm", "1cm"]), 'fo:margin-top="12pt"', 'fo:margin-bottom="%s"' % r.choice(["6pt", "100cm"]),
            'fo:break-before="page"', 'fo:break-after="page"', 'fo:break-before="column"']))
    return unique(props)


def style(r, family, name, parent=None):
    p = ' style:parent-style-name="%s"' % parent if parent else ""
    lst = ' style:list-style-name="%s"' % r.choice(["L1", "L2"]) if r.random() < 0.1 else ""
    return ('<style:style style:name="%s" style:family="%s"%s%s><style:paragraph-properties %s/>'
            '<style:text-properties %s/></style:style>' % (name, family, p, lst, para_props(r), text_props(r)))


def list_style(r, name):
    levels = ""
    for lv in range(1, r.randint(1, 11)):
        if r.random() < 0.5:
            levels += ('<text:list-level-style-number text:level="%d" style:num-format="%s" style:num-prefix="%s" '
                       'style:num-suffix="%s" text:start-value="%s">' % (lv, r.choice(["1", "a", "A", "i", "I", ""]),
                                                                         r.choice(["", "("]), r.choice([".", ")"]), r.choice(["1", "3", "0", "x"])))
            end = "</text:list-level-style-number>"
        else:
            levels += '<text:list-level-style-bullet text:level="%d" text:bullet-char="%s">' % (lv, r.choice(["•", "◦", "", "-"]))
            end = "</text:list-level-style-bullet>"
        if r.random() < 0.5:
            levels += ('<style:list-level-properties text:list-level-position-and-space-mode="label-alignment">'
                       '<style:list-level-label-alignment fo:margin-left="%s" fo:text-indent="-0.5cm"/></style:list-level-properties>'
                       % r.choice(["1cm", "2cm"]))
        else:
            levels += ('<style:list-level-properties text:space-before="%s" text:min-label-width="%s"/>'
                       % (r.choice(["0cm", "0.5cm"]), r.choice(["0.6cm", "0cm"])))
        if r.random() < 0.4:
            levels += '<style:text-properties style:font-name="%s" fo:font-size="%s"/>' % (r.choice(["OpenSymbol", "Wingdings", "StarSymbol"]), r.choice(["80%", "12pt"]))
        levels += end
    return '<text:list-style style:name="%s">%s</text:list-style>' % (name, levels)


def inline(r, depth=0):
    out = ""
    for _ in range(r.randint(0, 5)):
        k = r.random()
        if k < 0.35:
            out += r.choice(WORDS)
        elif k < 0.5 and depth < 3:
            out += '<text:span text:style-name="%s">%s</text:span>' % (r.choice(["T1", "T2", "Bold", "Missing"]), inline(r, depth + 1))
        elif k < 0.55 and depth < 3:
            out += '<text:a xlink:href="http://e.com">%s</text:a>' % inline(r, depth + 1)
        elif k < 0.6:
            out += r.choice(['<text:s/>', '<text:s text:c="%s"/>' % r.choice(["3", "0", "500", "x"])])
        elif k < 0.65:
            out += '<text:tab/>'
        elif k < 0.7:
            out += '<text:line-break/>'
        elif k < 0.77:
            out += ('<draw:frame svg:width="%s"><draw:image xlink:href="%s"/></draw:frame>'
                    % (r.choice(["3cm", "", "1in"]), r.choice(["Pictures/a.png", "Pictures/b.svm", "./Pictures/a.png", "http://x/y.png", "missing.png", "Pictures/"])))
        elif k < 0.8 and depth < 2:
            out += '<draw:frame><draw:text-box><text:p text:style-name="P1">%s</text:p><text:h>%s</text:h></draw:text-box></draw:frame>' % (inline(r, depth + 1), inline(r, depth + 1))
        elif k < 0.85:
            out += r.choice(['<text:note><text:note-body><text:p>note</text:p></text:note-body></text:note>',
                             '<office:annotation><text:p>comment</text:p></office:annotation>', '<text:soft-page-break/>',
                             '<draw:custom-shape><text:p>shape</text:p></draw:custom-shape>'])
        else:
            out += '<text:bookmark-start/><text:page-number>3</text:page-number><text:sequence>1</text:sequence>'
    return out


def paragraph(r):
    if r.random() < 0.25:
        lvl = ' text:outline-level="%s"' % r.choice(["1", "2", "12", "0", "x"]) if r.random() < 0.8 else ""
        return '<text:h text:style-name="%s"%s>%s</text:h>' % (r.choice(["H1", "P1", "Heading"]), lvl, inline(r))
    return '<text:p text:style-name="%s">%s</text:p>' % (r.choice(["P1", "P2", "Standard", "Missing", "Child"]), inline(r))


def lst(r, depth):
    attrs = ""
    if r.random() < 0.6:
        attrs += ' text:style-name="%s"' % r.choice(["L1", "L2", "Missing"])
    if r.random() < 0.2:
        attrs += ' text:continue-numbering="true"'
    if r.random() < 0.1:
        attrs += ' text:continue-list="x"'
    items = ""
    for _ in range(r.randint(0, 4)):
        tag = "text:list-header" if r.random() < 0.15 else "text:list-item"
        start = ' text:start-value="%s"' % r.choice(["5", "0", "x"]) if r.random() < 0.15 else ""
        items += "<%s%s>%s</%s>" % (tag, start, "".join(block(r, depth + 1) for _ in range(r.randint(0, 3))), tag)
    return "<text:list%s>%s</text:list>" % (attrs, items)


def table(r, depth):
    def rows():
        out = ""
        for _ in range(r.randint(0, 3)):
            cells = ""
            for _ in range(r.randint(0, 4)):
                if r.random() < 0.15:
                    cells += "<table:covered-table-cell/>"
                    continue
                a = ""
                if r.random() < 0.2:
                    a += ' table:number-columns-repeated="%s"' % r.choice(["2", "1000", "0"])
                if r.random() < 0.2:
                    a += ' table:number-columns-spanned="%s"' % r.choice(["2", "99"])
                cells += "<table:table-cell%s>%s</table:table-cell>" % (a, "".join(block(r, depth + 1) for _ in range(r.randint(0, 2))))
            out += "<table:table-row>%s</table:table-row>" % cells
        return out
    body = ""
    if r.random() < 0.3:
        body += "<table:table-header-rows>%s</table:table-header-rows>" % rows()
    body += rows()
    if r.random() < 0.2:
        body += "<table:table-row-group>%s</table:table-row-group>" % rows()
    return '<table:table><table:table-column/>%s</table:table>' % body


def block(r, depth=0):
    k = r.random()
    if depth < 3 and k < 0.12:
        return lst(r, depth)
    if depth < 2 and k < 0.18:
        return table(r, depth)
    if depth < 2 and k < 0.21:
        tag = r.choice(["text:section", "text:table-of-content", "text:index-body", "text:sequence-decls"])
        return "<%s>%s</%s>" % (tag, "".join(block(r, depth + 1) for _ in range(2)), tag)
    return paragraph(r)


def styles_xml(r):
    masters = ""
    names = r.sample(["Standard", "First", "Other"], r.randint(0, 3))
    for name in names:
        hdr = ""
        if r.random() < 0.7:
            hdr += '<style:header%s>%s</style:header>' % (r.choice(["", ' style:display="false"']), "".join(paragraph(r) for _ in range(r.randint(0, 3))))
        if r.random() < 0.7:
            hdr += '<style:footer>%s</style:footer>' % "".join(paragraph(r) for _ in range(r.randint(0, 2)))
        masters += '<style:master-page style:name="%s" style:page-layout-name="%s">%s</style:master-page>' % (name, r.choice(["pm1", "pm2", "none"]), hdr)
    return ('<office:document-styles %s><office:font-face-decls><style:font-face style:name="Liberation Serif" svg:font-family="\'Liberation Serif\'"/>'
            '<style:font-face style:name="DejaVu" svg:font-family="DejaVu Sans"/></office:font-face-decls><office:styles>'
            '<style:default-style style:family="paragraph"><style:text-properties %s/></style:default-style>%s%s%s%s'
            '</office:styles><office:automatic-styles><style:page-layout style:name="pm1"><style:page-layout-properties '
            'fo:page-width="%s" fo:page-height="29.7cm" fo:margin-top="2cm" fo:margin-bottom="%s" fo:margin-left="2cm" fo:margin-right="2cm"/>'
            '</style:page-layout><style:page-layout style:name="pm2"><style:page-layout-properties fo:page-width="5in"/></style:page-layout>'
            '</office:automatic-styles><office:master-styles>%s</office:master-styles></office:document-styles>'
            % (NS, text_props(r), style(r, "paragraph", "Standard"), style(r, "paragraph", "Heading", "Standard"),
               style(r, "text", "Bold"), list_style(r, "L2"), r.choice(["21cm", "1cm", "bad"]), r.choice(["2cm", "-1cm"]), masters))


def content_xml(r):
    autos = (style(r, "paragraph", "P1", r.choice(["Standard", "Heading", None])) + style(r, "paragraph", "P2") +
             style(r, "paragraph", "Child", "P1") + style(r, "paragraph", "H1", "Heading") + style(r, "text", "T1") +
             style(r, "text", "T2", "Bold") + list_style(r, "L1"))
    body = "".join(block(r) for _ in range(r.randint(0, 25)))
    return ('<office:document-content %s><office:automatic-styles>%s</office:automatic-styles><office:body><office:text>'
            '<text:sequence-decls/>%s</office:text></office:body></office:document-content>' % (NS, autos, body))


def make(path, r):
    z = zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED)
    z.writestr("mimetype", "application/vnd.oasis.opendocument.text")
    content = content_xml(r)
    if r.random() < 0.04:
        content = content[: r.randint(0, len(content))]
    if r.random() < 0.97:
        z.writestr("content.xml", content)
    if r.random() < 0.85:
        s = styles_xml(r)
        z.writestr("styles.xml", s if r.random() < 0.95 else s[:100])
    if r.random() < 0.7:
        z.writestr("meta.xml", '<office:document-meta %s><office:meta><dc:title>%s</dc:title><dc:creator>%s</dc:creator>'
                   '<meta:initial-creator>%s</meta:initial-creator></office:meta></office:document-meta>'
                   % (NS, r.choice(["  Title ", "", "Été"]), r.choice(["Ann", "  ", ""]), r.choice(["Bob", ""])))
    z.writestr("Pictures/a.png", b"\x89PNG\r\n\x1a\n" + b"\x00" * 30)
    z.writestr("Pictures/b.svm", b"SVM data")
    z.close()


def main():
    out, count, seed = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    os.makedirs(out, exist_ok=True)
    r = random.Random(seed)
    for i in range(count):
        make(os.path.join(out, "doc%05d.odt" % i), r)


if __name__ == "__main__":
    main()

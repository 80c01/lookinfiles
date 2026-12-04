#!/usr/bin/env python3
"""Random OpenDocument presentations for tools/rust_diff/diff_odp_reader.c.

usage: gen_odp.py <out_dir> <count> <seed>

Each file mixes what odp_reader.c reads: master pages with page layouts,
backgrounds (colour, gradients linear and radial, bitmaps tiled or not,
hatches, hidden) and shapes (placeholders, footer / date / page number
fields); pages with their own backgrounds, display flags and footer,
header and date-time declarations; frames with text boxes, pictures
(raster, SVG, metafiles, missing, external, "./" paths), tables or nothing
(placeholder boxes from the master or Impress' layout); rectangles,
rounded ones, ellipses, circles, lines, connectors, polygons, polylines,
paths, custom shapes (known types, enhanced paths with equations,
mirrors), captions; groups and links nested; draw:transform (rotate,
translate, scale, matrix, skew, units, garbage); graphic, presentation
and paragraph styles (fill, opacity, stroke, shadow, padding, vertical
alignment, wrap, fit); notes and titles; broken XML and missing parts."""
import os
import random
import sys
import zipfile

NS = ('xmlns:office="o" xmlns:style="s" xmlns:text="t" xmlns:table="tb" xmlns:draw="d" xmlns:fo="f" '
      'xmlns:svg="sv" xmlns:xlink="x" xmlns:presentation="p" xmlns:dc="dc"')


def pick(r, *xs):
    return r.choice(xs)


def graphic_props(r):
    props = {}
    for _ in range(r.randint(0, 8)):
        k, v = r.choice([
            ("draw:fill", pick(r, "solid", "none", "gradient", "bitmap", "hatch", "weird")),
            ("draw:fill-color", pick(r, "#ff0000", "#00ff00", "bad")),
            ("draw:fill-gradient-name", pick(r, "G1", "G2", "Missing")),
            ("draw:fill-image-name", pick(r, "I1", "I2", "I3", "Missing")),
            ("style:repeat", pick(r, "repeat", "stretch")), ("draw:fill-image-width", "2cm"), ("draw:fill-image-height", "1cm"),
            ("draw:fill-hatch-solid", pick(r, "true", "false")), ("draw:opacity", pick(r, "50%", "150%", "-5%", "x")),
            ("draw:stroke", pick(r, "none", "solid", "dash")), ("svg:stroke-color", pick(r, "#123456", "bad")),
            ("svg:stroke-width", pick(r, "0.1cm", "0cm", "3pt")), ("svg:stroke-opacity", pick(r, "30%", "200%")),
            ("draw:shadow", pick(r, "visible", "hidden")), ("draw:shadow-color", "#333333"), ("draw:shadow-offset-x", "0.3cm"),
            ("draw:shadow-opacity", pick(r, "40%", "x")), ("fo:padding", pick(r, "0.5cm", "x")), ("fo:padding-left", "1mm"),
            ("fo:padding-top", "2pt"), ("draw:textarea-vertical-align", pick(r, "middle", "bottom", "top")),
            ("fo:wrap-option", pick(r, "no-wrap", "wrap")), ("draw:fit-to-size", pick(r, "shrink-to-fit", "autofit", "true")),
            ("style:shrink-to-fit", pick(r, "true", "false")),
            ("presentation:background-visible", pick(r, "false", "true")),
            ("presentation:background-objects-visible", pick(r, "false", "true")),
            ("presentation:display-footer", pick(r, "false", "true")), ("presentation:display-page-number", pick(r, "true", "false")),
            ("presentation:display-date-time", pick(r, "false", "true")), ("presentation:display-header", pick(r, "false", "true"))])
        props[k] = v
    return " ".join('%s="%s"' % kv for kv in props.items())


def text_props(r):
    props = {}
    for _ in range(r.randint(0, 4)):
        k, v = r.choice([("fo:font-size", pick(r, "24pt", "150%", "x")), ("fo:font-weight", "bold"), ("fo:color", "#0000ff"),
                         ("style:font-name", pick(r, "Liberation Sans", "Missing")), ("fo:font-family", "'DejaVu Sans', x"),
                         ("fo:font-style", "italic"), ("style:text-position", pick(r, "super", "-33% 58%"))])
        props[k] = v
    return " ".join('%s="%s"' % kv for kv in props.items())


def style(r, family, name, parent=None):
    p = ' style:parent-style-name="%s"' % parent if parent else ""
    return ('<style:style style:name="%s" style:family="%s"%s><style:graphic-properties %s/><style:drawing-page-properties %s/>'
            '<style:paragraph-properties fo:text-align="%s"/><style:text-properties %s/></style:style>'
            % (name, family, p, graphic_props(r), graphic_props(r), pick(r, "center", "end", "start"), text_props(r)))


def transform(r):
    ops = []
    for _ in range(r.randint(1, 4)):
        ops.append(r.choice([
            "rotate (%s)" % pick(r, "0.5", "-1.5707963", "0", "3.14159"), "translate (%s %s)" % (pick(r, "2cm", "10", "1in"), pick(r, "3cm", "")),
            "translate(5mm)", "scale (%s)" % pick(r, "2", "0.5 1.5", "-1 1"), "matrix(1 0 0 1 10 20)", "matrix(1 2 3)",
            "skewX (0.3)", "skew (0.2)", "rotate()", "bogus(1)", "(1 2)", "rotate (1e400)"]))
    return " ".join(ops)


def box(r):
    a = ""
    if r.random() < 0.9:
        a += ' svg:width="%s" svg:height="%s"' % (pick(r, "10cm", "3in", "0cm", "x"), pick(r, "5cm", "2in"))
    a += ' svg:x="%s" svg:y="%s"' % (pick(r, "1cm", "2in", "-1cm"), pick(r, "2cm", "0"))
    if r.random() < 0.35:
        a += ' draw:transform="%s"' % transform(r)
    return a


def text_box(r):
    paras = ""
    for _ in range(r.randint(0, 3)):
        spans = r.choice(["Hello", "Title text", "été", "<text:span text:style-name=\"T1\">span</text:span>", "",
                          "<text:footer/> <text:date-time/> <text:page-number/> <text:header/>"])
        paras += '<text:p text:style-name="%s">%s</text:p>' % (pick(r, "P1", "P2", "Missing"), spans)
    if r.random() < 0.2:
        paras += '<text:list text:style-name="L1"><text:list-item><text:p>item</text:p></text:list-item></text:list>'
    return paras


def shape_styles(r):
    a = ""
    if r.random() < 0.6:
        a += ' draw:style-name="%s"' % pick(r, "gr1", "gr2", "gr3", "Missing")
    if r.random() < 0.4:
        a += ' presentation:style-name="%s"' % pick(r, "pr1", "Default-title", "Missing")
    if r.random() < 0.3:
        a += ' draw:text-style-name="P1"'
    if r.random() < 0.4:
        a += ' presentation:class="%s"' % pick(r, "title", "outline", "subtitle", "notes", "footer", "date-time", "page-number",
                                               "header", "graphic")
    if r.random() < 0.1:
        a += ' presentation:placeholder="%s"' % pick(r, "true", "false")
    return a


def frame(r):
    k = r.random()
    if k < 0.4:
        inner = "<draw:text-box>%s</draw:text-box>" % text_box(r)
    elif k < 0.7:
        inner = "".join('<draw:image xlink:href="%s"/>' % pick(r, "Pictures/a.png", "./Pictures/a.png", "Pictures/b.svg",
                                                                  "Pictures/c.svm", "Pictures/missing.png", "http://e/x.png",
                                                                  "Pictures/a.SVG", "noext", "Pictures/c.WMF")
                        for _ in range(r.randint(0, 3)))
    elif k < 0.85:
        rows = "".join("<table:table-row>%s</table:table-row>" % "".join(
            '<table:table-cell%s><text:p>c%d</text:p></table:table-cell>' % (pick(r, "", ' table:number-columns-spanned="2"'), i)
            for i in range(r.randint(0, 3))) for _ in range(r.randint(0, 3)))
        inner = '<table:table table:template-name="T"><table:table-column/>%s</table:table>' % rows
    else:
        inner = ""
    return "<draw:frame%s%s>%s</draw:frame>" % (shape_styles(r), box(r), inner)


def custom(r):
    eqs = "".join('<draw:equation draw:name="f%d" draw:formula="%s"/>' % (i, pick(r, "width/2", "$0 *2", "if(1,2,3)", "bad("))
                  for i in range(r.randint(0, 4)))
    attrs = ' draw:type="%s"' % pick(r, "rectangle", "ellipse", "ooxml-rect", "round-rectangle", "diamond", "chevron",
                                     "pentagon-right", "mystery", "ooxml-ellipse") if r.random() < 0.8 else ""
    if r.random() < 0.5:
        attrs += ' draw:enhanced-path="%s"' % pick(r, "M 0 0 L 21600 0 21600 21600 Z N", "M ?f0 0 L 100 100 N",
                                                   "U 10800 10800 10800 10800 0 360 Z N", "garbage")
    if r.random() < 0.3:
        attrs += ' svg:viewBox="%s"' % pick(r, "0 0 100 100", "0 0 0 0", "x")
    if r.random() < 0.2:
        attrs += ' draw:mirror-horizontal="true"'
    if r.random() < 0.2:
        attrs += ' draw:mirror-vertical="true"'
    if r.random() < 0.3:
        attrs += ' draw:modifiers="5400"'
    return "<draw:custom-shape%s%s><text:p>%s</text:p><draw:enhanced-geometry%s>%s</draw:enhanced-geometry></draw:custom-shape>" % (
        shape_styles(r), box(r), pick(r, "", "label"), attrs, eqs)


def shape(r, depth=0):
    k = r.random()
    if k < 0.3:
        return frame(r)
    if k < 0.4:
        return '<draw:rect%s%s%s>%s</draw:rect>' % (shape_styles(r), box(r), pick(r, "", ' draw:corner-radius="0.3cm"', ' draw:corner-radius="0"'), "<text:p>r</text:p>")
    if k < 0.45:
        return '<draw:%s%s%s/>' % (pick(r, "ellipse", "circle", "caption"), shape_styles(r), box(r))
    if k < 0.52:
        t = ' draw:transform="%s"' % transform(r) if r.random() < 0.3 else ""
        return '<draw:%s%s svg:x1="%s" svg:y1="1cm" svg:x2="%s" svg:y2="%s"%s/>' % (
            pick(r, "line", "connector"), shape_styles(r), pick(r, "1cm", "5cm"), pick(r, "4cm", "0cm"), pick(r, "0cm", "3cm"), t)
    if k < 0.62:
        kind = pick(r, "polygon", "polyline", "path")
        vb = ' svg:viewBox="%s"' % pick(r, "0 0 1000 1000", "10 10 500 500", "bad") if r.random() < 0.7 else ""
        data = (' svg:d="%s"' % pick(r, "M0 0 L 100 100 Z", "M 0 0 C 10 10 20 20 30 30", "m 0 0 l 10 10 z", "x")) if kind == "path" else \
            (' draw:points="%s"' % pick(r, "0,0 100,0 100,100", "0,0", "bad"))
        return '<draw:%s%s%s%s%s/>' % (kind, shape_styles(r), box(r), vb, data)
    if k < 0.75:
        return custom(r)
    if k < 0.82 and depth < 3:
        return '<draw:%s>%s</draw:%s>' % (pick(r, "g", "a"), "".join(shape(r, depth + 1) for _ in range(r.randint(0, 3))), "g")
    return pick(r, "<draw:unknown/>", "plain text", '<presentation:notes><draw:frame><draw:text-box><text:p>n</text:p></draw:text-box></draw:frame></presentation:notes>')


def page(r, i):
    attrs = ' draw:name="p%d"' % i
    if r.random() < 0.8:
        attrs += ' draw:master-page-name="%s"' % pick(r, "Default", "Other", "Missing")
    if r.random() < 0.6:
        attrs += ' draw:style-name="%s"' % pick(r, "dp1", "dp2", "Missing")
    for key, vals in (("use-footer-name", ["ftr1", "x"]), ("use-date-time-name", ["dtd1", "dtd2"]), ("use-header-name", ["hdr1"])):
        if r.random() < 0.4:
            attrs += ' presentation:%s="%s"' % (key, r.choice(vals))
    shapes = "".join(shape(r) for _ in range(r.randint(0, 8)))
    title = ""
    if r.random() < 0.5:
        title = '<draw:frame presentation:class="title"%s><draw:text-box><text:p>%s</text:p></draw:text-box></draw:frame>' % (box(r), pick(r, "Slide title", "", "Été"))
    notes = ""
    if r.random() < 0.4:
        notes = "<presentation:notes>%s</presentation:notes>" % "".join(
            '<draw:frame%s><draw:text-box><text:p>%s</text:p></draw:text-box></draw:frame>' % (pick(r, "", ' presentation:class="notes"', ' presentation:class="page"'), pick(r, "Note", "", "Second"))
            for _ in range(r.randint(0, 3)))
    return "<draw:page%s>%s%s%s</draw:page>" % (attrs, title, shapes, notes)


def content(r):
    autos = (style(r, "graphic", "gr1") + style(r, "graphic", "gr2", "gr1") + style(r, "graphic", "gr3") + style(r, "presentation", "pr1") +
             style(r, "drawing-page", "dp1") + style(r, "drawing-page", "dp2") + style(r, "paragraph", "P1") + style(r, "text", "T1"))
    decls = ('<presentation:footer-decl presentation:name="ftr1">Footer text</presentation:footer-decl>'
             '<presentation:header-decl presentation:name="hdr1">Header</presentation:header-decl>'
             '<presentation:date-time-decl presentation:name="dtd1" presentation:source="fixed">1 Jan</presentation:date-time-decl>'
             '<presentation:date-time-decl presentation:name="dtd2" presentation:source="current-date"/>'
             '<presentation:footer-decl>no name</presentation:footer-decl>')
    pages = "".join(page(r, i) for i in range(r.randint(0, 8)))
    if r.random() < 0.05:
        return '<office:document-content %s><office:body><office:text><text:p>x</text:p></office:text></office:body></office:document-content>' % NS
    return ('<office:document-content %s><office:automatic-styles>%s</office:automatic-styles><office:body><office:presentation>'
            '%s%s<presentation:settings/></office:presentation></office:body></office:document-content>' % (NS, autos, decls, pages))


def styles(r):
    masters = ""
    for name in r.sample(["Default", "Other"], r.randint(0, 2)):
        shapes = "".join(shape(r) for _ in range(r.randint(0, 4)))
        fields = "".join('<draw:frame presentation:class="%s"%s><draw:text-box><text:p>%s</text:p></draw:text-box></draw:frame>' % (
            c, box(r), c) for c in r.sample(["footer", "date-time", "page-number", "header", "title", "outline", "subtitle"], r.randint(0, 5)))
        masters += '<style:master-page style:name="%s" style:page-layout-name="%s" draw:style-name="%s">%s%s</style:master-page>' % (
            name, pick(r, "PM1", "PM2", "Missing"), pick(r, "dp1", "Mdp"), fields, shapes)
    return ('<office:document-styles %s><office:font-face-decls><style:font-face style:name="Liberation Sans" svg:font-family="&apos;Liberation Sans&apos;"/>'
            '</office:font-face-decls><office:styles><draw:gradient draw:name="G1" draw:style="%s" draw:start-color="#ff0000" draw:end-color="#0000ff" draw:angle="%s"/>'
            '<draw:gradient draw:name="G2" draw:style="radial" draw:start-color="#102030" draw:end-color="#f0e0d0"/>'
            '<draw:fill-image draw:name="I1" xlink:href="Pictures/a.png"/><draw:fill-image draw:name="I2" xlink:href="Pictures/c.svm"/>'
            '<draw:fill-image draw:name="I3" xlink:href="http://e/x.png"/>'
            '<style:default-style style:family="graphic"><style:graphic-properties %s/><style:text-properties %s/></style:default-style>'
            '%s%s<style:style style:name="Mdp" style:family="drawing-page"><style:drawing-page-properties %s/></style:style>'
            '</office:styles><office:automatic-styles><style:page-layout style:name="PM1"><style:page-layout-properties fo:page-width="%s" fo:page-height="%s"/>'
            '</style:page-layout><style:page-layout style:name="PM2"><style:page-layout-properties fo:page-width="10in"/></style:page-layout>'
            '</office:automatic-styles><office:master-styles>%s</office:master-styles></office:document-styles>'
            % (NS, pick(r, "linear", "axial"), pick(r, "300", "0", "45deg"), graphic_props(r), text_props(r), style(r, "presentation", "Default-title"),
               style(r, "presentation", "Default-outline1"), graphic_props(r), pick(r, "28cm", "x"), pick(r, "15.75cm", "21cm"), masters))


def make(path, r):
    z = zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED)
    z.writestr("mimetype", "application/vnd.oasis.opendocument.presentation")
    c = content(r)
    if r.random() < 0.04:
        c = c[: r.randint(0, len(c))]
    if r.random() < 0.97:
        z.writestr("content.xml", c)
    if r.random() < 0.9:
        z.writestr("styles.xml", styles(r))
    z.writestr("Pictures/a.png", b"\x89PNG\r\n\x1a\n" + bytes(r.randint(0, 255) for _ in range(20)))
    z.writestr("Pictures/b.svg", b"<svg/>")
    z.writestr("Pictures/c.svm", b"SVM")
    z.close()


def main():
    out, count, seed = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    os.makedirs(out, exist_ok=True)
    r = random.Random(seed)
    for i in range(count):
        make(os.path.join(out, "deck%05d.odp" % i), r)


if __name__ == "__main__":
    main()

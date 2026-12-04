#!/usr/bin/env python3
"""Random workbooks for tools/rust_diff/diff_spreadsheet.c.

usage: gen_sheets.py <out_dir> <count> <seed>

Excel files (.xlsx): workbook sheets with or without r:id (prefixes vary),
relationships present, missing or pointing nowhere (then the sheetN
fallback), shared strings with rich and phonetic runs, styles with
custom and builtin number formats, cells with and without references,
types s / b / str / inlineStr / e / n, numbers, dates, garbage, rows
skipped or repeated, columns past the limit. OpenDocument files (.ods):
tables nested or not, rows and cells repeated (huge empty runs too),
covered cells, paragraphs, spaces, tabs, line breaks. Broken XML, files
with neither part."""
import os
import random
import sys
import zipfile

CODES = ["0", "0.00", "#,##0", "#,##0.00", "0%", "0.0%", "0.00E+00", "yyyy-mm-dd", "d/m/yy h:mm", "h:mm:ss", "[h]:mm",
         "mm:ss", "General", "@", "\"Total\" 0.0", "[Red]0.00;[Blue]-0.00", "$#,##0.00", "#,##0 €", "£0", "0.0\\m",
         "[$-409]mmmm d, yyyy", "mm", "0.###", "#,##0.0#", "\"unterminated", "[broken", "", "x;y", "##0.0E+0", "?/?"]
VALUES = ["0", "1", "-1", "3.14159", "42", "1234567.891", "-0.004", "45000.5", "45000.99999999", "1e300", "-1e20", "1e15",
          "0.5", "2.5e-10", "nan", "inf", "-inf", "abc", " 12", "1e10", "60", "-700000", "12abc", "", "0x10", "1E+5"]


def esc(s):
    return s.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;").replace('"', "&quot;")


def ref(col, row):
    s = ""
    n = col + 1
    while n:
        n, r = divmod(n - 1, 26)
        s = chr(65 + r) + s
    return "%s%d" % (s, row)


def xlsx(path, r):
    z = zipfile.ZipFile(path, "w")
    n_sheets = r.randint(0, 5)
    prefix = r.choice(["r", "rel", "x"])
    sheets = ""
    rels = ""
    for i in range(n_sheets):
        attrs = ""
        if r.random() < 0.9:
            attrs += ' name="%s"' % esc(r.choice(["Sheet%d" % (i + 1), "Données", "a&b", "Q<1>"]))
        if r.random() < 0.85:
            attrs += ' %s:id="rId%d"' % (prefix, i + 1)
        sheets += "<sheet%s sheetId=\"%d\"/>" % (attrs, i + 1)
        target = r.choice(["worksheets/sheet%d.xml" % (i + 1), "/xl/worksheets/sheet%d.xml" % (i + 1), "worksheets/other%d.xml" % i,
                           "missing.xml"])
        rels += '<Relationship Id="rId%d" Type="t" Target="%s"/>' % (i + 1, target)
    wb = '<workbook xmlns="m" xmlns:%s="rr"><sheets>%s</sheets></workbook>' % (prefix, sheets)
    if r.random() < 0.03:
        wb = wb[: r.randint(0, len(wb))]
    if r.random() < 0.98:
        z.writestr("xl/workbook.xml", wb)
    else:
        z.writestr("content.xml", "<x/>") if r.random() < 0.5 else z.writestr("other.txt", "x")
    if r.random() < 0.9:
        z.writestr("xl/_rels/workbook.xml.rels", '<Relationships xmlns="p">%s</Relationships>' % rels)
    n_strings = r.randint(0, 12)
    if r.random() < 0.85:
        si = ""
        for i in range(n_strings):
            k = r.random()
            if k < 0.5:
                si += "<si><t>%s</t></si>" % esc(r.choice(["hello", "", "été", "x y", "a&b", "  pad  ", "ligne\nbreak"]))
            elif k < 0.8:
                si += "<si><r><t>rich</t></r><r><rPr/><t xml:space=\"preserve\"> text</t></r></si>"
            else:
                si += "<si><t>漢字</t><rPh sb=\"0\" eb=\"1\"><t>かんじ</t></rPh></si>"
        z.writestr("xl/sharedStrings.xml", '<sst xmlns="m">%s</sst>' % si)
    custom = {}
    if r.random() < 0.85:
        fmts = ""
        for k in range(r.randint(0, 6)):
            fid = r.choice([164, 165, 166, 14, 2, 170, 9])
            code = r.choice(CODES)
            fmts += '<numFmt numFmtId="%d" formatCode="%s"/>' % (fid, esc(code))
            custom[fid] = code
        xfs = "".join('<xf numFmtId="%s"/>' % r.choice(["0", "1", "2", "3", "4", "9", "10", "11", "14", "15", "18", "19", "20", "21",
                                                         "22", "37", "40", "45", "46", "47", "48", "49", "164", "165", "166", "170", "x"])
                      if r.random() < 0.95 else "<xf/>" for _ in range(r.randint(0, 12)))
        z.writestr("xl/styles.xml", '<styleSheet xmlns="m"><numFmts>%s</numFmts><cellStyleXfs><xf numFmtId="99"/></cellStyleXfs>'
                   '<cellXfs>%s</cellXfs></styleSheet>' % (fmts, xfs))
    for i in range(n_sheets):
        rows = ""
        row_no = 0
        for _ in range(r.randint(0, 25)):
            row_no += r.choice([1, 1, 1, 2, 5, 0])
            rattr = ' r="%d"' % row_no if r.random() < 0.85 else ""
            cells = ""
            col = 0
            for _ in range(r.randint(0, 7)):
                col += r.choice([0, 1, 1, 3, 40, 100])
                cattr = ' r="%s"' % (ref(col, max(row_no, 1)) if r.random() < 0.9 else r.choice(["1A", "", "ZZZZZ1"])) if r.random() < 0.8 else ""
                t = r.choice(["", "", "s", "b", "str", "inlineStr", "e", "n", "weird"])
                if t:
                    cattr += ' t="%s"' % t
                if r.random() < 0.6:
                    cattr += ' s="%s"' % r.choice(["0", "1", "2", "5", "11", "-1", "99", "x"])
                if t == "inlineStr":
                    inner = "<is><t>%s</t></is>" % esc(r.choice(["inline", "", "x"]))
                elif t == "s":
                    inner = "<v>%d</v>" % r.randint(-1, n_strings + 1)
                elif t == "b":
                    inner = "<v>%s</v>" % r.choice(["1", "0", "true"])
                elif r.random() < 0.15:
                    inner = ""
                else:
                    inner = "<f>SUM(A1)</f><v>%s</v>" % esc(r.choice(VALUES))
                cells += "<c%s>%s</c>" % (cattr, inner)
            rows += "<row%s>%s</row>" % (rattr, cells)
        data = '<worksheet xmlns="m"><sheetData>%s</sheetData></worksheet>' % rows
        if r.random() < 0.04:
            data = data[: r.randint(0, len(data))]
        name = r.choice(["xl/worksheets/sheet%d.xml" % (i + 1), "xl/worksheets/other%d.xml" % i])
        if r.random() < 0.95:
            z.writestr(name, data)
    z.close()


def ods_table(r, depth=0):
    rows = ""
    for _ in range(r.randint(0, 15)):
        rattr = ""
        if r.random() < 0.15:
            rattr = ' table:number-rows-repeated="%s"' % r.choice(["2", "3", "101", "1048000", "0", "-2", "x"])
        cells = ""
        for _ in range(r.randint(0, 6)):
            tag = "table:covered-table-cell" if r.random() < 0.1 else "table:table-cell"
            cattr = ""
            if r.random() < 0.2:
                cattr = ' table:number-columns-repeated="%s"' % r.choice(["2", "5", "150", "16384", "1200", "0", "-1"])
            inner = ""
            k = r.random()
            if k < 0.6:
                paras = []
                for _ in range(r.randint(1, 3)):
                    bits = r.choice(["val", "été", "a<text:s/>b", 'x<text:s text:c="3"/>y', "t<text:tab/>u", "l<text:line-break/>m",
                                     "<text:span>span</text:span>", "", "12.5"])
                    paras.append("<text:p>%s</text:p>" % bits)
                inner = "".join(paras)
            elif k < 0.7 and depth < 2:
                inner = "<table:table table:name=\"sub\">%s</table:table>" % ods_table(r, depth + 1)
            cells += "<%s%s>%s</%s>" % (tag, cattr, inner, tag)
        rows += "<table:table-row%s>%s</table:table-row>" % (rattr, cells)
    return rows


def ods(path, r):
    z = zipfile.ZipFile(path, "w")
    z.writestr("mimetype", "application/vnd.oasis.opendocument.spreadsheet")
    tables = ""
    for i in range(r.randint(0, 5)):
        name = ' table:name="%s"' % esc(r.choice(["Feuille%d" % (i + 1), "a&b", ""])) if r.random() < 0.9 else ""
        tables += "<table:table%s><table:table-column/>%s</table:table>" % (name, ods_table(r))
    c = ('<office:document-content xmlns:office="o" xmlns:table="t" xmlns:text="x"><office:body><office:spreadsheet>%s'
         '</office:spreadsheet></office:body></office:document-content>' % tables)
    if r.random() < 0.04:
        c = c[: r.randint(0, len(c))]
    if r.random() < 0.97:
        z.writestr("content.xml", c)
    z.close()


def main():
    out, count, seed = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    os.makedirs(out, exist_ok=True)
    r = random.Random(seed)
    for i in range(count):
        if r.random() < 0.55:
            xlsx(os.path.join(out, "book%05d.xlsx" % i), r)
        else:
            ods(os.path.join(out, "book%05d.ods" % i), r)


if __name__ == "__main__":
    main()

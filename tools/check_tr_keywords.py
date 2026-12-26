#!/usr/bin/env python3
"""Every wrapper of the translation functions is an xgettext keyword.

`make pot` extracts the strings passed to the keywords of XGETTEXT_FLAGS
(Makefile). A function (or a closure bound with `let`) of rust/lookin/src
that passes one of its parameters to tr(), ntr(), ctr(), tr_static()...,
or to another such wrapper, translates whatever its callers give it: when
they give a literal, xgettext must know the function, or the string never
reaches the catalogs. This script finds those wrappers and fails when one
is not a keyword with the right argument spec (docs/translations.md).

    python3 tools/check_tr_keywords.py          # check
    python3 tools/check_tr_keywords.py --list   # print every wrapper
"""

import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "rust", "lookin", "src")

# The functions that translate, with what each argument is: an int i is
# a msgid (singular, plural) and "ic" a context, as in xgettext's specs
BASE = {
    "tr": ["1"],
    "tr_static": ["1"],
    "tr_found": ["1"],
    "ctr": ["1c", "2"],
    "ctr_static": ["1c", "2"],
    "ntr": ["1", "2"],
    "g_dgettext": ["2"],
    "g_dpgettext2": ["2c", "3"],
    "g_dngettext": ["2", "3"],
    "gettext": ["1"],
    "ngettext": ["1", "2"],
}

# gettext.rs defines the base functions: its helpers are keywords already
# or take run-time msgids by design
SKIP_FILES = {"gettext.rs"}

# Wrappers that must not be keywords, with the reason
NOT_KEYWORDS = {
    # the keys of the shortcut lists stay as written; the few meant for
    # translation are marked with nc("key", ...) where they are written
    ("preview_summary.rs", "key"),
    # a closure (a keyword "add" would take every add("...") of the code):
    # its callers mark their tooltips with N_()
    ("canvas_table_bar.rs", "add"),
    # a name found at run time (N_() where it is written, or composed by
    # libarchive)
    ("archive_listing.rs", "archive_listing_format_label"),
}

FN_RE = re.compile(r"\bfn\s+([A-Za-z_]\w*)\s*(?:<[^(){};]*>)?\s*\(")
CLOSURE_RE = re.compile(r"\blet\s+(?:mut\s+)?([A-Za-z_]\w*)\s*=\s*(?:move\s*)?\|([^|]*)\|")


def strip(text):
    """text with comments, strings and char literals blanked (same length)"""
    out = []
    i, n = 0, len(text)
    while i < n:
        c = text[i]
        if text.startswith("//", i):
            j = text.find("\n", i)
            j = n if j < 0 else j
            out.append(" " * (j - i))
            i = j
        elif text.startswith("/*", i):
            j = text.find("*/", i + 2)
            j = n if j < 0 else j + 2
            out.append(re.sub(r"[^\n]", " ", text[i:j]))
            i = j
        elif c == "r" and re.match(r'r#*"', text[i:]) and (i == 0 or not (text[i - 1].isalnum() or text[i - 1] == "_")):
            m = re.match(r'r(#*)"', text[i:])
            end = '"' + m.group(1)
            j = text.find(end, i + len(m.group(0)))
            j = n if j < 0 else j + len(end)
            out.append('"' + re.sub(r"[^\n]", " ", text[i + 1:j - 1]) + '"')
            i = j
        elif c == '"':
            j = i + 1
            while j < n and text[j] != '"':
                j += 2 if text[j] == "\\" else 1
            j = min(j + 1, n)
            out.append('"' + re.sub(r"[^\n]", " ", text[i + 1:j - 1]) + '"')
            i = j
        elif c == "'":
            m = re.match(r"'(\\.[^']*|[^\\'])'", text[i:])
            if m:
                out.append(" " * len(m.group(0)))
                i += len(m.group(0))
            else:
                out.append(c)
                i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


_TEXTS = {}


def read(path):
    """(raw, stripped) text of path, read once"""
    if path not in _TEXTS:
        raw = open(path, encoding="utf-8").read()
        _TEXTS[path] = (raw, strip(raw))
    return _TEXTS[path]


def matching(text, i, open_c, close_c):
    """index just past the bracket closing the one at text[i]"""
    depth = 0
    for j in range(i, len(text)):
        if text[j] == open_c:
            depth += 1
        elif text[j] == close_c:
            depth -= 1
            if depth == 0:
                return j + 1
    return len(text)


def split_args(s):
    """the top-level comma-separated pieces of s"""
    args, depth, cur = [], 0, ""
    for c in s:
        if c in "([{<":
            depth += 1
        elif c in ")]}>":
            depth -= 1
        if c == "," and depth == 0:
            args.append(cur)
            cur = ""
        else:
            cur += c
    if cur.strip():
        args.append(cur)
    return args


def param_names(params):
    names = []
    for p in split_args(params):
        m = re.match(r"\s*(?:mut\s+)?([A-Za-z_]\w*)\s*(?::|$)", p)
        if m and m.group(1) != "self":
            names.append(m.group(1))
    return names


def functions():
    """(file, line, name, params, body) of every fn and let-closure"""
    for dirpath, _, files in os.walk(SRC):
        for f in sorted(files):
            if not f.endswith(".rs") or f in SKIP_FILES:
                continue
            path = os.path.join(dirpath, f)
            text = read(path)[1]
            for m in FN_RE.finditer(text):
                p_end = matching(text, m.end() - 1, "(", ")")
                params = text[m.end():p_end - 1]
                k = p_end
                while k < len(text) and text[k] not in "{;":
                    k += 1
                if k >= len(text) or text[k] == ";":
                    continue
                body = text[k:matching(text, k, "{", "}")]
                yield path, text.count("\n", 0, m.start()) + 1, m.group(1), param_names(params), body
            for m in CLOSURE_RE.finditer(text):
                k = m.end()
                depth = 0
                while k < len(text):
                    if text[k] in "([{":
                        depth += 1
                    elif text[k] in ")]}":
                        depth -= 1
                        if depth < 0:
                            break
                    elif text[k] == ";" and depth == 0:
                        break
                    k += 1
                yield path, text.count("\n", 0, m.start()) + 1, m.group(1), param_names(m.group(2)), text[m.end():k]


def bare(arg, name):
    """arg is the parameter name, maybe borrowed or with method calls"""
    return re.fullmatch(r"\s*[&*\s]*(?:mut\s+)?" + name + r"(\s*\.\s*\w+\s*\(\s*\))*\s*", arg) is not None


def stem(path):
    return os.path.splitext(os.path.basename(path))[0]


def callees(path, body, known, uses):
    """(name, spec, match) of each call in body to a translating function:
    a base one, a wrapper of the same file, or one of another file called
    through its module (`module::name(`) or imported by name (`use`)"""
    names = "|".join(sorted(known, key=len, reverse=True))
    for m in re.finditer(r"(?<![\w.])(?:(\w+)\s*::\s*)?(" + names + r")\s*\(", body):
        defs = known[m.group(2)]
        spec = defs.get(None) or defs.get(path)
        if spec is None:
            module = m.group(1)
            if module:
                module = uses[path].get(module, module)
            else:
                module = uses[path].get(m.group(2))
            if module:
                spec = next((sp for p, sp in defs.items() if p and stem(p) == module), None)
        if spec is not None:
            yield m.group(2), spec, m


def read_uses(path):
    """alias or imported name -> module stem, from the use lines of path"""
    text = read(path)[1]
    uses = {}
    for u in re.findall(r"\buse\s+([^;]*);", text):
        u = re.sub(r"\s+", " ", u).strip()
        head, _, tail = u.partition("{")
        mods = [x.strip() for x in head.split("::") if x.strip()]
        items = [x.strip() for x in tail.rstrip("} ").split(",")] if tail else [mods.pop()] if mods else []
        for item in items:
            path_part, _, alias = item.partition(" as ")
            parts = [x.strip() for x in (mods + path_part.split("::")) if x.strip()]
            if not parts:
                continue
            if alias:
                # use a::b as c: c is the module b (or the function b of a)
                uses[alias.strip()] = parts[-1]
            elif len(parts) > 1:
                # use a::b::c: c is a function of module b (or module c)
                uses[parts[-1]] = parts[-2]
    return uses


def find_wrappers():
    funcs = list(functions())
    uses = {path: read_uses(path) for path in {f[0] for f in funcs}}
    known = {name: {None: spec} for name, spec in BASE.items()}
    wrappers = {}
    changed = True
    while changed:
        changed = False
        for path, line, name, params, body in funcs:
            if not params:
                continue
            for callee, spec, m in list(callees(path, body, known, uses)):
                args = split_args(body[m.end():matching(body, m.end() - 1, "(", ")") - 1])
                mine = []
                for s in spec:
                    pos = int(s.rstrip("c"))
                    if pos > len(args):
                        continue
                    for i, p in enumerate(params):
                        if bare(args[pos - 1], p):
                            mine.append(str(i + 1) + ("c" if s.endswith("c") else ""))
                if any(not s.endswith("c") for s in mine):
                    spec_w = sorted(set(mine), key=lambda s: (not s.endswith("c"), int(s.rstrip("c"))))
                    defs = known.setdefault(name, {})
                    if path not in defs and None not in defs:
                        defs[path] = spec_w
                        changed = True
                    wrappers.setdefault((name, tuple(spec_w)), set()).add("%s:%d" % (os.path.relpath(path, ROOT), line))
    return wrappers


def makefile_keywords():
    text = open(os.path.join(ROOT, "Makefile"), encoding="utf-8").read()
    m = re.search(r"^XGETTEXT_FLAGS\s*=((?:.*\\\n)*.*)", text, re.M)
    kws = {}
    for k in re.findall(r"--keyword=(\S+)", m.group(1) if m else ""):
        name, _, spec = k.partition(":")
        kws[name] = spec or "1"
    return kws


def split_literals(kws):
    """The keyword calls xgettext misreads: a string cut with a backslash at
    the end of a line and indented (read as C, the indentation stays in the
    msgid), or strings chosen by an if or a match (only the first is taken)"""
    found = []
    call = re.compile(r"(?<![\w.])(?:" + "|".join(re.escape(k) for k in kws) + r")\s*\(")
    for dirpath, _, files in os.walk(SRC):
        for f in sorted(files):
            if not f.endswith(".rs"):
                continue
            path = os.path.join(dirpath, f)
            raw, text = read(path)
            for m in call.finditer(text):
                args = raw[m.end():matching(text, m.end() - 1, "(", ")")]
                where = "%s:%d" % (os.path.relpath(path, ROOT), text.count("\n", 0, m.start()) + 1)
                if re.search(r'\\\n[ \t]', args) and '"' in args:
                    found.append(where + ": a translated string continues on an indented line: write it on one line, xgettext keeps the indentation")
                inner = text[m.end():m.end() + len(args)]
                for n in reversed(list(call.finditer(inner))):
                    inner = inner[:n.start()] + inner[matching(inner, n.end() - 1, "(", ")"):]
                if re.search(r"\b(if|match)\b", inner) and inner.count('"') > 2:
                    found.append(where + ": xgettext takes only the first string of an if or a match: translate each string, if c { tr(\"a\") } else { tr(\"b\") }")
    return found


def main():
    wrappers = find_wrappers()
    kws = makefile_keywords()
    bad = 0
    for problem in split_literals(kws):
        bad += 1
        print(problem + " (docs/translations.md)", file=sys.stderr)
    for (name, spec), where in sorted(wrappers.items()):
        if all((os.path.basename(w.rsplit(":", 1)[0]), name) in NOT_KEYWORDS for w in where):
            continue
        want = ",".join(spec)
        if "--list" in sys.argv:
            print("%s:%s  %s" % (name, want, " ".join(sorted(set(where)))))
            continue
        have = kws.get(name)
        if have is None or set(have.split(",")) != set(spec):
            bad += 1
            print("%s: %s passes its parameters to a translation function: add --keyword=%s:%s to XGETTEXT_FLAGS (Makefile) or call tr()/ntr() with the literal (docs/translations.md)"
                  % (sorted(where)[0], name, name, want), file=sys.stderr)
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())

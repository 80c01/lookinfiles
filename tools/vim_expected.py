#!/usr/bin/env python3
"""Play key sequences in the real Vim and write down what they give.

The suite vim_compare (rust/lookin/tests/unit/vim/vim_compare.rs) plays the
same keys in the Vim engine and compares: Vim is needed here only, not to run
the tests.

  tools/vim_expected.py                    refresh tests/fixtures/vim/cases.txt
  tools/vim_expected.py --random 2000 --seed 7 > /tmp/r.txt
        random sequences; play them with
        VIM_CASES=/tmp/r.txt make unit T=vim_compare

A case is a line of tab separated fields: the text ("\\n" between lines, the
cursor at "\\c"), the keys (<Esc>, <CR>, <C-v>, <lt>...), then what Vim gave:
the text, "line,column" of the cursor (from 1, in characters), the mode, the
type (v, V or b) and the text of the unnamed register.
"""
import argparse
import concurrent.futures
import json
import pathlib
import random
import re
import subprocess
import sys
import tempfile

CASES = pathlib.Path(__file__).resolve().parent.parent / "tests/fixtures/vim/cases.txt"

SCRIPT = r'''
set nocompatible encoding=utf-8 nomore shortmess+=aoOtTWIcF belloff=all
set ignorecase smartcase hlsearch incsearch wrapscan expandtab autoindent
set shiftwidth=4 tabstop=8 softtabstop=-1 textwidth=0 backspace=indent,eol,start
set nrformats=bin,hex undolevels=1000 nojoinspaces formatoptions=tcq
set nostartofline startofline cpoptions=aABceFsz whichwrap= noswapfile
let s:out = []
for s:c in json_decode(join(readfile(s:in), ''))
  enew!
  let @" = '' | let @- = '' | let @0 = '' | let @/ = ''
  for s:r in range(char2nr('a'), char2nr('z')) + range(char2nr('1'), char2nr('9'))
    call setreg(nr2char(s:r), [])
  endfor
  set undolevels=-1
  call setline(1, s:c.lines)
  set undolevels=1000
  call setcursorcharpos(s:c.line, s:c.col)
  let s:keys = substitute(s:c.keys, '\\', '\\\\', 'g')
  let s:keys = substitute(s:keys, '"', '\\"', 'g')
  let s:keys = eval('"' . substitute(s:keys, '<\([^<>]\+\)>', '\\<\1>', 'g') . '"')
  try
    call feedkeys(s:keys, 'tx')
  catch
  endtry
  let s:mode = mode()
  call add(s:out, {'lines': getline(1, '$'), 'line': line('.'), 'col': charcol('.'), 'mode': s:mode, 'type': getregtype('"'), 'reg': getreg('"')})
  if s:mode !=# 'n'
    call feedkeys("\<C-\>\<C-n>", 'tx')
  endif
endfor
call writefile([json_encode(s:out)], s:outfile)
qall!
'''


def esc(s):
    return s.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n")


def unesc(s):
    return re.sub(r"\\(.)", lambda m: {"t": "\t", "n": "\n", "c": "\0"}.get(m[1], m[1]), s)


def play_one(case):
    """A Vim of its own for each case: it remembers the last :s, f, macro..."""
    with tempfile.TemporaryDirectory() as d:
        d = pathlib.Path(d)
        (d / "in.json").write_text(json.dumps([case], ensure_ascii=False))
        (d / "run.vim").write_text(f"let s:in = '{d}/in.json'\nlet s:outfile = '{d}/out.json'\n" + SCRIPT)
        try:
            subprocess.run(["vim", "-u", "NONE", "-i", "NONE", "-N", "-n", "-X", "-T", "dumb", "--not-a-term", "-S", str(d / "run.vim")],
                           stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, timeout=10, cwd=d)
            return json.loads((d / "out.json").read_text())[0]
        except (OSError, subprocess.TimeoutExpired):
            return None


def play(cases):
    """(text, keys) of each case, as in the file -> its line"""
    data = []
    for text, keys in cases:
        t = unesc(text)
        before = t.split("\0")[0] if "\0" in t else ""
        t = t.replace("\0", "")
        data.append({"lines": t.split("\n"), "line": before.count("\n") + 1,
                     "col": len(before.rsplit("\n", 1)[-1]) + 1, "keys": unesc(keys)})
    with concurrent.futures.ThreadPoolExecutor(8) as pool:
        out = list(pool.map(play_one, data))
    lines = []
    for (text, keys), o in zip(cases, out):
        if o is None:
            print(f"no result from vim: {text} {keys}", file=sys.stderr)
            continue
        kind = {"v": "v", "V": "V"}.get(o["type"][:1], "b" if o["type"] else "v")
        mode = {"\x16": "^V"}.get(o["mode"], o["mode"])
        lines.append("\t".join([text, keys, esc("\n".join(o["lines"])), f"{o['line']},{o['col']}", mode, kind, esc(o["reg"])]))
    return lines


TEXTS = [
    r"one two  three\nfoo(bar, baz) = qux;\n\n    indented line here\nlast one",
    r"int main(void) {\n    if (a[1] == \"x\") {\n        return 0x1f;\n    }\n}\n",
    r"alpha\nbeta gamma\n  delta\nepsilon zeta eta\ntheta",
    r"Une phrase. Deux phrases ! Trois ?\nÉté à la mer, 42 fois -7.\n\nfin <b>gras</b> fin",
    r"a b c d\ne f g h\ni j k l",
    r"x",
]
MOTIONS = ["h", "l", "j", "k", "w", "b", "e", "W", "B", "E", "0", "^", "$", "ge", "gE", "g_", "G", "gg", "+", "-", "_", "%", "{", "}",
           "(", ")", "fa", "te", "Fo", "Ta", ";", ",", "2w", "3l", "2j", "2e", "3|", "/o<CR>", "?e<CR>", "n", "N", "*", "#"]
OBJECTS = ["iw", "aw", "iW", "aW", "ip", "ap", "is", "as", "i(", "a(", "i\"", "a\"", "i{", "a{", "i[", "a[", "it", "at", "2aw", "2iw"]
OPS = ["d", "c", "y", ">", "<", "g~", "gU", "gu", "gq"]
SIMPLE = ["x", "X", "p", "P", "J", "gJ", "~", "D", "Y", "u", "<C-r>", ".", "2.", "ra", "3x", "dd", "yy", "2dd", ">>", "<<", "yyp", "ddP",
          "<C-a>", "<C-x>", "5<C-a>", "gp", "gP", "g~~", "2J", "&", "gv<Esc>", "ma", "`a", "'a", "``", "``", "gi<Esc>"]
TYPED = ["ab", " z", "x<BS>y", "(a)", "q<CR>r", "<Tab>k", "a b<C-w>c", "<C-u>v", "é"]


def random_keys(r):
    out = []
    for _ in range(r.randint(1, 4)):
        k = r.random()
        if k < 0.25:
            out.append(r.choice(MOTIONS))
        elif k < 0.55:
            op = r.choice(OPS if r.random() < 0.6 else ["d", "c", "y"])
            if op in ("g~", "gU", "gu"):  # an empty range changes a character, or the line: not copied
                out.append(op + r.choice(["w", "e", "iw", "aw", "$", "ip", "2j", "l", "fa", "%", "i(", "is"]))
                continue
            out.append(op + r.choice(OBJECTS if r.random() < 0.4 else MOTIONS) + (r.choice(TYPED) + "<Esc>" if op == "c" else ""))
        elif k < 0.75:
            out.append(r.choice(SIMPLE))
        elif k < 0.85:
            out.append(r.choice(["i", "a", "I", "A", "o", "O", "3i", "2o", "s", "S", "C", "R"]) + r.choice(TYPED) + "<Esc>")
        elif k < 0.97:
            v = r.choice(["v", "V", "<C-v>"])
            what = r.choice(["d", "y", "c" + r.choice(TYPED) + "<Esc>", ">", "<", "~", "U", "u", "J", "rz", "p", "ox", "Ox", "$d", "I" + "ab<Esc>", "$A" + "ab<Esc>", "D", "Y", "X"])
            if v != "<C-v>" and what[:1] in "I$":
                what = "d"
            out.append(v + r.choice(MOTIONS + OBJECTS) + what)
        else:
            out.append(r.choice([":s/a/b/<CR>", ":%s/e/<lt>&>/g<CR>", ":2,3d<CR>", ":g/a/s/a/A/<CR>", ":2m0<CR>", ":1t$<CR>", ":%j<CR>", ":2,3><CR>", ":sort<CR>"]))
    return "".join(out)


def random_text(r):
    t = r.choice(TEXTS)
    at = [m.start() for m in re.finditer(r"(?<!\\)[^\\]", t)]
    at = r.choice([i for i in at if i == 0 or t[i - 1] != "\\"])
    return t[:at] + r"\c" + t[at:]


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--random", type=int, default=0)
    p.add_argument("--seed", type=int, default=1)
    a = p.parse_args()
    if a.random:
        r = random.Random(a.seed)
        print("\n".join(play([(random_text(r), random_keys(r)) for _ in range(a.random)])))
        return
    lines = CASES.read_text().splitlines()
    cases = [(i, l.split("\t")) for i, l in enumerate(lines) if l and not l.startswith("#")]
    played = play([(f[0], f[1]) for _, f in cases])
    if len(played) != len(cases):
        sys.exit(1)
    for (i, _), new in zip(cases, played):
        lines[i] = new
    CASES.write_text("\n".join(lines) + "\n")


main()

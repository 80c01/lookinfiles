#!/usr/bin/env python3
"""Ratchet on the unsafe Rust of the program (run by `make check`).

Counts, in each .rs file of rust/ (comments and string literals left out):

  unsafe      the keyword unsafe (blocks, functions, impls, extern blocks)
  raw_ptr     raw pointer types (*mut T, *const T)
  extern_fn   functions with the C ABI (extern "C" fn: callbacks, exports)
  static_mut  static mut items
  main_cell   statics in a MainThreadCell (static mut by another name)
  transmute   calls of transmute

and compares them with tools/unsafe_baseline.tsv. A count above its line
fails: unsafe code does not grow. A count below it fails too, so that a
gain is locked in: run `make unsafe-baseline` and commit the new file.

  unsafe_ratchet.py            check against the baseline
  unsafe_ratchet.py update     rewrite the baseline from the tree
  unsafe_ratchet.py summary    totals by directory of rust/lookin/src
"""
import os
import re
import sys

ROOT = os.path.normpath(os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
RUST = os.path.join(ROOT, "rust")
BASELINE = os.path.join(ROOT, "tools", "unsafe_baseline.tsv")
METRICS = ("unsafe", "raw_ptr", "extern_fn", "static_mut", "main_cell", "transmute")
PATTERNS = {
    "unsafe": re.compile(r"\bunsafe\b"),
    "raw_ptr": re.compile(r"\*\s*(?:mut|const)\b"),
    "extern_fn": re.compile(r"\bextern\s+\"C\"\s+fn\b"),
    "static_mut": re.compile(r"(?<!')\bstatic\s+mut\b"),
    "main_cell": re.compile(r"\bstatic\s+\w+\s*:\s*(?:[\w:]+::)?MainThreadCell\b"),
    "transmute": re.compile(r"\btransmute\b"),
}
SKIP_DIRS = {"target", "vendor"}


def strip(src):
    """The code without its comments and the contents of its string and char
    literals (the ABI string of extern "C" is kept, the only one counted)."""
    out = []
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
        elif src.startswith("/*", i):
            depth, i = 1, i + 2
            while i < n and depth:
                if src.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif src.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    if src[i] == "\n":
                        out.append("\n")
                    i += 1
        elif c in "rb" and re.match(r"(?:br|r)#*\"", src[i:i + 260]) and not (i and (src[i - 1].isalnum() or src[i - 1] == "_")):
            m = re.match(r"(?:br|r)(#*)\"", src[i:])
            end = "\"" + m.group(1)
            j = src.find(end, i + m.end())
            j = n if j < 0 else j + len(end)
            out.append("\"\"" + "\n" * src.count("\n", i, j))
            i = j
        elif c == "\"" or (c == "b" and src.startswith("b\"", i) and not (i and (src[i - 1].isalnum() or src[i - 1] == "_"))):
            start = i
            i += 2 if c == "b" else 1
            while i < n and src[i] != "\"":
                i += 2 if src[i] == "\\" else 1
            i += 1
            lit = src[start:i]
            out.append("\"C\"" if lit == "\"C\"" else "\"\"" + "\n" * lit.count("\n"))
        elif c == "'":
            # a char literal ('a', '\n', '\u{..}'), not a lifetime ('a)
            m = re.match(r"'(?:\\(?:u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)|[^\\'])'", src[i:])
            if m:
                out.append("' '")
                i += m.end()
            else:
                out.append(c)
                i += 1
        else:
            out.append(c)
            i += 1
    return "".join(out)


def count_file(path):
    with open(path, encoding="utf-8") as f:
        code = strip(f.read())
    return tuple(len(PATTERNS[m].findall(code)) for m in METRICS)


def scan():
    counts = {}
    for d, dirs, files in os.walk(RUST):
        dirs[:] = sorted(x for x in dirs if x not in SKIP_DIRS)
        for name in files:
            if name.endswith(".rs"):
                path = os.path.join(d, name)
                c = count_file(path)
                if any(c):
                    counts[os.path.relpath(path, ROOT)] = c
    return counts


def load():
    base = {}
    with open(BASELINE, encoding="utf-8") as f:
        for line in f:
            if line.startswith("#") or not line.strip():
                continue
            parts = line.rstrip("\n").split("\t")
            base[parts[0]] = tuple(int(x) for x in parts[1:])
    return base


def write(counts):
    with open(BASELINE, "w", encoding="utf-8") as f:
        f.write("# Unsafe Rust per file (tools/unsafe_ratchet.py): counts only go down.\n")
        f.write("# file\t" + "\t".join(METRICS) + "\n")
        f.write("# total\t" + "\t".join(str(sum(c[k] for c in counts.values())) for k in range(len(METRICS))) + "\n")
        for path in sorted(counts):
            f.write(path + "\t" + "\t".join(map(str, counts[path])) + "\n")


def totals(counts, prefix=""):
    return [sum(c[k] for p, c in counts.items() if p.startswith(prefix)) for k in range(len(METRICS))]


def check():
    if not os.path.exists(BASELINE):
        print("unsafe: no tools/unsafe_baseline.tsv; run make unsafe-baseline")
        return 1
    base, now = load(), scan()
    zero = (0,) * len(METRICS)
    up, down = [], []
    for path in sorted(set(base) | set(now)):
        b, c = base.get(path, zero), now.get(path, zero)
        for k, m in enumerate(METRICS):
            if c[k] > b[k]:
                up.append(f"unsafe: {path}: {m} {b[k]} -> {c[k]} (unsafe code does not grow; docs/rust.md)")
            elif c[k] < b[k]:
                down.append(f"{path}: {m} {b[k]} -> {c[k]}")
    for line in up:
        print(line)
    if down and not up:
        print("unsafe: less unsafe code than tools/unsafe_baseline.tsv records:")
        for line in down[:20]:
            print("  " + line)
        if len(down) > 20:
            print(f"  ... and {len(down) - 20} more")
        print("unsafe: run make unsafe-baseline and commit tools/unsafe_baseline.tsv to lock the gain in")
    if up or down:
        return 1
    t = totals(now)
    print("Unsafe ratchet OK (" + ", ".join(f"{m} {v}" for m, v in zip(METRICS, t)) + ").")
    return 0


def summary():
    now = scan()
    src = "rust/lookin/src/"
    dirs = sorted({p[len(src):].split("/")[0] for p in now if p.startswith(src) and "/" in p[len(src):]})
    print("%-28s" % "directory" + "".join("%11s" % m for m in METRICS))
    for d in dirs:
        print("%-28s" % (src + d) + "".join("%11d" % v for v in totals(now, src + d + "/")))
    for p in ("rust/lookin/src/", "rust/lookin/tests/", "rust/"):
        print("%-28s" % (p + " (all)") + "".join("%11d" % v for v in totals(now, p)))
    return 0


def main(argv):
    cmd = argv[1] if len(argv) > 1 else "check"
    if cmd == "update":
        write(scan())
        print("tools/unsafe_baseline.tsv updated.")
        return 0
    if cmd == "summary":
        return summary()
    if cmd == "check":
        return check()
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))

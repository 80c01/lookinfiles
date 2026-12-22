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
  unsafe_ratchet.py progress   rewrite docs/unsafe-progress.md (update does it too)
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
PROGRESS = os.path.join(ROOT, "docs", "unsafe-progress.md")
# The baseline the reduction started from (2026-12-18, after the static mut)
START_REV = "3307512e"
# Step 3: the foundation modules (tools/check_deps.py RULES) that parse files
PARSER_DIRS = ("formats", "office", "markup", "mail", "org")
# Step 4: the layer 1 modules (docs/architecture.md, "1. Foundation"), from
# the state at the end of step 3
STEP4_REV = "19b7d485"
# Step 5: the modules above layer 1 (features, chrome, entry point: widgets
# through gtk4-rs), from the state once the crates were in
STEP5_REV = "7f5f966a"
# Step 6: the raw AppData, VirtualLayout and EditorTab in rust/lookin/src,
# counted at d31e6971 (2026-12-20) when step 6 started
STEP6_PATTERNS = {
    "`*mut AppData`": r"\*mut AppData\b",
    "`(*app).` dereferences": r"\(\*(?:app|a)\)\.",
    "`*mut EditorTab`": r"\*mut EditorTab\b",
    "`*mut VirtualLayout`": r"\*mut VirtualLayout\b",
    "unchecked accessors (`app_ref`, `app_mut`, `tab_ref`, `app_data*`)":
        r"\b(?:app_ref|app_mut|tab_ref|app_data|app_data_mut)\(",
}
# The phases of step 6 and their status, shown in the progress file (set
# by hand when a phase starts or ends)
STEP6_PHASES = [
    ("6.0", "foundations: constructors, app_slots, test builders", "done"),
    ("6.1", "module state moved from AppData fields into Ext", "done"),
    ("6.1z", "fields emptied by 6.1 removed", "done"),
    ("6.2a", "scalar fields to Cell", "done"),
    ("6.2b", "string fields to Bytes", "done"),
    ("6.2c", "widget and GObject fields to Slot / Held", "running"),
    ("6.2e", "page lists to PageList, expanded paths to a set", "to do"),
    ("6.2d", "tabs owned by Rc, Weak links", "to do"),
    ("6.3", "safe module bodies (3 agents in parallel)", "to do"),
    ("6.4", "public signatures take references", "to do"),
    ("6.5", "cleanup of the bridges, docs", "not approved yet"),
]

STEP6_START = {"`*mut AppData`": 1968, "`(*app).` dereferences": 1041, "`*mut EditorTab`": 673,
               "`*mut VirtualLayout`": 73,
               "unchecked accessors (`app_ref`, `app_mut`, `tab_ref`, `app_data*`)": 252}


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


def load_rev(rev):
    import subprocess
    text = subprocess.run(["git", "-C", ROOT, "show", rev + ":tools/unsafe_baseline.tsv"],
                          capture_output=True, text=True, check=True).stdout
    base = {}
    for line in text.splitlines():
        if line.startswith("#") or not line.strip():
            continue
        parts = line.split("\t")
        base[parts[0]] = tuple(int(x) for x in parts[1:])
    return base


def parser_modules():
    sys.path.insert(0, os.path.join(ROOT, "tools"))
    import check_deps
    out = []
    for d in PARSER_DIRS:
        for f in sorted(os.listdir(os.path.join(ROOT, "rust", "lookin", "src", d))):
            if f.endswith(".rs") and f[:-3] in check_deps.RULES:
                out.append(f"rust/lookin/src/{d}/{f}")
    return out


def layer1_modules():
    """The files of the modules listed under "1. Foundation" of
    docs/architecture.md"""
    names, on = [], False
    with open(os.path.join(ROOT, "docs", "architecture.md"), encoding="utf-8") as f:
        for line in f:
            if line.startswith("**1. Foundation"):
                on = True
            elif line.startswith("**2. "):
                break
            elif on:
                m = re.match(r"- `([a-z0-9_]+)`", line)
                if m:
                    names.append(m.group(1))
    files = {}
    for root, _, fs in os.walk(os.path.join(ROOT, "rust", "lookin", "src")):
        for f in fs:
            if f.endswith(".rs"):
                files.setdefault(f[:-3], []).append(os.path.relpath(os.path.join(root, f), ROOT))
    return sorted(p for n in set(names) for p in files.get(n, []))


def step5_modules():
    """The modules of rust/lookin/src/<dir>/ that are neither layer 1 nor
    file parsers (the files of the crate root are its FFI glue)"""
    done = set(layer1_modules()) | set(parser_modules())
    out = []
    src = os.path.join(ROOT, "rust", "lookin", "src")
    for d in sorted(os.listdir(src)):
        if not os.path.isdir(os.path.join(src, d)):
            continue
        for root, _, fs in os.walk(os.path.join(src, d)):
            for f in fs:
                p = os.path.relpath(os.path.join(root, f), ROOT)
                if f.endswith(".rs") and p not in done:
                    out.append(p)
    return sorted(out)


def pct(done, total):
    return 100.0 if total == 0 else 100.0 * done / total


def progress():
    start, now = load_rev(START_REV), load()
    zero = (0,) * len(METRICS)
    U, R, C = METRICS.index("unsafe"), METRICS.index("raw_ptr"), METRICS.index("main_cell")
    lines = ["# Unsafe reduction: progress", "",
             "Generated by `tools/unsafe_ratchet.py progress` (run by `make unsafe-baseline`):",
             "do not edit. The plan and the rules: [rust.md](rust.md#unsafe-code).", ""]
    # Whole program
    t0 = [sum(c[k] for c in start.values()) for k in range(len(METRICS))]
    t1 = [sum(c[k] for c in now.values()) for k in range(len(METRICS))]
    lines += ["## Whole code (rust/)", "", "| | start | now | change |", "|---|---:|---:|---:|"]
    for k, m in enumerate(METRICS):
        lines.append(f"| {m} | {t0[k]} | {t1[k]} | {t1[k] - t0[k]:+d} |")
    # Step 2b
    cells = sorted(p for p, c in start.items() if c[C])
    left = [p for p in cells if now.get(p, zero)[C]]
    lines += ["", f"## Step 2b: MainThreadCell statics: {pct(len(cells) - len(left), len(cells)):.0f} %", "",
              f"{len(cells) - len(left)} of {len(cells)} modules done.", "", "| module | left |", "|---|---:|"]
    for p in cells:
        n = now.get(p, zero)[C]
        lines.append(f"| {os.path.basename(p)} | {'done' if n == 0 else n} |")
    # Step 3
    mods = parser_modules()
    w0 = sum(start.get(p, zero)[U] + start.get(p, zero)[R] for p in mods)
    w1 = sum(now.get(p, zero)[U] + now.get(p, zero)[R] for p in mods)
    safe = [p for p in mods if now.get(p, zero)[U] == 0 and now.get(p, zero)[R] == 0]
    lines += ["", f"## Step 3: file parsers: {pct(w0 - w1, w0):.1f} %", "",
              f"Progress = the share of `unsafe` + raw pointers gone from the {len(mods)} parser modules "
              f"({w0} at the start, {w1} now). {len(safe)} modules are fully safe "
              "(no `unsafe`, no raw pointer: `#![forbid(unsafe_code)]`).", "",
              "| module | unsafe start | unsafe now | raw ptr start | raw ptr now | |", "|---|---:|---:|---:|---:|---|"]
    for p in mods:
        a, b = start.get(p, zero), now.get(p, zero)
        mark = "safe" if p in safe else ("" if (b[U], b[R]) == (a[U], a[R]) else "in progress")
        lines.append(f"| {p[len('rust/lookin/src/'):]} | {a[U]} | {b[U]} | {a[R]} | {b[R]} | {mark} |")
    # Step 4
    s4 = load_rev(STEP4_REV)
    mods = layer1_modules()
    w0 = sum(s4.get(p, zero)[U] + s4.get(p, zero)[R] for p in mods)
    w1 = sum(now.get(p, zero)[U] + now.get(p, zero)[R] for p in mods)
    safe = [p for p in mods if now.get(p, zero)[U] == 0 and now.get(p, zero)[R] == 0]
    lines += ["", f"## Step 4: layer 1 (foundation): {pct(w0 - w1, w0):.1f} %", "",
              f"Progress = the share of `unsafe` + raw pointers gone from the {len(mods)} modules of layer 1 "
              f"(docs/architecture.md) since the end of step 3 ({w0} then, {w1} now). {len(safe)} modules "
              "are fully safe. A module that calls a C library keeps its calls in a few private, "
              "commented wrappers: it counts as done when its public API is safe.", "",
              "| module | unsafe start | unsafe now | raw ptr start | raw ptr now | |", "|---|---:|---:|---:|---:|---|"]
    for p in mods:
        a, b = s4.get(p, zero), now.get(p, zero)
        mark = "safe" if p in safe else ("" if (b[U], b[R]) == (a[U], a[R]) else "in progress")
        lines.append(f"| {p[len('rust/lookin/src/'):]} | {a[U]} | {b[U]} | {a[R]} | {b[R]} | {mark} |")
    # Step 5
    s5 = load_rev(STEP5_REV)
    mods = step5_modules()
    w0 = sum(s5.get(p, zero)[U] + s5.get(p, zero)[R] for p in mods)
    w1 = sum(now.get(p, zero)[U] + now.get(p, zero)[R] for p in mods)
    safe = [p for p in mods if now.get(p, zero)[U] == 0 and now.get(p, zero)[R] == 0]
    lines += ["", f"## Step 5: widgets and features (layers 2 to 5): {pct(w0 - w1, w0):.1f} %", "",
              f"Progress = the share of `unsafe` + raw pointers gone from the {len(mods)} modules above layer 1 "
              f"since the crates of step 5 came in ({w0} then, {w1} now). {len(safe)} modules are fully safe.", "",
              "| directory | modules | safe | unsafe + raw ptr start | now |", "|---|---:|---:|---:|---:|"]
    dirs = {}
    for p in mods:
        d = p.split("/")[3]
        e = dirs.setdefault(d, [0, 0, 0, 0])
        e[0] += 1
        e[1] += p in safe
        e[2] += s5.get(p, zero)[U] + s5.get(p, zero)[R]
        e[3] += now.get(p, zero)[U] + now.get(p, zero)[R]
    for d, (n, sf, a, b) in sorted(dirs.items()):
        lines.append(f"| {d}/ | {n} | {sf} | {a} | {b} |")
    # Step 6
    import glob
    import re
    now6 = dict.fromkeys(STEP6_PATTERNS, 0)
    for path in glob.glob("rust/lookin/src/**/*.rs", recursive=True):
        with open(path, encoding="utf-8") as f:
            code = strip(f.read())
        for k, rx in STEP6_PATTERNS.items():
            now6[k] += len(re.findall(rx, code))
    a6, b6 = sum(STEP6_START.values()), sum(now6.values())
    lines += ["", f"## Step 6: AppData and tabs owned by Rust: {pct(a6 - b6, a6):.1f} %", "",
              f"Progress = the share gone of the raw application data in rust/lookin/src: pointers to "
              f"AppData, VirtualLayout and EditorTab, their dereferences and the unchecked accessors "
              f"({a6} when step 6 started, {b6} now).", "",
              "| what | start | now |", "|---|---:|---:|"]
    for k in STEP6_PATTERNS:
        lines.append(f"| {k} | {STEP6_START[k]} | {now6[k]} |")
    lines += ["", "Phases (the percentage moves mostly with 6.3 and 6.4):", "",
              "| phase | what | status |", "|---|---|---|"]
    for phase, what, status in STEP6_PHASES:
        lines.append(f"| {phase} | {what} | {status} |")
    with open(PROGRESS, "w", encoding="utf-8") as f:
        f.write("\n".join(lines) + "\n")
    return 0


def main(argv):
    cmd = argv[1] if len(argv) > 1 else "check"
    if cmd == "update":
        write(scan())
        print("tools/unsafe_baseline.tsv updated.")
        return progress()
    if cmd == "progress":
        return progress()
    if cmd == "summary":
        return summary()
    if cmd == "check":
        return check()
    print(__doc__)
    return 2


if __name__ == "__main__":
    sys.exit(main(sys.argv))

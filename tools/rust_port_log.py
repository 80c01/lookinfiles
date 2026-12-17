#!/usr/bin/env python3
"""Record a ported module in docs/rust-port-status.md, in the commit of the port.

- "N modules are ported" goes up by one; the lines of Rust and the C modules
  and lines left are counted again;
- the Log row of the module ported before (its commit still "—") gets that
  commit's hash; the new module's row goes after it, its commit "—" until
  the next port fills it;
- the module's replay command goes after the previous module's in
  "Replaying the differential tests";
- the "At a glance" block is generated again (tools/rust_port_progress.py).

usage: tools/rust_port_log.py <module> <prev module> <log text> <replay command>
Run from anywhere; the page is that of the repository.
"""
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
DOC = os.path.join(ROOT, "docs", "rust-port-status.md")


def sh(cmd):
    return subprocess.run(cmd, shell=True, cwd=ROOT, capture_output=True, text=True).stdout.strip()


def main():
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    module, prev, log, replay = sys.argv[1:]
    t = open(DOC, encoding="utf-8").read()
    rust = int(sh("cat rust/lookin/src/*/*.rs | wc -l"))
    n_c = int(sh("ls src/*/*.c src/*.c 2>/dev/null | wc -l"))
    lines_c = int(sh("cat src/*/*.c src/*.c 2>/dev/null | wc -l"))
    prev_hash = sh(f"git log --format=%h -1 --grep='^Port {prev} to Rust$'")[:8]
    if not prev_hash:
        sys.exit(f"no commit 'Port {prev} to Rust'")
    t, n = re.subn(r"- (\d+) modules are ported", lambda x: f"- {int(x.group(1)) + 1} modules are ported", t, count=1)
    assert n == 1, "the count of modules ported"
    t, n = re.subn(r"[\d,]+ lines of Rust; \d+ C modules are left\n  \([\d,]+ lines\)",
                   f"{rust:,} lines of Rust; {n_c} C modules are left\n  ({lines_c:,} lines)", t, count=1)
    assert n == 1, "the lines of Rust and of C"
    row = f"\n| {prev} | — | "
    assert t.count(row) == 1, f"one Log row of {prev} with its commit '—'"
    t = t.replace(row, f"\n| {prev} | {prev_hash} | ")
    i = t.index(f"\n| {prev} | {prev_hash} | ") + 1
    j = t.index("\n", i)
    t = t[:j + 1] + f"| {module} | — | {log} |\n" + t[j + 1:]
    i = t.index(f"\n| {prev} | `")
    i = t.index("\n", i + 1)
    t = t[:i + 1] + f"| {module} | {replay} |\n" + t[i + 1:]
    open(DOC, "w", encoding="utf-8").write(t)
    subprocess.run([sys.executable, os.path.join(ROOT, "tools", "rust_port_progress.py")], cwd=ROOT, check=True)
    print(f"{prev} {prev_hash}; {rust:,} lines of Rust; {n_c} C modules ({lines_c:,} lines) left")


if __name__ == "__main__":
    main()

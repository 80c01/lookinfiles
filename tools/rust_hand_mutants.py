#!/usr/bin/env python3
"""Hand mutants of a module, caught (or not) by its unit test.

Each mutant is one replacement in a file of the working tree; the unit test
is rebuilt and run, and must fail. The file is put back after each mutant
(and the build made again from it at the end), whatever happens.

usage: tools/rust_hand_mutants.py --build DIR <test> < mutants.py

<test>: a suite of the unit test binary (rust/lookin/tests/unit, e.g.
local_machine), run by `make unit T=<suite>`.

mutants.py: a Python list of (name, file under the repository, old, new);
`old` must occur once in the file.
"""
import argparse
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def relink(path):
    """A C file goes into liblookin_c.a, which cargo does not watch: touch
    the unit binary's root so that it links again with the changed archive"""
    if path.endswith(".c"):
        os.utime(os.path.join(ROOT, "rust", "lookin", "tests", "unit", "main.rs"))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--build", required=True, help="the build directory (BUILD_DIR), built")
    ap.add_argument("test")
    a = ap.parse_args()
    build = os.path.abspath(a.build)
    jobs = f"-j{os.cpu_count() or 4}"
    mutants = eval(sys.stdin.read())
    for name, path, old, _ in mutants:
        if open(os.path.join(ROOT, path)).read().count(old) != 1:
            sys.exit(f"{name}: the text to replace is not once in {path}")
    # make unit builds the suite, then runs it
    run = ["make", "-s", jobs, "BUILD_DIR=" + build, "unit", "T=" + a.test]
    # The unmutated suite must pass, or every verdict would read CAUGHT
    if subprocess.run(["timeout", "600"] + run, cwd=ROOT, capture_output=True).returncode != 0:
        sys.exit(f"{a.test}: fails (or is unknown) without a mutant")
    for name, path, old, new in mutants:
        f = os.path.join(ROOT, path)
        good = open(f).read()
        open(f, "w").write(good.replace(old, new))
        relink(path)
        try:
            r = subprocess.run(["timeout", "600"] + run, cwd=ROOT, capture_output=True, text=True,
                               errors="replace")
            if "could not compile" in r.stderr:
                print(f"{name}: BUILD FAIL {r.stderr[-300:]}", flush=True)
                continue
            failed = [line for line in r.stdout.splitlines() + r.stderr.splitlines()
                      if line.startswith("not ok") or line.startswith("FAILED:")]
            verdict = "CAUGHT" if r.returncode != 0 else "not caught"
            print(f"{name}: {verdict} {failed[0][:120] if failed else ''}", flush=True)
        finally:
            open(f, "w").write(good)
            relink(path)


if __name__ == "__main__":
    main()

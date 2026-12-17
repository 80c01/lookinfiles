#!/usr/bin/env python3
"""Hand mutants of a Rust port, caught (or not) by its unit test.

Each mutant is one replacement in a file of the working tree; the unit test
is rebuilt and run, and must fail. The file is put back after each mutant
(and the build made again from it at the end), whatever happens.

usage: tools/rust_hand_mutants.py --build DIR <test name, e.g. test_panels> < mutants.py

mutants.py: a Python list of (name, file under the repository, old, new);
`old` must occur once in the file. The test runs under xvfb-run when it is
one of DISPLAY_TESTS (it may need a display).
"""
import argparse
import os
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--build", required=True, help="the build directory (BUILD_DIR), built")
    ap.add_argument("test")
    a = ap.parse_args()
    build = os.path.abspath(a.build)
    target = os.path.join(build, "tests", a.test)
    mk = ["make", "-s", f"-j{os.cpu_count() or 4}", "BUILD_DIR=" + build, target]
    mutants = eval(sys.stdin.read())
    for name, path, old, _ in mutants:
        if open(os.path.join(ROOT, path)).read().count(old) != 1:
            sys.exit(f"{name}: the text to replace is not once in {path}")
    run = ["xvfb-run", "-a", target] if os.environ.get("DISPLAY") is None else [target]
    try:
        for name, path, old, new in mutants:
            f = os.path.join(ROOT, path)
            good = open(f).read()
            open(f, "w").write(good.replace(old, new))
            try:
                r = subprocess.run(mk, cwd=ROOT, capture_output=True, text=True)
                if r.returncode != 0:
                    print(f"{name}: BUILD FAIL {r.stderr[-300:]}", flush=True)
                    continue
                r = subprocess.run(["timeout", "600"] + run, cwd=ROOT, capture_output=True, text=True,
                                   errors="replace")
                failed = [line for line in r.stdout.splitlines() if line.startswith("not ok")]
                verdict = "CAUGHT" if r.returncode != 0 else "not caught"
                print(f"{name}: {verdict} {failed[0][:120] if failed else ''}", flush=True)
            finally:
                open(f, "w").write(good)
    finally:
        subprocess.run(mk, cwd=ROOT, capture_output=True)


if __name__ == "__main__":
    main()

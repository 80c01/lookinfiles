#!/usr/bin/env python3
"""Drop C unit tests ported to the unit test binary (rust/lookin/tests/unit).

usage: tools/drop_c_test.py <module>...   (module: path_kind for tests/test_path_kind.c)

For each module: deletes tests/test_<module>.c (git rm) and takes the test
out of the Makefile: the TESTS list, its TEST_DEPS_ / TEST_WRAP_ variables
(continuation lines included) and DISPLAY_TESTS. A test helper of tests/
(a .h) that no C test includes any more is reported, not deleted.
"""
import os
import re
import subprocess
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def drop(make, name):
    test = "test_" + name
    lines = make.split("\n")
    out = []
    i = 0
    found = False
    while i < len(lines):
        line = lines[i]
        # TEST_DEPS_test_x = ... / TEST_WRAP_test_x = ... and their continuations
        if re.match(rf"^TEST_(DEPS|WRAP)_{test}\s*[+:]?=", line):
            found = True
            while lines[i].endswith("\\"):
                i += 1
            i += 1
            continue
        out.append(line)
        i += 1
    make = "\n".join(out)
    # TESTS = ... (one line, maybe several TESTS += lines)
    def tests_line(m):
        words = m.group(2).split(" ")
        return m.group(1) + " ".join(w for w in words if w != test)
    make, n = re.subn(rf"^(TESTS \+?= )(.*\b{test}\b.*)$", tests_line, make, flags=re.M)
    found = found or n > 0
    # DISPLAY_TESTS: "$(BUILD_DIR)/tests/test_x" among continuation lines
    make, n = re.subn(rf" ?\$\(BUILD_DIR\)/tests/{test}(?=[ \\\n])", "", make)
    found = found or n > 0
    # A continuation line left empty: "\t\\" alone
    make = re.sub(r"\n\t *\\\n", "\n", make)
    return make, found


def main():
    names = sys.argv[1:]
    if not names:
        sys.exit(__doc__)
    path = os.path.join(ROOT, "Makefile")
    make = open(path).read()
    for name in names:
        make, found = drop(make, name)
        if not found:
            print(f"{name}: not in the Makefile")
        c = os.path.join("tests", f"test_{name}.c")
        if os.path.exists(os.path.join(ROOT, c)):
            subprocess.run(["git", "rm", "-q", c], cwd=ROOT, check=True)
        else:
            print(f"{name}: no {c}")
    # DISPLAY_TESTS ending on a continuation with nothing after it
    make = re.sub(r" \\\n\n", "\n\n", make)
    open(path, "w").write(make)
    tests = [f for f in os.listdir(os.path.join(ROOT, "tests")) if f.endswith(".c")]
    for h in sorted(f for f in os.listdir(os.path.join(ROOT, "tests")) if f.endswith(".h")):
        if not any(f'"{h}"' in open(os.path.join(ROOT, "tests", t)).read() for t in tests):
            print(f"tests/{h}: no C test includes it any more (delete it once its Rust side is in support/)")


if __name__ == "__main__":
    main()

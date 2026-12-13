#!/usr/bin/env python3
"""Mutants of a Rust port, caught (or not) by its differential test.

Each mutant is one replacement in a file under rust/; the differential test
(tools/rust_difftest.sh) must then find differences. The mutants run in
parallel lanes: each lane has its own copy of rust/ and its own cargo target
directory, and shares the rest of the main build (the C library, flags) by
symbolic links. The working tree is never changed.

usage: tools/rust_mutants.py --build DIR --work DIR [--lanes N] [--only NAME,NAME...] [--old COMMIT]
           <src/dir/module.c> <tools/rust_diff/diff_module.c> <rounds> <seed> < mutants.py

mutants.py: a Python list of (name, file under the repository, old, new);
`old` must occur once in the file. Environment: EXTRA_OBJS and the others of
tools/rust_difftest.sh are passed on; DIFF_NO_RERUN is set (gtk_side.h: a
difference found with both sides at once is not run again).
"""
import argparse
import os
import queue
import shutil
import subprocess
import sys
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def make_var(build, name):
    return subprocess.run(["make", "-s", "--no-print-directory", "BUILD_DIR=" + build, "--eval",
                           f"print-x: ; @echo $({name})", "print-x"],
                          cwd=ROOT, capture_output=True, text=True).stdout.strip()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--build", required=True, help="the main build directory (BUILD_DIR), built")
    ap.add_argument("--work", required=True, help="where the lanes live (kept between runs)")
    ap.add_argument("--lanes", type=int, default=3)
    ap.add_argument("--only", type=lambda v: v.split(","), default=[], help="names, comma separated")
    ap.add_argument("--timeout", type=int, default=1800)
    ap.add_argument("--old", default="HEAD", help="the commit with the old C (after the port: <port>~1)")
    ap.add_argument("src")
    ap.add_argument("harness")
    ap.add_argument("rounds")
    ap.add_argument("seed")
    a = ap.parse_args()
    main_build = os.path.abspath(a.build)
    mutants = eval(sys.stdin.read())
    if a.only:
        mutants = [m for m in mutants if m[0] in a.only]
    for name, path, old, _ in mutants:
        if open(os.path.join(ROOT, path)).read().count(old) != 1:
            sys.exit(f"{name}: the text to replace is not once in {path}")
    have, localedir = make_var(main_build, "LOOKIN_HAVE"), make_var(main_build, "LOCALEDIR")
    version = make_var(main_build, "VERSION")  # APP_VERSION of the entry point (app/main_window.rs)
    jobs = max(2, (os.cpu_count() or 4) // a.lanes)
    todo = queue.Queue()
    for m in mutants:
        todo.put(m)
    lock = threading.Lock()

    def say(text):
        with lock:
            print(text, flush=True)

    def setup(k):
        lane = os.path.join(os.path.abspath(a.work), f"lane{k}")
        os.makedirs(os.path.join(lane, "build", "difftest"), exist_ok=True)
        shutil.rmtree(os.path.join(lane, "rust"), ignore_errors=True)
        shutil.copytree(os.path.join(ROOT, "rust"), os.path.join(lane, "rust"), symlinks=True,
                        ignore=shutil.ignore_patterns("target"))
        # rust/lookin/build.rs reads ../../src (palette.h): the repository's, unchanged
        if not os.path.lexists(os.path.join(lane, "src")):
            os.symlink(os.path.join(ROOT, "src"), os.path.join(lane, "src"))
        for e in os.listdir(main_build):
            if e in ("cargo", "difftest"):
                continue
            link = os.path.join(lane, "build", e)
            if not os.path.lexists(link):
                os.symlink(os.path.join(main_build, e), link)
        if not os.path.exists(os.path.join(lane, "build", "cargo")):
            subprocess.run(["cp", "-a", os.path.join(main_build, "cargo"), os.path.join(lane, "build", "cargo")],
                           check=True)
        else:
            # a lane kept from an older run misses the crates built since (a new gtk4
            # feature...): copy what it lacks, or every lane rebuilds them at once
            def copy_missing(src, dst):
                if not os.path.lexists(dst):
                    shutil.copy2(src, dst, follow_symlinks=False)
            shutil.copytree(os.path.join(main_build, "cargo"), os.path.join(lane, "build", "cargo"),
                            symlinks=True, dirs_exist_ok=True, copy_function=copy_missing)
        return lane

    def build(lane):
        env = dict(os.environ, LOOKIN_HAVE=have, LOOKIN_LOCALEDIR=localedir, LOOKIN_VERSION=version)
        return subprocess.run(["cargo", "build", "--locked", "--release", "-j", str(jobs), "--manifest-path",
                               os.path.join(lane, "rust", "Cargo.toml"), "--target-dir",
                               os.path.join(lane, "build", "cargo"), "-p", "lookin"],
                              env=env, capture_output=True, text=True)

    def run_lane(k):
        lane = setup(k)
        r = build(lane)
        if r.returncode != 0:
            say(f"lane {k}: the unchanged copy does not build\n{r.stderr[-600:]}")
            return
        while True:
            try:
                name, path, old, new = todo.get_nowait()
            except queue.Empty:
                return
            f = os.path.join(lane, path)
            good = open(f).read()
            open(f, "w").write(good.replace(old, new))
            try:
                r = build(lane)
                if r.returncode != 0:
                    say(f"{name}: BUILD FAIL {r.stderr[-300:]}")
                    continue
                t0 = time.time()
                env = dict(os.environ, BUILD_DIR=os.path.join(lane, "build"), DIFF_NO_RERUN="1")
                r = subprocess.run(["timeout", str(a.timeout), "sh", "tools/rust_difftest.sh", a.src, a.old,
                                    a.harness, a.rounds, a.seed],
                                   cwd=ROOT, capture_output=True, text=True, errors="replace", env=env)
                last = ([line for line in r.stdout.splitlines() if "rounds," in line] or ["?"])[-1][:150]
                # Caught: differences found; any other failure says nothing
                found = [line for line in r.stdout.splitlines() if "rounds," in line and " 0 differences" not in line]
                verdict = "CAUGHT" if found else ("not caught" if r.returncode == 0 else
                                                  "FAILED " + (r.stdout + r.stderr)[-300:].replace("\n", "|"))
                say(f"{name}: {verdict} ({last}) {time.time() - t0:.0f}s")
            finally:
                open(f, "w").write(good)

    threads = [threading.Thread(target=run_lane, args=(k,)) for k in range(a.lanes)]
    for t in threads:
        t.start()
    for t in threads:
        t.join()


if __name__ == "__main__":
    main()

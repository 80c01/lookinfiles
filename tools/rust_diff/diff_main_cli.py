#!/usr/bin/env python3
"""Differential test of the command line of lookin_main() (the entry point,
src/main.c then rust/lookin/src/app/main_app.rs): the old program and the
new one run on the same random argument vectors without a display, so that
every path before gtk_init() is taken (options, their errors, the usage and
version texts, the size and editor values, the target checks), in English,
French and German. Their exit status, standard output and standard error
are compared (the process id and the time of GTK's "cannot open display"
warning masked). The window itself is diff_main.c's.

usage: diff_main_cli.py <old binary> <new binary> <cases> <seed>
"""
import os
import random
import re
import subprocess
import sys
import tempfile

TOKENS = ["-h", "--help", "-V", "--version", "-n", "--note", "-f", "--fullscreen", "-e", "--editor", "--editor=vim",
          "--editor=", "--editor=Emacs", "-e", "vim", "notepad", "EMACS", "foo", "-s", "--size", "--size=800X600",
          "--size=", "--size=0x5", "10x20", "10 x 20", "0x5", "10x20x", "-3x4", "1920x1080", " 7x8", "7x8 ",
          "10*20", "--", "-", "", "-z", "--zzz", "-ef", "--help=1", "--version2", "-sx", "x\udcffy", "caf\u00e9",
          "Notebook/Title", "a.org", "-n-", "--note=x"]


def run(binary, argv, env, cwd):
    args = [os.fsencode(a) for a in [binary] + argv]  # "\udcff": the byte 0xff, invalid UTF-8
    p = subprocess.run(args, env=env, cwd=cwd, capture_output=True, timeout=60)
    err = re.sub(rb"\(lookinfiles:\d+\)", b"(lookinfiles:PID)", p.stderr)
    err = re.sub(rb"\d\d:\d\d:\d\d\.\d\d\d", b"TIME", err)
    return p.returncode, p.stdout, err


def main():
    if len(sys.argv) != 5:
        sys.exit(__doc__)
    old, new, cases, seed = sys.argv[1], sys.argv[2], int(sys.argv[3]), int(sys.argv[4])
    rnd = random.Random(seed)
    work = tempfile.mkdtemp(prefix="diff-main-cli-")
    os.makedirs(os.path.join(work, "home", ".config"), exist_ok=True)
    os.makedirs(os.path.join(work, "dir"), exist_ok=True)
    with open(os.path.join(work, "file.txt"), "w") as f:
        f.write("text\n")
    paths = ["dir", "file.txt", "missing", "dir/", ".", work, os.path.join(work, "file.txt"), "/dev/null"]
    differences = 0
    for case in range(cases):
        argv = [rnd.choice(TOKENS + paths) for _ in range(rnd.randint(0, 5))]
        lang = rnd.choice(["en", "fr", "de", "C"])
        env = {k: v for k, v in os.environ.items() if k not in ("DISPLAY", "WAYLAND_DISPLAY")}
        env.update(LANGUAGE=lang, LANG="C.UTF-8", HOME=os.path.join(work, "home"),
                   XDG_CONFIG_HOME=os.path.join(work, "home", ".config"))
        a = run(old, argv, env, work)
        b = run(new, argv, env, work)
        if a != b:
            differences += 1
            print(f"case {case} LANGUAGE={lang} argv={argv!r}:\n  old {a!r}\n  new {b!r}")
    subprocess.run(["rm", "-rf", work])
    print(f"{cases} cases, {differences} differences")
    sys.exit(1 if differences else 0)


if __name__ == "__main__":
    main()

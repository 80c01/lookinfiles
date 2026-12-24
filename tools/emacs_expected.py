#!/usr/bin/env python3
"""Play key sequences in GNU Emacs and write down what they give.

The case "compare" of the suite editor_emacs
(rust/lookin/tests/unit/editor/editor_emacs.rs) plays the same keys in the
Emacs mode and compares: Emacs is needed here only, not to run the tests.

  tools/emacs_expected.py                    refresh tests/fixtures/emacs/cases.txt
  tools/emacs_expected.py --random 2000 --seed 7 > /tmp/r.txt
        random sequences of 1 to 4 commands; play them with
        EMACS_CASES=/tmp/r.txt make unit T=editor_emacs
  tools/emacs_expected.py --each 20 > /tmp/r.txt
        each command alone, 20 times

A case is a line of tab separated fields: the text ("\\n" between lines, point
at "\\c"), the keys as Emacs writes them (C-u 2 C-f, SPC, DEL, RET), then what
Emacs gave: the text, the offset of point, that of the mark (- when the region
is not active) and the last kill.
"""
import argparse
import concurrent.futures
import json
import os
import pathlib
import pty
import random
import re
import select
import signal
import sys
import tempfile
import time

CASES = pathlib.Path(__file__).resolve().parent.parent / "tests/fixtures/emacs/cases.txt"

# In a terminal, not --batch: there an error ends Emacs. The set-up is that of
# LookinFiles: 72 columns, spaces, RET does not indent (its view does).
SCRIPT = r'''
(setq inhibit-startup-screen t ring-bell-function 'ignore make-backup-files nil auto-save-default nil
      line-move-visual nil enable-recursive-minibuffers t select-enable-clipboard nil)
(setq-default indent-tabs-mode nil fill-column 72)
;; An error, C-g in a search: the keys left stay
(fset 'discard-input 'ignore)
(setq command-error-function (lambda (&rest _) nil))
(electric-indent-mode -1)
(dolist (c '(upcase-region downcase-region set-goal-column)) (put c 'disabled nil))
(defvar lf-out nil)
(defvar lf-buffer nil)
(defun lf-end () (interactive) (throw 'lf-done nil))
(define-key global-map [f12] 'lf-end)
(define-key isearch-mode-map [f12] 'isearch-abort)
(define-key query-replace-map [f12] 'exit)
(dolist (c (append (json-parse-string (with-temp-buffer (insert-file-contents lf-in) (buffer-string)) :object-type 'alist) nil))
  (setq lf-buffer (generate-new-buffer "case"))
  (switch-to-buffer lf-buffer)
  (text-mode)
  (insert (alist-get 'text c))
  (goto-char (1+ (alist-get 'point c)))
  (buffer-disable-undo) (buffer-enable-undo)
  (setq kill-ring (list "KILL" "old") kill-ring-yank-pointer kill-ring mark-ring nil global-mark-ring nil
        search-ring nil regexp-search-ring nil register-alist nil killed-rectangle nil last-kbd-macro nil
        query-replace-defaults nil last-command nil this-command nil defining-kbd-macro nil
        unread-command-events (append (append (kbd (alist-get 'keys c)) nil) (list 'f12 'f12 'f12)))
  (setq fill-column 72)
  (catch 'lf-done (recursive-edit))
  (setq unread-command-events nil)
  (with-current-buffer lf-buffer
    (push (list :text (buffer-substring-no-properties (point-min) (point-max)) :point (1- (point))
                :mark (if (region-active-p) (1- (mark t)) -1)
                :kill (substring-no-properties (or (car kill-ring) "")))
          lf-out)
    (set-buffer-modified-p nil))
  (kill-buffer lf-buffer))
(let ((coding-system-for-write 'no-conversion))
  (with-temp-file lf-outfile (set-buffer-multibyte nil) (insert (json-serialize (vconcat (nreverse lf-out))))))
(kill-emacs)
'''


def esc(s):
    return s.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n")


def unesc(s):
    return re.sub(r"\\(.)", lambda m: {"t": "\t", "n": "\n", "c": "\0"}.get(m[1], m[1]), s)


def play_some(cases, patience=40):
    """One Emacs for these cases (each starts from nothing); None: it hung"""
    with tempfile.TemporaryDirectory() as d:
        d = pathlib.Path(d)
        (d / "in.json").write_text(json.dumps(cases, ensure_ascii=False))
        (d / "run.el").write_text(f'(setq lf-in "{d}/in.json" lf-outfile "{d}/out.json")\n' + SCRIPT)
        pid, fd = pty.fork()
        if pid == 0:
            os.chdir(d)
            os.environ.update(TERM="vt100", HOME=str(d), LC_ALL="C.UTF-8")
            os.execvp("emacs", ["emacs", "-nw", "-Q", "-l", str(d / "run.el")])
        end = time.monotonic() + patience
        while time.monotonic() < end:
            if select.select([fd], [], [], 0.5)[0]:
                try:
                    if not os.read(fd, 65536):
                        break
                except OSError:  # it ended
                    break
        else:
            os.kill(pid, signal.SIGKILL)
        os.close(fd)
        os.waitpid(pid, 0)
        try:
            return json.loads((d / "out.json").read_text())
        except OSError:
            return None


def play_all(cases):
    out = play_some(cases, 8 + len(cases) * 0.1)
    if out is not None:
        return out
    if len(cases) == 1:
        return [None]
    half = len(cases) // 2
    return play_all(cases[:half]) + play_all(cases[half:])


def play(cases):
    """(text, keys) of each case, as in the file -> its line"""
    data = []
    for text, keys in cases:
        t = unesc(text)
        data.append({"text": t.replace("\0", ""), "point": max(t.find("\0"), 0), "keys": keys})
    parts = [data[i:i + 50] for i in range(0, len(data), 50)]
    with concurrent.futures.ThreadPoolExecutor(12) as pool:
        out = [o for part in pool.map(play_all, parts) for o in part]
    lines = []
    for (text, keys), o in zip(cases, out):
        if o is None:
            print(f"no result from Emacs: {text} {keys}", file=sys.stderr)
            continue
        mark = "-" if o["mark"] < 0 else str(o["mark"])
        lines.append("\t".join([text, keys, esc(o["text"]), str(o["point"]), mark, esc(o["kill"])]))
    return lines


TEXTS = [
    r"one two  three\nfoo(bar, baz) = qux;\n\n    indented line here\nlast one",
    r"int main(void) {\n    if (a[1] == \"x\") {\n        return 0x1f;\n    }\n}\n",
    r"alpha\nbeta gamma\n  delta\nepsilon zeta eta\ntheta",
    r"Une phrase.  Deux phrases !  Trois ?\nÉté à la mer, 42 fois -7.\n\nfin <b>gras</b> fin",
    r"a b c d\ne f g h\ni j k l",
    r"x",
    r"def f(self, *args):\n    \"\"\"Doc. More.\"\"\"\n    x = {'k': [1, 2]}  \n\n\n    return self.a_b(x)\n",
    r"L'été (très chaud).  Il fait 30 °C !\nDon't stop...  Ok?  \n  \nZoo\nabc\nZoo\n\n\n",
]
MOVES = ["C-f", "C-b", "C-n", "C-p", "M-f", "M-b", "C-a", "C-e", "M-m", "M-<", "M->", "M-a", "M-e", "M-{", "M-}", "C-M-f", "C-M-b",
         "C-M-u", "C-M-d", "M-g g 2 RET", "C-u 3 C-f", "C-u 2 C-n", "C-u 2 M-f", "C-u - 2 M-f", "C-u C-b", "C-u 2 C-a", "C-u 2 C-e"]
EDITS = ["C-d", "DEL", "M-d", "M-DEL", "C-k", "C-k C-k", "C-k C-y", "M-k", "M-z e", "C-y", "C-y M-y", "C-u 2 C-d", "C-u 2 M-d",
         "C-u 2 C-k", "C-u 0 C-k", "C-u - 1 C-k", "C-o", "C-j", "RET", "C-t", "M-t", "C-x C-t", "M-^", "M-\\", "M-SPC", "C-x C-o", "M-u", "M-l",
         "M-c", "C-u - 1 M-c", "C-u 3 x", "a b", "( a )", "é", "C-/", "C-x u", "M-q", "M-d M-d C-y", "M-d C-f M-d C-y M-y"]
REGIONS = ["C-w", "M-w", "M-w C-y", "DEL", "C-x C-u", "C-x C-l", "C-x C-x", "C-g", "x", "C-w C-y", "C-u 2 C-x TAB", "M-x s o r t - l i n e s RET",
           "M-x r e v e r s e - r e g i o n RET", "M-x d e l e t e - d u p l i c a t e - l i n e s RET", "M-% e RET x RET !",
           "C-x r k", "C-x r d", "C-x r c", "C-x r o", "C-x r t Z RET", "C-x r N", "C-x r k C-x r y", "C-x r M-w M-> C-x r y",
           "C-x r s q C-e C-x r i q", "C-x r r q M-> C-x r i q", ""]
MARKS = ["C-SPC", "C-x h", "M-h", "C-M-SPC", "C-x SPC"]
# Not here: keyboard macros. Emacs reads the keys waiting before those of the macro
OTHERS = ["C-s e RET", "C-s e C-s RET", "C-r a RET", "C-r a C-r RET", "C-s a C-w RET", "C-s e C-s C-r RET", "C-s e C-g", "C-s z z RET",
          "C-s a C-f", "C-M-s [ a e ] + RET", "C-M-s ^ . C-s RET", "C-M-r \\ < f RET", "M-% a RET o o RET y n !", "M-% e RET RET y q",
          "C-M-% \\ ( . \\ ) e RET \\ 1 _ RET !", "C-M-% ^ RET > RET !", "M-x d e l e t e - t r a i l i n g - w h i t e s p a c e RET",
          "C-x r SPC p M-> C-x r j p", "C-SPC M-> C-u C-SPC"]


def units():
    region = [f"{m} {go} {what}".strip() for m in MARKS for go in ("M-f", "C-n C-f") for what in REGIONS]
    return MOVES + EDITS + region + OTHERS


def random_keys(r):
    out = []
    for _ in range(r.randint(1, 4)):
        k = r.random()
        if k < 0.35:
            out.append(r.choice(MOVES))
        elif k < 0.7:
            out.append(r.choice(EDITS))
        elif k < 0.88:
            out.append(f"{r.choice(MARKS)} {r.choice(MOVES)} {r.choice(REGIONS)}".strip())
        else:
            out.append(r.choice(OTHERS))
    return " ".join(out)


def random_text(r):
    t = unesc(r.choice(TEXTS))
    at = r.randrange(len(t) + 1)
    return esc(t[:at]) + r"\c" + esc(t[at:])


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("--random", type=int, default=0)
    p.add_argument("--each", type=int, default=0)
    p.add_argument("--seed", type=int, default=1)
    a = p.parse_args()
    r = random.Random(a.seed)
    if a.random:
        print("\n".join(play([(random_text(r), random_keys(r)) for _ in range(a.random)])))
        return
    if a.each:
        print("\n".join(play([(random_text(r), u) for u in units() for _ in range(a.each)])))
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

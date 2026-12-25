//! The commands of the Emacs mode that move and edit, by name (M-x) and by
//! key, with the numeric argument of C-u.
#![forbid(unsafe_code)]

use crate::core::app_types::Tab;
use crate::editor::editor_defs::tab_buffer;
use crate::editor::editor_emacs_base::*;
use crate::editor::editor_emacs_edit::*;
use crate::editor::editor_emacs_kill::{copy_region, kill, kill_region, yank, yank_pop};
use crate::editor::editor_emacs_move::*;
use crate::editor::editor_emacs_rect::{self as rect, Cut};
use crate::editor::editor_emacs_rect_mode::{rectangle_exchange, rectangle_toggle};
use crate::editor::editor_emacs_shell::{ask_command, ask_region};
use crate::editor::editor_modes::{CASE_CAPITALIZE, CASE_LOWER, CASE_UPPER};
use crate::glib::{FALSE, TRUE};
use gtk4::gdk::ffi as gdk;
use gtk4::prelude::*;
use gtk4::{MovementStep, TextIter};
use std::ffi::{c_int, c_uint};
use std::rc::Rc;

/// The numeric argument (None: there is none)
type Arg = Option<c_int>;

struct Command {
    name: &'static str,
    keys: &'static [&'static str],
    run: fn(&Tab, Arg),
}

const fn command(name: &'static str, keys: &'static [&'static str], run: fn(&Tab, Arg)) -> Command {
    Command { name, keys, run }
}

fn n(arg: Arg) -> c_int {
    arg.unwrap_or(1)
}

/// Kill from point to where n moves go
fn kill_to(tab: &Tab, n: c_int, forward: fn(&mut TextIter), backward: fn(&mut TextIter)) {
    let Some(b) = tab_buffer(tab) else { return };
    let p = b.iter_at_mark(&b.get_insert());
    let to = moved(&p, n, forward, backward);
    if to == p {
        fail(tab);
    }
    kill(tab, &p, &to);
}

/// M-k
fn kill_sentence(tab: &Tab, arg: Arg) {
    let at_end = |p: TextIter| p.is_end() && before(&p) != '\n';
    if n(arg) > 0 && tab_buffer(tab).is_some_and(|b| at_end(b.iter_at_mark(&b.get_insert()))) {
        fail(tab);
        return emacs_echo(tab, "End of buffer");
    }
    kill_to(tab, n(arg), sentence_right, sentence_left);
}

/// C-k: to the end of the line, the line break when no text is before it; n lines with an
/// argument, 0: to the start of the line
fn kill_line(tab: &Tab, arg: Arg) {
    let Some(b) = tab_buffer(tab) else { return };
    let p = b.iter_at_mark(&b.get_insert());
    let mut to = p;
    match arg {
        None if to.is_end() => {
            fail(tab);
            return emacs_echo(tab, "End of buffer");
        }
        None => {
            while matches!(to.char(), ' ' | '\t') && to.forward_char() {}
            if to.ends_line() {
                to.forward_line(); // only blanks were left: the line break too
            } else {
                to_line_end(&mut to);
            }
        }
        Some(n) if n > 0 => {
            to.forward_lines(n);
        }
        Some(n) => {
            to.set_line_offset(0);
            to.backward_lines(-n);
        }
    }
    kill(tab, &p, &to);
}

fn kill_whole_line(tab: &Tab, _arg: Arg) {
    let Some(b) = tab_buffer(tab) else { return };
    let mut start = b.iter_at_mark(&b.get_insert());
    start.set_line_offset(0);
    let mut end = start;
    end.forward_line();
    b.place_cursor(&start);
    kill(tab, &start, &end);
}

/// C-a / C-e with an argument: the line n - 1 below
fn line_start(tab: &Tab, arg: Arg) {
    let below = n(arg) - 1;
    go(
        tab,
        below,
        |it| {
            it.forward_line();
        },
        |it| {
            it.backward_line();
        },
    );
    go_in_line(tab, |it| it.set_line_offset(0));
}

fn line_end(tab: &Tab, arg: Arg) {
    if n(arg) != 1 {
        line_start(tab, arg);
    }
    go_in_line(tab, to_line_end);
}

/// C-v / M-v: a page, or n lines
fn scroll_text(tab: &Tab, arg: Arg, dir: c_int) {
    match arg {
        Some(n) => move_step(tab, MovementStep::DisplayLines, n * dir),
        None => move_step(tab, MovementStep::Pages, dir),
    }
}

fn to_edge(tab: &Tab, end: bool) {
    let Some(b) = tab_buffer(tab) else { return };
    leave_mark(tab, &b.iter_at_mark(&b.get_insert()));
    move_point(tab, &if end { b.end_iter() } else { b.start_iter() });
}

/// Make from..to the region, point at from
fn select(tab: &Tab, from: &TextIter, to: &TextIter) {
    set_mark(tab, to);
    set(tab, |s| s.emacs_mark_active = TRUE);
    move_point(tab, from);
}

/// The region active: its mark goes on with f, point stays; false: it is not
fn mark_further(tab: &Tab, f: impl FnOnce(&TextIter, bool) -> TextIter) -> bool {
    let Some(b) = tab_buffer(tab) else { return false };
    let mark = get(tab, |s| s.emacs_mark.clone().filter(|_| s.emacs_mark_active != FALSE));
    let Some(mark) = mark.map(|m| b.iter_at_mark(&m)) else { return false };
    let p = b.iter_at_mark(&b.get_insert());
    let to = f(&mark, mark < p);
    replace_mark(tab, &to);
    move_point(tab, &p);
    true
}

/// M-h: the paragraph with the empty line before it; again: one more
fn mark_paragraph(tab: &Tab, arg: Arg) {
    let Some(b) = tab_buffer(tab) else { return };
    if mark_further(tab, |m, _| moved(m, n(arg), paragraph_right, paragraph_left)) {
        return;
    }
    let end = moved(&b.iter_at_mark(&b.get_insert()), n(arg).max(1), paragraph_right, paragraph_left);
    let start = moved(&end, -n(arg).max(1), paragraph_right, paragraph_left);
    select(tab, &start, &end);
}

/// C-M-SPC: the mark after the next expression; again: one more
fn mark_sexp(tab: &Tab, arg: Arg) {
    let Some(b) = tab_buffer(tab) else { return };
    if mark_further(tab, |m, back| moved(m, arg.unwrap_or(if back { -1 } else { 1 }), sexp_right, sexp_left)) {
        return;
    }
    let p = b.iter_at_mark(&b.get_insert());
    let to = moved(&p, n(arg), sexp_right, sexp_left);
    if to == p && !p.is_end() {
        fail(tab);
        return emacs_echo(tab, "Containing expression ends prematurely");
    }
    select(tab, &p, &to);
}

/// M-z: kill up to the n-th character asked, with it (a small letter: a
/// capital too)
fn zap(tab: &Tab, c: char, n: c_int) {
    let Some(b) = tab_buffer(tab) else { return };
    let p = b.iter_at_mark(&b.get_insert());
    let mut to = p;
    for _ in 0..n.max(1) {
        loop {
            if to.is_end() {
                fail(tab);
                return emacs_echo(tab, &format!("Search failed: {c}"));
            }
            let found = to.char() == c || to.char().to_lowercase().eq([c]);
            to.forward_char();
            if found {
                break;
            }
        }
    }
    kill(tab, &p, &to);
}

const COMMANDS: &[Command] = &[
    command("forward-char", &["C-f"], |t, a| go(t, n(a), char_right, char_left)),
    command("backward-char", &["C-b"], |t, a| go(t, -n(a), char_right, char_left)),
    command("next-line", &["C-n"], |t, a| move_step(t, MovementStep::DisplayLines, n(a))),
    command("previous-line", &["C-p"], |t, a| move_step(t, MovementStep::DisplayLines, -n(a))),
    command("forward-word", &["M-f"], |t, a| go(t, n(a), word_right, word_left)),
    command("backward-word", &["M-b"], |t, a| go(t, -n(a), word_right, word_left)),
    command("move-beginning-of-line", &["C-a"], line_start),
    command("move-end-of-line", &["C-e"], line_end),
    command("back-to-indentation", &["M-m"], |t, _| go_in_line(t, to_indentation)),
    command("forward-sentence", &["M-e"], |t, a| go(t, n(a), sentence_right, sentence_left)),
    command("backward-sentence", &["M-a"], |t, a| go(t, -n(a), sentence_right, sentence_left)),
    command("forward-paragraph", &["M-}"], |t, a| go(t, n(a), paragraph_right, paragraph_left)),
    command("backward-paragraph", &["M-{"], |t, a| go(t, -n(a), paragraph_right, paragraph_left)),
    command("forward-sexp", &["C-M-f"], |t, a| go(t, n(a), sexp_right, sexp_left)),
    command("backward-sexp", &["C-M-b"], |t, a| go(t, -n(a), sexp_right, sexp_left)),
    command("backward-up-list", &["C-M-u"], |t, a| go(t, n(a).abs(), list_up, |_| ())),
    command("down-list", &["C-M-d"], |t, a| go(t, n(a).abs(), list_down, |_| ())),
    command("beginning-of-buffer", &["M-<"], |t, _| to_edge(t, false)),
    command("end-of-buffer", &["M->"], |t, _| to_edge(t, true)),
    command("scroll-up-command", &["C-v"], |t, a| scroll_text(t, a, 1)),
    command("scroll-down-command", &["M-v"], |t, a| scroll_text(t, a, -1)),
    command("mark-paragraph", &["M-h"], mark_paragraph),
    command("mark-sexp", &["C-M-SPC", "C-M-@"], mark_sexp),
    command("exchange-point-and-mark", &["C-x C-x"], |t, _| {
        if !rectangle_exchange(t) {
            exchange_mark(t);
        }
    }),
    command("rectangle-mark-mode", &["C-x SPC"], |t, _| rectangle_toggle(t)),
    command("kill-region", &["C-w"], |t, _| {
        if rectangle(t).is_some() {
            rect::cut_shown(t, Cut::Kill)
        } else {
            kill_region(t)
        }
    }),
    command("kill-ring-save", &["M-w"], |t, _| {
        if rectangle(t).is_some() {
            rect::cut_shown(t, Cut::Copy)
        } else {
            copy_region(t)
        }
    }),
    command("yank", &["C-y"], |t, a| {
        if a.is_some() || !rect::yank_killed(t) {
            yank(t, n(a));
        }
    }),
    command("yank-pop", &["M-y"], |t, a| yank_pop(t, n(a))),
    command("kill-line", &["C-k"], kill_line),
    command("kill-whole-line", &["C-S-DEL"], kill_whole_line),
    command("kill-word", &["M-d"], |t, a| kill_to(t, n(a), word_right, word_left)),
    command("backward-kill-word", &["M-DEL", "C-DEL"], |t, a| kill_to(t, -n(a), word_right, word_left)),
    command("kill-sentence", &["M-k"], kill_sentence),
    command("kill-sexp", &[], |t, a| kill_to(t, n(a), sexp_right, sexp_left)),
    command("zap-to-char", &["M-z"], |t, a| read_char(t, "Zap to char: ", n(a), zap)),
    command(
        "quoted-insert",
        &[], // C-q quits the program
        |t, a| read_char(t, "Insert as it is: ", n(a), insert_repeated),
    ),
    command("delete-char", &["C-d"], |t, a| delete_chars(t, n(a), a.is_some())),
    command("open-line", &["C-o"], |t, a| open_line(t, n(a))),
    command("newline", &["C-m"], |t, a| insert_repeated(t, '\n', n(a))),
    command("newline-and-indent", &["C-j"], |t, a| newline_indent(t, n(a))),
    command("transpose-chars", &["C-t"], |t, a| transpose_chars(t, n(a))),
    command("transpose-words", &["M-t"], |t, a| transpose_words(t, n(a))),
    command("transpose-lines", &["C-x C-t"], |t, a| transpose_lines(t, n(a))),
    command("delete-indentation", &["M-^"], join_line),
    command("delete-horizontal-space", &["M-\\"], |t, a| delete_blanks(t, n(a))),
    command("just-one-space", &["M-SPC"], |t, a| one_space(t, n(a))),
    command("delete-blank-lines", &["C-x C-o"], |t, a| delete_blank_lines(t, n(a))),
    command("comment-line", &["M-;", "C-x C-;"], |t, a| comment_lines(t, n(a))),
    command("fill-paragraph", &["M-q"], |t, a| fill_paragraph(t, n(a))),
    command("set-fill-column", &["C-x f", "C-x F"], set_fill_column),
    command("upcase-word", &["M-u"], |t, a| change_case(t, CASE_UPPER, n(a))),
    command("downcase-word", &["M-l"], |t, a| change_case(t, CASE_LOWER, n(a))),
    command("capitalize-word", &["M-c"], |t, a| change_case(t, CASE_CAPITALIZE, n(a))),
    command("upcase-region", &["C-x C-u"], |t, _| region_case(t, CASE_UPPER)),
    command("downcase-region", &["C-x C-l"], |t, _| region_case(t, CASE_LOWER)),
    command("indent-rigidly", &["C-x TAB"], indent_rigidly),
    command("sort-lines", &[], |t, a| sort_lines(t, n(a))),
    command("reverse-region", &[], |t, a| reverse_lines(t, n(a))),
    command("delete-duplicate-lines", &[], |t, a| delete_duplicates(t, n(a))),
    command("delete-trailing-whitespace", &[], |t, a| delete_trailing(t, n(a))),
    command("count-words", &[], |t, a| count_words(t, n(a))),
    command("what-cursor-position", &["C-x ="], |t, a| describe_char(t, n(a))),
    command("shell-command", &["M-!"], |t, a| ask_command(t, a.is_some())),
    command("shell-command-on-region", &["M-|"], |t, a| ask_region(t, a.is_some())),
    command("kill-rectangle", &["C-x r k"], |t, _| rect::cut(t, Cut::Kill)),
    command("copy-rectangle-as-kill", &["C-x r M-w"], |t, _| rect::cut(t, Cut::Copy)),
    command("delete-rectangle", &["C-x r d"], |t, _| rect::cut(t, Cut::Delete)),
    command("clear-rectangle", &["C-x r c"], |t, _| rect::cut(t, Cut::Clear)),
    command("open-rectangle", &["C-x r o"], |t, _| rect::cut(t, Cut::Open)),
    command("yank-rectangle", &["C-x r y"], |t, _| rect::yank_rectangle(t)),
    command("rectangle-number-lines", &["C-x r N"], |t, _| rect::number_lines(t)),
    command("string-rectangle", &["C-x r t"], |t, _| rect::ask_text(t)),
    command("copy-to-register", &["C-x r s"], |t, _| read_char(t, "Copy to register: ", 1, rect::copy_to_register)),
    command("copy-rectangle-to-register", &["C-x r r"], |t, _| {
        read_char(t, "Copy rectangle to register: ", 1, rect::rectangle_to_register)
    }),
    command("insert-register", &["C-x r i"], |t, _| read_char(t, "Insert register: ", 1, rect::insert_register)),
    command("point-to-register", &["C-x r SPC"], |t, _| {
        read_char(t, "Point to register: ", 1, rect::point_to_register)
    }),
    command("jump-to-register", &["C-x r j"], |t, _| read_char(t, "Jump to register: ", 1, rect::jump_to_register)),
    command("insert-file", &["C-x i"], |t, _| {
        emacs_prompt(t, "Insert file: ", "", Some(Rc::new(|t, name, _| insert_file(t, name.unwrap_or_default()))), None)
    }),
];

/// A key as Emacs writes it ("C-M-f", "M-DEL", "C-t")
pub fn key_name(keyval: c_uint, state: c_uint) -> String {
    let mut name = String::new();
    if state & gdk::GDK_CONTROL_MASK != 0 {
        name.push_str("C-");
    }
    if state & gdk::GDK_ALT_MASK != 0 {
        name.push_str("M-");
    }
    let is = |k: c_int| keyval == key(k);
    let special = if is(gdk::GDK_KEY_space) {
        "SPC"
    } else if is(gdk::GDK_KEY_BackSpace) || is(gdk::GDK_KEY_Delete) && state & gdk::GDK_ALT_MASK != 0 {
        "DEL"
    } else if is(gdk::GDK_KEY_Tab) {
        "TAB"
    } else {
        ""
    };
    if special.is_empty() {
        // Shift tells letters apart only without Ctrl and Alt (C-x r N)
        let plain = state & (gdk::GDK_CONTROL_MASK | gdk::GDK_ALT_MASK) == 0;
        match key_char(if plain { keyval } else { lower(keyval) }) {
            Some(c) => name.push(c),
            None => name.push_str("that key"),
        }
    } else {
        if state & gdk::GDK_SHIFT_MASK != 0 {
            name.push_str("S-");
        }
        name.push_str(special);
    }
    name
}

/// Run the command of a key ("C-x C-t"); false: it has none here
pub fn run_bound(tab: &Tab, keys: &str) -> bool {
    let found = COMMANDS.iter().find(|c| c.keys.contains(&keys));
    if let Some(c) = found {
        (c.run)(tab, argument(tab));
    }
    found.is_some()
}

/// Run a command by its name; false: no such command here
pub fn run_named(tab: &Tab, name: &str) -> bool {
    let found = COMMANDS.iter().find(|c| c.name == name);
    if let (Some(c), Some(b)) = (found, tab_buffer(tab)) {
        // As by a key: a change ends the region
        if changes_text(&b, || (c.run)(tab, None)) {
            emacs_deactivate_mark(tab);
        }
    }
    found.is_some()
}

pub fn command_names() -> impl Iterator<Item = &'static str> {
    COMMANDS.iter().map(|c| c.name)
}

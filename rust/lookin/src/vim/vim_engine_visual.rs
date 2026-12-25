//! Vim engine: Visual mode selection and its commands (vim_engine_visual.c)

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_engine_ex::cmdline_open;
use super::vim_engine_goto::match_near;
use super::vim_engine_insert::start_insert;
use super::vim_engine_motions::{do_motion, move_cursor};
use super::vim_engine_normal::{increment_at, open_cmdline_for, put_over_selection, scroll_page};
use super::vim_engine_ops::{apply_operator, join_lines, range_iters};
use super::vim_keys::{ctrl, KEY_ESC};
use super::vim_motion::{clamp_normal, line_end, set_vcol, vcol, vcol_end};
use super::vim_motion_textobj::{paragraph_lines, textobj};
use super::vim_parse::VimCmd;
use super::vim_text::{at_mark, end_of, push_char, It};
use crate::vim::vim_engine::RegType;
use crate::vim::vim_engine::ScrollCursor;
use crate::vim::vim_engine::VimMode;
use crate::vim::vim_parse::CmdKind;
use gtk4::prelude::*;
use std::ffi::c_int;

// ---------------------------------------------------------------------------
// Visual mode
// ---------------------------------------------------------------------------

/// The anchor of the Visual selection
fn visual_anchor(e: &VimEngine) -> It {
    field_mark_iter(e, &e.vis_anchor)
}

/// Block columns of the selection, inclusive: (l1, l2, c1, c2)
fn block_cols(e: &VimEngine) -> (c_int, c_int, c_int, c_int) {
    let a = visual_anchor(e);
    let c = cursor(e);
    let ts = e.opt.get().tabstop;
    let (la, lc) = (a.line(), c.line());
    let (va, vc) = (vcol(&a, ts), vcol(&c, ts));
    let (ea, ec) = (vcol_end(&a, ts) - 1, vcol_end(&c, ts) - 1);
    let c2 = if e.vis_eol.get() { VIM_MAXCOL } else { ea.max(ec) };
    (la.min(lc), la.max(lc), va.min(vc), c2)
}

/// Characters of line covered by block columns [c1, c2]
pub fn block_line_span(e: &VimEngine, line: c_int, c1: c_int, c2: c_int) -> Option<(It, It)> {
    let ts = e.opt.get().tabstop;
    let mut s = iter_line(e, line);
    set_vcol(&mut s, c1, ts);
    if vcol(&s, ts) < c1 && s.ends_line() {
        return None; // line shorter than the block
    }
    let mut t = s;
    if c2 == VIM_MAXCOL {
        line_end(&mut t);
    } else {
        while !t.ends_line() && vcol(&t, ts) <= c2 {
            t.fwd();
        }
    }
    Some((s, t))
}

pub fn visual_bounds(e: &VimEngine) -> (It, It) {
    let a = visual_anchor(e);
    let c = cursor(e);
    let (mut start, mut end) = if a <= c { (a, c) } else { (c, a) };
    if e.mode.get() == VimMode::VisualLine || e.mode.get() == VimMode::VisualBlock {
        start.set_line_off(0);
        if !end.fwd_line() {
            end = end_of(&e.buf);
        }
    } else if !end.is_end() {
        let on_char = !end.ends_line();
        end.fwd();
        // v$ takes the line break too, and v with j to a shorter line
        let past = e.want_eol.get() || e.curswant.get() >= vcol(&end, e.opt.get().tabstop);
        if on_char && end.ends_line() && past && c >= a {
            end.fwd();
        }
    }
    (start, end)
}

pub fn update_visual(e: &VimEngine) {
    if e.updating_visual.get() {
        return;
    }
    e.updating_visual.set(true);
    remove_tag_everywhere(e, &e.tag_visual);
    if is_visual(e.mode.get()) && e.vis_anchor.borrow().is_some() {
        // Our highlight replaces GTK's selection
        let cur = cursor(e);
        let bound = at_mark(&e.buf, &e.buf.selection_bound());
        if !cur.same(&bound) {
            place_cursor(e, &cur);
        }
        if e.mode.get() == VimMode::VisualBlock {
            let (l1, l2, c1, c2) = block_cols(e);
            for l in l1..=l2 {
                if let Some((a, b)) = block_line_span(e, l, c1, c2) {
                    e.buf.apply_tag(&e.tag_visual, &a.0, &b.0);
                }
            }
        } else {
            let (s, t) = visual_bounds(e);
            e.buf.apply_tag(&e.tag_visual, &s.0, &t.0);
        }
    }
    e.updating_visual.set(false);
}

pub fn enter_visual(e: &VimEngine, mode: VimMode) {
    let it = cursor(e);
    if !is_visual(e.mode.get()) {
        set_field_mark(e, &e.vis_anchor, &it);
        e.vis_eol.set(false);
    }
    set_mode(e, mode);
    update_visual(e);
}

/// Leave Visual mode, remembering the selection for gv and '< '>
pub fn exit_visual(e: &VimEngine) {
    if !is_visual(e.mode.get()) {
        return;
    }
    let a = visual_anchor(e);
    let c = cursor(e);
    let (s, mut t) = visual_bounds(e);
    if e.mode.get() == VimMode::Visual {
        if t > s {
            t.back();
        }
        set_mark(e, b'<' as u32, &s);
        set_mark(e, b'>' as u32, &t);
    } else {
        let (mut first, mut last) = if a <= c { (a, c) } else { (c, a) };
        if e.mode.get() == VimMode::VisualLine {
            first.set_line_off(0);
            line_end(&mut last);
            clamp_normal(&mut last);
        }
        set_mark(e, b'<' as u32, &first);
        set_mark(e, b'>' as u32, &last);
    }
    e.last_vis_mode.set(e.mode.get());
    e.last_vis_eol.set(e.vis_eol.get());
    e.last_vis_anchor_off.set(a.off());
    e.last_vis_cursor_off.set(c.off());
    set_mode(e, VimMode::Normal);
    update_visual(e);
}

pub fn reselect_visual(e: &VimEngine) {
    if e.last_vis_mode.get() == VimMode::Normal {
        beep(e);
        return;
    }
    let m = e.last_vis_mode.get();
    let (a, c) = (e.last_vis_anchor_off.get(), e.last_vis_cursor_off.get());
    let eol = e.last_vis_eol.get();
    if is_visual(e.mode.get()) {
        let ca = visual_anchor(e);
        let cc = cursor(e);
        e.last_vis_mode.set(e.mode.get());
        e.last_vis_anchor_off.set(ca.off());
        e.last_vis_cursor_off.set(cc.off());
        e.last_vis_eol.set(e.vis_eol.get());
    }
    let it = iter_at(e, a);
    set_field_mark(e, &e.vis_anchor, &it);
    let it = iter_at(e, c);
    place_cursor(e, &it);
    e.vis_eol.set(eol);
    set_mode(e, m);
    update_visual(e);
}

/// The selection as an operator range
pub fn visual_range(e: &VimEngine) -> VimRange {
    let mut r = VimRange::default();
    if e.mode.get() == VimMode::VisualBlock {
        (r.line1, r.line2, r.vcol1, r.vcol2) = block_cols(e);
        r.ty = RegType::Block;
        let s = iter_line(e, r.line1);
        let mut t = iter_line(e, r.line2);
        line_end(&mut t);
        r.start = s.off();
        r.end = t.off();
    } else {
        let (s, t) = visual_bounds(e);
        r.start = s.off();
        r.end = t.off();
        r.cursor = r.start;
        r.ty = if e.mode.get() == VimMode::VisualLine { RegType::Line } else { RegType::Char };
        r.line1 = s.line();
        let mut last = t;
        if last > s {
            last.back();
        }
        r.line2 = last.line();
        if r.ty == RegType::Line {
            r.line2 = visual_anchor(e).line().max(cursor_line(e));
        }
    }
    r
}

// ---------------------------------------------------------------------------
// Visual mode commands
// ---------------------------------------------------------------------------

fn record_visual_dot(e: &VimEngine, cmd: &VimCmd, r: &VimRange, mode: VimMode) {
    let mut s = Vec::new();
    for k in [cmd.key[0], cmd.key[1], cmd.arg] {
        if k != 0 {
            push_char(&mut s, k);
        }
    }
    e.shared.dot_vis_mode.set(mode);
    e.shared.dot_vis_lines.set(r.line2 - r.line1);
    e.shared.dot_vis_cols.set(if mode == VimMode::VisualBlock {
        if r.vcol2 == VIM_MAXCOL {
            1
        } else {
            r.vcol2 - r.vcol1 + 1
        }
    } else if mode == VimMode::Visual && r.line1 == r.line2 {
        r.end - r.start
    } else {
        iter_at(e, r.end).line_off()
    });
    e.shared.dot_count.set(0);
    e.shared.dot_reg.set(cmd.reg);
    if is_insert(e.mode.get()) {
        *e.dot_pending.borrow_mut() = Some(s);
        e.dot_pending_visual.set(true);
    } else {
        *e.shared.dot.borrow_mut() = s;
        e.shared.dot_visual.set(true);
    }
}

/// The Visual selection [start, end) (None: not in Visual mode)
pub fn selection(e: &VimEngine) -> Option<(It, It)> {
    if !is_visual(e.mode.get()) || e.vis_anchor.borrow().is_none() {
        return None;
    }
    Some(visual_bounds(e))
}

/// Select [start, end) in Visual mode
pub fn select(e: &VimEngine, start: &It, end: &It) {
    if start >= end {
        return;
    }
    let s = *start;
    let mut t = *end;
    t.back(); // Visual mode includes the cursor
    if !is_visual(e.mode.get()) {
        enter_visual(e, VimMode::Visual);
    } else if e.mode.get() != VimMode::Visual {
        set_mode(e, VimMode::Visual);
    }
    set_field_mark(e, &e.vis_anchor, &s);
    place_cursor(e, &t);
    update_visual(e);
    remember_column(e);
}

/// gn / gN: select the match, or extend the selection to it
pub fn select_match(e: &VimEngine, forward: bool) {
    let visual = is_visual(e.mode.get());
    let Some((s, mut t)) = match_near(e, forward, visual) else { return beep(e) };
    if t > s {
        t.back();
    }
    let (from, to) = if forward { (s, t) } else { (t, s) };
    if !visual {
        place_cursor(e, &from);
        enter_visual(e, VimMode::Visual);
    }
    place_cursor(e, &to);
    update_visual(e);
    remember_column(e);
}

fn visual_text_object(e: &VimEngine, cmd: &VimCmd) {
    if cmd.key[1] == b'n' as u32 {
        // an / in: the syntax node around the selection, or back (host)
        let done = host(e).select_node(cmd.key[0] == b'a' as u32, count1(cmd));
        if !done {
            beep(e);
        }
        return;
    }
    let a = visual_anchor(e);
    let c = cursor(e);
    let (mut s, mut t) = if a.same(&c) { (c, c) } else { visual_bounds(e) };
    let mut lw = false;
    let last = paragraph_lines(cmd.key[0] == b'a' as u32, count1(cmd), &s, &t).1;
    if !textobj(cmd.key[1], cmd.key[0] == b'a' as u32, count1(cmd), &mut s, &mut t, &mut lw) || s > t {
        beep(e);
        return;
    }
    // ip takes lines, brackets and tags characters; a block of words stays one
    if cmd.key[1] == b'p' as u32 {
        set_mode(e, VimMode::VisualLine);
    } else if e.mode.get() != VimMode::VisualBlock || !b"wW\"'`".iter().any(|&c| cmd.key[1] == c as u32) {
        set_mode(e, VimMode::Visual);
    }
    set_field_mark(e, &e.vis_anchor, &s);
    if t > s && !(cmd.key[1] == b'p' as u32 && t.starts_line() && t.line() == last) {
        t.back();
        if cmd.key[1] == b's' as u32 {
            clamp_normal(&mut t);
        }
    }
    place_cursor(e, &t);
    update_visual(e);
    remember_column(e);
}

fn visual_block_insert(e: &VimEngine, append: bool, to_eol: bool) {
    let r = visual_range(e);
    exit_visual(e);
    let ts = e.opt.get().tabstop;
    e.blk_active.set(true);
    e.blk_first.set(r.line1);
    e.blk_last.set(r.line2);
    e.blk_append.set(append);
    e.blk_left.set(r.vcol1);
    e.blk_eol.set(to_eol || (append && r.vcol2 == VIM_MAXCOL));
    let mut it = iter_line(e, r.line1);
    if e.blk_eol.get() {
        line_end(&mut it);
        e.blk_vcol.set(vcol(&it, ts));
    } else {
        e.blk_vcol.set(if append { r.vcol2 + 1 } else { r.vcol1 });
        set_vcol(&mut it, e.blk_vcol.get(), ts);
        let v = vcol(&it, ts);
        if append && v < e.blk_vcol.get() {
            let pad = vec![b' '; (e.blk_vcol.get() - v) as usize];
            insert_text(e, &mut it, &pad);
        }
    }
    place_cursor(e, &it);
    start_insert(e, if append { b'A' as u32 } else { b'I' as u32 }, 1, VimMode::Insert);
}

const fn k(c: u8) -> u32 {
    c as u32
}

pub fn exec_visual(e: &VimEngine, cmd: &VimCmd) {
    if cmd.kind == CmdKind::Motion {
        if cmd.key[0] == k(b'/') || cmd.key[0] == k(b'?') {
            open_cmdline_for(e, cmd.key[0], cmd.count, None);
            return;
        }
        let cur = cursor(e);
        let Some(m) = do_motion(e, cmd, false, &cur) else {
            beep(e);
            return;
        };
        if e.mode.get() == VimMode::VisualBlock && !m.want_eol && !m.keep_want {
            e.vis_eol.set(false);
        }
        move_cursor(e, &m);
        return;
    }
    if cmd.kind == CmdKind::Textobj {
        visual_text_object(e, cmd);
        return;
    }
    let (kk, k1) = (cmd.key[0], cmd.key[1]);
    let n = count1(cmd);
    let mode = e.mode.get();

    if kk == KEY_ESC || kk == ctrl(b'c') {
        exit_visual(e);
        return;
    }
    if kk == k(b'v') || kk == k(b'V') || kk == ctrl(b'v') {
        let want = if kk == k(b'v') {
            VimMode::Visual
        } else if kk == k(b'V') {
            VimMode::VisualLine
        } else {
            VimMode::VisualBlock
        };
        if want == mode {
            exit_visual(e);
        } else {
            enter_visual(e, want);
        }
        return;
    }
    if kk == k(b'o') || kk == k(b'O') {
        let a = visual_anchor(e);
        let c = cursor(e);
        if kk == k(b'O') && mode == VimMode::VisualBlock {
            let ts = e.opt.get().tabstop;
            let (va, vc) = (vcol(&a, ts), vcol(&c, ts));
            let (mut na, mut nc) = (a, c);
            set_vcol(&mut na, vc, ts);
            set_vcol(&mut nc, va, ts);
            set_field_mark(e, &e.vis_anchor, &na);
            place_cursor(e, &nc);
        } else {
            set_field_mark(e, &e.vis_anchor, &c);
            place_cursor(e, &a);
        }
        update_visual(e);
        remember_column(e);
        return;
    }
    if kk == k(b'g') && k1 == k(b'v') {
        reselect_visual(e);
        return;
    }
    if kk == k(b'g') && (k1 == k(b'n') || k1 == k(b'N')) {
        select_match(e, k1 == k(b'n'));
        return;
    }
    if kk == k(b':') {
        exit_visual(e);
        cmdline_open(e, k(b':'), Some(b"'<,'>"));
        return;
    }
    if kk == k(b'm') {
        let c = cursor(e);
        set_mark(e, cmd.arg, &c);
        return;
    }
    if kk == k(b'z') {
        let how = if k1 == k(b't') {
            ScrollCursor::CursorTop
        } else if k1 == k(b'b') {
            ScrollCursor::CursorBottom
        } else {
            ScrollCursor::CursorCenter
        };
        host(e).scroll(how, 0);
        return;
    }
    if b"eydufb".iter().any(|&c| kk == ctrl(c)) {
        scroll_page(e, kk, cmd.count);
        return;
    }
    if kk == k(b'I') || kk == k(b'A') {
        if mode != VimMode::VisualBlock {
            // Insert at the start / append after the end of the selection
            let (s, mut t) = visual_bounds(e);
            if mode == VimMode::VisualLine {
                t = iter_line(e, visual_range(e).line2);
                line_end(&mut t);
            } else if t.starts_line() && t.line() > s.line() {
                t.back(); // v$A: before the line break
            }
            let at = if kk == k(b'I') { s.off() } else { t.off() };
            exit_visual(e);
            let it = iter_at(e, at);
            place_cursor(e, &it);
            start_insert(e, kk, 1, VimMode::Insert);
            return;
        }
        let r = visual_range(e);
        visual_block_insert(e, kk == k(b'A'), false);
        record_visual_dot(e, cmd, &r, mode);
        return;
    }

    // Commands acting on the selection
    let mut r = visual_range(e);
    let mut op = *cmd;
    op.kind = CmdKind::VisualOp;
    op.op = [0, 0];
    let mut change = true;
    match char::from_u32(kk).unwrap_or('\0') {
        'd' | 'x' => op.op[0] = k(b'd'),
        'X' | 'D' => {
            op.op[0] = k(b'd');
            if mode == VimMode::VisualBlock {
                if kk == k(b'D') {
                    r.vcol2 = VIM_MAXCOL;
                }
            } else {
                r.ty = RegType::Line;
            }
        }
        'y' => {
            op.op[0] = k(b'y');
            change = false;
        }
        'Y' => {
            op.op[0] = k(b'y');
            change = false;
            if mode != VimMode::VisualBlock {
                r.ty = RegType::Line;
            }
        }
        'c' | 's' => op.op[0] = k(b'c'),
        'C' | 'S' | 'R' => {
            op.op[0] = k(b'c');
            if mode == VimMode::VisualBlock && kk == k(b'C') {
                r.vcol2 = VIM_MAXCOL;
            } else {
                r.ty = RegType::Line;
            }
        }
        '<' | '>' | '=' => op.op[0] = kk,
        '!' => {
            op.op[0] = kk;
            change = false;
        }
        '~' => op.op = [k(b'g'), k(b'~')],
        'u' => op.op = [k(b'g'), k(b'u')],
        'U' => op.op = [k(b'g'), k(b'U')],
        'g' => {
            if b"~uU?qwc".iter().any(|&c| k1 == k(c)) {
                op.op = [k(b'g'), k1];
            }
        }
        _ => {}
    }
    if r.ty == RegType::Line && mode != VimMode::VisualLine {
        let (s, t) = range_iters(e, &r);
        r.start = s.off();
        r.end = t.off();
        r.cursor = r.start;
    }
    if op.op[0] != 0 {
        exit_visual(e);
        apply_operator(e, &op, &mut r, false);
        if change {
            record_visual_dot(e, cmd, &r, mode);
        }
        return;
    }
    if kk == k(b'r') {
        exit_visual(e);
        let rch = utf8(cmd.arg);
        if r.ty == RegType::Block {
            for l in r.line1..=r.line2 {
                let Some((mut a, mut b)) = block_line_span(e, l, r.vcol1, r.vcol2) else { continue };
                let na = b.off() - a.off();
                let mut rep = Vec::new();
                for _ in 0..na {
                    rep.extend_from_slice(crate::glib::until_nul(&rch));
                }
                delete(e, &mut a, &mut b);
                insert_text(e, &mut a, &rep);
            }
        } else {
            let (mut s, mut t) = range_iters(e, &r);
            let text = s.slice(&t);
            let mut rep = Vec::new();
            let mut i = 0;
            while i < text.len() && text[i] != 0 {
                if text[i] == b'\n' {
                    rep.push(b'\n');
                } else {
                    rep.extend_from_slice(crate::glib::until_nul(&rch));
                }
                i = super::vim_text::next(&text, i);
            }
            delete(e, &mut s, &mut t);
            insert_text(e, &mut s, &rep);
        }
        let mut it = iter_at(e, r.start);
        if r.ty == RegType::Block {
            it = iter_line(e, r.line1);
            set_vcol(&mut it, r.vcol1, e.opt.get().tabstop);
        }
        set_cursor(e, &it);
        record_visual_dot(e, cmd, &r, mode);
        return;
    }
    if kk == k(b'J') {
        exit_visual(e);
        join_lines(e, r.line1, r.line2.max(r.line1 + 1), true);
        record_visual_dot(e, cmd, &r, mode);
        return;
    }
    if kk == k(b'g') {
        if k1 == k(b'J') {
            exit_visual(e);
            join_lines(e, r.line1, r.line2.max(r.line1 + 1), false);
            record_visual_dot(e, cmd, &r, mode);
            return;
        }
        if k1 == ctrl(b'a') || k1 == ctrl(b'x') {
            exit_visual(e);
            let step = if k1 == ctrl(b'a') { 1 } else { -1 } * n as i64;
            let mut delta = step;
            for l in r.line1..=r.line2 {
                let mut p = iter_line(e, l);
                let mut le = p;
                line_end(&mut le);
                if increment_at(e, &mut p, le.off(), delta) {
                    delta += step;
                }
            }
            set_cursor_line(e, r.line1, false);
            return;
        }
        exit_visual(e);
        return;
    }
    if kk == k(b'p') || kk == k(b'P') {
        put_over_selection(e, cmd.reg, n, kk == k(b'P'));
        record_visual_dot(e, cmd, &r, mode);
        return;
    }
    if kk == ctrl(b'a') || kk == ctrl(b'x') {
        exit_visual(e);
        let delta = if kk == ctrl(b'a') { 1 } else { -1 } * n as i64;
        for l in r.line1..=r.line2 {
            let mut p = iter_line(e, l);
            if l == r.line1 && r.ty == RegType::Char {
                p = iter_at(e, r.start);
            }
            let mut le = p;
            line_end(&mut le);
            increment_at(e, &mut p, le.off(), delta);
        }
        set_cursor_line(e, r.line1, false);
        record_visual_dot(e, cmd, &r, mode);
        return;
    }
    beep(e);
}

/// The ! operator: the command line opens with the lines as a range
pub fn open_filter(e: &VimEngine, cmd: &VimCmd, l1: c_int, l2: c_int) {
    if cmd.kind == CmdKind::VisualOp {
        cmdline_open(e, b':' as u32, Some(b"'<,'>!"));
        return;
    }
    let it = iter_line(e, l1);
    place_cursor(e, &it);
    let range = if l2 > l1 { format!(".,.+{}!", l2 - l1) } else { ".!".to_string() };
    cmdline_open(e, b':' as u32, Some(range.as_bytes()));
    e.cl_filter.set(Some(*cmd)); // for . once the command is typed
}

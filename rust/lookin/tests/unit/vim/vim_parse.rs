//! vim_parse: the Normal / Visual command grammar.

use crate::support::{cstr, owned, Suite};
use gtk4::gdk::ffi as gdk;
use lookin::vim::vim_keys::{ctrl, vim_key_from_gdk, vim_key_normalize, vim_keys_from_notation, vim_keys_to_display, KEY_ESC};
use lookin::vim::vim_parse::{vim_cmd_is, vim_cmd_op_is, vim_parse, VimCmd};
use std::ffi::{c_int, c_uint};

pub const SUITE: Suite = Suite {
    name: "vim_parse",
    display: false,
    cases: &[
        ("incomplete_invalid", incomplete_invalid),
        ("operators", operators),
        ("motions_commands", motions_commands),
        ("visual", visual),
        ("notation", notation),
    ],
    ..Suite::BASE
};

// VimParseStatus of src/vim/vim_parse.h
const VIM_PARSE_INCOMPLETE: c_int = 0;
const VIM_PARSE_INVALID: c_int = 1;
const VIM_PARSE_DONE: c_int = 2;
// VimCmdKind
const VIM_CMD_MOTION: c_int = 0;
const VIM_CMD_OPERATOR: c_int = 1;
const VIM_CMD_OPERATOR_LINES: c_int = 2;
const VIM_CMD_TEXTOBJ: c_int = 4;
const VIM_CMD_SIMPLE: c_int = 5;

fn parse(notation: &str, visual: bool, cmd: &mut VimCmd) -> c_int {
    let n = cstr(notation);
    // SAFETY: a C string; the keys handed over
    let keys = unsafe { owned(vim_keys_from_notation(n.as_ptr())) }.unwrap();
    let k: Vec<u32> = keys.chars().map(u32::from).collect();
    // SAFETY: k.len() keys; a command of ours
    unsafe { vim_parse(k.as_ptr(), k.len(), visual.into(), 0, cmd) }
}

fn cmd_is(c: &VimCmd, k0: u32, k1: u32) -> bool {
    // SAFETY: a command of ours
    unsafe { vim_cmd_is(c, k0, k1) != 0 }
}

fn cmd_op_is(c: &VimCmd, o0: u32, o1: u32) -> bool {
    // SAFETY: a command of ours
    unsafe { vim_cmd_op_is(c, o0, o1) != 0 }
}

fn incomplete_invalid() {
    let mut c = VimCmd::default();
    assert_eq!(parse("d", false, &mut c), VIM_PARSE_INCOMPLETE);
    assert_eq!(parse("2", false, &mut c), VIM_PARSE_INCOMPLETE);
    assert_eq!(parse("\"", false, &mut c), VIM_PARSE_INCOMPLETE);
    assert_eq!(parse("\"a2d3", false, &mut c), VIM_PARSE_INCOMPLETE);
    assert_eq!(parse("g", false, &mut c), VIM_PARSE_INCOMPLETE);
    assert_eq!(parse("di", false, &mut c), VIM_PARSE_INCOMPLETE);
    assert_eq!(parse("f", false, &mut c), VIM_PARSE_INCOMPLETE);
    assert_eq!(parse("dQ", false, &mut c), VIM_PARSE_INVALID);
    assert_eq!(parse("d<Esc>", false, &mut c), VIM_PARSE_INVALID);
    assert_eq!(parse("f<Esc>", false, &mut c), VIM_PARSE_INVALID);
    assert_eq!(parse("diz", false, &mut c), VIM_PARSE_INVALID);
    assert_eq!(parse("gZ", false, &mut c), VIM_PARSE_INVALID);
}

fn operators() {
    let mut c = VimCmd::default();
    assert_eq!(parse("2d3w", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_OPERATOR);
    assert_eq!(c.count, 6);
    assert!(cmd_op_is(&c, b'd' as u32, 0));
    assert!(cmd_is(&c, b'w' as u32, 0));

    assert_eq!(parse("\"a3yy", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_OPERATOR_LINES);
    assert_eq!(c.reg, b'a' as u32);
    assert_eq!(c.count, 3);

    assert_eq!(parse("3\"bdd", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.reg, b'b' as u32);

    assert_eq!(parse("ci(", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'i' as u32, b'(' as u32));

    assert_eq!(parse("gUiw", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_op_is(&c, b'g' as u32, b'U' as u32));
    assert!(cmd_is(&c, b'i' as u32, b'w' as u32));

    assert_eq!(parse("g~~", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_OPERATOR_LINES);
    assert_eq!(parse("gUgU", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_OPERATOR_LINES);

    assert_eq!(parse("dfx", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'f' as u32, 0));
    assert_eq!(c.arg, b'x' as u32);

    assert_eq!(parse("dgg", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'g' as u32, b'g' as u32));

    assert_eq!(parse("d0", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'0' as u32, 0));

    assert_eq!(parse("d10j", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.count, 10);

    assert_eq!(parse("dvj", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.force, b'v' as u32);

    assert_eq!(parse("d/", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'/' as u32, 0));
}

fn motions_commands() {
    let mut c = VimCmd::default();
    assert_eq!(parse("10j", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_MOTION);
    assert_eq!(c.count, 10);
    assert_eq!(parse("0", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'0' as u32, 0));
    assert_eq!(parse("<Down>", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'j' as u32, 0));
    assert_eq!(parse("<CR>", false, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'+' as u32, 0));
    assert_eq!(parse("'a", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.arg, b'a' as u32);
    assert_eq!(parse("]}", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_MOTION);

    assert_eq!(parse("3x", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_SIMPLE);
    assert_eq!(parse("rx", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.arg, b'x' as u32);
    assert_eq!(parse("qa", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.arg, b'a' as u32);
    assert_eq!(parse("@@", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(parse("gJ", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_SIMPLE);
    assert_eq!(parse("zz", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(parse("za", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(parse("zM", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(parse("za", true, &mut c), VIM_PARSE_INVALID);
    assert_eq!(parse("ZZ", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(parse("<C-r>", false, &mut c), VIM_PARSE_DONE);
    assert_eq!(parse("<C-v>", false, &mut c), VIM_PARSE_DONE);

    // Recording: q alone stops
    let q: u32 = b'q' as u32;
    // SAFETY: one key; a command of ours
    assert_eq!(unsafe { vim_parse(&q, 1, 0, 1, &mut c) }, VIM_PARSE_DONE);
    assert_eq!(c.arg, 0);
}

fn visual() {
    let mut c = VimCmd::default();
    assert_eq!(parse("iw", true, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_TEXTOBJ);
    assert_eq!(parse("d", true, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_SIMPLE);
    assert_eq!(parse("3>", true, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.count, 3);
    assert_eq!(parse("o", true, &mut c), VIM_PARSE_DONE);
    assert_eq!(parse("gu", true, &mut c), VIM_PARSE_DONE);
    assert!(cmd_is(&c, b'g' as u32, b'u' as u32));
    assert_eq!(parse("rx", true, &mut c), VIM_PARSE_DONE);
    assert_eq!(parse("$", true, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.kind, VIM_CMD_MOTION);
    assert_eq!(parse("\"ay", true, &mut c), VIM_PARSE_DONE);
    assert_eq!(c.reg, b'a' as u32);
}

fn notation() {
    let n = cstr("a<Esc><C-r><lt>b<CR>");
    // SAFETY: a C string; the strings handed over are freed
    unsafe {
        let k = vim_keys_from_notation(n.as_ptr());
        let shown = owned(vim_keys_to_display(k));
        assert_eq!(shown.as_deref(), Some("a^[^R<b^M"));
        glib::ffi::g_free(k.cast());
    }
    assert_eq!(vim_key_normalize(0x1b), KEY_ESC);
    assert_eq!(vim_key_normalize(ctrl(b'[')), KEY_ESC);
    assert_eq!(vim_key_normalize(0x01), ctrl(b'a'));
    let key = |k: c_int| k as c_uint;
    assert_eq!(vim_key_from_gdk(key(gdk::GDK_KEY_a), gdk::GDK_CONTROL_MASK), ctrl(b'a'));
    assert_eq!(vim_key_from_gdk(key(gdk::GDK_KEY_A), gdk::GDK_SHIFT_MASK), b'A' as u32);
    assert_eq!(vim_key_from_gdk(key(gdk::GDK_KEY_x), gdk::GDK_ALT_MASK), 0);
    assert_eq!(vim_key_from_gdk(key(gdk::GDK_KEY_V), gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK), 0);
    assert_eq!(vim_key_from_gdk(key(gdk::GDK_KEY_Shift_L), 0), 0);
}

//! vim_parse: the Normal / Visual command grammar.

use crate::support::Suite;
use crate::support::{gdk_key, gdk_mods};
use gtk4::gdk::ffi as gdk;
use lookin::vim::vim_keys::{ctrl, from_notation, to_display, vim_key_from_gdk, vim_key_normalize, KEY_ESC};
use lookin::vim::vim_parse::CmdKind;
use lookin::vim::vim_parse::ParseState;
use lookin::vim::vim_parse::{parse as vim_parse, VimCmd};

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

// VimParseStatus of vim/vim_parse.rs
// VimCmdKind

fn parse(notation: &str, visual: bool, cmd: &mut VimCmd) -> ParseState {
    let keys = String::from_utf8(from_notation(notation.as_bytes())).unwrap();
    let k: Vec<u32> = keys.chars().map(u32::from).collect();
    vim_parse(&k, visual, false, cmd)
}

fn cmd_is(c: &VimCmd, k0: u32, k1: u32) -> bool {
    c.key == [k0, k1]
}

fn cmd_op_is(c: &VimCmd, o0: u32, o1: u32) -> bool {
    c.op == [o0, o1]
}

fn incomplete_invalid() {
    let mut c = VimCmd::default();
    assert_eq!(parse("d", false, &mut c), ParseState::Incomplete);
    assert_eq!(parse("2", false, &mut c), ParseState::Incomplete);
    assert_eq!(parse("\"", false, &mut c), ParseState::Incomplete);
    assert_eq!(parse("\"a2d3", false, &mut c), ParseState::Incomplete);
    assert_eq!(parse("g", false, &mut c), ParseState::Incomplete);
    assert_eq!(parse("di", false, &mut c), ParseState::Incomplete);
    assert_eq!(parse("f", false, &mut c), ParseState::Incomplete);
    assert_eq!(parse("dQ", false, &mut c), ParseState::Invalid);
    assert_eq!(parse("d<Esc>", false, &mut c), ParseState::Invalid);
    assert_eq!(parse("f<Esc>", false, &mut c), ParseState::Invalid);
    assert_eq!(parse("diz", false, &mut c), ParseState::Invalid);
    assert_eq!(parse("gZ", false, &mut c), ParseState::Invalid);
}

fn operators() {
    let mut c = VimCmd::default();
    assert_eq!(parse("2d3w", false, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::Operator);
    assert_eq!(c.count, 6);
    assert!(cmd_op_is(&c, b'd' as u32, 0));
    assert!(cmd_is(&c, b'w' as u32, 0));

    assert_eq!(parse("\"a3yy", false, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::OperatorLines);
    assert_eq!(c.reg, b'a' as u32);
    assert_eq!(c.count, 3);

    assert_eq!(parse("3\"bdd", false, &mut c), ParseState::Done);
    assert_eq!(c.reg, b'b' as u32);

    assert_eq!(parse("ci(", false, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'i' as u32, b'(' as u32));

    assert_eq!(parse("gUiw", false, &mut c), ParseState::Done);
    assert!(cmd_op_is(&c, b'g' as u32, b'U' as u32));
    assert!(cmd_is(&c, b'i' as u32, b'w' as u32));

    assert_eq!(parse("g~~", false, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::OperatorLines);
    assert_eq!(parse("gUgU", false, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::OperatorLines);

    assert_eq!(parse("dfx", false, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'f' as u32, 0));
    assert_eq!(c.arg, b'x' as u32);

    assert_eq!(parse("dgg", false, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'g' as u32, b'g' as u32));

    assert_eq!(parse("d0", false, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'0' as u32, 0));

    assert_eq!(parse("d10j", false, &mut c), ParseState::Done);
    assert_eq!(c.count, 10);

    assert_eq!(parse("dvj", false, &mut c), ParseState::Done);
    assert_eq!(c.force, b'v' as u32);

    assert_eq!(parse("d/", false, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'/' as u32, 0));
}

fn motions_commands() {
    let mut c = VimCmd::default();
    assert_eq!(parse("10j", false, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::Motion);
    assert_eq!(c.count, 10);
    assert_eq!(parse("0", false, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'0' as u32, 0));
    assert_eq!(parse("<Down>", false, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'j' as u32, 0));
    assert_eq!(parse("<CR>", false, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'+' as u32, 0));
    assert_eq!(parse("'a", false, &mut c), ParseState::Done);
    assert_eq!(c.arg, b'a' as u32);
    assert_eq!(parse("]}", false, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::Motion);

    assert_eq!(parse("3x", false, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::Simple);
    assert_eq!(parse("rx", false, &mut c), ParseState::Done);
    assert_eq!(c.arg, b'x' as u32);
    assert_eq!(parse("qa", false, &mut c), ParseState::Done);
    assert_eq!(c.arg, b'a' as u32);
    assert_eq!(parse("@@", false, &mut c), ParseState::Done);
    assert_eq!(parse("gJ", false, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::Simple);
    assert_eq!(parse("zz", false, &mut c), ParseState::Done);
    assert_eq!(parse("za", false, &mut c), ParseState::Done);
    assert_eq!(parse("zM", false, &mut c), ParseState::Done);
    assert_eq!(parse("za", true, &mut c), ParseState::Invalid);
    assert_eq!(parse("ZZ", false, &mut c), ParseState::Done);
    assert_eq!(parse("<C-r>", false, &mut c), ParseState::Done);
    assert_eq!(parse("<C-v>", false, &mut c), ParseState::Done);

    // Recording: q alone stops
    let q: u32 = b'q' as u32;
    assert_eq!(vim_parse(&[q], false, true, &mut c), ParseState::Done);
    assert_eq!(c.arg, 0);
}

fn visual() {
    let mut c = VimCmd::default();
    assert_eq!(parse("iw", true, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::Textobj);
    assert_eq!(parse("d", true, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::Simple);
    assert_eq!(parse("3>", true, &mut c), ParseState::Done);
    assert_eq!(c.count, 3);
    assert_eq!(parse("o", true, &mut c), ParseState::Done);
    assert_eq!(parse("gu", true, &mut c), ParseState::Done);
    assert!(cmd_is(&c, b'g' as u32, b'u' as u32));
    assert_eq!(parse("rx", true, &mut c), ParseState::Done);
    assert_eq!(parse("$", true, &mut c), ParseState::Done);
    assert_eq!(c.kind, CmdKind::Motion);
    assert_eq!(parse("\"ay", true, &mut c), ParseState::Done);
    assert_eq!(c.reg, b'a' as u32);
}

fn notation() {
    let shown = to_display(&from_notation(b"a<Esc><C-r><lt>b<CR>"));
    assert_eq!(shown, b"a^[^R<b^M");
    assert_eq!(vim_key_normalize(0x1b), KEY_ESC);
    assert_eq!(vim_key_normalize(ctrl(b'[')), KEY_ESC);
    assert_eq!(vim_key_normalize(0x01), ctrl(b'a'));
    let key = |k: i32| k as u32;
    assert_eq!(vim_key_from_gdk(gdk_key(key(gdk::GDK_KEY_a)), gdk_mods(gdk::GDK_CONTROL_MASK)), ctrl(b'a'));
    assert_eq!(vim_key_from_gdk(gdk_key(key(gdk::GDK_KEY_A)), gdk_mods(gdk::GDK_SHIFT_MASK)), b'A' as u32);
    assert_eq!(vim_key_from_gdk(gdk_key(key(gdk::GDK_KEY_x)), gdk_mods(gdk::GDK_ALT_MASK)), 0);
    assert_eq!(
        vim_key_from_gdk(gdk_key(key(gdk::GDK_KEY_V)), gdk_mods(gdk::GDK_CONTROL_MASK | gdk::GDK_SHIFT_MASK)),
        0
    );
    assert_eq!(vim_key_from_gdk(gdk_key(key(gdk::GDK_KEY_Shift_L)), gdk_mods(0)), 0);
}

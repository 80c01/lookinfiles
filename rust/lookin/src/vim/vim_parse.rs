//! Normal / Visual mode command grammar (vim/vim_parse.rs)

#![forbid(unsafe_code)]

/// How far a command typed is
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParseState {
    Incomplete,
    Invalid,
    Done,
}

/// What a normal-mode command is
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CmdKind {
    #[default]
    Motion,
    Operator,
    OperatorLines,
    VisualOp,
    Textobj,
    Simple,
    Surround,
}

// VimParseStatus
// VimCmdKind

// vim_keys.rs
const KEY_ESC: u32 = 0xE001;
const KEY_CR: u32 = 0xE002;
const KEY_BS: u32 = 0xE003;
const KEY_TAB: u32 = 0xE004;
const KEY_DEL: u32 = 0xE005;
const KEY_LEFT: u32 = 0xE006;
const KEY_RIGHT: u32 = 0xE007;
const KEY_UP: u32 = 0xE008;
const KEY_DOWN: u32 = 0xE009;
const KEY_HOME: u32 = 0xE00A;
const KEY_END: u32 = 0xE00B;
const KEY_PAGEUP: u32 = 0xE00C;
const KEY_PAGEDOWN: u32 = 0xE00D;
const KEY_INSERT: u32 = 0xE00E;
const KEY_NL: u32 = b'\n' as u32;

const fn ctrl(c: u8) -> u32 {
    0xE100 + c as u32
}

/// VimCmd
#[repr(C)]
#[derive(Default, Clone, Copy)]
pub struct VimCmd {
    pub kind: CmdKind,
    pub reg: u32,
    pub count: i32,
    pub op: [u32; 2],
    pub key: [u32; 2],
    pub arg: u32,
    pub force: u32,
    pub with: u32, // surround: the new pair
    pub tag: u32,  // where its tag starts in the keys (< and t)
}

/// Keys standing for other keys in Normal / Visual mode
fn alias(k: u32) -> u32 {
    match k {
        KEY_LEFT | KEY_BS => 'h' as u32,
        KEY_RIGHT => 'l' as u32,
        _ if k == ' ' as u32 => 'l' as u32,
        KEY_UP => 'k' as u32,
        _ if k == ctrl(b'p') => 'k' as u32,
        KEY_DOWN | KEY_NL => 'j' as u32,
        _ if k == ctrl(b'n') => 'j' as u32,
        KEY_END => '$' as u32,
        KEY_CR => '+' as u32,
        KEY_DEL => 'x' as u32,
        KEY_INSERT => 'i' as u32,
        KEY_PAGEDOWN => ctrl(b'f'),
        KEY_PAGEUP => ctrl(b'b'),
        _ => k,
    }
}

fn in_set(k: u32, set: &str) -> bool {
    k != 0 && k < 128 && set.as_bytes().contains(&(k as u8))
}

fn is_motion(k0: u32, k1: u32) -> bool {
    if k1 == 0 {
        return in_set(k0, "hjklwWbBeE0^$G%{}()HML+-_|nN*#;,/?fFtT`'");
    }
    match k0 {
        0x67 => in_set(k1, "geE_jk0^$mM*#dDo"), // g
        0x5B => in_set(k1, "({[]"),             // [
        0x5D => in_set(k1, ")}[]"),             // ]
        _ => false,
    }
}

/// Consumed keys (0 when none) and the status
type Step = (usize, ParseState);

/// A motion at keys[pos]
fn parse_motion(keys: &[u32], pos: usize, out: &mut VimCmd) -> Step {
    let n = keys.len();
    let mut k = alias(keys[pos]);
    if k == KEY_HOME {
        k = '0' as u32;
    }
    if in_set(k, "fFtT`'") {
        if pos + 1 >= n {
            return (0, ParseState::Incomplete);
        }
        let a = keys[pos + 1];
        if a == KEY_ESC {
            return (0, ParseState::Invalid);
        }
        out.key = [k, 0];
        out.arg = a;
        return (2, ParseState::Done);
    }
    if k == 'g' as u32 || k == '[' as u32 || k == ']' as u32 {
        if pos + 1 >= n {
            return (0, ParseState::Incomplete);
        }
        let k1 = keys[pos + 1];
        if !is_motion(k, k1) {
            return (0, ParseState::Invalid);
        }
        out.key = [k, k1];
        return (2, ParseState::Done);
    }
    if is_motion(k, 0) {
        out.key = [k, 0];
        return (1, ParseState::Done);
    }
    (0, ParseState::Invalid)
}

fn parse_textobj(keys: &[u32], pos: usize, out: &mut VimCmd) -> Step {
    let k = keys[pos];
    if k != 'i' as u32 && k != 'a' as u32 {
        return (0, ParseState::Invalid);
    }
    if pos + 1 >= keys.len() {
        return (0, ParseState::Incomplete);
    }
    let o = keys[pos + 1];
    if !in_set(o, "wWsp()b[]{}B<>\"'`tn") {
        return (0, ParseState::Invalid); // n: syntax node (host)
    }
    out.key = [k, o];
    (2, ParseState::Done)
}

/// Operator at keys[pos]
fn parse_operator(keys: &[u32], pos: usize, op: &mut [u32; 2]) -> Step {
    let k = keys[pos];
    if in_set(k, "dcy<>=!") {
        *op = [k, 0];
        return (1, ParseState::Done);
    }
    if k == 'g' as u32 {
        if pos + 1 >= keys.len() {
            return (0, ParseState::Incomplete);
        }
        if in_set(keys[pos + 1], "~uU?qwc") {
            *op = ['g' as u32, keys[pos + 1]];
            return (2, ParseState::Done);
        }
    }
    (0, ParseState::Invalid)
}

fn simple_done(out: &mut VimCmd, k0: u32, k1: u32, arg: u32, used: usize) -> Step {
    out.key = [k0, k1];
    out.arg = arg;
    (used, ParseState::Done)
}

const CTRL_KEYS: [u32; 18] = [
    ctrl(b'r'),
    ctrl(b'a'),
    ctrl(b'x'),
    ctrl(b'e'),
    ctrl(b'y'),
    ctrl(b'd'),
    ctrl(b'u'),
    ctrl(b'f'),
    ctrl(b'b'),
    ctrl(b'o'),
    KEY_TAB,
    ctrl(b'g'),
    ctrl(b'l'),
    ctrl(b'v'),
    ctrl(b'c'),
    KEY_ESC,
    ctrl(b']'),
    ctrl(b'^'),
];

fn parse_simple(keys: &[u32], pos: usize, visual: bool, recording: bool, out: &mut VimCmd) -> Step {
    let k = alias(keys[pos]);
    let more = pos + 1 < keys.len();
    let k1 = if more { keys[pos + 1] } else { 0 };
    let is = |c: char| k == c as u32;

    // Commands taking a character
    let mut takes_arg = is('r') || is('m') || is('@') || (is('q') && !recording);
    if visual && (is('m') || is('q') || is('@')) {
        takes_arg = !is('q') || !recording;
    }
    if takes_arg {
        if !more {
            return (0, ParseState::Incomplete);
        }
        if k1 == KEY_ESC {
            return (0, ParseState::Invalid);
        }
        return simple_done(out, k, 0, k1, 2);
    }
    if is('g') || is('z') || is('Z') {
        if !more {
            return (0, ParseState::Incomplete);
        }
        let set = if is('g') {
            if visual {
                "Jv~uU?qwJcnN"
            } else {
                "JpPviI&tTa8rynNfF;,"
            }
        } else if is('z') {
            if visual {
                "ztb.-"
            } else {
                "ztb.-acoACOMRjk"
            }
        } else {
            "ZQ"
        };
        if in_set(k1, set)
            || (is('z') && k1 == KEY_CR)
            || (is('g') && k1 == ctrl(b'g'))
            || (is('g') && visual && (k1 == ctrl(b'a') || k1 == ctrl(b'x')))
        {
            return simple_done(out, k, k1, 0, 2);
        }
        return (0, ParseState::Invalid);
    }
    if !visual && (is('[') || is(']')) {
        if !more {
            return (0, ParseState::Incomplete);
        }
        if k1 == 'd' as u32 {
            return simple_done(out, k, k1, 0, 2);
        }
        return (0, ParseState::Invalid);
    }
    if CTRL_KEYS.contains(&k) {
        return simple_done(out, k, 0, 0, 1);
    }
    let set = if visual { "oOIAJ~uUpPxXdDyYcCsSR<>=!:vV&" } else { "xXsSCDYpPJR~uU.iIaAoOvV:&qK" };
    if in_set(k, set) {
        return simple_done(out, k, 0, 0, 1);
    }
    (0, ParseState::Invalid)
}

/// The new pair of a surround command at keys[p]; a tag goes on up to its >
/// or Enter
fn parse_pair(keys: &[u32], p: usize, out: &mut VimCmd) -> ParseState {
    let Some(&key) = keys.get(p) else { return ParseState::Incomplete };
    out.kind = CmdKind::Surround;
    out.with = key;
    out.tag = p as u32 + 1;
    if keys[p..].contains(&KEY_ESC) {
        return ParseState::Invalid;
    }
    let last = keys[keys.len() - 1];
    if in_set(key, "<t") && (keys.len() == p + 1 || (last != '>' as u32 && last != KEY_CR)) {
        return ParseState::Incomplete;
    }
    ParseState::Done
}

/// ys{motion}{pair}, yss{pair}, cs{old}{new}, ds{old}: from keys[p], after
/// the s
fn parse_surround(keys: &[u32], mut p: usize, out: &mut VimCmd) -> ParseState {
    let Some(&key) = keys.get(p) else { return ParseState::Incomplete };
    if key == KEY_ESC {
        return ParseState::Invalid;
    }
    if out.op[0] != 'y' as u32 {
        out.arg = key;
        if out.op[0] == 'd' as u32 {
            out.kind = CmdKind::Surround;
            return ParseState::Done;
        }
        return parse_pair(keys, p + 1, out);
    }
    if key == 's' as u32 {
        return parse_pair(keys, p + 1, out);
    }
    let mut count = 0;
    while p < keys.len() && is_digit(keys[p], count > 0) {
        count = add_digit(count, keys[p]);
        p += 1;
    }
    if count > 0 {
        out.count = count;
    }
    if p >= keys.len() {
        return ParseState::Incomplete;
    }
    let (mut used, mut st) = parse_textobj(keys, p, out);
    if st == ParseState::Invalid {
        (used, st) = parse_motion(keys, p, out);
    }
    if st != ParseState::Done || in_set(out.key[0], "/?") {
        return if st == ParseState::Done { ParseState::Invalid } else { st };
    }
    parse_pair(keys, p + used, out)
}

fn add_digit(count: i32, d: u32) -> i32 {
    if count > 99_999_999 {
        return count;
    }
    count * 10 + (d as i32 - '0' as i32)
}

fn is_digit(k: u32, first_too: bool) -> bool {
    (k >= '1' as u32 && k <= '9' as u32) || (k == '0' as u32 && first_too)
}

/// Done when the command of end keys is the whole of them
fn whole(keys: &[u32], end: usize) -> ParseState {
    if end == keys.len() {
        ParseState::Done
    } else {
        ParseState::Invalid
    }
}

/// A command of Visual mode, its count and register read
fn parse_visual(keys: &[u32], pos: usize, recording: bool, out: &mut VimCmd) -> ParseState {
    if keys[pos] == 'g' as u32 && keys.get(pos + 1) == Some(&('S' as u32)) {
        return parse_pair(keys, pos + 2, out);
    }
    let (used, st) = parse_textobj(keys, pos, out);
    if st == ParseState::Incomplete {
        return st;
    }
    if st == ParseState::Done {
        out.kind = CmdKind::Textobj;
        return whole(keys, pos + used);
    }
    let (used, st) = parse_motion(keys, pos, out);
    if st == ParseState::Done {
        out.kind = CmdKind::Motion;
        return whole(keys, pos + used);
    }
    let (_, st2) = parse_simple(keys, pos, true, recording, out);
    if st2 == ParseState::Done {
        out.kind = CmdKind::Simple;
        return ParseState::Done;
    }
    if st == ParseState::Incomplete || st2 == ParseState::Incomplete {
        ParseState::Incomplete
    } else {
        ParseState::Invalid
    }
}

/// What follows operator op: a count, a motion, a text object, itself (dd)
fn parse_operand(keys: &[u32], mut p: usize, op: [u32; 2], out: &mut VimCmd) -> ParseState {
    let n = keys.len();
    let count1 = out.count;
    let mut count2 = 0;
    loop {
        if p >= n {
            return ParseState::Incomplete;
        }
        let k = keys[p];
        if is_digit(k, count2 > 0) {
            count2 = add_digit(count2, k);
            p += 1;
            continue;
        }
        if k == 'v' as u32 || k == 'V' as u32 || k == ctrl(b'v') {
            out.force = k;
            p += 1;
            continue;
        }
        break;
    }
    if count2 > 0 {
        out.count = if count1 > 0 { count1.wrapping_mul(count2) } else { count2 };
    }
    if keys[p] == KEY_ESC {
        return ParseState::Invalid;
    }
    if op[1] == 0 && in_set(op[0], "dcy") && keys[p] == 's' as u32 && out.force == 0 {
        return parse_surround(keys, p + 1, out);
    }
    // Doubled: dd, >>, g~~ / g~g~
    if op[1] == 0 && keys[p] == op[0] {
        out.kind = CmdKind::OperatorLines;
        return whole(keys, p + 1);
    }
    if op[1] != 0 {
        if keys[p] == op[1] {
            out.kind = CmdKind::OperatorLines;
            return whole(keys, p + 1);
        }
        if keys[p] == 'g' as u32 {
            if p + 1 >= n {
                return ParseState::Incomplete;
            }
            if keys[p + 1] == op[1] {
                out.kind = CmdKind::OperatorLines;
                return whole(keys, p + 2);
            }
        }
    }
    if keys[p] == 'g' as u32 && keys.get(p + 1).is_some_and(|&k| in_set(k, "nN")) {
        out.kind = CmdKind::Operator;
        out.key = [keys[p], keys[p + 1]];
        return whole(keys, p + 2);
    }
    let (used, st) = parse_textobj(keys, p, out);
    if st == ParseState::Incomplete {
        return st;
    }
    if st == ParseState::Done {
        out.kind = CmdKind::Operator;
        return whole(keys, p + used);
    }
    let (used, st) = parse_motion(keys, p, out);
    if st == ParseState::Done {
        out.kind = CmdKind::Operator;
        return whole(keys, p + used);
    }
    st
}

pub fn parse(keys: &[u32], visual: bool, recording: bool, out: &mut VimCmd) -> ParseState {
    *out = VimCmd::default();
    let n = keys.len();
    let mut pos = 0;
    let mut count1 = 0;
    // Register and count, in any order
    loop {
        if pos >= n {
            return ParseState::Incomplete;
        }
        let k = keys[pos];
        if k == '"' as u32 {
            if pos + 1 >= n {
                return ParseState::Incomplete;
            }
            if keys[pos + 1] == KEY_ESC {
                return ParseState::Invalid;
            }
            out.reg = keys[pos + 1];
            pos += 2;
            continue;
        }
        if is_digit(k, count1 > 0) {
            count1 = add_digit(count1, k);
            pos += 1;
            continue;
        }
        break;
    }
    out.count = count1;

    if visual {
        return parse_visual(keys, pos, recording, out);
    }

    // Operator pending
    let mut op = [0u32; 2];
    let (used, st) = parse_operator(keys, pos, &mut op);
    if st == ParseState::Incomplete {
        // "g" alone may also start a g-motion or a g-command
        return ParseState::Incomplete;
    }
    if st == ParseState::Done {
        out.op = op;
        return parse_operand(keys, pos + used, op, out);
    }

    let (used, st) = parse_motion(keys, pos, out);
    if st == ParseState::Done {
        out.kind = CmdKind::Motion;
        return whole(keys, pos + used);
    }
    let (used, st2) = parse_simple(keys, pos, false, recording, out);
    if st2 == ParseState::Done {
        out.kind = CmdKind::Simple;
        return whole(keys, pos + used);
    }
    if st == ParseState::Incomplete || st2 == ParseState::Incomplete {
        ParseState::Incomplete
    } else {
        ParseState::Invalid
    }
}

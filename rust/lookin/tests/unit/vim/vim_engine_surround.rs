//! ys, cs, ds and gS (pairs around a text) and gc (comments)

use crate::support::vim_typing::{buffer, shown, type_keys};
use crate::support::Suite;
use lookin::vim::vim_engine::{VimEngine, VimHost};
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "vim_engine_surround",
    display: false,
    cases: &[("surround", surround), ("comments", comments)],
    ..Suite::BASE
};

struct Code;

impl VimHost for Code {
    fn toggle_comment(&self, text: &[u8]) -> Option<Vec<u8>> {
        let text = String::from_utf8_lossy(text);
        let on = text.lines().all(|l| l.starts_with('#'));
        let line = |l: &str| if on { l[1..].to_string() } else { format!("#{l}") };
        Some(text.lines().map(line).collect::<Vec<_>>().join("\n").into_bytes())
    }
}

#[track_caller]
fn check(text: &str, keys: &str, want: &str) {
    let e = VimEngine::new(&buffer(text), Some(Rc::new(Code)));
    type_keys(&e, keys);
    assert_eq!(shown(&e), want, "{keys}");
}

fn surround() {
    check("one t|wo three", "ysiw)", "one |(two) three");
    check("one t|wo three", "ysaw(", "one |( two ) three");
    check("one t|wo three", "ys2w\"", "one t|\"wo three\"");
    check("  one t|wo", "yss]", "  |[one two]");
    check("one t|wo", "ysiwt<BS>", "one t|wo"); // the tag is not complete
    check("one t|wo", "ysiw<lt>a href=\"x\">", "one |<a href=\"x\">two</a>");
    check("one t|wo", "ysiwtb<CR>", "one |<b>two</b>");
    check("f(a, |b)", "cs)]", "f|[a, b]");
    check("f( a|b )", "ds(", "f|ab");
    check("f( a|b )", "ds)", "f| ab ");
    check("x \"a |b\" y", "cs\"'", "x |'a b' y");
    check("x 'a |b' y", "ds'", "x |a b y");
    check("x *a |b* y", "cs*_", "x |_a b_ y");
    check("<p>a <i>|b</i></p>", "cst<lt>em>", "<p>a |<em>b</em></p>");
    check("<p>a <i>|b</i></p>", "dst", "<p>a |b</p>");
    check("|a (b)", "ds)", "|a (b)"); // not around the cursor
    check("one |two three", "vegS}", "one |{two} three");
    check("a\n  o|ne\n  two\nb", "VjgS{", "a\n  |{\n      one\n      two\n  }\nb");
    check("o|ne two", "ysiw)w.", "(|(one)) two");
    check("o|ne two", "ysiw)Wysiw)u", "(one) |two");
    check("a|a bb", "ysiw\"W.", "\"aa\" |\"bb\"");
    // Registers are kept, an unknown pair does nothing
    check("o|ne two", "yiwysiw)P", "on|e(one) two");
    check("o|ne", "ysiwz", "o|ne");
}

fn comments() {
    check("a\n|b\nc", "gcc", "a\n|#b\nc");
    check("a\n|b\nc", "gccgcc", "a\n|b\nc");
    check("|a\nb\nc", "gcj", "|#a\n#b\nc");
    check("|a\nb\nc", "gccj.", "#a\n|#b\nc");
    check("|a\nb\nc", "Vjgc", "|#a\n#b\nc");
    check("|a\nb\n\nc", "gcipu", "|a\nb\n\nc");
    let e = VimEngine::new(&buffer("|a"), None);
    type_keys(&e, "gcc");
    assert_eq!(shown(&e), "|a");
}

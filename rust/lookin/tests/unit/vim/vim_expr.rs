//! The expressions of Ctrl+R =

use crate::support::vim_typing::{buffer, shown, type_keys};
use crate::support::Suite;
use lookin::vim::vim_engine::VimEngine;
use lookin::vim::vim_expr::{eval, Value};

pub const SUITE: Suite = Suite {
    name: "vim_expr",
    display: false,
    cases: &[("values", values), ("errors", errors), ("typed", typed)],
    ..Suite::BASE
};

fn lookup(name: &str, args: &[Value]) -> Option<Value> {
    match name {
        "@a" => Some(Value::Text("12".into())),
        "line" => args.first().map(|_| Value::Int(7)),
        _ => None,
    }
}

#[track_caller]
fn is(text: &str, want: &str) {
    assert_eq!(eval(text, &lookup).map(|v| v.text()).as_deref(), Ok(want), "{text}");
}

fn values() {
    is("1+2*3", "7");
    is("(1+2) * 3", "9");
    is("7/2", "3");
    is("-7/2", "-3");
    is("7 % 4", "3");
    is("7/2.0", "3.5");
    is("0.1+0.2", "0.3");
    is("1.0", "1.0");
    is("1234567.0", "1234567.0");
    is("0x1f + 0b11", "34");
    is("--3 - -1", "4");
    is("'a' . 'b' .. \"c\\n\"", "abc\n");
    is("'it''s'", "it's");
    is("'3 cats' + 2", "5");
    is("@a * 2", "24");
    is("line('.') + 1", "8");
    is("repeat('-', 3+1)", "----");
    is("pow(2, 10)", "1024.0");
    is("float2nr(round(2.6))", "3");
    is("sqrt(2)", "1.414214");
    is("12345.678901234", "12345.678901");
    is("0.00001", "1.0e-5");
    is("123456789012345678.0", "1.234568e17");
    is("abs(-3) . toupper('é')", "3É");
}

fn errors() {
    for (text, want) in [
        ("", "E15: Invalid expression: "),
        ("1+", "E15: Invalid expression: 1+"),
        ("1 2", "E15: Invalid expression: 1 2"),
        ("(1", "E110: Missing ')'"),
        ("'a", "E114: Missing quote"),
        ("\"a\\", "E114: Missing quote"),
        ("1/0", "E1154: Divide by zero"),
        ("foo", "E121: Undefined variable: foo"),
        ("foo(1)", "E117: Unknown function: foo"),
        ("abs(1", "E15: Invalid expression: abs(1"),
        ("0x", "E15: Invalid expression: 0x"),
        ("99999999999999999999", "E1510: Value too large"),
        ("repeat('ab', 999999999)", "E1510: Value too large"),
    ] {
        assert_eq!(eval(text, &lookup), Err(want.to_string()), "{text}");
    }
    assert!(eval(&"(".repeat(100_000), &lookup).is_err());
}

fn typed() {
    let check = |text: &str, keys: &str, want: &str| {
        let e = VimEngine::new(&buffer(text), None);
        type_keys(&e, keys);
        assert_eq!(shown(&e), want, "{keys}");
    };
    check("a|b", "i<C-r>=6*7<CR>x<Esc>", "a42|xb");
    check("a|b", "a<C-r>=6*7<CR><Esc>", "ab4|2");
    check("|a\nb", "A<C-r>=line('.')<CR><Esc>j.", "a1\nb|1"); // the text is repeated
    check("a|b", "i<C-r>=6*<Esc>x<Esc>", "a|xb"); // given up: still in Insert
    check("a|b", "i<C-r>=6*<CR>x<Esc>", "a|xb"); // an error
    check("a|b", "ix<C-r>=1<CR>y<Esc>u", "a|b"); // one undo step
    check("|a\nb", "qqA<C-r>=line('.')<CR><Esc>jq@q", "a1\nb|2"); // a macro computes again
    check("|foo\n", "jif<C-x><C-n><Esc>", "foo\nfo|o");
    check("|a", "i<C-x>x<Esc>", "|xa"); // Ctrl+X alone does nothing
}

//! emacs_regex: the syntax of Emacs (what is a character and what is not),
//! the errors, the matches in characters, the replacement text

use crate::support::Suite;
use gtk4::glib::GString;
use lookin::editor::emacs_regex::{compile, expand, has_upper, matches, quote, Match};

pub const SUITE: Suite = Suite {
    name: "emacs_regex",
    cases: &[("syntax", syntax), ("errors", errors), ("found", found), ("replacement", replacement)],
    ..Suite::BASE
};

fn all(pattern: &str, text: &str, from: i32, cut: bool) -> Vec<Match> {
    let re = compile(pattern).unwrap_or_else(|e| panic!("{pattern}: {e}"));
    let mut out = Vec::new();
    matches(&re, GString::from(text).as_gstr(), from, cut, |m| {
        out.push(m);
        true
    });
    out
}

fn syntax() {
    // pattern, text, the texts found between "|"
    const CASES: &[(&str, &str, &str)] = &[
        ("(a|b){2}", "(a|b){2} ab", "(a|b){2}"),
        ("\\(a\\|b\\)+", "aab c b", "aab|b"),
        ("\\(?:ab\\)\\{2\\}", "ababab", "abab"),
        ("a\\{2,\\}", "a aa aaa", "aa|aaa"),
        ("ba\\{,1\\}", "b ba baa", "b|ba|ba"),
        ("\\(?1:a\\)\\1", "aa", "aa"),
        ("\\(.\\)\\1", "xaab", "aa"),
        ("\\(a\\)\\10", "aa0", "aa0"),
        ("*a", "*a a", "*a"),
        ("\\(*a\\)", "*a", "*a"),
        ("^*a", "*a", "*a"),
        ("^^a", "^a", "^a"),
        ("a^b$c", "a^b$c", "a^b$c"),
        ("^a$", "a\nb\na", "a|a"),
        ("^\\(a\\|b$\\)", "ax\nb\nbx", "a|b"),
        ("a+?", "aaa", "a|a|a"),
        ("a*+b", "aab", "aab"),
        ("a.c", "abc a\nc", "abc"),
        ("a\\nb", "a\nb", "a\nb"),
        ("[]a]+", "x]a", "]a"),
        ("[^]a]", "]ab", "b"),
        ("[\\n]+", "n\\", "n\\"), // no escapes in a collection
        ("[[:digit:]_-]+", "a1_-2", "1_-2"),
        ("[a[:]+", "[a:", "[a:"),
        ("[[:nonascii:]]", "aé", "é"),
        ("\\<a\\w*\\>", "ab ba a", "ab|a"),
        ("\\_<ab\\_>", "ab abc", "ab"),
        ("\\`a", "a\na", "a"),
        ("a\\'", "a\na", "a"),
        ("a\\s-+b\\S-", "a  bc", "a  bc"),
        ("a\\.b", "a.b axb", "a.b"),
        ("été", "Été", "Été"),
        ("Foo", "foo Foo", "Foo"),
        ("\\Wfoo", " FOO", " FOO"),
    ];
    let mut wrong = String::new();
    for &(pattern, text, want) in CASES {
        let found: Vec<String> = all(pattern, text, 0, false).iter().map(|m| m.groups[0].clone().unwrap()).collect();
        if found.join("|") != want {
            wrong.push_str(&format!("{pattern} in {text:?}: {found:?}, not {want:?}\n"));
        }
    }
    assert!(wrong.is_empty(), "DIFF {wrong}");
    let odd = "a.*+?[^$\\(b)";
    assert_eq!(all(&quote(odd), odd, 0, false).len(), 1);
    assert!(has_upper("aB") && !has_upper("\\Wa") && !has_upper("a\\\\b"));
}

fn errors() {
    for (pattern, said) in [
        ("\\(a", "Unmatched ( or \\("),
        ("a\\)", "Unmatched ) or \\)"),
        ("[a", "Unmatched [ or [^"),
        ("[]", "Unmatched [ or [^"),
        ("a\\", "Trailing backslash"),
        ("a\\{2", "Unmatched \\{"),
        ("a\\{x\\}", "Invalid content of \\{\\}"),
        ("\\1", "Invalid regular expression"),
        ("[z-a]", "Invalid regular expression"),
        ("\\sx", "Invalid syntax designator"),
        ("\\cg", "\\c is not supported"),
        ("\\_x", "Invalid regular expression"),
    ] {
        assert_eq!(compile(pattern).err().as_deref(), Some(said), "{pattern}");
    }
}

fn found() {
    let at = |m: Vec<Match>| m.iter().map(|m| (m.start, m.end)).collect::<Vec<_>>();
    // characters, not bytes; empty matches go on
    assert_eq!(at(all("é+", "aéé bé", 0, false)), [(1, 3), (5, 6)]);
    assert_eq!(at(all("é+", "aéé bé", 2, false)), [(2, 3), (5, 6)]);
    assert_eq!(at(all("^", "a\nb\n", 0, false)), [(0, 0), (2, 2), (4, 4)]);
    assert_eq!(at(all("x*", "axb", 0, false)), [(0, 0), (1, 2), (2, 2), (3, 3)]);
    assert_eq!(at(all("^a", "ba", 1, false)), []);
    assert_eq!(at(all("a", "a", 2, false)), []);
    // the text goes on after its end
    assert_eq!(at(all("a$", "a\na", 0, true)), [(0, 1)]);
    let groups = all("\\(a\\)\\|\\(b\\)", "b", 0, false).remove(0).groups;
    assert_eq!(groups, [Some("b".to_string()), None, Some("b".to_string())]);
}

fn replacement() {
    let groups = [Some("ab".to_string()), None, Some("b".to_string())];
    for (rep, want) in [
        ("<\\&>", Some("<ab>")),
        ("\\2\\1\\3-", Some("b-")),
        ("\\#", Some("7")),
        ("\\\\&", Some("\\&")),
        ("a\\nb\\t", Some("a\nb\t")),
        ("$1&", Some("$1&")),
        ("\\q", None),
        ("a\\", None),
    ] {
        assert_eq!(expand(rep, &groups, 7).as_deref(), want, "{rep}");
    }
}

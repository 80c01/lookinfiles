//! tab_tree: the editor tabs of a workspace as text.

use crate::support::Suite;
use lookin::workspace::tab_tree::*;

pub const SUITE: Suite = Suite {
    name: "tab_tree",
    display: false,
    cases: &[
        ("round_trip", round_trip),
        ("fields", fields),
        ("build", build),
        ("invalid", invalid),
        ("counts", counts),
    ],
    ..Suite::BASE
};

fn parse(text: &str) -> Option<TabTreeNode> {
    tab_tree_parse(text.as_bytes())
}

fn to_string(n: Option<&TabTreeNode>) -> String {
    String::from_utf8(tab_tree_to_string(n)).unwrap()
}

fn round_trip() {
    let texts = [
        "[0]",
        "[0*,2,5!]",
        "H:0.500([0*,2],V:0.400([1!],[0]))",
        "H:0.500([0,t*],[t])",
        "V:0.700([0],[o,o*,t])",
        "V:0.300(H:0.700([3],[4*!]),[1])",
    ];
    for text in texts {
        let n = parse(text);
        assert!(n.is_some());
        assert_eq!(to_string(n.as_ref()), text);
    }
}

fn fields() {
    let n = parse("H:0.250([0*,2],[1!])").unwrap();
    assert!(!n.is_notebook);
    assert!(!n.vertical);
    assert!((n.frac - 0.25).abs() <= 1e-9);
    let (first, second) = (n.first.as_deref().unwrap(), n.second.as_deref().unwrap());
    assert!(first.is_notebook);
    assert_eq!(first.tabs.len(), 2);
    assert_eq!(first.tabs[1], 2);
    assert_eq!(first.current, 0);
    assert_eq!(first.focused, -1);
    assert_eq!(second.current, -1);
    assert_eq!(second.focused, 0);
    // A terminal tab
    let n = parse("[0,t*]").unwrap();
    assert_eq!(n.tabs[1], TAB_TREE_TERMINAL);
    assert_eq!(n.current, 1);
    // The fraction is clamped
    let n = parse("V:1.5([0],[1])").unwrap();
    assert!((n.frac - 0.95).abs() <= 1e-9);
}

fn build() {
    let mut a = tab_tree_notebook_new();
    tab_tree_notebook_add(&mut a, 3);
    a.current = tab_tree_notebook_add(&mut a, 1) as i32;
    let mut b = tab_tree_notebook_new();
    b.focused = tab_tree_notebook_add(&mut b, 0) as i32;
    let n = tab_tree_split_new(true, 0.6, Some(a), Some(b));
    assert_eq!(to_string(n.as_ref()), "V:0.600([3,1*],[0!])");
    // A split with one side missing is that side
    let mut a = tab_tree_notebook_new();
    tab_tree_notebook_add(&mut a, 0);
    let n = tab_tree_split_new(false, 0.5, None, Some(a.clone()));
    assert!(n == Some(a));
    assert!(tab_tree_split_new(false, 0.5, None, None).is_none());
    assert_eq!(to_string(None), "");
}

fn invalid() {
    let bad = [
        "",
        "[]",
        "[",
        "[0,]",
        "[,0]",
        "[a]",
        "[0]x",
        "H:0.5([0])",
        "H:([0],[1])",
        "X:0.5([0],[1])",
        "H:0.5([0],[1]",
        "[99999999999]",
        "T",
        "[tt]",
        "[t1]",
    ];
    for text in bad {
        assert!(parse(text).is_none(), "{text}");
    }
}

fn counts() {
    assert_eq!(tab_tree_notebook_count(None), 0);
    assert_eq!(tab_tree_terminal_count(None), 0);
    let n = parse("H:0.500([0,t],V:0.400([t,t*],[1]))");
    assert!(n.is_some());
    assert_eq!(tab_tree_notebook_count(n.as_ref()), 3);
    assert_eq!(tab_tree_terminal_count(n.as_ref()), 3);
}

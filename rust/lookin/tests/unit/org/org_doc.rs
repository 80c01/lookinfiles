//! org_doc: Org-mode headings, structure editing, TODO keywords, priorities,
//! tags, planning, clock, lists, checkboxes, statistics cookies, links and
//! templates. "‸" marks the cursor.

use crate::support::org_test_util::{doc_vec, doc_vec_text, lines_vec};
use crate::support::Suite;
use lookin::org::org_doc::{
    org_clock_in, org_clock_out, org_collect_tags, org_entry_end, org_expand_template, org_fold_kind, org_get_tags,
    org_heading_at, org_heading_build, org_heading_next, org_heading_parent, org_heading_parse, org_insert_heading,
    org_link_at, org_link_find_internal, org_link_format, org_move_subtree, org_priority, org_promote,
    org_set_planning, org_set_tags, org_startup_visibility, org_subtree_end, org_todo_config_new, org_todo_cycle,
    org_todo_is_done, org_toggle_heading, Lines, OrgHeading, OrgPos, OrgSwap, OrgTodoConfig,
};
use lookin::org::org_list::{
    org_ctrl_c_minus, org_cycle_bullet, org_indent_item, org_insert_item, org_item_parse, org_move_item,
    org_toggle_checkbox, org_update_statistics,
};
use lookin::org::org_time::Now;
use std::ffi::c_int;

pub const SUITE: Suite = Suite {
    name: "org_doc",
    display: false,
    cases: &[
        ("heading_parse", heading_parse),
        ("heading_build_tags_column", heading_build_tags_column),
        ("subtree_bounds", subtree_bounds),
        ("promote_demote", promote_demote),
        ("move_subtree", move_subtree),
        ("insert_heading", insert_heading),
        ("toggle_heading", toggle_heading),
        ("todo_cycle", todo_cycle),
        ("todo_logdone_and_repeat", todo_logdone_and_repeat),
        ("todo_log_state", todo_log_state),
        ("priority", priority),
        ("tags", tags),
        ("startup_visibility", startup_visibility),
        ("collect_tags", collect_tags),
        ("planning", planning),
        ("clock", clock),
        ("item_parse", item_parse),
        ("insert_item", insert_item),
        ("indent_item", indent_item),
        ("move_item", move_item),
        ("cycle_bullet", cycle_bullet),
        ("checkbox", checkbox),
        ("todo_statistics", todo_statistics),
        ("links", links),
        ("templates", templates),
    ],
    ..Suite::BASE
};

// OrgFoldKind of org/org_doc.rs
use lookin::org::org_doc::{ORG_FOLD_DRAWER, ORG_FOLD_HEADING, ORG_FOLD_NONE};
const ORG_FOLD_BLOCK: c_int = 3;
// OrgStartupVisibility of org/org_doc.rs
const ORG_STARTUP_SHOW_ALL: c_int = 0;
const ORG_STARTUP_OVERVIEW: c_int = 1;
const ORG_STARTUP_CONTENTS: c_int = 2;

/// Run op on before; check the text (with cursor) after it
fn check<D>(before: &str, op: fn(&mut Lines, &mut OrgPos, D) -> bool, data: D, ok: bool, after: &str) {
    let mut pos = OrgPos::default();
    let mut lines = doc_vec(before, &mut pos);
    let r = op(&mut lines, &mut pos, data);
    assert_eq!(r, ok);
    assert_eq!(doc_vec_text(&lines, &pos), after);
}

fn fixed_now() -> Now {
    Now::new(&gtk4::glib::TimeZone::utc(), 2026, 10, 29, 9, 30, 0.0).expect("a date")
}

fn config_new(lines: &Lines) -> OrgTodoConfig {
    org_todo_config_new(lines)
}

// ---- Operations wrapped for check() ----

fn op_promote(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    org_promote(lines, p, -1, d != 0, &mut None)
}
fn op_demote(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    org_promote(lines, p, 1, d != 0, &mut None)
}
fn op_move(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    org_move_subtree(lines, p, d, &mut OrgSwap::default(), &mut None)
}
fn op_insert_heading(lines: &mut Lines, p: &mut OrgPos, flags: c_int) -> bool {
    let cfg = config_new(lines);
    org_insert_heading(lines, p, Some(&cfg), (flags & 1) != 0, (flags & 2) != 0)
}
fn op_todo(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    let cfg = config_new(lines);
    let h = org_heading_at(lines, p.line);
    org_todo_cycle(lines, p, h, &cfg, d, Some(&fixed_now()), &mut None)
}
fn op_priority(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    let cfg = config_new(lines);
    let line = p.line;
    org_priority(lines, p, line, Some(&cfg), d, 0)
}
fn op_tags(lines: &mut Lines, p: &mut OrgPos, d: Option<&str>) -> bool {
    let cfg = config_new(lines);
    let line = p.line;
    org_set_tags(lines, p, line, Some(&cfg), d.unwrap_or_default().as_bytes())
}
fn op_schedule(lines: &mut Lines, p: &mut OrgPos, d: Option<&str>) -> bool {
    let h = org_heading_at(lines, p.line);
    org_set_planning(lines, p, h, b"SCHEDULED", d.map(str::as_bytes))
}
fn op_deadline(lines: &mut Lines, p: &mut OrgPos, d: Option<&str>) -> bool {
    let h = org_heading_at(lines, p.line);
    org_set_planning(lines, p, h, b"DEADLINE", d.map(str::as_bytes))
}
fn op_toggle_heading(lines: &mut Lines, p: &mut OrgPos, _d: Option<&str>) -> bool {
    org_toggle_heading(lines, p)
}
fn op_insert_item(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    org_insert_item(lines, p, d != 0)
}
fn op_indent_item(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    org_indent_item(lines, p, d, &mut None)
}
fn op_move_item(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    org_move_item(lines, p, d, None, &mut None)
}
fn op_bullet(lines: &mut Lines, p: &mut OrgPos, d: c_int) -> bool {
    org_cycle_bullet(lines, p, d)
}
fn op_checkbox(lines: &mut Lines, p: &mut OrgPos, _d: Option<&str>) -> bool {
    let cfg = config_new(lines);
    let r = org_toggle_checkbox(lines, p, &mut None);
    if r {
        org_update_statistics(lines, Some(&cfg));
    }
    r
}
fn op_ctrl_c_minus(lines: &mut Lines, p: &mut OrgPos, _d: Option<&str>) -> bool {
    org_ctrl_c_minus(lines, p)
}
fn op_template(lines: &mut Lines, p: &mut OrgPos, _d: Option<&str>) -> bool {
    org_expand_template(lines, p)
}
fn op_clock_in(lines: &mut Lines, p: &mut OrgPos, _d: Option<&str>) -> bool {
    let h = org_heading_at(lines, p.line);
    org_clock_in(lines, p, h, &fixed_now(), &mut None)
}
fn op_clock_out(lines: &mut Lines, p: &mut OrgPos, _d: Option<&str>) -> bool {
    let later = fixed_now().add_minutes(95).expect("a date");
    org_clock_out(lines, p, &later, &mut None)
}

// ---- Tests ----

fn heading_parse() {
    let lines = lines_vec("#+TODO: TODO NEXT(n) | DONE CANCELLED\n");
    let cfg = config_new(&lines);
    let h = org_heading_parse(b"** NEXT [#A] Write tests   :work:urgent:", Some(&cfg)).expect("a heading");
    assert_eq!(h.level, 2);
    assert_eq!(h.keyword.as_deref(), Some(&b"NEXT"[..]));
    assert_eq!(h.priority, b'A');
    assert_eq!(h.title.as_deref(), Some(&b"Write tests"[..]));
    assert_eq!(h.tags.as_deref(), Some(&b":work:urgent:"[..]));
    let h = org_heading_parse(b"* TODOS are not keywords", Some(&cfg)).expect("a heading");
    assert!(h.keyword.is_none());
    assert_eq!(h.title.as_deref(), Some(&b"TODOS are not keywords"[..]));
    assert!(org_heading_parse(b"*bold* text", Some(&cfg)).is_none());
    assert!(org_todo_is_done(Some(&cfg), b"CANCELLED"));
    assert!(!org_todo_is_done(Some(&cfg), b"NEXT"));
}

fn heading_build_tags_column() {
    let h = OrgHeading { level: 1, title: Some(b"Title".to_vec()), tags: Some(b":a:".to_vec()), ..Default::default() };
    let s = String::from_utf8(org_heading_build(&h)).unwrap();
    assert_eq!(s.chars().count(), 77);
    assert!(s.starts_with("* Title "));
    assert!(s.ends_with(" :a:"));
}

fn subtree_bounds() {
    let mut lines = lines_vec("* A\ntext\n** B\nb\n* C\n");
    let mut last = -1;
    assert_eq!(org_subtree_end(&lines, 0), 4);
    assert_eq!(org_entry_end(&lines, 0), 2);
    assert_eq!(org_subtree_end(&lines, 4), 5); // final newline excluded
    assert_eq!(org_heading_parent(&lines, 2), 0);
    assert_eq!(org_heading_next(&lines, 1, 1, true), 4);
    assert_eq!(org_heading_next(&lines, 2, 1, true), -1);
    assert_eq!(org_heading_next(&lines, 4, -1, true), 0);
    assert_eq!(org_fold_kind(&lines, 0, &mut last), ORG_FOLD_HEADING);
    assert_eq!(last, 3);

    lines = lines_vec("* A\n:PROPERTIES:\n:ID: 1\n:END:\n#+begin_src c\nx;\n#+END_SRC\n");
    assert_eq!(org_fold_kind(&lines, 1, &mut last), ORG_FOLD_DRAWER);
    assert_eq!(last, 3);
    assert_eq!(org_fold_kind(&lines, 4, &mut last), ORG_FOLD_BLOCK);
    assert_eq!(last, 6);
    assert_eq!(org_fold_kind(&lines, 2, &mut last), ORG_FOLD_NONE);
}

fn todo_cycle() {
    check("* Task‸\n", op_todo, 1, true, "* TODO Task‸\n");
    check("* TODO Task‸\n", op_todo, 1, true, "* DONE Task‸\n");
    check("* DONE Task‸\n", op_todo, 1, true, "* Task‸\n");
    check("* Task‸\n", op_todo, -1, true, "* DONE Task‸\n");
    // Custom sequence, cursor anywhere in the entry
    check(
        "#+TODO: TODO NEXT | DONE\n* NEXT Task\nbody‸\n",
        op_todo,
        1,
        true,
        "#+TODO: TODO NEXT | DONE\n* DONE Task\nbody‸\n",
    );
    // Tags stay aligned
    let want = format!("* TODO Task‸{:63}:x:\n", "");
    check("* Task‸ :x:\n", op_todo, 1, true, &want);
}

fn tags() {
    let want = format!("* Task‸{:60}:work:home:\n", "");
    check("* Task‸\n", op_tags, Some("work home"), true, &want);
    check("* Task‸ :a:\n", op_tags, Some(""), true, "* Task‸\n");
    let lines = lines_vec("* T :a:b:");
    assert_eq!(org_get_tags(&lines, 0, None).as_deref(), Some(&b":a:b:"[..]));
}

fn startup_visibility() {
    const CASES: &[(&str, c_int)] = &[
        ("* A\n", ORG_STARTUP_OVERVIEW),
        ("#+STARTUP: content\n* A\n", ORG_STARTUP_CONTENTS),
        ("#+startup: logdone showall\n", ORG_STARTUP_SHOW_ALL),
        ("#+STARTUP: nofold\n#+STARTUP: fold\n", ORG_STARTUP_OVERVIEW),
        ("#+STARTUP: showeverything\n", ORG_STARTUP_SHOW_ALL),
    ];
    for &(text, vis) in CASES {
        assert_eq!(org_startup_visibility(&lines_vec(text)), vis);
    }
}

fn collect_tags() {
    let lines = lines_vec("#+TAGS: { home work(w) } urgent\n* A :work:x:\n* B :x:\ntext :not:\n");
    let tags = org_collect_tags(&lines, None);
    assert_eq!(tags, [&b"home"[..], b"urgent", b"work", b"x"]);
}

fn item_parse() {
    let it = org_item_parse(b"  - [X] done").expect("an item");
    assert_eq!(it.indent, 2);
    assert_eq!(it.bullet(), b"-");
    assert_eq!(it.checkbox, b'X');
    assert_eq!(it.content, 8);
    let it = org_item_parse(b"12) twelve").expect("an item");
    assert!(it.ordered);
    assert_eq!(it.number, 12);
    assert!(org_item_parse(b"* heading").is_none());
    assert!(org_item_parse(b"  * star item").is_some());
    assert!(org_item_parse(b"-----").is_none());
    assert!(org_item_parse(b"-1 is negative").is_none());
}

fn links() {
    let line = b"See [[https://example.org][the site]] or http://x.y/z now";
    assert_eq!(org_link_at(line, 6).as_deref(), Some(&b"https://example.org"[..]));
    assert_eq!(org_link_at(line, 45).as_deref(), Some(&b"http://x.y/z"[..]));
    assert!(org_link_at(line, 1).is_none());
    assert_eq!(org_link_format(b"file:a.org", Some(b"A")), b"[[file:a.org][A]]");
    assert_eq!(org_link_format(b"x", Some(b"")), b"[[x]]");

    let lines =
        lines_vec("* TODO Intro :a:\n** Details\n:PROPERTIES:\n:CUSTOM_ID: det\n:END:\n<<here>> text\n#+NAME: tbl\n");
    assert_eq!(org_link_find_internal(&lines, None, b"*Details"), 1);
    let cfg = config_new(&lines);
    assert_eq!(org_link_find_internal(&lines, Some(&cfg), b"*Intro"), 0);
    assert_eq!(org_link_find_internal(&lines, None, b"#det"), 1);
    assert_eq!(org_link_find_internal(&lines, None, b"here"), 5);
    assert_eq!(org_link_find_internal(&lines, None, b"tbl"), 6);
    assert_eq!(org_link_find_internal(&lines, None, b"nowhere"), -1);
}

fn promote_demote() {
    check("** A‸\n*** B\n", op_promote, 0, true, "* A‸\n*** B\n");
    check("** A‸\n*** B\n", op_promote, 1, true, "* A‸\n** B\n");
    check("* A‸\n** B\n", op_demote, 1, true, "** A‸\n*** B\n");
    check("* A‸\n", op_promote, 0, false, "* A‸\n");
}

fn move_subtree() {
    check("* A\na\n* B‸\nb\n", op_move, -1, true, "* B‸\nb\n* A\na\n");
    check("* A‸\na\n** A1\n* B\nb\n", op_move, 1, true, "* B\nb\n* A‸\na\n** A1\n");
    check("* A\n** B‸\n* C\n", op_move, -1, false, "* A\n** B‸\n* C\n");
    check("* A‸\n", op_move, 1, false, "* A‸\n");
}

fn insert_heading() {
    // After the subtree when on a heading
    check("* A‸\na\n** A1\n* B\n", op_insert_heading, 0, true, "* A\na\n** A1\n* ‸\n* B\n");
    // At column 0 of a heading: above
    check("‸** A\n", op_insert_heading, 0, true, "** ‸\n** A\n");
    // In body text: split the line
    check("* A\nsome‸ text\n", op_insert_heading, 0, true, "* A\nsome\n* ‸text\n");
    // Respect content, TODO
    check("* A\nbo‸dy\n\n* B\n", op_insert_heading, 3, true, "* A\nbody\n* TODO ‸\n\n* B\n");
    // No heading yet
    check("‸", op_insert_heading, 0, true, "* ‸");
}

fn toggle_heading() {
    check("* A\ntext‸\n", op_toggle_heading, None, true, "* A\n** text‸\n");
    check("** A‸\n", op_toggle_heading, None, true, "A‸\n");
    check("- [X] done‸\n", op_toggle_heading, None, true, "* DONE done‸\n");
}

fn todo_logdone_and_repeat() {
    check(
        "#+STARTUP: logdone\n* TODO Task‸\n",
        op_todo,
        1,
        true,
        "#+STARTUP: logdone\n* DONE Task‸\nCLOSED: [2026-10-29 Thu 09:30]\n",
    );
    check(
        "* DONE Task‸\nCLOSED: [2026-10-29 Thu 09:30] SCHEDULED: <2026-10-28 Wed>\n",
        op_todo,
        -1,
        true,
        "* TODO Task‸\nSCHEDULED: <2026-10-28 Wed>\n",
    );
    check("* DONE Task‸\nCLOSED: [2026-10-29 Thu 09:30]\nbody\n", op_todo, -1, true, "* TODO Task‸\nbody\n");
    // A repeating entry is not closed: its date moves on
    check(
        "* TODO Water plants‸\nSCHEDULED: <2026-10-27 Tue +1w>\n",
        op_todo,
        1,
        true,
        "* TODO Water plants‸\nSCHEDULED: <2026-11-03 Tue +1w>\n",
    );
}

fn todo_log_state() {
    // '!' logs entering the state, newest line first, after planning
    check("#+TODO: TODO RUNNING(r!) | DONE\n* TODO Task‸\nSCHEDULED: <2026-10-30 Fri>\nbody\n", op_todo, 1, true, "#+TODO: TODO RUNNING(r!) | DONE\n* RUNNING Task‸\nSCHEDULED: <2026-10-30 Fri>\n- State \"RUNNING\"    from \"TODO\"       [2026-10-29 Thu 09:30]\nbody\n");
    // "/!" logs leaving it; no keyword before gives an empty "from"
    check(
        "#+TODO: TODO(t/!) | DONE\n* TODO Task‸\n",
        op_todo,
        1,
        true,
        "#+TODO: TODO(t/!) | DONE\n* DONE Task‸\n- State \"DONE\"       from \"TODO\"       [2026-10-29 Thu 09:30]\n",
    );
    check(
        "#+TODO: TODO(!) | DONE\n* Task‸\n",
        op_todo,
        1,
        true,
        "#+TODO: TODO(!) | DONE\n* TODO Task‸\n- State \"TODO\"       from              [2026-10-29 Thu 09:30]\n",
    );
    // Unflagged keywords log nothing
    check(
        "#+TODO: TODO RUNNING(r!) | DONE\n* RUNNING Task‸\n",
        op_todo,
        1,
        true,
        "#+TODO: TODO RUNNING(r!) | DONE\n* DONE Task‸\n",
    );
    // logdrawer: into a :LOGBOOK: drawer, after the property drawer
    check("#+STARTUP: logdrawer\n#+TODO: TODO RUNNING(!) | DONE(!)\n* TODO Task‸\n:PROPERTIES:\n:ID: 1\n:END:\n", op_todo, 1, true, "#+STARTUP: logdrawer\n#+TODO: TODO RUNNING(!) | DONE(!)\n* RUNNING Task‸\n:PROPERTIES:\n:ID: 1\n:END:\n:LOGBOOK:\n- State \"RUNNING\"    from \"TODO\"       [2026-10-29 Thu 09:30]\n:END:\n");
    check("#+STARTUP: logdrawer\n#+TODO: TODO RUNNING(!) | DONE(!)\n* RUNNING Task‸\n:LOGBOOK:\n- State \"RUNNING\"    from \"TODO\"       [2026-10-28 Wed 08:00]\n:END:\n", op_todo, 1, true, "#+STARTUP: logdrawer\n#+TODO: TODO RUNNING(!) | DONE(!)\n* DONE Task‸\n:LOGBOOK:\n- State \"DONE\"       from \"RUNNING\"    [2026-10-29 Thu 09:30]\n- State \"RUNNING\"    from \"TODO\"       [2026-10-28 Wed 08:00]\n:END:\n");
}

fn priority() {
    check("* TODO Task‸\n", op_priority, 1, true, "* TODO [#A] Task‸\n");
    check("* [#A] Task‸\n", op_priority, 1, true, "* Task‸\n");
    check("* [#B] Task‸\n", op_priority, -1, true, "* [#C] Task‸\n");
    check("* Task‸\n", op_priority, -1, true, "* [#C] Task‸\n");
}

fn planning() {
    check(
        "* Task‸\nbody\n",
        op_schedule,
        Some("<2026-11-02 Mon>"),
        true,
        "* Task‸\nSCHEDULED: <2026-11-02 Mon>\nbody\n",
    );
    check(
        "* Task\nSCHEDULED: <2026-11-02 Mon>\nbody‸\n",
        op_deadline,
        Some("<2026-11-05 Thu>"),
        true,
        "* Task\nDEADLINE: <2026-11-05 Thu> SCHEDULED: <2026-11-02 Mon>\nbody‸\n",
    );
    check("* Task\nSCHEDULED: <2026-11-02 Mon>\nbody‸\n", op_schedule, None, true, "* Task\nbody‸\n");
}

fn clock() {
    check(
        "* Task‸\nbody\n",
        op_clock_in,
        None,
        true,
        "* Task‸\n:LOGBOOK:\nCLOCK: [2026-10-29 Thu 09:30]\n:END:\nbody\n",
    );
    check(
        "* Task\n:LOGBOOK:\nCLOCK: [2026-10-29 Thu 09:30]\n:END:\nbody‸\n",
        op_clock_out,
        None,
        true,
        "* Task\n:LOGBOOK:\nCLOCK: [2026-10-29 Thu 09:30]--[2026-10-29 Thu 11:05] =>  1:35\n:END:\nbody‸\n",
    );
    check("* Task‸\n", op_clock_out, None, false, "* Task‸\n");
    // A second clock goes on top of the logbook
    check("* Task‸\nSCHEDULED: <2026-11-02 Mon>\n:LOGBOOK:\nCLOCK: [2026-10-28 Wed 10:00]--[2026-10-28 Wed 11:00] =>  1:00\n:END:\n", op_clock_in, None, true, "* Task‸\nSCHEDULED: <2026-11-02 Mon>\n:LOGBOOK:\nCLOCK: [2026-10-29 Thu 09:30]\nCLOCK: [2026-10-28 Wed 10:00]--[2026-10-28 Wed 11:00] =>  1:00\n:END:\n");
}

fn insert_item() {
    check("- a‸\n- b\n", op_insert_item, 0, true, "- a\n- ‸\n- b\n");
    check("1. a‸\n2. b\n", op_insert_item, 0, true, "1. a\n2. ‸\n3. b\n");
    check("- [X] a‸\n  more\n", op_insert_item, 0, true, "- [X] a\n  more\n- [ ] ‸\n");
    check("- first‸ second\n", op_insert_item, 1, true, "- first\n- [ ] ‸second\n");
    check("‸- a\n", op_insert_item, 0, true, "- ‸\n- a\n");
    check("plain‸\n", op_insert_item, 0, false, "plain‸\n");
}

fn indent_item() {
    check("- a\n- b‸\n  - c\n", op_indent_item, 1, true, "- a\n  - b‸\n    - c\n");
    check("- a\n  - b‸\n", op_indent_item, -1, true, "- a\n- b‸\n");
    check("- a‸\n", op_indent_item, 1, false, "- a‸\n");
    check("- a‸\n", op_indent_item, -1, false, "- a‸\n");
    check("1. a\n2. b‸\n3. c\n", op_indent_item, 1, true, "1. a\n   1. b‸\n2. c\n");
}

fn move_item() {
    check("- a\n  sub\n- b‸\n", op_move_item, -1, true, "- b‸\n- a\n  sub\n");
    check("1. a‸\n2. b\n", op_move_item, 1, true, "1. b\n2. a‸\n");
    check("- a‸\n", op_move_item, 1, false, "- a‸\n");
    // Siblings a blank line apart
    check("- a\n\n- b‸\n", op_move_item, -1, true, "- b‸\n- a\n\n");
}

fn cycle_bullet() {
    check("- a‸\n- b\n", op_bullet, 1, true, "+ a‸\n+ b\n");
    check("+ a‸\n+ b\n", op_bullet, 1, true, "1. a‸\n2. b\n");
    check("  + a‸\n", op_bullet, 1, true, "  * a‸\n");
    check("1) a‸\n", op_bullet, 1, true, "- a‸\n");
    check("text‸\n", op_ctrl_c_minus, None, true, "- text‸\n");
}

fn checkbox() {
    check("- [ ] a‸\n", op_checkbox, None, true, "- [X] a‸\n");
    check("- [X] a‸\n", op_checkbox, None, true, "- [ ] a‸\n");
    // Parent follows its children
    check("- [ ] p\n  - [X] a\n  - [ ] b‸\n", op_checkbox, None, true, "- [X] p\n  - [X] a\n  - [X] b‸\n");
    check("- [X] p\n  - [X] a‸\n  - [X] b\n", op_checkbox, None, true, "- [-] p\n  - [ ] a‸\n  - [X] b\n");
    // Children follow their parent
    check("- [ ] p‸\n  - [ ] a\n  - [X] b\n", op_checkbox, None, true, "- [X] p‸\n  - [X] a\n  - [X] b\n");
    // Cookies
    check("* Tasks [/]\n- [ ] a‸\n- [ ] b\n", op_checkbox, None, true, "* Tasks [1/2]\n- [X] a‸\n- [ ] b\n");
    check(
        "- list [%]\n  - [ ] a‸\n  - [X] b\n  - [ ] c\n  - [ ] d\n",
        op_checkbox,
        None,
        true,
        "- list [50%]\n  - [X] a‸\n  - [X] b\n  - [ ] c\n  - [ ] d\n",
    );
    check("- no box‸\n", op_checkbox, None, false, "- no box‸\n");
    // A child partly done: the parent is partly done, even with none done
    check(
        "- [X] p\n  - [-] a\n    - [X] x\n    - [ ] y\n  - [X] b‸\n",
        op_checkbox,
        None,
        true,
        "- [-] p\n  - [-] a\n    - [X] x\n    - [ ] y\n  - [ ] b‸\n",
    );
    // Percentages round down
    check(
        "- list [%]\n  - [ ] a‸\n  - [X] b\n  - [ ] c\n",
        op_checkbox,
        None,
        true,
        "- list [66%]\n  - [X] a‸\n  - [X] b\n  - [ ] c\n",
    );
}

fn todo_statistics() {
    check(
        "* Project [/]\n** TODO a‸\n** DONE b\n** c\n",
        op_todo,
        1,
        true,
        "* Project [2/2]\n** DONE a‸\n** DONE b\n** c\n",
    );
}

fn templates() {
    check("<s‸", op_template, None, true, "#+begin_src ‸\n\n#+end_src");
    check("  <s python‸", op_template, None, true, "  #+begin_src python\n  ‸\n  #+end_src");
    check("<q‸\n", op_template, None, true, "#+begin_quote\n‸\n#+end_quote\n");
    check("<l‸", op_template, None, true, "#+begin_export latex\n‸\n#+end_export");
    check("<z‸", op_template, None, false, "<z‸");
    check("<s‸ x", op_template, None, false, "<s‸ x");
}

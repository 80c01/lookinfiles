//! org_doc: Org-mode headings, structure editing, TODO keywords, priorities,
//! tags, planning, clock, lists, checkboxes, statistics cookies, links and
//! templates. "‸" marks the cursor.

use crate::support::garray::{ptr_len, ptr_str};
use crate::support::org_test_util::{doc_new, doc_text, lines_new, OrgPos};
use crate::support::{borrowed, cstr, owned, Suite};
use glib::ffi::{
    g_date_time_add_minutes, g_date_time_new, g_date_time_unref, g_ptr_array_unref, g_time_zone_new_utc, g_time_zone_unref,
    GDateTime, GPtrArray,
};
use lookin::org::org_doc::{
    org_clock_in, org_clock_out, org_collect_tags, org_entry_end, org_expand_template, org_fold_kind, org_get_tags,
    org_heading_at, org_heading_build, org_heading_clear, org_heading_next, org_heading_parent, org_heading_parse,
    org_insert_heading, org_link_at, org_link_find_internal, org_link_format, org_move_subtree, org_priority, org_promote,
    org_set_planning, org_set_tags, org_startup_visibility, org_subtree_end, org_todo_config_free, org_todo_config_new,
    org_todo_cycle, org_todo_is_done, org_toggle_heading, OrgTodoConfig,
};
use lookin::org::org_list::{
    org_ctrl_c_minus, org_cycle_bullet, org_indent_item, org_insert_item, org_item_parse, org_move_item, org_toggle_checkbox,
    org_update_statistics,
};
use std::ffi::{c_char, c_int, CStr};
use std::ptr::{null, null_mut};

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

// OrgFoldKind of src/org/org_doc.h
const ORG_FOLD_NONE: c_int = 0;
const ORG_FOLD_HEADING: c_int = 1;
const ORG_FOLD_DRAWER: c_int = 2;
const ORG_FOLD_BLOCK: c_int = 3;
// OrgStartupVisibility of src/org/org_doc.h
const ORG_STARTUP_SHOW_ALL: c_int = 0;
const ORG_STARTUP_OVERVIEW: c_int = 1;
const ORG_STARTUP_CONTENTS: c_int = 2;

/// OrgHeading of src/org/org_doc.h (its Rust fields are crate-private)
#[repr(C)]
struct OrgHeading {
    level: c_int,
    keyword: *mut c_char,
    priority: c_char,
    title: *mut c_char,
    tags: *mut c_char,
}

/// OrgItem of src/org/org_doc.h (its Rust fields are private)
#[repr(C)]
#[derive(Default)]
struct OrgItem {
    indent: c_int,
    bullet: [c_char; 12],
    ordered: i32,
    number: c_int,
    checkbox: c_char,
    content: c_int,
}

type Lines = *mut lookin::glib::GPtrArray;

fn l(lines: *mut GPtrArray) -> Lines {
    lines.cast()
}

/// Run op on before; check the text (with cursor) after it
fn check<D>(before: &str, op: fn(*mut GPtrArray, &mut OrgPos, D) -> bool, data: D, ok: bool, after: &str) {
    let mut pos = OrgPos::default();
    let lines = doc_new(before, &mut pos);
    let r = op(lines, &mut pos, data);
    assert_eq!(r, ok);
    let got = doc_text(lines, &pos);
    assert_eq!(got, after);
}

fn fixed_now() -> *mut GDateTime {
    // SAFETY: GLib constructors; the zone unreferenced here
    unsafe {
        let tz = g_time_zone_new_utc();
        let dt = g_date_time_new(tz, 2026, 10, 29, 9, 30, 0.0);
        g_time_zone_unref(tz);
        dt
    }
}

fn config_new(lines: *mut GPtrArray) -> *mut OrgTodoConfig {
    // SAFETY: lines of org_lines_new()
    unsafe { org_todo_config_new(l(lines)) }
}

fn config_free(cfg: *mut OrgTodoConfig) {
    // SAFETY: a config of config_new(), freed once
    unsafe { org_todo_config_free(cfg) };
}

fn heading_at(lines: *mut GPtrArray, line: c_int) -> c_int {
    // SAFETY: lines of org_lines_new()
    unsafe { org_heading_at(l(lines), line) }
}

fn opt(s: &Option<std::ffi::CString>) -> *const c_char {
    s.as_ref().map_or(null(), |c| c.as_ptr())
}

// ---- Operations wrapped for check() ----
// SAFETY of each: lines of doc_new(), a position of ours, configs and dates
// made and freed here, no swap or message wanted

fn op_promote(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    // SAFETY: see above
    unsafe { org_promote(l(lines), p.ptr(), -1, d, null_mut()) != 0 }
}
fn op_demote(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    // SAFETY: see above
    unsafe { org_promote(l(lines), p.ptr(), 1, d, null_mut()) != 0 }
}
fn op_move(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    // SAFETY: see above
    unsafe { org_move_subtree(l(lines), p.ptr(), d, null_mut(), null_mut()) != 0 }
}
fn op_insert_heading(lines: *mut GPtrArray, p: &mut OrgPos, flags: c_int) -> bool {
    let cfg = config_new(lines);
    // SAFETY: see above
    let r = unsafe { org_insert_heading(l(lines), p.ptr(), cfg, ((flags & 1) != 0).into(), ((flags & 2) != 0).into()) != 0 };
    config_free(cfg);
    r
}
fn op_todo(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    let cfg = config_new(lines);
    let now = fixed_now();
    let h = heading_at(lines, p.line);
    // SAFETY: see above
    let r = unsafe { org_todo_cycle(l(lines), p.ptr(), h, cfg, d, now.cast(), null_mut()) != 0 };
    // SAFETY: the date of fixed_now(), unreferenced once
    unsafe { g_date_time_unref(now) };
    config_free(cfg);
    r
}
fn op_priority(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    let cfg = config_new(lines);
    let line = p.line;
    // SAFETY: see above
    let r = unsafe { org_priority(l(lines), p.ptr(), line, cfg, d, 0) != 0 };
    config_free(cfg);
    r
}
fn op_tags(lines: *mut GPtrArray, p: &mut OrgPos, d: Option<&str>) -> bool {
    let cfg = config_new(lines);
    let line = p.line;
    let t = d.map(cstr);
    // SAFETY: see above
    let r = unsafe { org_set_tags(l(lines), p.ptr(), line, cfg, opt(&t)) != 0 };
    config_free(cfg);
    r
}
fn op_schedule(lines: *mut GPtrArray, p: &mut OrgPos, d: Option<&str>) -> bool {
    let h = heading_at(lines, p.line);
    let t = d.map(cstr);
    // SAFETY: see above
    unsafe { org_set_planning(l(lines), p.ptr(), h, c"SCHEDULED".as_ptr(), opt(&t)) != 0 }
}
fn op_deadline(lines: *mut GPtrArray, p: &mut OrgPos, d: Option<&str>) -> bool {
    let h = heading_at(lines, p.line);
    let t = d.map(cstr);
    // SAFETY: see above
    unsafe { org_set_planning(l(lines), p.ptr(), h, c"DEADLINE".as_ptr(), opt(&t)) != 0 }
}
fn op_toggle_heading(lines: *mut GPtrArray, p: &mut OrgPos, _d: Option<&str>) -> bool {
    // SAFETY: see above
    unsafe { org_toggle_heading(l(lines), p.ptr()) != 0 }
}
fn op_insert_item(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    // SAFETY: see above
    unsafe { org_insert_item(l(lines), p.ptr(), d) != 0 }
}
fn op_indent_item(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    // SAFETY: see above
    unsafe { org_indent_item(l(lines), p.ptr(), d, null_mut()) != 0 }
}
fn op_move_item(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    // SAFETY: see above
    unsafe { org_move_item(l(lines), p.ptr(), d, null_mut(), null_mut()) != 0 }
}
fn op_bullet(lines: *mut GPtrArray, p: &mut OrgPos, d: c_int) -> bool {
    // SAFETY: see above
    unsafe { org_cycle_bullet(l(lines), p.ptr(), d) != 0 }
}
fn op_checkbox(lines: *mut GPtrArray, p: &mut OrgPos, _d: Option<&str>) -> bool {
    let cfg = config_new(lines);
    // SAFETY: see above
    let r = unsafe { org_toggle_checkbox(l(lines), p.ptr(), null_mut()) != 0 };
    if r {
        // SAFETY: see above
        unsafe { org_update_statistics(l(lines), cfg.cast()) };
    }
    config_free(cfg);
    r
}
fn op_ctrl_c_minus(lines: *mut GPtrArray, p: &mut OrgPos, _d: Option<&str>) -> bool {
    // SAFETY: see above
    unsafe { org_ctrl_c_minus(l(lines), p.ptr()) != 0 }
}
fn op_template(lines: *mut GPtrArray, p: &mut OrgPos, _d: Option<&str>) -> bool {
    // SAFETY: see above
    unsafe { org_expand_template(l(lines), p.ptr()) != 0 }
}
fn op_clock_in(lines: *mut GPtrArray, p: &mut OrgPos, _d: Option<&str>) -> bool {
    let now = fixed_now();
    let h = heading_at(lines, p.line);
    // SAFETY: see above
    let r = unsafe { org_clock_in(l(lines), p.ptr(), h, now.cast(), null_mut()) != 0 };
    // SAFETY: the date of fixed_now(), unreferenced once
    unsafe { g_date_time_unref(now) };
    r
}
fn op_clock_out(lines: *mut GPtrArray, p: &mut OrgPos, _d: Option<&str>) -> bool {
    let now = fixed_now();
    // SAFETY: see above; both dates unreferenced once
    unsafe {
        let later = g_date_time_add_minutes(now, 95);
        let r = org_clock_out(l(lines), p.ptr(), later.cast(), null_mut()) != 0;
        g_date_time_unref(later);
        g_date_time_unref(now);
        r
    }
}

// ---- Tests ----

fn heading_parse() {
    let lines = lines_new("#+TODO: TODO NEXT(n) | DONE CANCELLED\n");
    let cfg = config_new(lines);
    let mut h: OrgHeading = OrgHeading { level: 0, keyword: null_mut(), priority: 0, title: null_mut(), tags: null_mut() };
    let hp = (&mut h as *mut OrgHeading).cast();
    // SAFETY: C strings; a config of ours; the heading cleared after each parse
    unsafe {
        assert!(org_heading_parse(c"** NEXT [#A] Write tests   :work:urgent:".as_ptr(), cfg, hp) != 0);
        assert_eq!(h.level, 2);
        assert_eq!(borrowed(h.keyword), Some("NEXT"));
        assert_eq!(h.priority, b'A' as c_char);
        assert_eq!(borrowed(h.title), Some("Write tests"));
        assert_eq!(borrowed(h.tags), Some(":work:urgent:"));
        org_heading_clear(hp);
        assert!(org_heading_parse(c"* TODOS are not keywords".as_ptr(), cfg, hp) != 0);
        assert!(h.keyword.is_null());
        assert_eq!(borrowed(h.title), Some("TODOS are not keywords"));
        org_heading_clear(hp);
        assert!(org_heading_parse(c"*bold* text".as_ptr(), cfg, hp) == 0);
        assert!(org_todo_is_done(cfg, c"CANCELLED".as_ptr()) != 0);
        assert!(org_todo_is_done(cfg, c"NEXT".as_ptr()) == 0);
    }
    config_free(cfg);
    // SAFETY: lines of ours, freed once
    unsafe { g_ptr_array_unref(lines) };
}

fn heading_build_tags_column() {
    let h = OrgHeading { level: 1, keyword: null_mut(), priority: 0, title: c"Title".as_ptr() as *mut c_char, tags: c":a:".as_ptr() as *mut c_char };
    // SAFETY: a heading of ours (only read); the text handed over
    let s = unsafe { owned(org_heading_build((&h as *const OrgHeading).cast())) }.unwrap();
    assert_eq!(s.chars().count(), 77);
    assert!(s.starts_with("* Title "));
    assert!(s.ends_with(" :a:"));
}

fn subtree_bounds() {
    let mut lines = lines_new("* A\ntext\n** B\nb\n* C\n");
    let mut last = -1;
    // SAFETY: lines of org_lines_new(), freed once each; an int of ours
    unsafe {
        assert_eq!(org_subtree_end(l(lines), 0), 4);
        assert_eq!(org_entry_end(l(lines), 0), 2);
        assert_eq!(org_subtree_end(l(lines), 4), 5); // final newline excluded
        assert_eq!(org_heading_parent(l(lines), 2), 0);
        assert_eq!(org_heading_next(l(lines), 1, 1, 1), 4);
        assert_eq!(org_heading_next(l(lines), 2, 1, 1), -1);
        assert_eq!(org_heading_next(l(lines), 4, -1, 1), 0);
        assert_eq!(org_fold_kind(l(lines), 0, &mut last), ORG_FOLD_HEADING);
        assert_eq!(last, 3);
        g_ptr_array_unref(lines);

        lines = lines_new("* A\n:PROPERTIES:\n:ID: 1\n:END:\n#+begin_src c\nx;\n#+END_SRC\n");
        assert_eq!(org_fold_kind(l(lines), 1, &mut last), ORG_FOLD_DRAWER);
        assert_eq!(last, 3);
        assert_eq!(org_fold_kind(l(lines), 4, &mut last), ORG_FOLD_BLOCK);
        assert_eq!(last, 6);
        assert_eq!(org_fold_kind(l(lines), 2, &mut last), ORG_FOLD_NONE);
        g_ptr_array_unref(lines);
    }
}

fn todo_cycle() {
    check("* Task‸\n", op_todo, 1, true, "* TODO Task‸\n");
    check("* TODO Task‸\n", op_todo, 1, true, "* DONE Task‸\n");
    check("* DONE Task‸\n", op_todo, 1, true, "* Task‸\n");
    check("* Task‸\n", op_todo, -1, true, "* DONE Task‸\n");
    // Custom sequence, cursor anywhere in the entry
    check("#+TODO: TODO NEXT | DONE\n* NEXT Task\nbody‸\n", op_todo, 1, true, "#+TODO: TODO NEXT | DONE\n* DONE Task\nbody‸\n");
    // Tags stay aligned
    let want = format!("* TODO Task‸{:63}:x:\n", "");
    check("* Task‸ :x:\n", op_todo, 1, true, &want);
}

fn tags() {
    let want = format!("* Task‸{:60}:work:home:\n", "");
    check("* Task‸\n", op_tags, Some("work home"), true, &want);
    check("* Task‸ :a:\n", op_tags, Some(""), true, "* Task‸\n");
    let lines = lines_new("* T :a:b:");
    // SAFETY: lines of ours, freed once; the text handed over
    unsafe {
        let t = owned(org_get_tags(l(lines), 0, null()));
        assert_eq!(t.as_deref(), Some(":a:b:"));
        g_ptr_array_unref(lines);
    }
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
        let lines = lines_new(text);
        // SAFETY: lines of ours, freed once
        unsafe {
            assert_eq!(org_startup_visibility(l(lines)), vis);
            g_ptr_array_unref(lines);
        }
    }
}

fn collect_tags() {
    let lines = lines_new("#+TAGS: { home work(w) } urgent\n* A :work:x:\n* B :x:\ntext :not:\n");
    // SAFETY: lines and tags of ours, freed once; the strings read before
    unsafe {
        let tags: *mut GPtrArray = org_collect_tags(l(lines), null()).cast();
        assert_eq!(ptr_len(tags), 4);
        assert_eq!(ptr_str(tags, 0), "home");
        assert_eq!(ptr_str(tags, 1), "urgent");
        assert_eq!(ptr_str(tags, 2), "work");
        assert_eq!(ptr_str(tags, 3), "x");
        g_ptr_array_unref(tags);
        g_ptr_array_unref(lines);
    }
}

fn item_parse() {
    let mut it = OrgItem::default();
    let ip = (&mut it as *mut OrgItem).cast();
    // SAFETY: C strings; an item of ours
    unsafe {
        assert!(org_item_parse(c"  - [X] done".as_ptr(), ip) != 0);
        assert_eq!(it.indent, 2);
        assert_eq!(CStr::from_ptr(it.bullet.as_ptr()).to_str(), Ok("-"));
        assert_eq!(it.checkbox, b'X' as c_char);
        assert_eq!(it.content, 8);
        assert!(org_item_parse(c"12) twelve".as_ptr(), ip) != 0);
        assert!(it.ordered != 0);
        assert_eq!(it.number, 12);
        assert!(org_item_parse(c"* heading".as_ptr(), ip) == 0);
        assert!(org_item_parse(c"  * star item".as_ptr(), ip) != 0);
        assert!(org_item_parse(c"-----".as_ptr(), ip) == 0);
        assert!(org_item_parse(c"-1 is negative".as_ptr(), ip) == 0);
    }
}

fn links() {
    let line = c"See [[https://example.org][the site]] or http://x.y/z now";
    // SAFETY: C strings; texts handed over; lines and config of ours, freed once
    unsafe {
        assert_eq!(owned(org_link_at(line.as_ptr(), 6)).as_deref(), Some("https://example.org"));
        assert_eq!(owned(org_link_at(line.as_ptr(), 45)).as_deref(), Some("http://x.y/z"));
        assert!(org_link_at(line.as_ptr(), 1).is_null());
        assert_eq!(owned(org_link_format(c"file:a.org".as_ptr(), c"A".as_ptr())).as_deref(), Some("[[file:a.org][A]]"));
        assert_eq!(owned(org_link_format(c"x".as_ptr(), c"".as_ptr())).as_deref(), Some("[[x]]"));

        let lines = lines_new("* TODO Intro :a:\n** Details\n:PROPERTIES:\n:CUSTOM_ID: det\n:END:\n<<here>> text\n#+NAME: tbl\n");
        assert_eq!(org_link_find_internal(l(lines), null(), c"*Details".as_ptr()), 1);
        let cfg = config_new(lines);
        assert_eq!(org_link_find_internal(l(lines), cfg, c"*Intro".as_ptr()), 0);
        config_free(cfg);
        assert_eq!(org_link_find_internal(l(lines), null(), c"#det".as_ptr()), 1);
        assert_eq!(org_link_find_internal(l(lines), null(), c"here".as_ptr()), 5);
        assert_eq!(org_link_find_internal(l(lines), null(), c"tbl".as_ptr()), 6);
        assert_eq!(org_link_find_internal(l(lines), null(), c"nowhere".as_ptr()), -1);
        g_ptr_array_unref(lines);
    }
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
    check("#+STARTUP: logdone\n* TODO Task‸\n", op_todo, 1, true, "#+STARTUP: logdone\n* DONE Task‸\nCLOSED: [2026-10-29 Thu 09:30]\n");
    check("* DONE Task‸\nCLOSED: [2026-10-29 Thu 09:30] SCHEDULED: <2026-10-28 Wed>\n", op_todo, -1, true, "* TODO Task‸\nSCHEDULED: <2026-10-28 Wed>\n");
    check("* DONE Task‸\nCLOSED: [2026-10-29 Thu 09:30]\nbody\n", op_todo, -1, true, "* TODO Task‸\nbody\n");
    // A repeating entry is not closed: its date moves on
    check("* TODO Water plants‸\nSCHEDULED: <2026-10-27 Tue +1w>\n", op_todo, 1, true, "* TODO Water plants‸\nSCHEDULED: <2026-11-03 Tue +1w>\n");
}

fn todo_log_state() {
    // '!' logs entering the state, newest line first, after planning
    check("#+TODO: TODO RUNNING(r!) | DONE\n* TODO Task‸\nSCHEDULED: <2026-10-30 Fri>\nbody\n", op_todo, 1, true, "#+TODO: TODO RUNNING(r!) | DONE\n* RUNNING Task‸\nSCHEDULED: <2026-10-30 Fri>\n- State \"RUNNING\"    from \"TODO\"       [2026-10-29 Thu 09:30]\nbody\n");
    // "/!" logs leaving it; no keyword before gives an empty "from"
    check("#+TODO: TODO(t/!) | DONE\n* TODO Task‸\n", op_todo, 1, true, "#+TODO: TODO(t/!) | DONE\n* DONE Task‸\n- State \"DONE\"       from \"TODO\"       [2026-10-29 Thu 09:30]\n");
    check("#+TODO: TODO(!) | DONE\n* Task‸\n", op_todo, 1, true, "#+TODO: TODO(!) | DONE\n* TODO Task‸\n- State \"TODO\"       from              [2026-10-29 Thu 09:30]\n");
    // Unflagged keywords log nothing
    check("#+TODO: TODO RUNNING(r!) | DONE\n* RUNNING Task‸\n", op_todo, 1, true, "#+TODO: TODO RUNNING(r!) | DONE\n* DONE Task‸\n");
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
    check("* Task‸\nbody\n", op_schedule, Some("<2026-11-02 Mon>"), true, "* Task‸\nSCHEDULED: <2026-11-02 Mon>\nbody\n");
    check("* Task\nSCHEDULED: <2026-11-02 Mon>\nbody‸\n", op_deadline, Some("<2026-11-05 Thu>"), true, "* Task\nDEADLINE: <2026-11-05 Thu> SCHEDULED: <2026-11-02 Mon>\nbody‸\n");
    check("* Task\nSCHEDULED: <2026-11-02 Mon>\nbody‸\n", op_schedule, None, true, "* Task\nbody‸\n");
}

fn clock() {
    check("* Task‸\nbody\n", op_clock_in, None, true, "* Task‸\n:LOGBOOK:\nCLOCK: [2026-10-29 Thu 09:30]\n:END:\nbody\n");
    check("* Task\n:LOGBOOK:\nCLOCK: [2026-10-29 Thu 09:30]\n:END:\nbody‸\n", op_clock_out, None, true, "* Task\n:LOGBOOK:\nCLOCK: [2026-10-29 Thu 09:30]--[2026-10-29 Thu 11:05] =>  1:35\n:END:\nbody‸\n");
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
    check("- list [%]\n  - [ ] a‸\n  - [X] b\n  - [ ] c\n  - [ ] d\n", op_checkbox, None, true, "- list [50%]\n  - [X] a‸\n  - [X] b\n  - [ ] c\n  - [ ] d\n");
    check("- no box‸\n", op_checkbox, None, false, "- no box‸\n");
    // A child partly done: the parent is partly done, even with none done
    check("- [X] p\n  - [-] a\n    - [X] x\n    - [ ] y\n  - [X] b‸\n", op_checkbox, None, true, "- [-] p\n  - [-] a\n    - [X] x\n    - [ ] y\n  - [ ] b‸\n");
    // Percentages round down
    check("- list [%]\n  - [ ] a‸\n  - [X] b\n  - [ ] c\n", op_checkbox, None, true, "- list [66%]\n  - [X] a‸\n  - [X] b\n  - [ ] c\n");
}

fn todo_statistics() {
    check("* Project [/]\n** TODO a‸\n** DONE b\n** c\n", op_todo, 1, true, "* Project [2/2]\n** DONE a‸\n** DONE b\n** c\n");
}

fn templates() {
    check("<s‸", op_template, None, true, "#+begin_src ‸\n\n#+end_src");
    check("  <s python‸", op_template, None, true, "  #+begin_src python\n  ‸\n  #+end_src");
    check("<q‸\n", op_template, None, true, "#+begin_quote\n‸\n#+end_quote\n");
    check("<l‸", op_template, None, true, "#+begin_export latex\n‸\n#+end_export");
    check("<z‸", op_template, None, false, "<z‸");
    check("<s‸ x", op_template, None, false, "<s‸ x");
}

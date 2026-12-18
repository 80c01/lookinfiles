//! task_parse: messages in the output of build and test commands.

use crate::support::{borrowed, cstr, owned, Suite};
use lookin::glib::GPtrArray;
use lookin::tasks::task_parse::*;
use std::ffi::{c_char, c_int};

pub const SUITE: Suite = Suite {
    name: "task_parse",
    display: false,
    cases: &[
        ("gcc", gcc),
        ("make_directories", make_directories),
        ("colours_and_repeats", colours_and_repeats),
        ("not_places", not_places),
        ("linker", linker),
        ("rust", rust),
        ("tsc_and_msvc", tsc_and_msvc),
        ("eslint", eslint),
        ("python", python),
        ("go", go),
        ("matcher", matcher),
    ],
    ..Suite::BASE
};

// TaskMessageKind (task_parse.rs)
const TASK_MSG_ERROR: c_int = 0;
const TASK_MSG_WARNING: c_int = 1;
const TASK_MSG_NOTE: c_int = 2;

fn new_parser(dir: &str) -> *mut TaskParser {
    let d = cstr(dir);
    // SAFETY: a C string
    unsafe { task_parser_new(d.as_ptr()) }
}

fn feed(p: *mut TaskParser, line: &str) {
    let l = cstr(line);
    // SAFETY: a live parser, a C string
    unsafe { task_parser_feed(p, l.as_ptr()) };
}

fn finish(p: *mut TaskParser) {
    // SAFETY: a live parser
    unsafe { task_parser_finish(p) };
}

fn add_matcher(p: *mut TaskParser, pattern: &str) -> bool {
    let s = cstr(pattern);
    // SAFETY: a live parser, a C string
    unsafe { task_parser_add_matcher(p, s.as_ptr()) != 0 }
}

/// The messages of output (lines split on '\n') run in dir
fn parse(dir: &str, output: &str) -> *mut TaskParser {
    let p = new_parser(dir);
    for l in output.split('\n') {
        feed(p, l);
    }
    finish(p);
    p
}

fn messages(p: *mut TaskParser) -> *const GPtrArray {
    // SAFETY: a live parser
    unsafe { task_parser_messages(p) }
}

fn msg(p: *mut TaskParser, i: u32) -> &'static TaskMessage {
    let msgs = messages(p);
    // SAFETY: the messages of a live parser; the case stops using them
    // before freeing it
    unsafe {
        assert!(i < (*msgs).len);
        &*(*(*msgs).pdata.add(i as usize) as *const TaskMessage)
    }
}

fn n_msgs(p: *mut TaskParser) -> u32 {
    // SAFETY: the messages of a live parser
    unsafe { (*messages(p)).len }
}

fn count(p: *mut TaskParser, kind: c_int) -> u32 {
    // SAFETY: a live parser
    unsafe { task_parser_count(p, kind) }
}

fn text(s: *const c_char) -> Option<&'static str> {
    // SAFETY: NULL or a string of a live message
    unsafe { borrowed(s) }
}

fn free(p: *mut TaskParser) {
    // SAFETY: a parser of task_parser_new(), not used after
    unsafe { task_parser_free(p) };
}

fn gcc() {
    let p = parse(
        "/proj",
        concat!(
            "cc -Wall -c src/main.c -o build/main.o\n",
            "src/main.c: In function 'main':\n",
            "src/main.c:12:5: error: 'x' undeclared (first use in this function)\n",
            "   12 |     x = 1;\n",
            "      |     ^\n",
            "src/main.c:12:5: note: each undeclared identifier is reported only once\n",
            "In file included from src/main.c:3:\n",
            "                 from src/other.c:1:\n",
            "src/util.h:7:13: warning: 'helper' defined but not used [-Wunused-function]\n",
            "src/main.c:20: error: no column\n",
            "make: *** [Makefile:12: build/main.o] Error 1\n",
        ),
    );
    assert_eq!(n_msgs(p), 4);
    assert_eq!(msg(p, 0).kind, TASK_MSG_ERROR);
    assert_eq!(text(msg(p, 0).file), Some("/proj/src/main.c"));
    assert_eq!(msg(p, 0).line, 12);
    assert_eq!(msg(p, 0).column, 5);
    assert_eq!(text(msg(p, 0).text), Some("'x' undeclared (first use in this function)"));
    assert_eq!(msg(p, 0).output_line, 2);
    assert_eq!(msg(p, 1).kind, TASK_MSG_NOTE);
    assert_eq!(msg(p, 2).kind, TASK_MSG_WARNING);
    assert_eq!(text(msg(p, 2).file), Some("/proj/src/util.h"));
    assert_eq!(msg(p, 3).line, 20);
    assert_eq!(msg(p, 3).column, 0);
    assert_eq!(count(p, TASK_MSG_ERROR), 2);
    assert_eq!(count(p, TASK_MSG_WARNING), 1);
    assert_eq!(count(p, TASK_MSG_NOTE), 1);
    free(p);
}

fn make_directories() {
    let p = parse(
        "/proj",
        concat!(
            "make -C lib\n",
            "make[1]: Entering directory '/proj/lib'\n",
            "util.c:3:1: error: expected ';'\n",
            "make[2]: Entering directory '/proj/lib/sub'\n",
            "deep.c:1:1: warning: empty file\n",
            "make[2]: Leaving directory '/proj/lib/sub'\n",
            "make[1]: Leaving directory '/proj/lib'\n",
            "main.c:4:2: error: back at the top\n",
            "ninja: Entering directory `build'\n",
            "../src/a.c:9:1: error: from ninja\n",
        ),
    );
    assert_eq!(n_msgs(p), 4);
    assert_eq!(text(msg(p, 0).file), Some("/proj/lib/util.c"));
    assert_eq!(text(msg(p, 1).file), Some("/proj/lib/sub/deep.c"));
    assert_eq!(text(msg(p, 2).file), Some("/proj/main.c"));
    assert_eq!(text(msg(p, 3).file), Some("/proj/src/a.c"));
    free(p);
}

fn colours_and_repeats() {
    let p = parse(
        "/proj",
        concat!(
            "\x1b[01m\x1b[Ksrc/a.c:1:2:\x1b[m\x1b[K \x1b[01;31m\x1b[Kerror: \x1b[m\x1b[Kbad\n",
            "src/a.c:1:2: error: bad\n",
            "[ 10%] Building\r[ 20%] Building\rsrc/b.c:3:4: warning: last\r\n",
        ),
    );
    assert_eq!(n_msgs(p), 2);
    assert_eq!(text(msg(p, 0).text), Some("bad"));
    assert_eq!(text(msg(p, 1).file), Some("/proj/src/b.c"));
    assert_eq!(msg(p, 1).kind, TASK_MSG_WARNING);
    let line = cstr("\x1b]8;;file:///x\x07link\x1b]8;;\x07 \x1b[1mbold\x1b[0m");
    // SAFETY: a C string; the result handed over
    let clean = unsafe { owned(task_parse_clean_line(line.as_ptr())) };
    assert_eq!(clean.as_deref(), Some("link bold"));
    free(p);
}

fn not_places() {
    let p = parse(
        "/proj",
        concat!(
            "Started at 12:30:45 today\n",
            "Note: 12: not a file\n",
            "  VITE v5.0.0  ready in 300 ms\n",
            "  ➜  Local:   http://localhost:5173/\n",
            "Listening on localhost:8080\n",
            "error: could not compile `demo` (bin \"demo\") due to 1 previous error\n",
            "gcc: error: unrecognized command-line option '-Wfoo'\n",
        ),
    );
    assert_eq!(n_msgs(p), 0);
    free(p);
}

fn linker() {
    let p = parse(
        "/proj",
        concat!(
            "/usr/bin/ld: /tmp/ccX.o: in function `main':\n",
            "/usr/bin/ld: main.c:5: undefined reference to `helper'\n",
            "collect2: error: ld returned 1 exit status\n",
        ),
    );
    assert_eq!(n_msgs(p), 1);
    assert_eq!(text(msg(p, 0).file), Some("/proj/main.c"));
    assert_eq!(msg(p, 0).line, 5);
    assert_eq!(text(msg(p, 0).text), Some("undefined reference to `helper'"));
    free(p);
}

fn rust() {
    let p = parse(
        "/proj",
        concat!(
            "   Compiling demo v0.1.0 (/proj)\n",
            "warning: unused variable: `y`\n",
            " --> src/main.rs:3:9\n",
            "  |\n",
            "3 |     let y = 2;\n",
            "  |         ^ help: if this is intentional, prefix it with an underscore: `_y`\n",
            "  |\n",
            "  = note: `#[warn(unused_variables)]` on by default\n",
            "\n",
            "error[E0308]: mismatched types\n",
            " --> src/main.rs:4:18\n",
            "  |\n",
            "4 |     let x: i32 = \"a\";\n",
            "\n",
            "error: aborting due to 1 previous error\n",
            "\n",
            "thread 'main' panicked at src/lib.rs:10:5:\n",
            "attempt to divide by zero\n",
            "thread 'old' panicked at 'boom', src/old.rs:2:3\n",
        ),
    );
    assert_eq!(n_msgs(p), 4);
    assert_eq!(msg(p, 0).kind, TASK_MSG_WARNING);
    assert_eq!(text(msg(p, 0).text), Some("unused variable: `y`"));
    assert_eq!(text(msg(p, 0).file), Some("/proj/src/main.rs"));
    assert_eq!(msg(p, 0).line, 3);
    assert_eq!(msg(p, 0).column, 9);
    assert_eq!(msg(p, 1).kind, TASK_MSG_ERROR);
    assert_eq!(text(msg(p, 1).text), Some("mismatched types"));
    assert_eq!(text(msg(p, 2).file), Some("/proj/src/lib.rs"));
    assert_eq!(text(msg(p, 2).text), Some("attempt to divide by zero"));
    assert_eq!(text(msg(p, 3).text), Some("boom"));
    assert_eq!(msg(p, 3).line, 2);
    free(p);
}

fn tsc_and_msvc() {
    let p = parse(
        "/web",
        concat!(
            "src/app.ts(12,5): error TS2322: Type 'string' is not assignable to type 'number'.\n",
            "src/app.ts:14:1 - warning TS6133: 'x' is declared but its value is never read.\n",
            "C:\\proj\\main.cpp(7,3): error C2065: 'y': undeclared identifier\n",
        ),
    );
    assert_eq!(n_msgs(p), 3);
    assert_eq!(text(msg(p, 0).file), Some("/web/src/app.ts"));
    assert_eq!(msg(p, 0).line, 12);
    assert_eq!(msg(p, 0).column, 5);
    assert_eq!(text(msg(p, 0).text), Some("TS2322: Type 'string' is not assignable to type 'number'."));
    assert_eq!(msg(p, 1).kind, TASK_MSG_WARNING);
    assert_eq!(msg(p, 2).line, 7);
    free(p);
}

fn eslint() {
    let p = parse(
        "/web",
        concat!(
            "\n",
            "/web/src/index.js\n",
            "   3:7   error    'unused' is assigned a value but never used  no-unused-vars\n",
            "  10:1   warning  Unexpected console statement                no-console\n",
            "\n",
            "\u{2716} 2 problems (1 error, 1 warning)\n",
        ),
    );
    assert_eq!(n_msgs(p), 2);
    assert_eq!(text(msg(p, 0).file), Some("/web/src/index.js"));
    assert_eq!(msg(p, 0).line, 3);
    assert_eq!(msg(p, 0).column, 7);
    assert_eq!(msg(p, 1).kind, TASK_MSG_WARNING);
    assert_eq!(text(msg(p, 1).text), Some("Unexpected console statement                no-console"));
    free(p);
}

fn python() {
    let p = parse(
        "/py",
        concat!(
            "Traceback (most recent call last):\n",
            "  File \"/py/app/main.py\", line 8, in <module>\n",
            "    run()\n",
            "  File \"/py/app/main.py\", line 5, in run\n",
            "    json.loads(x)\n",
            "  File \"/usr/lib/python3.12/json/__init__.py\", line 346, in loads\n",
            "    return _default_decoder.decode(s)\n",
            "ValueError: bad input\n",
            "tests/test_x.py:12: AssertionError\n",
            "app/old.py:3: DeprecationWarning: use new()\n",
        ),
    );
    assert_eq!(n_msgs(p), 3);
    assert_eq!(text(msg(p, 0).file), Some("/py/app/main.py"));
    assert_eq!(msg(p, 0).line, 5);
    assert_eq!(text(msg(p, 0).text), Some("ValueError: bad input"));
    assert_eq!(text(msg(p, 1).file), Some("/py/tests/test_x.py"));
    assert_eq!(msg(p, 1).kind, TASK_MSG_ERROR);
    assert_eq!(msg(p, 2).kind, TASK_MSG_WARNING);
    free(p);
}

fn go() {
    let p = parse(
        "/go",
        concat!(
            "# demo\n",
            "./main.go:7:2: undefined: fmt.Printn\n",
            "--- FAIL: TestAdd (0.00s)\n",
            "    add_test.go:9: got 3, want 4\n",
        ),
    );
    assert_eq!(n_msgs(p), 2);
    assert_eq!(text(msg(p, 0).file), Some("/go/main.go"));
    assert_eq!(text(msg(p, 0).text), Some("undefined: fmt.Printn"));
    assert_eq!(text(msg(p, 1).file), Some("/go/add_test.go"));
    assert_eq!(msg(p, 1).line, 9);
    free(p);
}

fn matcher() {
    let p = new_parser("/proj");
    assert!(!add_matcher(p, "("));
    assert!(!add_matcher(p, "^(?<file>.*)$"));
    assert!(add_matcher(p, "^\\[(?<severity>\\w+)\\] (?<file>\\S+) line (?<line>\\d+)(?:, col (?<column>\\d+))?: (?<message>.*)$"));
    feed(p, "[WARN] lib/a.lua line 4, col 2: shadowed name");
    feed(p, "[ERROR] lib/b.lua line 9: nil call");
    feed(p, "src/c.c:1:2: error: still the built-in ones");
    finish(p);
    assert_eq!(n_msgs(p), 3);
    assert_eq!(msg(p, 0).kind, TASK_MSG_WARNING);
    assert_eq!(text(msg(p, 0).file), Some("/proj/lib/a.lua"));
    assert_eq!(msg(p, 0).line, 4);
    assert_eq!(msg(p, 0).column, 2);
    assert_eq!(text(msg(p, 0).text), Some("shadowed name"));
    assert_eq!(msg(p, 1).kind, TASK_MSG_ERROR);
    assert_eq!(msg(p, 1).column, 0);
    assert_eq!(text(msg(p, 2).file), Some("/proj/src/c.c"));
    free(p);
}

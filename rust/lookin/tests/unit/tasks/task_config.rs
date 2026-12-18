//! task_config: the tasks of .lookinfiles/tasks.toml.

use crate::support::{borrowed, cstr, Suite};
use glib::ffi::{g_error_free, g_ptr_array_unref, GError, GPtrArray};
use lookin::tasks::task_config::task_config_parse;
use lookin::tasks::task_def::TaskDef;
use std::ffi::c_char;
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "task_config",
    display: false,
    cases: &[("tasks", tasks), ("errors", errors)],
    ..Suite::BASE
};

fn task(tasks: *mut GPtrArray, i: u32) -> &'static TaskDef {
    // SAFETY: a live array of TaskDefs; the task lives until the array is
    // freed (the case stops using it before)
    unsafe {
        assert!(i < (*tasks).len);
        &*(*(*tasks).pdata.add(i as usize) as *const TaskDef)
    }
}

fn text(p: *const c_char) -> Option<&'static str> {
    // SAFETY: a string of a live task
    unsafe { borrowed(p) }
}

fn nth(v: *mut *mut c_char, i: usize) -> Option<&'static str> {
    // SAFETY: v has more than i items (its NULL end included)
    text(unsafe { *v.add(i) })
}

fn parse(text: &str, error: &mut *mut GError) -> *mut GPtrArray {
    let (t, d) = (cstr(text), cstr("/proj"));
    // SAFETY: C strings; error a location
    unsafe { task_config_parse(t.as_ptr(), d.as_ptr(), (error as *mut *mut GError).cast()) }.cast()
}

fn tasks() {
    let text_ = "# The project's tasks\n\
[[task]]\n\
name = \"fast tests\"\n\
command = \"./run_tests.sh --fast && echo \\\"done\\\"\"  # through the shell\n\
cwd = \"tests\"\n\
env = { CC = \"clang\", \"V\" = '1' }\n\
\n\
[[task]]\n\
name = 'install'\n\
args = [\n    \"make\",  # the program\n    \"-C\", 'build',\n    \"install\",\n\
]\n\
matcher = '^(?<file>[^:]+):(?<line>\\d+): (?<message>.*)$'\n\
default = true\n";
    let mut error: *mut GError = null_mut();
    let tasks = parse(text_, &mut error);
    assert!(error.is_null());
    // SAFETY: a live array
    assert_eq!(unsafe { (*tasks).len }, 2);
    // The default one first
    let install = task(tasks, 0);
    assert_eq!(text(install.label), Some("install"));
    assert_eq!(nth(install.argv, 0), Some("make"));
    assert_eq!(nth(install.argv, 2), Some("build"));
    assert_eq!(nth(install.argv, 3), Some("install"));
    assert_eq!(nth(install.argv, 4), None);
    assert_eq!(text(install.detail), Some("make -C build install"));
    assert_eq!(text(install.dir), Some("/proj"));
    assert_eq!(text(install.matcher), Some("^(?<file>[^:]+):(?<line>\\d+): (?<message>.*)$"));
    assert!(install.env.is_null());
    let fast = task(tasks, 1);
    assert_eq!(text(fast.label), Some("fast tests"));
    #[cfg(not(windows))]
    {
        assert_eq!(nth(fast.argv, 0), Some("sh"));
        assert_eq!(nth(fast.argv, 1), Some("-c"));
        assert_eq!(nth(fast.argv, 2), Some("./run_tests.sh --fast && echo \"done\""));
    }
    assert_eq!(text(fast.detail), Some("./run_tests.sh --fast && echo \"done\""));
    assert_eq!(text(fast.dir), Some("/proj/tests"));
    assert_eq!(nth(fast.env, 0), Some("CC=clang"));
    assert_eq!(nth(fast.env, 1), Some("V=1"));
    assert_eq!(nth(fast.env, 2), None);
    // SAFETY: the array returned
    unsafe { g_ptr_array_unref(tasks) };
    let tasks = parse("", &mut error);
    assert!(error.is_null());
    // SAFETY: a live array, then freed
    unsafe {
        assert_eq!((*tasks).len, 0);
        g_ptr_array_unref(tasks);
    }
}

/// text is refused, the error naming line
fn refused(text_: &str, line: i32, part: &str) {
    let mut error: *mut GError = null_mut();
    let tasks = parse(text_, &mut error);
    assert!(tasks.is_null());
    assert!(!error.is_null());
    // SAFETY: the error set, freed after
    unsafe {
        let message = borrowed((*error).message).unwrap();
        if !message.contains(&line.to_string()) || !message.contains(part) {
            panic!("unexpected error for {text_}: {message}");
        }
        g_error_free(error);
    }
}

fn errors() {
    refused("name = \"x\"\n", 1, "[[task]]");
    refused("[[task]]\nname = \"x\"\n", 1, "command");
    refused("[[task]]\nname = \"x\"\ncommand = \"a\"\nargs = [\"b\"]\n", 1, "command");
    refused("[[task]]\ncommand = \"a\"\n", 1, "name");
    refused("[[task]]\nname = \"x\"\ncommand = \"a\nb\"\n", 3, "closed");
    refused("[[task]]\nname = \"x\"\ncomand = \"a\"\n", 3, "comand");
    refused("[[task]]\nname = \"x\"\nname = \"y\"\n", 3, "twice");
    refused("[[task]]\nname = \"x\"\nargs = \"make\"\n", 3, "array");
    refused("[[task]]\nname = \"x\"\ndefault = \"yes\"\n", 3, "true");
    refused("[task]\n", 1, "[[task]]");
    refused("[[task]]\nname = \"x\" extra\n", 2, "after");
    refused("[[task]]\nname = \"x\"\ncommand = \"a\"\nmatcher = \"(\"\n", 1, "regular expression");
    refused("[[task]]\nname = \"x\"\ncommand = \"a\"\nmatcher = \"^(?<file>.*)$\"\n", 1, "line");
}

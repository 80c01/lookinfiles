//! task_config: the tasks of .lookinfiles/tasks.toml.

use crate::support::utf8::AsUtf8;
use crate::support::Suite;
use lookin::tasks::task_config::task_config_parse;
use lookin::tasks::task_def::TaskDef;

pub const SUITE: Suite =
    Suite { name: "task_config", display: false, cases: &[("tasks", tasks), ("errors", errors)], ..Suite::BASE };

fn task(tasks: &[TaskDef], i: u32) -> &TaskDef {
    assert!((i as usize) < tasks.len());
    &tasks[i as usize]
}

fn text<T: AsUtf8 + ?Sized>(p: &T) -> Option<&str> {
    p.as_utf8()
}

fn opt<T: AsUtf8>(p: &Option<T>) -> Option<&str> {
    p.as_ref().and_then(AsUtf8::as_utf8)
}

fn nth(v: &[Vec<u8>], i: usize) -> Option<&str> {
    v.get(i).and_then(|a| std::str::from_utf8(a).ok())
}

fn parse(text: &str, error: &mut Option<String>) -> Option<Vec<TaskDef>> {
    match task_config_parse(text.as_bytes(), b"/proj") {
        Ok(tasks) => Some(tasks),
        Err(message) => {
            *error = Some(String::from_utf8(message).unwrap());
            None
        }
    }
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
    let mut error = None;
    let tasks = parse(text_, &mut error).unwrap();
    assert!(error.is_none());
    assert_eq!(tasks.len(), 2);
    // The default one first
    let install = task(&tasks, 0);
    assert_eq!(text(&install.label), Some("install"));
    assert_eq!(nth(&install.argv, 0), Some("make"));
    assert_eq!(nth(&install.argv, 2), Some("build"));
    assert_eq!(nth(&install.argv, 3), Some("install"));
    assert_eq!(nth(&install.argv, 4), None);
    assert_eq!(opt(&install.detail), Some("make -C build install"));
    assert_eq!(text(&install.dir), Some("/proj"));
    assert_eq!(opt(&install.matcher), Some("^(?<file>[^:]+):(?<line>\\d+): (?<message>.*)$"));
    assert!(install.env.is_empty());
    let fast = task(&tasks, 1);
    assert_eq!(text(&fast.label), Some("fast tests"));
    #[cfg(not(windows))]
    {
        assert_eq!(nth(&fast.argv, 0), Some("sh"));
        assert_eq!(nth(&fast.argv, 1), Some("-c"));
        assert_eq!(nth(&fast.argv, 2), Some("./run_tests.sh --fast && echo \"done\""));
    }
    assert_eq!(opt(&fast.detail), Some("./run_tests.sh --fast && echo \"done\""));
    assert_eq!(text(&fast.dir), Some("/proj/tests"));
    assert_eq!(nth(&fast.env, 0), Some("CC=clang"));
    assert_eq!(nth(&fast.env, 1), Some("V=1"));
    assert_eq!(nth(&fast.env, 2), None);
    let tasks = parse("", &mut error).unwrap();
    assert!(error.is_none());
    assert_eq!(tasks.len(), 0);
}

/// text is refused, the error naming line
fn refused(text_: &str, line: i32, part: &str) {
    let mut error = None;
    let tasks = parse(text_, &mut error);
    assert!(tasks.is_none());
    let message = error.unwrap();
    if !message.contains(&line.to_string()) || !message.contains(part) {
        panic!("unexpected error for {text_}: {message}");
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

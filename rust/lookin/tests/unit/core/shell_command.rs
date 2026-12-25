//! shell_command: the output, the input and the folder of a command, the
//! failures told, the output shown

use crate::support::Suite;
use lookin::core::shell_command::{output_shown, output_text, shell_command};

pub const SUITE: Suite = Suite {
    name: "shell_command",
    cases: &[("run", run), ("large_input", large_input), ("shown", shown)],
    ..Suite::BASE
};

fn run() {
    type Case<'a> = (&'a str, Option<&'a str>, &'a str, Option<&'a str>);
    const CASES: &[Case] = &[
        ("echo a; echo b", None, "a\nb\n", None),
        ("cat", Some("x\ny"), "x\ny", None),
        ("cat", None, "", None), // nothing to read: it ends
        ("pwd", None, "/\n", None),
        ("echo out; exit 3", None, "out\n", Some("shell returned 3")),
        ("echo 'no such' >&2; echo more >&2; exit 1", None, "", Some("no such")),
        ("kill -9 $$", None, "", Some("Child process killed by signal 9")),
    ];
    for &(command, input, out, error) in CASES {
        let ran = shell_command(command.as_bytes(), Some(b"/"), input.map(str::as_bytes)).expect(command);
        assert_eq!(String::from_utf8_lossy(&ran.out), out, "{command}");
        assert_eq!(ran.error.as_deref().map(String::from_utf8_lossy).as_deref(), error, "{command}");
    }
}

/// An input larger than a pipe holds: a command that ends without reading it
/// all still gives its output, one that reads it all gets it whole
fn large_input() {
    let input = "0123456789abcde\n".repeat(64 * 1024);
    let run = |command: &str| {
        let ran = shell_command(command.as_bytes(), None, Some(input.as_bytes()));
        ran.unwrap_or_else(|e| panic!("{command}: {}", String::from_utf8_lossy(&e)))
    };
    for (command, out) in [
        ("head -n 1", "0123456789abcde\n"),
        ("printf x", "x"),
        ("wc -c | tr -d ' '", "1048576\n"),
        ("cat > /dev/null; echo end", "end\n"),
    ] {
        let ran = run(command);
        assert_eq!(String::from_utf8_lossy(&ran.out), out, "{command}");
        assert!(ran.error.is_none(), "{command}");
    }
    assert!(run("cat").out == input.as_bytes());
    // A failure is still one
    assert_eq!(run("exit 3").error.as_deref(), Some(&b"shell returned 3"[..]));
}

fn shown() {
    assert_eq!(output_text(b"a\n\n"), b"a\n");
    assert_eq!(output_text(b"a\0b"), b"a");
    assert_eq!(output_text(b"\xff"), "\u{fffd}".as_bytes());
    assert_eq!(output_shown(b"a\nb\n"), "a\nb");
    let many: String = (1..=25).map(|i| format!("{i}\n")).collect();
    let shown = output_shown(many.as_bytes());
    assert_eq!(shown.lines().count(), 21);
    assert!(shown.ends_with("20\n(5 more lines)"));
}

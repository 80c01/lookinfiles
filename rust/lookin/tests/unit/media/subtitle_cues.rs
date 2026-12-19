//! subtitle_cues: cues kept and looked up by time, subtitle text made into
//! valid Pango markup.

use crate::support::Suite;
use lookin::media::subtitle_cues::{subtitle_markup, SubtitleCues, CUE_MAX, CUE_NO_DURATION};

pub const SUITE: Suite = Suite {
    name: "subtitle_cues",
    display: false,
    cases: &[("at", at), ("no_duration", no_duration), ("limits", limits), ("markup", markup)],
    ..Suite::BASE
};

const S: i64 = 1_000_000_000;

fn at() {
    let mut cues = SubtitleCues::new();
    assert!(cues.is_empty());
    assert_eq!(cues.at(0), None);
    cues.push(S / 2, Some(S / 2), "one".into());
    cues.push(2 * S, Some(S / 2), "two".into());
    assert_eq!(cues.len(), 2);
    assert_eq!(cues.at(0), None);
    assert_eq!(cues.at(S / 2 - 1), None);
    assert_eq!(cues.at(S / 2).as_deref(), Some("one"));
    assert_eq!(cues.at(S - 1).as_deref(), Some("one"));
    // The end excluded: the gap
    assert_eq!(cues.at(S), None);
    assert_eq!(cues.at(3 * S / 2), None);
    assert_eq!(cues.at(2 * S).as_deref(), Some("two"));
    assert_eq!(cues.at(5 * S / 2), None);
    // Overlapping cues: both, by start, one per line; one received twice
    // kept once; the same text in two cues at once shown once
    cues.push(2 * S + S / 4, Some(S), "<i>three</i>".into());
    cues.push(2 * S, Some(S / 2), "two".into());
    assert_eq!(cues.len(), 3);
    assert_eq!(cues.at(2 * S + S / 4).as_deref(), Some("two\n<i>three</i>"));
    cues.push(2 * S + S / 8, Some(S / 4), "two".into());
    assert_eq!(cues.len(), 4);
    assert_eq!(cues.at(2 * S + S / 4).as_deref(), Some("two\n<i>three</i>"));
    assert_eq!(cues.at(3 * S).as_deref(), Some("<i>three</i>"));
    // A cue before the segment start (negative stream time)
    cues.push(-S / 2, Some(S / 4), "early".into());
    assert_eq!(cues.at(-S * 3 / 8).as_deref(), Some("early"));
    assert_eq!(cues.at(-S / 4), None);
    cues.clear();
    assert!(cues.is_empty());
    assert_eq!(cues.at(S / 2), None);
}

fn no_duration() {
    let mut cues = SubtitleCues::new();
    // Until the next cue
    cues.push(0, None, "a".into());
    cues.push(S, Some(S), "b".into());
    assert_eq!(cues.at(S - 1).as_deref(), Some("a"));
    assert_eq!(cues.at(S).as_deref(), Some("b"));
    // At most CUE_NO_DURATION when nothing follows; a negative duration is
    // no duration
    cues.clear();
    cues.push(0, Some(-1), "c".into());
    assert_eq!(cues.at(CUE_NO_DURATION - 1).as_deref(), Some("c"));
    assert_eq!(cues.at(CUE_NO_DURATION), None);
}

fn limits() {
    let mut cues = SubtitleCues::new();
    // Empty or blank text: no cue
    cues.push(0, Some(S), String::new());
    cues.push(0, Some(S), " \n".into());
    assert!(cues.is_empty());
    // The oldest cues go past CUE_MAX
    for i in 0..CUE_MAX as i64 + 10 {
        cues.push(i * S, Some(S), format!("{i}"));
    }
    assert_eq!(cues.len(), CUE_MAX);
    assert_eq!(cues.at(0), None);
    assert_eq!(cues.at(10 * S).as_deref(), Some("10"));
    // No overflow at the end of time
    cues.push(i64::MAX - 1, Some(S), "last".into());
    assert_eq!(cues.at(i64::MAX - 1).as_deref(), Some("last"));
}

fn markup() {
    // Plain text escaped
    assert_eq!(subtitle_markup(b"Tom & Jerry <3", false), "Tom &amp; Jerry &lt;3");
    // Markup kept, escaped when Pango cannot parse it
    assert_eq!(subtitle_markup(b"<i>Hello</i> &amp; bye", true), "<i>Hello</i> &amp; bye");
    assert_eq!(subtitle_markup(b"<i>Hello & bye", true), "&lt;i&gt;Hello &amp; bye");
    // Line ends around it and NULs dropped, CRLF inside made LF
    assert_eq!(subtitle_markup(b"\r\nline one\r\nline two\n\0", false), "line one\nline two");
    // Invalid UTF-8 made valid
    let text = subtitle_markup(b"caf\xe9 ok", false);
    assert_eq!(text, "caf\u{fffd} ok");
    assert_eq!(subtitle_markup(b"\xff<b>x</b>", true), "\u{fffd}<b>x</b>");
}

//! Subtitle files (SubRip .srt, WebVTT .vtt, SubStation .ass / .ssa) as a
//! table of their cues: when each starts, how long it stays, its text
//! (formats/subtitle_view.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter, PreviewStyle};

/// Rows shown
pub const SUBTITLE_MAX_ROWS: usize = 2000;
/// Characters of a text shown
const MAX_TEXT_WIDTH: u32 = 120;

/// A text shown from start to end, in milliseconds
#[derive(Debug, PartialEq, Eq)]
pub struct SubtitleCue {
    pub start: u64,
    pub end: u64,
    /// Its lines, without their styles
    pub text: String,
}

/// "01:02:03,456", "02:03.456", "1:02:03.45": in milliseconds
fn parse_time(text: &str) -> Option<u64> {
    let text = text.trim();
    let (whole, fraction) = text.split_once([',', '.']).unwrap_or((text, ""));
    let mut seconds = 0u64;
    let mut parts = 0;
    for part in whole.split(':') {
        let n: u64 = part.trim().parse().ok()?;
        seconds = seconds.checked_mul(60)?.checked_add(n)?;
        parts += 1;
    }
    if !(2..=3).contains(&parts) || !fraction.bytes().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let digits = format!("{fraction:0<3}");
    seconds.checked_mul(1000)?.checked_add(digits[..3].parse().ok()?)
}

/// "start --> end" and the settings after it
fn parse_times(line: &str) -> Option<(u64, u64)> {
    let (start, rest) = line.split_once("-->")?;
    Some((parse_time(start)?, parse_time(rest.split_whitespace().next()?)?))
}

/// The text without what open and close hold ("<i>", "{\an8}")
fn strip_tags(text: &str, open: char, close: char) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find(open) {
        out.push_str(&rest[..at]);
        match rest[at..].find(close) {
            Some(end) => rest = &rest[at + end + close.len_utf8()..],
            None => {
                rest = &rest[at..];
                break;
            }
        }
    }
    out.push_str(rest);
    out
}

fn plain_text(text: &str) -> String {
    let text = strip_tags(text, '<', '>').replace("{\\", "\u{1}");
    let text = strip_tags(&text, '\u{1}', '}').replace('\u{1}', "{\\");
    let entities = [("&lt;", "<"), ("&gt;", ">"), ("&nbsp;", " "), ("&lrm;", ""), ("&rlm;", ""), ("&amp;", "&")];
    entities.iter().fold(text, |t, (from, to)| if t.contains(from) { t.replace(from, to) } else { t })
}

/// SubRip and WebVTT: a line of times, then the text up to a blank line
fn parse_blocks(text: &str) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let mut lines = text.lines();
    while let Some(line) = lines.next() {
        let Some((start, end)) = parse_times(line) else { continue };
        let body: Vec<&str> = lines.by_ref().take_while(|l| !l.trim().is_empty()).map(str::trim).collect();
        cues.push(SubtitleCue { start, end, text: plain_text(&body.join("\n")) });
    }
    cues
}

/// SubStation: "Dialogue:" lines whose fields the "Format:" of [Events] names
fn parse_events(text: &str) -> Vec<SubtitleCue> {
    let mut cues = Vec::new();
    let mut in_events = false;
    let mut columns = (1, 2, 9);
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            in_events = line.eq_ignore_ascii_case("[Events]");
        } else if let Some(format) = line.strip_prefix("Format:").filter(|_| in_events) {
            let names: Vec<&str> = format.split(',').map(str::trim).collect();
            let find = |name: &str| names.iter().position(|n| n.eq_ignore_ascii_case(name));
            if let (Some(start), Some(end), Some(text)) = (find("Start"), find("End"), find("Text")) {
                columns = (start, end, text);
            }
        } else if let Some(event) = line.strip_prefix("Dialogue:").filter(|_| in_events) {
            // (the text is last and may hold commas)
            let fields: Vec<&str> = event.splitn(columns.2 + 1, ',').collect();
            let time = |i: usize| fields.get(i).and_then(|t| parse_time(t));
            if let (Some(start), Some(end), Some(text)) = (time(columns.0), time(columns.1), fields.get(columns.2)) {
                let text = strip_tags(text, '{', '}').replace("\\N", "\n").replace("\\n", "\n").replace("\\h", " ");
                cues.push(SubtitleCue { start, end, text });
            }
        }
    }
    cues
}

/// The cues of a subtitle file, in the order of the file
pub fn subtitle_parse(text: &str) -> Vec<SubtitleCue> {
    if text.lines().any(|l| l.trim().eq_ignore_ascii_case("[Events]")) {
        parse_events(text)
    } else {
        parse_blocks(text)
    }
}

fn time_text(ms: u64) -> String {
    let s = ms / 1000;
    format!("{}:{:02}:{:02}.{:03}", s / 3600, s / 60 % 60, s % 60, ms % 1000)
}

/// The table of the cues, or why there is none; note: the text is cut
pub fn subtitle_view_append(doc: &mut DocWriter, text: &[u8], note: Option<&[u8]>) -> Result<(), ParseError> {
    let cues = subtitle_parse(&glib::lossy(text));
    if cues.is_empty() {
        return Err(tr("no subtitles found").into());
    }
    let count = cues.len() as u64;
    let end = cues.iter().map(|c| c.end).max().unwrap_or(0);
    let summary = glib::printf_s(&ntr("%s subtitle", "%s subtitles", count), &count_text(count));
    // TRANSLATORS: the time the last subtitle ends at
    let last = glib::printf_s(&tr("up to %s"), time_text(end).as_bytes());
    doc.append_styled(PreviewStyle::Dim, &[&summary, " · ".as_bytes(), &last, b"\n"].concat());
    if let Some(note) = note {
        doc.note(note);
    }
    doc.append(b"\n");
    let mut table = DocTable::new(3);
    table.set_row_numbers(true);
    table.set_max_cell_width(MAX_TEXT_WIDTH);
    table.set_right_aligned(1);
    table.set_header(&[tr("Start"), tr("Duration"), tr("Text")]);
    for cue in cues.iter().take(SUBTITLE_MAX_ROWS) {
        let duration = cue.end.saturating_sub(cue.start);
        let seconds = format!("{}.{} s", duration / 1000, duration % 1000 / 100);
        table.add_row(&[time_text(cue.start), seconds, cue.text.replace('\n', " / ")]);
    }
    doc.add_table(&table);
    if cues.len() > SUBTITLE_MAX_ROWS {
        doc.note(&glib::printf_s(&tr("\nShowing the first %s rows."), &count_text(SUBTITLE_MAX_ROWS as u64)));
    }
    Ok(())
}

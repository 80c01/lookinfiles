//! The subtitles of a video as timed cues (media/subtitle_cues.rs): the
//! text samples of GStreamer's text sink kept with their times, the cue
//! of a position looked up, and the text made into valid Pango markup.
//! media_player draws the cue over the video.

#![forbid(unsafe_code)]

use gtk4::pango;

/// A cue without duration lasts until the next one, at most this (ns)
pub const CUE_NO_DURATION: i64 = 5_000_000_000;
/// Cues kept at most (the oldest go first): a film's subtitle file whole
pub const CUE_MAX: usize = 10000;

/// A subtitle shown from start to end (stream time in ns, end excluded)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Cue {
    pub start: i64,
    pub end: Option<i64>, // None: no duration given
    pub markup: String,
}

/// The cues received, in order of arrival
#[derive(Default, Debug)]
pub struct SubtitleCues {
    cues: Vec<Cue>,
}

impl SubtitleCues {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.cues.clear();
    }

    pub fn len(&self) -> usize {
        self.cues.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    /// Keep a cue (an empty text is no cue, one already kept is not kept
    /// twice: the sink hands its preroll sample again when it plays);
    /// duration None or negative: none given
    pub fn push(&mut self, start: i64, duration: Option<i64>, markup: String) {
        if markup.trim().is_empty() {
            return;
        }
        let end = duration.filter(|&d| d >= 0).map(|d| start.saturating_add(d));
        let cue = Cue { start, end, markup };
        if self.cues.contains(&cue) {
            return;
        }
        if self.cues.len() >= CUE_MAX {
            self.cues.remove(0);
        }
        self.cues.push(cue);
    }

    /// The end of cue i: its own, or for one without duration the start of
    /// the next cue that starts after it, at most CUE_NO_DURATION
    fn end_of(&self, i: usize) -> i64 {
        let cue = &self.cues[i];
        if let Some(end) = cue.end {
            return end;
        }
        let cap = cue.start.saturating_add(CUE_NO_DURATION);
        self.cues.iter().map(|c| c.start).filter(|&s| s > cue.start).fold(cap, i64::min)
    }

    /// The markup shown at pos: the cues whose interval holds it, by start
    /// (one per line); None when there is none
    pub fn at(&self, pos: i64) -> Option<String> {
        let mut shown: Vec<(i64, usize)> = (0..self.cues.len())
            .filter(|&i| self.cues[i].start <= pos && pos < self.end_of(i))
            .map(|i| (self.cues[i].start, i))
            .collect();
        if shown.is_empty() {
            return None;
        }
        shown.sort();
        // The same text in two cues at once (a cue clipped by a seek and
        // the whole one) shows once
        let mut lines: Vec<&str> = Vec::new();
        for (_, i) in shown {
            let m = self.cues[i].markup.as_str();
            if !lines.contains(&m) {
                lines.push(m);
            }
        }
        Some(lines.join("\n"))
    }
}

/// The text of a text sample as Pango markup: valid UTF-8, without the
/// line ends around it; plain text (utf8) escaped, markup (pango-markup)
/// kept when Pango can parse it, escaped otherwise
pub fn subtitle_markup(text: &[u8], is_markup: bool) -> String {
    let text = String::from_utf8_lossy(text);
    let text = text.trim_matches(|c: char| c == '\0' || c == '\n' || c == '\r');
    let text = text.replace("\r\n", "\n").replace('\0', "");
    if is_markup && pango::parse_markup(&text, '\0').is_ok() {
        return text;
    }
    gtk4::glib::markup_escape_text(&text).to_string()
}

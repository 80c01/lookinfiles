//! Playlists (.m3u, .m3u8, .pls) as a table of their titles
//! (formats/playlist_view.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter, PreviewStyle};

const MAX_ROWS: usize = 2000;

/// A title of a playlist
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PlaylistEntry {
    /// The file or the address
    pub location: String,
    pub title: String,
    /// In seconds; None when unknown (a radio)
    pub seconds: Option<u64>,
}

/// A length in seconds, maybe with decimals; -1 for none
fn parse_seconds(text: &str) -> Option<u64> {
    text.trim().parse::<f64>().ok().filter(|&s| s > 0.0 && s < 1e9).map(|s| s.round() as u64)
}

/// Paths line by line, details in the comments before them
fn parse_m3u(text: &str) -> Vec<PlaylistEntry> {
    let mut entries = Vec::new();
    let mut next = PlaylistEntry::default();
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(info) = line.strip_prefix("#EXTINF:") {
            // "123 tvg-id="x",Title": the commas in quotes do not end the attributes
            let mut quoted = false;
            let comma = info.find(|c| {
                quoted ^= c == '"';
                c == ',' && !quoted
            });
            let (details, title) = comma.map_or((info, ""), |i| (&info[..i], &info[i + 1..]));
            next.seconds = parse_seconds(details.split_whitespace().next().unwrap_or_default());
            next.title = title.trim().to_owned();
        } else if !line.starts_with('#') {
            entries.push(PlaylistEntry { location: line.to_owned(), ..std::mem::take(&mut next) });
        }
    }
    entries
}

/// "File1=", "Title1=", "Length1=", in any order
fn parse_pls(text: &str) -> Vec<PlaylistEntry> {
    let mut entries = std::collections::BTreeMap::<u32, PlaylistEntry>::new();
    for (name, value) in text.lines().filter_map(|l| l.trim().split_once('=')) {
        let name = name.trim().to_lowercase();
        let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
        let Ok(number) = digits.parse() else { continue };
        let value = value.trim();
        match &name[..name.len() - digits.len()] {
            "file" => entries.entry(number).or_default().location = value.to_owned(),
            "title" => entries.entry(number).or_default().title = value.to_owned(),
            "length" => entries.entry(number).or_default().seconds = parse_seconds(value),
            _ => {}
        }
    }
    entries.into_values().filter(|e| !e.location.is_empty()).collect()
}

/// The titles of a playlist, in the order they are played
pub fn playlist_parse(text: &str) -> Vec<PlaylistEntry> {
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if text.get(..10).is_some_and(|t| t.eq_ignore_ascii_case("[playlist]")) {
        parse_pls(text)
    } else {
        parse_m3u(text)
    }
}

fn time_text(seconds: u64) -> String {
    let (h, m, s) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// The table of the titles, or why there is none; note: the text is cut
pub fn playlist_view_append(doc: &mut DocWriter, text: &[u8], note: Option<&[u8]>) -> Result<(), ParseError> {
    let entries = playlist_parse(&glib::lossy(text));
    if entries.is_empty() {
        return Err(tr("no title found").into());
    }
    let n = entries.len() as u64;
    let mut summary = glib::printf_s(&ntr("Playlist · %s title", "Playlist · %s titles", n), &count_text(n));
    let total = entries.iter().filter_map(|e| e.seconds).sum::<u64>();
    if total > 0 {
        summary.extend_from_slice(format!(" · {}", time_text(total)).as_bytes());
    }
    doc.append_styled(PreviewStyle::Dim, &summary);
    doc.append(b"\n");
    if let Some(note) = note {
        doc.note(note);
    }
    doc.append(b"\n");
    let mut table = DocTable::new(3);
    table.set_row_numbers(true);
    table.set_max_cell_width(100);
    table.set_right_aligned(1);
    table.set_header(&[tr("Title"), tr("Duration"), tr("File")]);
    for e in entries.iter().take(MAX_ROWS) {
        let title =
            if e.title.is_empty() { glib::lossy(glib::basename(e.location.as_bytes())) } else { e.title.clone() };
        table.add_row(&[title, e.seconds.map_or_else(String::new, time_text), e.location.clone()]);
    }
    doc.add_table(&table);
    if entries.len() > MAX_ROWS {
        doc.note(&glib::printf_s(&tr("\nShowing the first %s rows."), &count_text(MAX_ROWS as u64)));
    }
    Ok(())
}

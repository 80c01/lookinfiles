//! Calendars, contacts and desktop entries for the preview
//! (formats/card_view.rs)

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::DocWriter;
use crate::preview::preview_doc::PreviewStyle;
use gtk4::glib::{Bytes, DateTime, KeyFile, KeyFileFlags};
use std::ffi::{c_int, CStr};

/// Most events, to-dos or contacts shown
const MAX_ITEMS: usize = 300;

// --- Content lines ---

/// A content line, NAME;PARAM=x:VALUE
pub struct VLine {
    /// Upper case, without its group ("item1.")
    pub name: Vec<u8>,
    pub params: Vec<u8>,
    pub value: Vec<u8>,
}

type Line = VLine;

/// The content lines of a vCard or iCalendar text, unfolded
pub fn vformat_parse(text: &[u8]) -> Vec<VLine> {
    // Unfold: a line break followed by a space or tab continues the line
    let mut unfolded = Vec::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let c = text[i];
        if c == b'\r' {
        } else if c == b'\n' && i + 1 < text.len() && (text[i + 1] == b' ' || text[i + 1] == b'\t') {
            i += 1;
        } else {
            unfolded.push(c);
        }
        i += 1;
    }
    // C read the text up to a NUL
    unfolded.truncate(unfolded.iter().position(|&c| c == 0).unwrap_or(unfolded.len()));
    let mut lines = Vec::new();
    for line in unfolded.split(|&c| c == b'\n') {
        // The value starts after the first ':' outside a quoted parameter
        let mut quoted = false;
        let mut colon = None;
        for (k, &c) in line.iter().enumerate() {
            if c == b'"' {
                quoted = !quoted;
            } else if c == b':' && !quoted {
                colon = Some(k);
                break;
            }
        }
        let Some(colon) = colon.filter(|&c| c > 0) else { continue };
        let head = &line[..colon];
        let (name, params) = match head.iter().position(|&c| c == b';') {
            Some(s) => (&head[..s], &head[s + 1..]),
            None => (head, &b""[..]),
        };
        let name = match name.iter().rposition(|&c| c == b'.') {
            Some(d) => &name[d + 1..],
            None => name,
        };
        lines.push(Line {
            name: name.to_ascii_uppercase(),
            params: params.to_vec(),
            value: line[colon + 1..].to_vec(),
        });
    }
    lines
}

/// A value with its escapes ("\\n", "\\,") undone
pub fn vformat_unescape(value: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(value.len());
    let mut i = 0;
    while i < value.len() {
        let mut c = value[i];
        if c == b'\\' && i + 1 < value.len() {
            i += 1;
            c = if value[i] == b'n' || value[i] == b'N' { b'\n' } else { value[i] };
        }
        out.push(c);
        i += 1;
    }
    out
}

/// The values of a parameter, joined with ','
pub fn vformat_param(params: &[u8], key: &[u8]) -> Option<Vec<u8>> {
    let mut out: Option<Vec<u8>> = None;
    if params.is_empty() {
        return None;
    }
    for part in params.split(|&c| c == b';') {
        let v = if part.len() > key.len() && part[..key.len()].eq_ignore_ascii_case(key) && part[key.len()] == b'=' {
            &part[key.len() + 1..]
        } else if key == b"TYPE" && !part.contains(&b'=') && !part.is_empty() {
            part // vCard 2.1: bare types ("TEL;CELL;WORK:")
        } else {
            continue;
        };
        let o = match out.as_mut() {
            Some(o) => {
                o.push(b',');
                o
            }
            None => out.insert(Vec::new()),
        };
        let unquoted: Vec<u8> = v.iter().map(|&c| if c == b'"' { b' ' } else { c }).collect();
        o.extend_from_slice(glib::strip(&unquoted));
    }
    out
}

/// The time (-1 if invalid), and whether it is a date, known once the
/// value has the shape of a date or date-time (C set *all_day then, before
/// checking the date itself)
pub fn vformat_parse_time(value: &[u8]) -> (i64, Option<bool>) {
    // C read the value as a C string
    let value = glib::until_nul(value);
    let n = value.len();
    let date = glib::scan_ints(value, &[4, 2, 2]);
    if n < 8 || date.len() != 3 {
        return (-1, None);
    }
    let date_only = n == 8;
    let mut time = Vec::new();
    if !date_only {
        // sscanf(): the seconds stay 0 when missing
        time = glib::scan_ints(&value[9..], &[2, 2, 2]);
        if value[8] != b'T' || time.len() < 2 {
            return (-1, None);
        }
    }
    time.resize(3, 0);
    let utc = !date_only && value[n - 1] == b'Z';
    let (y, mo, d, h, mi, s) = (date[0], date[1], date[2], time[0], time[1], time[2] as f64);
    let dt = if utc { DateTime::from_utc(y, mo, d, h, mi, s) } else { DateTime::from_local(y, mo, d, h, mi, s) };
    match dt {
        Ok(dt) => (dt.to_unix(), Some(date_only)),
        Err(_) => (-1, Some(date_only)),
    }
}

/// (time, all day), None when invalid
fn parse_time(value: &[u8]) -> Option<(i64, bool)> {
    match vformat_parse_time(value) {
        (t, Some(a)) if t != -1 => Some((t, a)),
        _ => None,
    }
}

fn time_or_invalid(value: &[u8]) -> i64 {
    vformat_parse_time(value).0
}

/// Value of the first line with this name, unescaped
fn first_value(lines: &[Line], name: &[u8]) -> Option<Vec<u8>> {
    first_line(lines, name).map(|l| vformat_unescape(&l.value))
}

fn first_line<'a>(lines: &'a [Line], name: &[u8]) -> Option<&'a Line> {
    lines.iter().find(|l| l.name == name)
}

/// Byte length of the first max characters of text (g_utf8_offset_to_pointer())
fn chars_len(text: &[u8], max: usize) -> Option<usize> {
    let mut p = 0;
    for _ in 0..max {
        if p >= text.len() {
            return None;
        }
        p += match text[p] {
            0xc0..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf7 => 4,
            0xf8..=0xfb => 5,
            0xfc..=0xfd => 6,
            _ => 1,
        };
    }
    (p < text.len()).then_some(p)
}

/// Text cut to max characters on its first lines
fn shorten(text: Option<Vec<u8>>, max: usize) -> Option<Vec<u8>> {
    let text = text?;
    match chars_len(&text, max) {
        None => Some(glib::strip(&text).to_vec()),
        Some(cut) => {
            let mut out = glib::strip(&text[..cut]).to_vec();
            out.extend_from_slice("…".as_bytes());
            Some(out)
        }
    }
}

/// A "label  value" line (nothing for none)
fn field(doc: &mut DocWriter, label: &CStr, value: Option<&[u8]>) {
    if let Some(value) = value {
        doc.field(label.to_bytes(), value);
    }
}

fn field_styled(doc: &mut DocWriter, label: &[u8], value: Option<&[u8]>, style: PreviewStyle) {
    if let Some(value) = value {
        doc.field_styled(label, value, style);
    }
}

// --- iCalendar ---

#[derive(Clone, Copy)]
struct CalItem {
    from: usize,
    to: usize,
    todo: bool,
    start: i64,
}

/// Events by start, then the to-dos by due date
fn compare_items(x: &CalItem, y: &CalItem) -> std::cmp::Ordering {
    x.todo.cmp(&y.todo).then(x.start.cmp(&y.start))
}

/// A time formatted in the local time zone, with its year and day of the
/// year (empty and 0 when out of range)
fn format_time(t: i64, format: &CStr) -> (Vec<u8>, c_int, c_int) {
    let Ok(dt) = DateTime::from_unix_local(t) else { return (Vec::new(), 0, 0) };
    let text = format.to_str().ok().and_then(|f| dt.format(f).ok()).map(|t| t.as_bytes().to_vec()).unwrap_or_default();
    (text, dt.year(), dt.day_of_year())
}

fn format_when(start_line: &Line, end_line: Option<&Line>) -> Vec<u8> {
    let Some((start, all_day)) = parse_time(&start_line.value).filter(|t| t.0 >= 0) else {
        return start_line.value.clone();
    };
    let (mut out, year, day) = if all_day {
        format_time(start, &tr("%Y-%m-%d %a (all day)"))
    } else {
        format_time(start, c"%Y-%m-%d %a %H:%M")
    };
    if let Some(end_line) = end_line.filter(|_| !all_day) {
        let end = time_or_invalid(&end_line.value);
        if end > start {
            let (_, ey, ed) = format_time(end, c"%Y");
            let same_day = ed == day && ey == year;
            let (end_text, _, _) = format_time(end, if same_day { c"%H:%M" } else { c"%Y-%m-%d %a %H:%M" });
            out.extend_from_slice(" – ".as_bytes());
            out.extend(end_text);
        }
    }
    if let Some(tz) = vformat_param(&start_line.params, b"TZID").filter(|_| !all_day) {
        out.extend_from_slice(b" (");
        out.extend(tz);
        out.push(b')');
    }
    out
}

/// "FREQ=WEEKLY;BYDAY=MO,WE;COUNT=10" -> "weekly on MO/WE, 10 times"
fn format_rrule(rule: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let parts: Vec<&[u8]> = if rule.is_empty() { Vec::new() } else { rule.split(|&c| c == b';').collect() };
    let mut freq = None;
    let mut interval = None;
    for p in &parts {
        if let Some(f) = p.strip_prefix(b"FREQ=") {
            freq = Some(f);
        } else if let Some(i) = p.strip_prefix(b"INTERVAL=") {
            interval = Some(i);
        }
    }
    if let Some(freq) = freq {
        let u = [&b"DAILY"[..], b"WEEKLY", b"MONTHLY", b"YEARLY"].iter().position(|f| f.eq_ignore_ascii_case(freq));
        match (u, interval) {
            (Some(u), Some(n)) if n != b"1" => {
                let format = match u {
                    0 => tr("every %s days"),
                    1 => tr("every %s weeks"),
                    2 => tr("every %s months"),
                    _ => tr("every %s years"),
                };
                out.extend(glib::printf_s(&format, n));
            }
            (Some(u), _) => {
                let text = match u {
                    0 => tr("every day"),
                    1 => tr("every week"),
                    2 => tr("every month"),
                    _ => tr("every year"),
                };
                out.extend_from_slice(text.as_bytes());
            }
            (None, _) => out.extend_from_slice(freq),
        }
    }
    for p in &parts {
        if let Some(days) = p.strip_prefix(b"BYDAY=") {
            let days: Vec<u8> = days.iter().map(|&c| if c == b',' { b'/' } else { c }).collect();
            out.extend(glib::printf_s(&tr(" on %s"), &days));
        } else if let Some(count) = p.strip_prefix(b"COUNT=") {
            out.extend(glib::printf_s(&tr(", %s times"), count));
        } else if let Some(until) = p.strip_prefix(b"UNTIL=") {
            let until = time_or_invalid(until);
            if until >= 0 {
                let (text, _, _) = format_time(until, c"%Y-%m-%d");
                out.extend(glib::printf_s(&tr(", until %s"), &text));
            }
        }
    }
    out
}

/// "mailto:a@b" -> "a@b", with the CN parameter when there is one
fn format_person(line: &Line) -> Vec<u8> {
    let v = &line.value;
    let v = if v.len() >= 7 && v[..7].eq_ignore_ascii_case(b"mailto:") { &v[7..] } else { &v[..] };
    match vformat_param(&line.params, b"CN") {
        Some(cn) => [&cn[..], b" <", v, b">"].concat(),
        None => v.to_vec(),
    }
}

fn is(value: &[u8], what: &[u8]) -> bool {
    value.eq_ignore_ascii_case(what)
}

/// The events and to-dos of an iCalendar text; false when it has none
pub fn card_view_append_calendar(doc: &mut DocWriter, text: &[u8]) -> bool {
    let lines = vformat_parse(text);
    let mut items = Vec::new();
    let mut depth_start: Option<usize> = None;
    let mut todo = false;
    for (i, l) in lines.iter().enumerate() {
        let component = is(&l.value, b"VEVENT") || is(&l.value, b"VTODO");
        if l.name == b"BEGIN" && component {
            depth_start = Some(i + 1);
            todo = is(&l.value, b"VTODO");
        } else if l.name == b"END" && component {
            if let Some(from) = depth_start.take() {
                let start = first_line(&lines[from..i], if todo { b"DUE" } else { b"DTSTART" });
                let start = start.map_or(i64::MAX, |s| time_or_invalid(&s.value));
                items.push(CalItem { from, to: i, todo, start });
            }
        }
    }
    if items.is_empty() {
        return false;
    }
    // Stable, as g_array_sort()
    items.sort_by(compare_items);

    let events = items.iter().filter(|it| !it.todo).count() as u32;
    let todos = items.len() as u32 - events;
    if let Some(name) = first_value(&lines, b"X-WR-CALNAME") {
        doc.append_styled(PreviewStyle::Heading2, &name);
        doc.append(b"\n");
    }
    let mut counts = Vec::new();
    if events > 0 {
        counts.extend(glib::printf_u(&ntr("%u event", "%u events", events as u64), &[events]));
    }
    if todos > 0 {
        if !counts.is_empty() {
            counts.extend_from_slice(" · ".as_bytes());
        }
        counts.extend(glib::printf_u(&ntr("%u to-do", "%u to-dos", todos as u64), &[todos]));
    }
    doc.note(&counts);

    for it in items.iter().take(MAX_ITEMS) {
        let todo = it.todo;
        let ls = &lines[it.from..it.to];
        doc.append(b"\n");
        match first_value(ls, b"SUMMARY") {
            Some(s) => doc.append_styled(PreviewStyle::Section, &s),
            None => doc.append_styled(PreviewStyle::Section, tr("(no title)").as_bytes()),
        }
        if todo {
            doc.append_styled(PreviewStyle::Dim, tr("  to-do").as_bytes());
        }
        doc.append(b"\n");
        if let Some(start) = first_line(ls, if todo { b"DUE" } else { b"DTSTART" }) {
            let when = format_when(start, first_line(ls, b"DTEND"));
            field(doc, &if todo { tr("Due") } else { tr("When") }, Some(&when));
        }
        field(doc, &tr("Where"), first_value(ls, b"LOCATION").as_deref());
        if let Some(rrule) = first_line(ls, b"RRULE") {
            field(doc, &tr("Repeats"), Some(&format_rrule(&rrule.value)));
        }
        if let Some(organizer) = first_line(ls, b"ORGANIZER") {
            field(doc, &tr("Organizer"), Some(&format_person(organizer)));
        }
        let mut attendees = Vec::new();
        let mut n_attendees = 0u32;
        for l in ls.iter().filter(|l| l.name == b"ATTENDEE") {
            n_attendees += 1;
            if n_attendees <= 10 {
                if !attendees.is_empty() {
                    attendees.push(b'\n');
                }
                attendees.extend(format_person(l));
            }
        }
        if n_attendees > 10 {
            attendees.extend(glib::printf_u(&tr("\n… %u more"), &[n_attendees - 10]));
        }
        field(doc, &tr("Attendees"), Some(&attendees));
        if let Some(status) = first_value(ls, b"STATUS") {
            field(doc, &tr("Status"), Some(&status.to_ascii_lowercase()));
        }
        field(doc, &tr("Notes"), shorten(first_value(ls, b"DESCRIPTION"), 400).as_deref());
    }
    if items.len() > MAX_ITEMS {
        doc.note(tr("\n(more items not shown)").as_bytes());
    }
    true
}

// --- vCard ---

/// Embedded photo of a vCard ("PHOTO;ENCODING=b:..." or a data: URI)
fn card_photo(l: &Line) -> Option<Bytes> {
    let mut v = &l.value[..];
    let mut base64 = vformat_param(&l.params, b"ENCODING").is_some_and(|e| is(&e, b"b") || is(&e, b"BASE64"));
    if v.starts_with(b"data:") {
        let comma = v.iter().position(|&c| c == b',');
        base64 = comma.is_some_and(|c| v[..c].windows(7).any(|w| w == b";base64"));
        if let Some(c) = comma {
            v = &v[c + 1..];
        }
    }
    if !base64 {
        return None;
    }
    let data = glib::base64_decode(v);
    (!data.is_empty()).then(|| Bytes::from_owned(data))
}

/// Label of a TYPE parameter: "work, voice" -> "work" (first type, lower
/// case)
fn type_label(l: &Line) -> Option<Vec<u8>> {
    let types = vformat_param(&l.params, b"TYPE")?;
    types
        .split(|&c| c == b',')
        .map(glib::strip)
        .find(|t| !is(t, b"pref") && !is(t, b"internet") && !is(t, b"voice") && !t.is_empty())
        .map(<[u8]>::to_ascii_lowercase)
}

/// Structured value ("a;b;;c") joined with sep, empty parts skipped
fn join_parts(value: &[u8], sep: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    if value.is_empty() {
        return out;
    }
    for part in value.split(|&c| c == b';') {
        let p = vformat_unescape(part);
        let p = glib::strip(&p);
        if !p.is_empty() {
            if !out.is_empty() {
                out.extend_from_slice(sep);
            }
            out.extend_from_slice(p);
        }
    }
    out
}

fn append_multi(doc: &mut DocWriter, lines: &[Line], name: &[u8], label: &CStr, address: bool) {
    let mut values = Vec::new();
    for l in lines.iter().filter(|l| l.name == name) {
        if !values.is_empty() {
            values.push(b'\n');
        }
        values.extend(if address { join_parts(&l.value, b", ") } else { vformat_unescape(&l.value) });
        if let Some(t) = type_label(l) {
            values.extend_from_slice(b" (");
            values.extend(t);
            values.push(b')');
        }
    }
    field(doc, label, Some(&values));
}

/// The contacts of a vCard text; false when it has none
pub fn card_view_append_contacts(doc: &mut DocWriter, text: &[u8]) -> bool {
    let lines = vformat_parse(text);
    let mut shown = 0usize;
    let mut total = 0u32;
    let mut begin: Option<usize> = None;
    for (i, l) in lines.iter().enumerate() {
        if l.name == b"BEGIN" && is(&l.value, b"VCARD") {
            begin = Some(i + 1);
            continue;
        }
        if l.name != b"END" || !is(&l.value, b"VCARD") {
            continue;
        }
        let Some(from) = begin.take() else { continue };
        let ls = &lines[from..i];
        total += 1;
        if shown >= MAX_ITEMS {
            continue;
        }
        shown += 1;
        let name = first_value(ls, b"FN").or_else(|| first_line(ls, b"N").map(|n| join_parts(&n.value, b" ")));
        if !doc.text().is_empty() {
            doc.append(b"\n");
        }
        if let Some(image) = first_line(ls, b"PHOTO").and_then(card_photo) {
            doc.add_image(&image, 96);
            doc.append(b"\n");
        }
        match name {
            Some(n) => doc.append_styled(PreviewStyle::Heading3, &n),
            None => doc.append_styled(PreviewStyle::Heading3, tr("(no name)").as_bytes()),
        }
        doc.append(b"\n");
        if let Some(org) = first_line(ls, b"ORG") {
            field(doc, &tr("Organization"), Some(&join_parts(&org.value, b", ")));
        }
        field(doc, &tr("Title"), first_value(ls, b"TITLE").as_deref());
        append_multi(doc, ls, b"EMAIL", &tr("E-mail"), false);
        append_multi(doc, ls, b"TEL", &tr("Phone"), false);
        append_multi(doc, ls, b"ADR", &tr("Address"), true);
        append_multi(doc, ls, b"URL", &tr("Web"), false);
        field(doc, &tr("Birthday"), first_value(ls, b"BDAY").as_deref());
        field(doc, &tr("Note"), shorten(first_value(ls, b"NOTE"), 300).as_deref());
    }
    if total == 0 {
        return false;
    }
    let more = total - shown as u32;
    if more > 0 {
        doc.note(&glib::printf_u(
            &ntr("\n%u more contact not shown.", "\n%u more contacts not shown.", more as u64),
            &[more],
        ));
    }
    true
}

// --- Desktop entries ---

/// The strings of a list of a key file
fn list_items(list: Result<gtk4::glib::PtrSlice<gtk4::glib::GStringPtr>, gtk4::glib::Error>) -> Option<Vec<Vec<u8>>> {
    list.ok().map(|l| l.iter().map(|s| s.as_str().as_bytes().to_vec()).collect())
}

/// The fields and actions of a desktop entry; false when it is not one
pub fn card_view_append_desktop(doc: &mut DocWriter, text: &[u8]) -> bool {
    let kf = KeyFile::new();
    let g = "Desktop Entry";
    if kf.load_from_bytes(&Bytes::from(text), KeyFileFlags::NONE).is_err() || !kf.has_group(g) {
        return false;
    }
    let locale = |group: &str, key: &str| kf.locale_string(group, key, None).ok().map(|s| s.as_bytes().to_vec());
    let string = |group: &str, key: &str| kf.string(group, key).ok().map(|s| s.as_bytes().to_vec());
    match locale(g, "Name") {
        Some(name) => doc.append_styled(PreviewStyle::Heading2, &name),
        None => doc.append_styled(PreviewStyle::Heading2, tr("(no name)").as_bytes()),
    }
    doc.append(b"\n");
    let generic = locale(g, "GenericName");
    let comment = locale(g, "Comment");
    if generic.is_some() || comment.is_some() {
        let mut line = generic.clone().unwrap_or_default();
        if generic.is_some() && comment.is_some() {
            line.extend_from_slice(" — ".as_bytes());
        }
        line.extend(comment.unwrap_or_default());
        doc.note(&line);
    }
    doc.append(b"\n");

    // "URL" is not marked for translation: C passed it to _() as is
    let url_label = "URL";
    let fields: [(&str, std::ffi::CString); 11] = [
        ("Type", tr("Type")),
        ("Exec", tr("Command")),
        ("TryExec", tr("Requires")),
        ("Path", tr("Directory")),
        ("Icon", tr("Icon")),
        ("Terminal", tr("Terminal")),
        ("StartupWMClass", tr("Window class")),
        ("NoDisplay", tr("Hidden")),
        ("OnlyShowIn", tr("Only in")),
        ("NotShowIn", tr("Not in")),
        ("URL", tr(url_label)),
    ];
    for (key, label) in &fields {
        let mut v = string(g, key);
        if let Some(v) = v.as_mut().filter(|v| v.ends_with(b";")) {
            v.pop();
        }
        let style = if *key == "Exec" { PreviewStyle::Mono } else { PreviewStyle::Plain };
        field_styled(doc, label.as_bytes(), v.as_deref(), style);
    }
    let joined = |items: &[Vec<u8>]| items.join(&b", "[..]);
    if let Some(cats) = list_items(kf.string_list(g, "Categories")).filter(|c| !c.is_empty()) {
        field(doc, &tr("Categories"), Some(&joined(&cats)));
    }
    if let Some(keywords) = list_items(kf.locale_string_list(g, "Keywords", None)).filter(|c| !c.is_empty()) {
        field(doc, &tr("Keywords"), Some(&joined(&keywords)));
    }
    if let Some(mimes) = list_items(kf.string_list(g, "MimeType")).filter(|c| !c.is_empty()) {
        let mut list = mimes.iter().take(8).cloned().collect::<Vec<_>>().join(&b'\n');
        if mimes.len() > 8 {
            list.extend(glib::printf_u(&tr("\n… %u more"), &[(mimes.len() - 8) as u32]));
        }
        field(doc, &tr("Opens"), Some(&list));
    }

    let mut header = false;
    for group in kf.groups().iter() {
        let group = group.as_str();
        let Some(name) = group.strip_prefix("Desktop Action ") else { continue };
        if !header {
            doc.section(tr("Actions").as_bytes());
            header = true;
        }
        let action = locale(group, "Name");
        let exec = string(group, "Exec");
        field_styled(doc, action.as_deref().unwrap_or(name.as_bytes()), exec.as_deref(), PreviewStyle::Mono);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_lines() {
        let lines = vformat_parse(b"BEGIN:VCARD\r\nitem1.email;TYPE=\"a:b\":x\r\n fold\r\n:no\r\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].name, b"EMAIL");
        assert_eq!(lines[1].params, b"TYPE=\"a:b\"");
        assert_eq!(lines[1].value, b"xfold");
        assert_eq!(vformat_unescape(b"a\\,b\\nc\\"), b"a,b\nc\\");
        assert_eq!(vformat_param(b"TYPE=work;PREF=1;CELL", b"TYPE").as_deref(), Some(&b"work,CELL"[..]));
        assert_eq!(vformat_param(b"CHARSET=UTF-8", b"TYPE"), None);
        assert_eq!(join_parts(b"a;;b\\;c", b", "), b"a, b\\, c");
        assert_eq!(shorten(Some("ééé".as_bytes().to_vec()), 2).unwrap(), "éé…".as_bytes());
        assert_eq!(shorten(Some(b" ab ".to_vec()), 4).unwrap(), b"ab");
    }
}

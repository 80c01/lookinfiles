//! Calendars, contacts and desktop entries for the preview
//! (src/formats/card_view.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc};
use crate::gettext::{ntr, tr};
use crate::glib::{self, cstring, strdup, GArray, GDateTime, Gboolean, KeyFile};
use std::ffi::{c_char, c_int, c_void, CStr};
use std::ptr::{null, null_mut};

/// Most events, to-dos or contacts shown
const MAX_ITEMS: usize = 300;
const STYLE_HEADING2: c_int = 26;
const STYLE_HEADING3: c_int = 27;
const STYLE_MONO: c_int = 29;

/// VLine: a content line, NAME;PARAM=x:VALUE
#[repr(C)]
pub struct VLine {
    name: *mut c_char,
    params: *mut c_char,
    value: *mut c_char,
}

extern "C" {
    fn g_array_set_clear_func(array: *mut GArray, clear: unsafe extern "C" fn(*mut c_void));
    fn g_array_sort(array: *mut GArray, compare: unsafe extern "C" fn(*const c_void, *const c_void) -> c_int);
    fn g_array_free(array: *mut GArray, free_segment: Gboolean) -> *mut c_char;
    fn sscanf(s: *const c_char, format: *const c_char, ...) -> c_int;
    fn g_date_time_new_utc(year: c_int, month: c_int, day: c_int, hour: c_int, minute: c_int, seconds: f64) -> *mut GDateTime;
    fn g_date_time_format(datetime: *mut GDateTime, format: *const c_char) -> *mut c_char;
    fn g_date_time_get_year(dt: *mut GDateTime) -> c_int;
    fn g_date_time_get_day_of_year(dt: *mut GDateTime) -> c_int;
    fn g_base64_decode(text: *const c_char, out_len: *mut usize) -> *mut u8;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_key_file_load_from_data(kf: *mut c_void, data: *const c_char, length: usize, flags: c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_has_group(kf: *mut c_void, group: *const c_char) -> Gboolean;
    fn g_key_file_get_locale_string(kf: *mut c_void, group: *const c_char, key: *const c_char, locale: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_key_file_get_locale_string_list(kf: *mut c_void, group: *const c_char, key: *const c_char, locale: *const c_char, length: *mut usize, error: *mut *mut c_void) -> *mut *mut c_char;
    fn g_key_file_get_groups(kf: *mut c_void, length: *mut usize) -> *mut *mut c_char;
    fn preview_doc_field_styled(doc: *mut PreviewDoc, label: *const c_char, value: *const c_char, style: c_int);
    fn preview_doc_add_image(doc: *mut PreviewDoc, data: *mut c_void, max_width: c_int);
}

// --- Content lines ---

struct Line {
    name: Vec<u8>,
    params: Vec<u8>,
    value: Vec<u8>,
}

fn parse(text: &[u8]) -> Vec<Line> {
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
        lines.push(Line { name: name.to_ascii_uppercase(), params: params.to_vec(), value: line[colon + 1..].to_vec() });
    }
    lines
}

unsafe extern "C" fn vline_clear(data: *mut c_void) {
    let l = &*(data as *const VLine);
    glib::g_free(l.name.cast());
    glib::g_free(l.params.cast());
    glib::g_free(l.value.cast());
}

/// # Safety
/// `text` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn vformat_parse(text: *const c_char, len: usize) -> *mut GArray {
    let bytes = if text.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast::<u8>(), len) };
    let lines: Vec<VLine> = parse(bytes).iter().map(|l| VLine { name: strdup(&l.name), params: strdup(&l.params), value: strdup(&l.value) }).collect();
    let a = glib::g_array_new(0, 1, std::mem::size_of::<VLine>() as u32);
    g_array_set_clear_func(a, vline_clear);
    if !lines.is_empty() {
        glib::g_array_append_vals(a, lines.as_ptr().cast(), lines.len() as u32);
    }
    a
}

fn unescape(value: &[u8]) -> Vec<u8> {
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

/// # Safety
/// `value` is a C string.
#[no_mangle]
pub unsafe extern "C" fn vformat_unescape(value: *const c_char) -> *mut c_char {
    strdup(&unescape(glib::cstr(value).unwrap_or_default()))
}

fn param(params: &[u8], key: &[u8]) -> Option<Vec<u8>> {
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

/// # Safety
/// `params` and `key` are C strings.
#[no_mangle]
pub unsafe extern "C" fn vformat_param(params: *const c_char, key: *const c_char) -> *mut c_char {
    match param(glib::cstr(params).unwrap_or_default(), glib::cstr(key).unwrap_or_default()) {
        Some(v) => strdup(&v),
        None => null_mut(),
    }
}

/// The time (-1 if invalid), and whether it is a date, known once the
/// value has the shape of a date or date-time (C set *all_day then, before
/// checking the date itself)
fn parse_time_full(value: &[u8]) -> (i64, Option<bool>) {
    let n = value.len();
    let v = cstring(value);
    let (mut y, mut mo, mut d, mut h, mut mi, mut s): (c_int, c_int, c_int, c_int, c_int, c_int) = (0, 0, 0, 0, 0, 0);
    // SAFETY: C strings, int destinations
    unsafe {
        if n < 8 || sscanf(v.as_ptr(), c"%4d%2d%2d".as_ptr(), &mut y, &mut mo, &mut d) != 3 {
            return (-1, None);
        }
        let date_only = n == 8;
        if !date_only && (value[8] != b'T' || sscanf(v.as_ptr().add(9), c"%2d%2d%2d".as_ptr(), &mut h, &mut mi, &mut s) < 2) {
            return (-1, None);
        }
        let utc = !date_only && value[n - 1] == b'Z';
        let dt = if utc { g_date_time_new_utc(y, mo, d, h, mi, s as f64) } else { glib::g_date_time_new_local(y, mo, d, h, mi, s as f64) };
        if dt.is_null() {
            return (-1, Some(date_only));
        }
        let t = glib::g_date_time_to_unix(dt);
        glib::g_date_time_unref(dt);
        (t, Some(date_only))
    }
}

/// (time, all day), None when invalid
fn parse_time(value: &[u8]) -> Option<(i64, bool)> {
    match parse_time_full(value) {
        (t, Some(a)) if t != -1 => Some((t, a)),
        _ => None,
    }
}

/// # Safety
/// `value` is a C string; `all_day` NULL or a gboolean.
#[no_mangle]
pub unsafe extern "C" fn vformat_parse_time(value: *const c_char, all_day: *mut Gboolean) -> i64 {
    let (t, a) = parse_time_full(glib::cstr(value).unwrap_or_default());
    if let (Some(a), false) = (a, all_day.is_null()) {
        *all_day = a as Gboolean;
    }
    t
}

fn time_or_invalid(value: &[u8]) -> i64 {
    parse_time_full(value).0
}

/// Value of the first line with this name, unescaped
fn first_value(lines: &[Line], name: &[u8]) -> Option<Vec<u8>> {
    first_line(lines, name).map(|l| unescape(&l.value))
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

fn opt_ptr(v: &Option<std::ffi::CString>) -> *const c_char {
    v.as_ref().map_or(null(), |c| c.as_ptr())
}

unsafe fn field(doc: *mut PreviewDoc, label: &CStr, value: Option<&[u8]>) {
    let v = value.map(cstring);
    pd::preview_doc_field(doc, label.as_ptr(), opt_ptr(&v));
}

unsafe fn field_styled(doc: *mut PreviewDoc, label: &[u8], value: Option<&[u8]>, style: c_int) {
    let l = cstring(label);
    let v = value.map(cstring);
    preview_doc_field_styled(doc, l.as_ptr(), opt_ptr(&v), style);
}

unsafe fn append_styled(doc: *mut PreviewDoc, style: c_int, text: &[u8]) {
    let t = cstring(text);
    pd::preview_doc_append(doc, style, t.as_ptr());
}

unsafe fn note(doc: *mut PreviewDoc, text: &[u8]) {
    let t = cstring(text);
    pd::preview_doc_note(doc, t.as_ptr());
}

// --- iCalendar ---

#[repr(C)]
#[derive(Clone, Copy)]
struct CalItem {
    from: u32,
    to: u32,
    todo: Gboolean,
    start: i64,
}

unsafe extern "C" fn compare_items(a: *const c_void, b: *const c_void) -> c_int {
    let x = &*(a as *const CalItem);
    let y = &*(b as *const CalItem);
    if x.todo != y.todo {
        return if x.todo != 0 { 1 } else { -1 };
    }
    (x.start > y.start) as c_int - (x.start < y.start) as c_int
}

/// GDateTime of a time, formatted
fn format_time(t: i64, format: &CStr) -> (Vec<u8>, c_int, c_int) {
    // SAFETY: a new date, freed here; the text is copied then freed
    unsafe {
        let dt = glib::g_date_time_new_from_unix_local(t);
        let text = glib::take(g_date_time_format(dt, format.as_ptr())).unwrap_or_default();
        let r = (text, g_date_time_get_year(dt), g_date_time_get_day_of_year(dt));
        glib::g_date_time_unref(dt);
        r
    }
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
    if let Some(tz) = param(&start_line.params, b"TZID").filter(|_| !all_day) {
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
    match param(&line.params, b"CN") {
        Some(cn) => [&cn[..], b" <", v, b">"].concat(),
        None => v.to_vec(),
    }
}

fn is(value: &[u8], what: &[u8]) -> bool {
    value.eq_ignore_ascii_case(what)
}

/// # Safety
/// `doc` is a PreviewDoc; `text` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn card_view_append_calendar(doc: *mut PreviewDoc, text: *const c_char, len: usize) -> Gboolean {
    let bytes = if text.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast::<u8>(), len) };
    let lines = parse(bytes);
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
                items.push(CalItem { from: from as u32, to: i as u32, todo: todo as Gboolean, start });
            }
        }
    }
    if items.is_empty() {
        return 0;
    }
    // g_array_sort() as C did: ties keep the order GLib gives them
    let a = glib::array_from(&items);
    g_array_sort(a, compare_items);
    let items: Vec<CalItem> = glib::array_items::<CalItem>(a).to_vec();
    g_array_free(a, 1);

    let events = items.iter().filter(|it| it.todo == 0).count() as u32;
    let todos = items.len() as u32 - events;
    if let Some(name) = first_value(&lines, b"X-WR-CALNAME") {
        append_styled(doc, STYLE_HEADING2, &name);
        pd::append(doc, b"\n");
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
    note(doc, &counts);

    for it in items.iter().take(MAX_ITEMS) {
        let todo = it.todo != 0;
        let ls = &lines[it.from as usize..it.to as usize];
        pd::append(doc, b"\n");
        match first_value(ls, b"SUMMARY") {
            Some(s) => append_styled(doc, pd::STYLE_SECTION, &s),
            None => pd::preview_doc_append(doc, pd::STYLE_SECTION, tr("(no title)").as_ptr()),
        }
        if todo {
            pd::preview_doc_append(doc, pd::STYLE_DIM, tr("  to-do").as_ptr());
        }
        pd::append(doc, b"\n");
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
        pd::preview_doc_note(doc, tr("\n(more items not shown)").as_ptr());
    }
    1
}

// --- vCard ---

/// Embedded photo of a vCard ("PHOTO;ENCODING=b:..." or a data: URI)
fn card_photo(l: &Line) -> Option<*mut c_void> {
    let mut v = &l.value[..];
    let mut base64 = param(&l.params, b"ENCODING").is_some_and(|e| is(&e, b"b") || is(&e, b"BASE64"));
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
    let text = cstring(v);
    let mut n = 0usize;
    // SAFETY: a C string; the data is taken by the GBytes, or freed
    unsafe {
        let data = g_base64_decode(text.as_ptr(), &mut n);
        if n == 0 {
            glib::g_free(data.cast());
            return None;
        }
        Some(glib::g_bytes_new_take(data.cast(), n))
    }
}

/// Label of a TYPE parameter: "work, voice" -> "work" (first type, lower
/// case)
fn type_label(l: &Line) -> Option<Vec<u8>> {
    let types = param(&l.params, b"TYPE")?;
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
        let p = unescape(part);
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

unsafe fn append_multi(doc: *mut PreviewDoc, lines: &[Line], name: &[u8], label: &CStr, address: bool) {
    let mut values = Vec::new();
    for l in lines.iter().filter(|l| l.name == name) {
        if !values.is_empty() {
            values.push(b'\n');
        }
        values.extend(if address { join_parts(&l.value, b", ") } else { unescape(&l.value) });
        if let Some(t) = type_label(l) {
            values.extend_from_slice(b" (");
            values.extend(t);
            values.push(b')');
        }
    }
    field(doc, label, Some(&values));
}

/// # Safety
/// `doc` is a PreviewDoc; `text` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn card_view_append_contacts(doc: *mut PreviewDoc, text: *const c_char, len: usize) -> Gboolean {
    let bytes = if text.is_null() || len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast::<u8>(), len) };
    let lines = parse(bytes);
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
        if !pd::text(doc).is_empty() {
            pd::append(doc, b"\n");
        }
        if let Some(image) = first_line(ls, b"PHOTO").and_then(card_photo) {
            preview_doc_add_image(doc, image, 96);
            pd::append(doc, b"\n");
            g_bytes_unref(image);
        }
        match name {
            Some(n) => append_styled(doc, STYLE_HEADING3, &n),
            None => pd::preview_doc_append(doc, STYLE_HEADING3, tr("(no name)").as_ptr()),
        }
        pd::append(doc, b"\n");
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
        return 0;
    }
    let more = total - shown as u32;
    if more > 0 {
        note(doc, &glib::printf_u(&ntr("\n%u more contact not shown.", "\n%u more contacts not shown.", more as u64), &[more]));
    }
    1
}

// --- Desktop entries ---

/// A list of a key file (n strings), freed here; None when missing
unsafe fn take_list(v: *mut *mut c_char) -> Option<Vec<Vec<u8>>> {
    if v.is_null() {
        return None;
    }
    let items = glib::strv_items(v);
    glib::g_strfreev_notify(v.cast());
    Some(items)
}

/// # Safety
/// `doc` is a PreviewDoc; `text` holds len bytes.
#[no_mangle]
pub unsafe extern "C" fn card_view_append_desktop(doc: *mut PreviewDoc, text: *const c_char, len: usize) -> Gboolean {
    let kf = KeyFile::new();
    let k = kf.as_ptr();
    let g = c"Desktop Entry";
    if g_key_file_load_from_data(k, if text.is_null() { c"".as_ptr() } else { text }, len, 0, null_mut()) == 0 || g_key_file_has_group(k, g.as_ptr()) == 0 {
        return 0;
    }
    let locale = |group: *const c_char, key: &CStr| glib::take(g_key_file_get_locale_string(k, group, key.as_ptr(), null(), null_mut()));
    match locale(g.as_ptr(), c"Name") {
        Some(name) => append_styled(doc, STYLE_HEADING2, &name),
        None => pd::preview_doc_append(doc, STYLE_HEADING2, tr("(no name)").as_ptr()),
    }
    pd::append(doc, b"\n");
    let generic = locale(g.as_ptr(), c"GenericName");
    let comment = locale(g.as_ptr(), c"Comment");
    if generic.is_some() || comment.is_some() {
        let mut line = generic.clone().unwrap_or_default();
        if generic.is_some() && comment.is_some() {
            line.extend_from_slice(" — ".as_bytes());
        }
        line.extend(comment.unwrap_or_default());
        note(doc, &line);
    }
    pd::append(doc, b"\n");

    // "URL" is not marked for translation: C passed it to _() as is
    let url_label = "URL";
    let fields: [(&CStr, std::ffi::CString); 11] = [
        (c"Type", tr("Type")),
        (c"Exec", tr("Command")),
        (c"TryExec", tr("Requires")),
        (c"Path", tr("Directory")),
        (c"Icon", tr("Icon")),
        (c"Terminal", tr("Terminal")),
        (c"StartupWMClass", tr("Window class")),
        (c"NoDisplay", tr("Hidden")),
        (c"OnlyShowIn", tr("Only in")),
        (c"NotShowIn", tr("Not in")),
        (c"URL", tr(url_label)),
    ];
    for (key, label) in &fields {
        let mut v = kf.string(g, key);
        if let Some(v) = v.as_mut().filter(|v| v.ends_with(b";")) {
            v.pop();
        }
        let style = if key.to_bytes() == b"Exec" { STYLE_MONO } else { pd::STYLE_PLAIN };
        field_styled(doc, label.as_bytes(), v.as_deref(), style);
    }
    let joined = |items: &[Vec<u8>]| items.join(&b", "[..]);
    if let Some(cats) = kf.string_list(g, c"Categories").filter(|c| !c.is_empty()) {
        field(doc, &tr("Categories"), Some(&joined(&cats)));
    }
    let keywords = take_list(g_key_file_get_locale_string_list(k, g.as_ptr(), c"Keywords".as_ptr(), null(), null_mut(), null_mut()));
    if let Some(keywords) = keywords.filter(|c| !c.is_empty()) {
        field(doc, &tr("Keywords"), Some(&joined(&keywords)));
    }
    if let Some(mimes) = kf.string_list(g, c"MimeType").filter(|c| !c.is_empty()) {
        let mut list = mimes.iter().take(8).cloned().collect::<Vec<_>>().join(&b'\n');
        if mimes.len() > 8 {
            list.extend(glib::printf_u(&tr("\n… %u more"), &[(mimes.len() - 8) as u32]));
        }
        field(doc, &tr("Opens"), Some(&list));
    }

    let groups = take_list(g_key_file_get_groups(k, null_mut())).unwrap_or_default();
    let mut header = false;
    for group in &groups {
        let Some(name) = group.strip_prefix(b"Desktop Action ") else { continue };
        if !header {
            pd::preview_doc_section(doc, tr("Actions").as_ptr());
            header = true;
        }
        let gc = cstring(group);
        let action = locale(gc.as_ptr(), c"Name");
        let exec = kf.string(&gc, c"Exec");
        field_styled(doc, action.as_deref().unwrap_or(name), exec.as_deref(), STYLE_MONO);
    }
    1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_lines() {
        let lines = parse(b"BEGIN:VCARD\r\nitem1.email;TYPE=\"a:b\":x\r\n fold\r\n:no\r\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].name, b"EMAIL");
        assert_eq!(lines[1].params, b"TYPE=\"a:b\"");
        assert_eq!(lines[1].value, b"xfold");
        assert_eq!(unescape(b"a\\,b\\nc\\"), b"a,b\nc\\");
        assert_eq!(param(b"TYPE=work;PREF=1;CELL", b"TYPE").as_deref(), Some(&b"work,CELL"[..]));
        assert_eq!(param(b"CHARSET=UTF-8", b"TYPE"), None);
        assert_eq!(join_parts(b"a;;b\\;c", b", "), b"a, b\\, c");
        assert_eq!(shorten(Some("ééé".as_bytes().to_vec()), 2).unwrap(), "éé…".as_bytes());
        assert_eq!(shorten(Some(b" ab ".to_vec()), 4).unwrap(), b"ab");
    }
}

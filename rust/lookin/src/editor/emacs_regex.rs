//! Emacs regular expressions translated to GRegex (PCRE): \( \) \| group and
//! choose, ( ) | { } are characters. \n and \t, which Emacs does not know, are
//! the line break and the tab: C-q, which types them there, quits here.
#![forbid(unsafe_code)]

use gtk4::glib::{GStr, MatchInfo, Regex, RegexCompileFlags, RegexMatchFlags};
use std::ffi::c_int;

/// A match, in characters
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Match {
    pub start: c_int,
    pub end: c_int,
    /// \& and \1 to \9 (None: a group that took no part)
    pub groups: Vec<Option<String>>,
}

fn literal(out: &mut String, c: char) {
    if c.is_ascii_punctuation() {
        out.push('\\');
    }
    out.push(c);
}

/// text as a regular expression that matches it (C-w in C-M-s)
pub fn quote(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if ".*+?[^$\\".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A [...] whose "[" is read
fn collection(p: &mut std::iter::Peekable<std::str::Chars>, out: &mut String) -> Result<(), String> {
    let unmatched = || "Unmatched [ or [^".to_string();
    out.push('[');
    if p.next_if_eq(&'^').is_some() {
        out.push('^');
    }
    let mut first = true;
    loop {
        let c = p.next().ok_or_else(unmatched)?;
        match c {
            ']' if !first => break,
            '[' if p.peek() == Some(&':') => {
                let rest: String = p.clone().skip(1).collect();
                let Some((name, _)) = rest.split_once(":]").filter(|(n, _)| n.chars().all(|c| c.is_ascii_alphabetic()))
                else {
                    out.push_str("\\[");
                    first = false;
                    continue;
                };
                p.nth(name.len() + 2);
                out.push_str(&match name {
                    "nonascii" | "multibyte" => "[:^ascii:]".to_string(),
                    "unibyte" => "[:ascii:]".to_string(),
                    name => format!("[:{name}:]"),
                });
            }
            '\\' | '[' | ']' | '^' => out.extend(['\\', c]), // no escapes here in Emacs
            c => out.push(c),
        }
        first = false;
    }
    out.push(']');
    Ok(())
}

/// The \ before c
fn escaped(c: char, p: &mut std::iter::Peekable<std::str::Chars>, out: &mut String) -> Result<(), String> {
    match c {
        '<' => out.push_str("\\b(?=\\w)"),
        '>' => out.push_str("\\b(?<=\\w)"),
        '`' => out.push_str("\\A"),
        '\'' => out.push_str("\\z"),
        'w' | 'W' | 'b' | 'B' => out.extend(['\\', c]),
        'n' => out.push_str("\\n"),
        't' => out.push_str("\\t"),
        '1'..='9' => out.push_str(&format!("\\g{{{c}}}")),
        '_' => match p.next() {
            Some(c @ ('<' | '>')) => return escaped(c, p, out),
            _ => return Err("Invalid regular expression".to_string()),
        },
        's' | 'S' => {
            let yes = c == 's';
            out.push_str(match p.next() {
                Some('-' | ' ') => {
                    if yes {
                        "\\s"
                    } else {
                        "\\S"
                    }
                }
                Some('w' | '_') => {
                    if yes {
                        "\\w"
                    } else {
                        "\\W"
                    }
                }
                Some('.') => {
                    if yes {
                        "[[:punct:]]"
                    } else {
                        "[^[:punct:]]"
                    }
                }
                None => return Err("Premature end of regular expression".to_string()),
                _ => return Err("Invalid syntax designator".to_string()),
            });
        }
        'c' | 'C' | '=' => return Err(format!("\\{c} is not supported")),
        c => literal(out, c),
    }
    Ok(())
}

/// \{n,m\} whose \{ is read
fn interval(p: &mut std::iter::Peekable<std::str::Chars>) -> Result<String, String> {
    let rest: String = p.clone().collect();
    let (inside, _) = rest.split_once("\\}").ok_or("Unmatched \\{")?;
    let (least, most) = inside.split_once(',').unwrap_or((inside, inside));
    if !inside.chars().all(|c| c.is_ascii_digit() || c == ',') || most.contains(',') {
        return Err("Invalid content of \\{\\}".to_string());
    }
    p.nth(inside.chars().count() + 1);
    let least = if least.is_empty() { "0" } else { least };
    Ok(if inside.contains(',') || inside.is_empty() { format!("{{{least},{most}}}") } else { format!("{{{least}}}") })
}

/// The pattern, a group or a choice ends: $ is the end of a line
fn ends_here(mut p: std::iter::Peekable<std::str::Chars>) -> bool {
    matches!((p.next(), p.next()), (None, _) | (Some('\\'), Some(')' | '|')))
}

/// The PCRE pattern of an Emacs one
fn translate(pattern: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut p = pattern.chars().peekable();
    let mut atom: Option<usize> = None; // where what * repeats starts
    let mut repeated = false; // it is repeated already
    let mut open: Vec<usize> = Vec::new();
    let mut start = true; // of the pattern, a group or a choice
    while let Some(c) = p.next() {
        let was_start = std::mem::take(&mut start);
        let repeat = match c {
            '*' | '+' | '?' if atom.is_some() => {
                let lazy = p.next_if_eq(&'?').is_some();
                Some(if lazy { format!("{c}?") } else { c.to_string() })
            }
            '\\' if p.peek() == Some(&'{') && atom.is_some() => {
                p.next();
                Some(interval(&mut p)?)
            }
            _ => None,
        };
        if let (Some(repeat), Some(at)) = (repeat, atom) {
            if repeated {
                // Emacs repeats what is repeated; a++ is something else in PCRE
                out.insert_str(at, "(?:");
                out.push(')');
            }
            out.push_str(&repeat);
            repeated = true;
            continue;
        }
        let at = out.len();
        let mut is_atom = true;
        match c {
            '^' if was_start => {
                out.push_str("(?<![^\\n])"); // ^ of PCRE misses the empty last line
                is_atom = false;
            }
            '$' if ends_here(p.clone()) => {
                out.push('$');
                is_atom = false;
            }
            '.' => out.push_str("[^\\n]"),
            '[' => collection(&mut p, &mut out)?,
            '\\' => match p.next() {
                None => return Err("Trailing backslash".to_string()),
                Some('(') => {
                    open.push(at);
                    out.push('(');
                    if p.next_if_eq(&'?').is_some() {
                        let mut numbered = false;
                        while p.next_if(char::is_ascii_digit).is_some() {
                            numbered = true;
                        }
                        if p.next() != Some(':') {
                            return Err("Invalid regular expression".to_string());
                        }
                        if !numbered {
                            out.push_str("?:");
                        }
                    }
                    is_atom = false;
                    start = true;
                }
                Some(')') => {
                    let from = open.pop().ok_or("Unmatched ) or \\)")?;
                    out.push(')');
                    atom = Some(from);
                    repeated = false;
                    continue;
                }
                Some('|') => {
                    out.push('|');
                    is_atom = false;
                    start = true;
                }
                Some(c) => {
                    escaped(c, &mut p, &mut out)?;
                    is_atom = !"<>`'bB_".contains(c);
                }
            },
            c => literal(&mut out, c),
        }
        atom = is_atom.then_some(at);
        repeated = false;
    }
    if !open.is_empty() {
        return Err("Unmatched ( or \\(".to_string());
    }
    Ok(out)
}

/// An upper-case letter typed (not that of \W): the case matters
pub fn has_upper(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if c.is_uppercase() {
            return true;
        }
    }
    false
}

/// A compiled expression. Err: what is wrong in it
pub fn compile(pattern: &str) -> Result<Regex, String> {
    let mut flags = RegexCompileFlags::MULTILINE | RegexCompileFlags::NEWLINE_LF;
    if !has_upper(pattern) {
        flags |= RegexCompileFlags::CASELESS;
    }
    match Regex::new(&translate(pattern)?, flags, RegexMatchFlags::DEFAULT) {
        Ok(Some(re)) => Ok(re),
        _ => Err("Invalid regular expression".to_string()),
    }
}

/// Counts characters up to growing byte positions
struct Offsets<'a> {
    text: &'a str,
    byte: usize,
    chars: c_int,
}

impl Offsets<'_> {
    fn at(&mut self, byte: usize) -> c_int {
        if byte < self.byte {
            (self.byte, self.chars) = (0, 0); // a match in a lookbehind
        }
        self.chars += self.text[self.byte..byte].chars().count() as c_int;
        self.byte = byte;
        self.chars
    }
}

fn found(info: &MatchInfo, offsets: &mut Offsets) -> Option<Match> {
    let (s, e) = info.fetch_pos(0)?;
    let (s, e) = (usize::try_from(s).ok()?, usize::try_from(e).ok()?);
    let groups = (0..info.match_count().clamp(1, 10))
        .map(|i| {
            let (s, e) = info.fetch_pos(i)?;
            offsets.text.get(usize::try_from(s).ok()?..usize::try_from(e).ok()?).map(str::to_string)
        })
        .collect();
    let start = offsets.at(s);
    Some(Match { start, end: offsets.at(e), groups })
}

/// Call each with the matches from a character on, until it says false.
/// cut: the text goes on after its end, which is then no end of line
pub fn matches(re: &Regex, text: &GStr, from: c_int, cut: bool, mut each: impl FnMut(Match) -> bool) {
    let s = text.as_str();
    let Some(byte) = s.char_indices().map(|(i, _)| i).chain([s.len()]).nth(from.max(0) as usize) else { return };
    let flags = if cut { RegexMatchFlags::NOTEOL } else { RegexMatchFlags::DEFAULT };
    let Ok(info) = re.match_full(text, byte as c_int, flags) else { return };
    let mut offsets = Offsets { text: s, byte: 0, chars: 0 };
    while info.matches() {
        let Some(m) = found(&info, &mut offsets) else { return };
        if !each(m) || info.next().is_err() {
            return;
        }
    }
}

/// The replacement of a match: \& it, \1 to \9 its groups, \# how many were
/// replaced before, \\ a backslash, \n and \t as in the expression.
/// None: another \
pub fn expand(rep: &str, groups: &[Option<String>], nth: usize) -> Option<String> {
    let group = |i: usize| groups.get(i).cloned().flatten().unwrap_or_default();
    let mut out = String::new();
    let mut chars = rep.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            '&' => out.push_str(&group(0)),
            d @ '1'..='9' => out.push_str(&group(d as usize - '0' as usize)),
            '#' => out.push_str(&nth.to_string()),
            '\\' => out.push('\\'),
            'n' => out.push('\n'),
            't' => out.push('\t'),
            _ => return None,
        }
    }
    Some(out)
}

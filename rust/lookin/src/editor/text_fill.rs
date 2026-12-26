//! Filling paragraphs (M-q): the lines of a text cut again at a width, each
//! paragraph on its own, with its indentation, its comment mark or its list
//! bullet kept.
#![forbid(unsafe_code)]

const MARKS: [&str; 10] = ["///", "//!", "//", "##", "#", ";;", ";", "--", "%", ">"];

/// What a line starts with: its blanks and comment mark, then the bullet of
/// a list item ("- ", "12. ")
fn prefix(line: &str) -> (&str, &str) {
    let blanks = |s: &str| s.len() - s.trim_start().len();
    let mut end = blanks(line);
    // "#", "%"... only before a blank: "#include" is text
    if let Some(m) = MARKS.iter().find(|m| {
        line[end..].strip_prefix(**m).is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
    }) {
        end += m.len();
        end += blanks(&line[end..]);
    }
    let rest = &line[end..];
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let mark = match rest.as_bytes().get(digits) {
        Some(b'.' | b')') if digits > 0 => digits + 1,
        Some(b'-' | b'*' | b'+') if digits == 0 => 1,
        _ => 0,
    };
    let bullet = if mark > 0 && rest[mark..].starts_with(' ') { mark + blanks(&rest[mark..]) } else { 0 };
    (&line[..end], &rest[..bullet])
}

/// Whether a text ends with the end of a sentence
fn ends_sentence(text: &str) -> bool {
    text.trim_end_matches(['"', '\'', ')', ']', '}', '»', '”', '’']).ends_with(['.', '?', '!', '…'])
}

/// The words of a line, each with the number of blanks before it
fn words(line: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut rest = line;
    std::iter::from_fn(move || {
        let word = rest.trim_start();
        let gap = rest.len() - word.len();
        let n = word.find(char::is_whitespace).unwrap_or(word.len());
        rest = &word[n..];
        (n > 0).then_some((gap, &word[..n]))
    })
}

/// The text of one paragraph filled, without a last line break
fn paragraph(lines: &[&str], width: usize) -> String {
    let (first, bullet) = prefix(lines[0]);
    // The other lines: as the second one is, under the text of an item
    let under = format!("{first}{}", " ".repeat(bullet.chars().count()));
    let next = match lines.get(1) {
        Some(l) if bullet.is_empty() => prefix(l).0.to_string(),
        _ => under,
    };
    let mut out = format!("{first}{bullet}");
    let mut column = out.chars().count();
    let mut start = true; // no word on this line yet
                          // Two blanks after a sentence stay, and are put where lines are joined
    let wide = lines.iter().any(|l| {
        let w: Vec<_> = words(l).collect();
        w.windows(2).any(|w| w[1].0 > 1 && ends_sentence(w[0].1))
    });
    let mut sentence = false;
    for line in lines {
        let (p, b) = prefix(line);
        let skip = if std::ptr::eq(*line, lines[0]) { p.len() + b.len() } else { p.len() };
        for (i, (gap, word)) in words(&line[skip..]).enumerate() {
            let n = word.chars().count();
            let blanks = if wide && sentence && (i == 0 || gap > 1) { 2 } else { 1 };
            sentence = ends_sentence(word);
            if !start && column + blanks + n > width {
                out.push('\n');
                out.push_str(&next);
                column = next.chars().count();
                start = true;
            }
            if !start {
                out.push_str(&"  "[..blanks]);
                column += blanks;
            }
            out.push_str(word);
            column += n;
            start = false;
        }
    }
    out.trim_end().to_string()
}

/// Whether nothing but blanks and a comment mark is on the line: it is
/// between paragraphs
pub fn is_break(line: &str) -> bool {
    let (p, b) = prefix(line);
    b.is_empty() && line[p.len()..].trim().is_empty()
}

/// Whether the line starts a paragraph of its own: a list item
pub fn is_item(line: &str) -> bool {
    !prefix(line).1.is_empty()
}

/// Fill every paragraph of text
pub fn fill(text: &str, width: usize) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut block: Vec<&str> = Vec::new();
    for line in text.split('\n') {
        if !block.is_empty() && (is_break(line) || is_item(line)) {
            out.push(paragraph(&std::mem::take(&mut block), width));
        }
        if is_break(line) {
            out.push(line.to_string());
        } else {
            block.push(line);
        }
    }
    if !block.is_empty() {
        out.push(paragraph(&block, width));
    }
    out.join("\n")
}

/// The characters of text that filling keeps in order: no blanks, no comment
/// marks; each with its place
fn kept(text: &str) -> impl Iterator<Item = usize> + '_ {
    let mut line_at = 0;
    text.split('\n').flat_map(move |line| {
        let at = line_at;
        line_at += line.chars().count() + 1;
        let mark = prefix(line).0.chars().count();
        line.chars().enumerate().skip(mark).filter(|(_, c)| !c.is_whitespace()).map(move |(i, _)| at + i)
    })
}

/// Where the character at a place of text went, in the text filled. A place
/// in the blanks a line starts with is before its first character, one in
/// other blanks after the last character
pub fn follow(text: &str, at: usize, filled: &str) -> usize {
    let before = kept(text).take_while(|&i| i < at).count();
    let to = |n: usize| kept(filled).nth(n);
    let Some(next) = kept(text).nth(before) else {
        return filled.chars().count().min(to(before.max(1) - 1).map_or(at, |i| i + 1));
    };
    let Some(last) = before.checked_sub(1).and_then(|n| kept(text).nth(n)) else {
        return if next == at { to(0).unwrap_or(at) } else { at.min(to(0).unwrap_or(0)) };
    };
    let breaks = |from: usize, to: usize| text.chars().skip(from).take(to - from).any(|c| c == '\n');
    if next == at || breaks(last + 1, at) && !breaks(at, next) {
        return to(before).unwrap_or(at);
    }
    to(before - 1).map_or(filled.chars().count(), |i| i + 1)
}

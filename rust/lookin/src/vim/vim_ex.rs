//! Ex command line parsing (vim/vim_ex.rs)

#![forbid(unsafe_code)]

use super::vim_map::map_command;

/// The base of an address of a command line
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AddrKind {
    #[default]
    None,
    Number,
    Current,
    Last,
    Mark,
    SearchFwd,
    SearchBwd,
    SearchNext,
    SearchPrev,
}

/// An address while parsing
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Addr {
    pub kind: AddrKind,
    pub number: i32,
    pub mark: u32,
    pub pattern: Option<Vec<u8>>,
    pub offset: i32,
}

/// A parsed command
#[derive(Default, Debug, PartialEq)]
pub struct Cmd {
    pub naddr: i32,
    pub addr: [Addr; 2],
    pub semicolon: bool,
    pub whole: bool,
    pub name: Vec<u8>,
    pub typed: Vec<u8>,
    pub bang: bool,
    pub args: Vec<u8>,
    pub next: Option<Vec<u8>>, // the command after "|"
}

/// (name, shortest abbreviation, canonical name of an alias); order
/// matters when abbreviations overlap: the first match wins
const EX_NAMES: &[(&str, usize, Option<&str>)] = &[
    ("substitute", 1, None),
    ("set", 2, None),
    ("setlocal", 4, Some("set")),
    ("saveas", 3, None),
    ("sort", 3, None),
    ("write", 1, None),
    ("wq", 2, None),
    ("wall", 2, None),
    ("wqall", 3, None),
    ("xit", 1, None),
    ("xall", 2, None),
    ("exit", 3, Some("xit")),
    ("quit", 1, None),
    ("qall", 2, None),
    ("quitall", 5, Some("qall")),
    ("edit", 1, None),
    ("enew", 3, None),
    ("checktime", 4, None),
    ("update", 2, None),
    ("undo", 1, None),
    ("delete", 1, None),
    ("display", 2, Some("registers")),
    ("yank", 1, None),
    ("print", 1, None),
    ("put", 2, None),
    ("move", 1, None),
    ("mark", 2, None),
    ("marks", 4, None),
    ("copy", 2, None),
    ("t", 1, Some("copy")),
    ("center", 2, None),
    ("join", 1, None),
    ("jumps", 2, None),
    ("global", 1, None),
    ("vglobal", 1, None),
    ("normal", 4, None),
    ("nohlsearch", 3, None),
    ("registers", 3, None),
    ("redo", 3, None),
    ("read", 1, None),
    ("retab", 3, None),
    ("right", 2, None),
    ("left", 2, None),
    ("k", 1, Some("mark")),
    ("tabnext", 4, None),
    ("tabprevious", 4, None),
    ("tabNext", 4, Some("tabprevious")),
    ("bnext", 2, Some("tabnext")),
    ("bprevious", 2, Some("tabprevious")),
    ("bNext", 2, Some("tabprevious")),
    ("file", 1, None),
    ("help", 1, None),
    ("tag", 2, None),
    ("Symbols", 3, None),
    ("WSymbols", 4, None),
    ("References", 3, None),
    ("Problems", 4, None),
    ("Rename", 3, None),
    ("Format", 3, None),
    ("CodeAction", 5, None),
    ("Implementation", 4, None),
    ("TypeDefinition", 3, None),
    ("Tagbar", 6, Some("TagbarToggle")),
    ("TagbarToggle", 7, None),
    ("split", 2, None),
    ("vsplit", 2, None),
    ("only", 2, None),
    ("source", 2, None),
    ("close", 3, None),
];

/// The names offered by the command-line completion
pub const COMMAND_NAMES: &[&str] = &[
    "substitute",
    "set",
    "saveas",
    "sort",
    "write",
    "wq",
    "wall",
    "wqall",
    "xit",
    "xall",
    "quit",
    "qall",
    "edit",
    "enew",
    "checktime",
    "update",
    "undo",
    "delete",
    "yank",
    "print",
    "put",
    "move",
    "mark",
    "marks",
    "copy",
    "center",
    "join",
    "jumps",
    "global",
    "vglobal",
    "normal",
    "nohlsearch",
    "registers",
    "redo",
    "read",
    "retab",
    "right",
    "left",
    "tabnext",
    "tabprevious",
    "file",
    "help",
    "tag",
    "Symbols",
    "WSymbols",
    "References",
    "Problems",
    "Rename",
    "Format",
    "CodeAction",
    "Implementation",
    "TypeDefinition",
    "TagbarToggle",
    "split",
    "vsplit",
    "only",
    "close",
    "source",
    "map",
    "nmap",
    "vmap",
    "imap",
    "omap",
    "noremap",
    "nnoremap",
    "vnoremap",
    "inoremap",
    "onoremap",
    "unmap",
    "nunmap",
];

fn expand_name(typed: &[u8]) -> Option<&'static str> {
    let canon = |&(n, _, full): &(&'static str, usize, Option<&'static str>)| full.unwrap_or(n);
    EX_NAMES
        .iter()
        .find(|e| e.0.as_bytes() == typed)
        .or_else(|| EX_NAMES.iter().find(|e| typed.len() >= e.1 && e.0.as_bytes().starts_with(typed)))
        .map(canon)
}

fn skip_blanks(s: &[u8], mut p: usize) -> usize {
    while matches!(s.get(p), Some(b' ' | b'\t')) {
        p += 1;
    }
    p
}

/// Text from p up to the unescaped delimiter ("\delim" becomes delim), and
/// the offset after the delimiter
fn read_delimited(s: &[u8], mut p: usize, delim: u8) -> (Vec<u8>, usize) {
    let mut out = Vec::new();
    while p < s.len() && s[p] != delim {
        if s[p] == b'\\' && p + 1 < s.len() {
            if s[p + 1] != delim {
                out.push(b'\\');
            }
            out.push(s[p + 1]);
            p += 2;
            continue;
        }
        out.push(s[p]);
        p += 1;
    }
    if p < s.len() {
        p += 1;
    }
    (out, p)
}

/// What follows the pattern of a search: /pat/e, /pat/s+1, /pat/-2
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct SearchOffset {
    pub line: bool, // n lines from the match
    pub end: bool,  // from its last character, else from its first one
    pub n: i32,
}

impl SearchOffset {
    fn parse(s: &[u8]) -> Option<SearchOffset> {
        let mut o = SearchOffset { line: true, ..Default::default() };
        let mut p = 0;
        if let Some(c @ (b'e' | b's' | b'b')) = s.first() {
            (o.line, o.end, p) = (false, *c == b'e', 1);
        }
        let sign = s.get(p).copied().filter(|c| matches!(c, b'+' | b'-'));
        p += usize::from(sign.is_some());
        let from = p;
        let n = digits(s, &mut p);
        o.n = if p > from { n } else { i32::from(sign.is_some()) };
        if sign == Some(b'-') {
            o.n = -o.n;
        }
        if s.is_empty() || p < s.len() {
            return None;
        }
        Some(o)
    }

    /// As typed after the pattern
    pub fn text(&self) -> String {
        match (self.line, self.end, self.n) {
            (false, false, 0) => String::new(),
            (true, _, n) => format!("{n:+}"),
            (_, end, n) => format!("{}{n:+}", if end { "e" } else { "s" }),
        }
    }
}

/// The pattern and the offset of a search typed after delim (/ or ?). A text
/// with a plain delimiter that starts no offset (/usr/bin) is all pattern.
pub fn split_search(text: &[u8], delim: u8) -> (Vec<u8>, SearchOffset) {
    let (pat, p) = read_delimited(text, 0, delim);
    let closed = p > 0 && text[p - 1] == delim && !(p > 1 && text[p - 2] == b'\\' && pat.last() == Some(&delim));
    if !closed || p == text.len() {
        return (pat, SearchOffset::default());
    }
    match SearchOffset::parse(&text[p..]) {
        Some(o) => (pat, o),
        None => (text.to_vec(), SearchOffset::default()),
    }
}

/// A search as typed after delim, for the dot command
pub fn join_search(pat: &[u8], offset: SearchOffset, delim: u8) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < pat.len() {
        if pat[i] == b'\\' && i + 1 < pat.len() {
            out.push(b'\\');
            i += 1;
        } else if pat[i] == delim {
            out.push(b'\\');
        }
        out.push(pat[i]);
        i += 1;
    }
    let offset = offset.text();
    if !offset.is_empty() {
        out.push(delim);
        out.extend_from_slice(offset.as_bytes());
    }
    out
}

fn digits(s: &[u8], p: &mut usize) -> i32 {
    let mut n: i32 = 0;
    while let Some(&c) = s.get(*p).filter(|c| c.is_ascii_digit()) {
        n = n.wrapping_mul(10).wrapping_add((c - b'0') as i32);
        *p += 1;
    }
    n
}

fn parse_offsets(s: &[u8], mut p: usize, a: &mut Addr, any: &mut bool) -> usize {
    loop {
        let mut q = skip_blanks(s, p);
        match s.get(q) {
            Some(&c @ (b'+' | b'-')) => {
                let sign = if c == b'-' { -1 } else { 1 };
                q += 1;
                let n = if s.get(q).is_some_and(u8::is_ascii_digit) { digits(s, &mut q) } else { 1 };
                a.offset = a.offset.wrapping_add(sign * n);
                *any = true;
                p = q;
            }
            Some(c) if c.is_ascii_digit() && *any => {
                // ".5" means ".+5"
                a.offset = a.offset.wrapping_add(digits(s, &mut q));
                p = q;
            }
            _ => return p,
        }
    }
}

fn parse_address(s: &[u8], p: usize) -> (Addr, bool, usize) {
    let mut a = Addr::default();
    let mut found = true;
    let mut p = skip_blanks(s, p);
    match s.get(p) {
        Some(c) if c.is_ascii_digit() => {
            a.kind = AddrKind::Number;
            a.number = digits(s, &mut p);
        }
        Some(b'.') => {
            a.kind = AddrKind::Current;
            p += 1;
        }
        Some(b'$') => {
            a.kind = AddrKind::Last;
            p += 1;
        }
        Some(b'\'') if p + 1 < s.len() => {
            a.kind = AddrKind::Mark;
            a.mark = s[p + 1] as u32;
            p += 2;
        }
        Some(&d @ (b'/' | b'?')) => {
            a.kind = if d == b'/' { AddrKind::SearchFwd } else { AddrKind::SearchBwd };
            let (pat, next) = read_delimited(s, p + 1, d);
            a.pattern = (!pat.is_empty()).then_some(pat);
            p = next;
        }
        Some(b'\\') if matches!(s.get(p + 1), Some(b'/' | b'?')) => {
            a.kind = if s[p + 1] == b'/' { AddrKind::SearchNext } else { AddrKind::SearchPrev };
            p += 2;
        }
        Some(b'+' | b'-') => a.kind = AddrKind::Current,
        _ => found = false,
    }
    if found {
        p = parse_offsets(s, p, &mut a, &mut found);
    }
    (a, found, p)
}

/// Cut the arguments at the "|" that starts another command ("\|" is a "|"
/// of the argument). :global, :normal and shell commands keep it; for :s, it
/// is a plain character of the pattern and of the replacement.
fn split_bar(cmd: &mut Cmd) {
    let shell = cmd.name == b"!"
        || matches!(cmd.name.as_slice(), b"read" | b"write")
            && (cmd.args.first() == Some(&b'!') || (cmd.bang && cmd.name == b"read"));
    if shell || matches!(cmd.name.as_slice(), b"global" | b"vglobal" | b"normal") {
        return;
    }
    if cmd.name == b"substitute" {
        let rest = split_pattern(&cmd.args, true).map_or_else(|flags| flags.len(), |(_, _, rest)| rest.len());
        let from = cmd.args.len() - rest;
        if let Some(bar) = cmd.args[from..].iter().position(|&c| c == b'|') {
            cmd.next = Some(cmd.args[from + bar + 1..].to_vec());
            cmd.args.truncate(from + bar);
        }
        return;
    }
    let mut args = Vec::new();
    let mut i = 0;
    while i < cmd.args.len() {
        match cmd.args[i] {
            b'|' => {
                cmd.next = Some(cmd.args[i + 1..].to_vec());
                break;
            }
            b'\\' if cmd.args.get(i + 1) == Some(&b'|') => {
                args.push(b'|');
                i += 1;
            }
            c => args.push(c),
        }
        i += 1;
    }
    cmd.args = args;
}

/// Parse the first command of a line, or the error message
pub fn parse(line: &[u8]) -> Result<Cmd, Vec<u8>> {
    let mut cmd = Cmd::default();
    let s = line;
    // Leading colons and blanks are ignored (":::s" is ":s")
    let mut p = s.iter().take_while(|&&c| matches!(c, b':' | b' ' | b'\t')).count();
    match s.get(p) {
        Some(b'%') => {
            cmd.whole = true;
            cmd.naddr = 2;
            cmd.addr[0] = Addr { kind: AddrKind::Number, number: 1, ..Default::default() };
            cmd.addr[1] = Addr { kind: AddrKind::Last, ..Default::default() };
            p += 1;
        }
        Some(b'*') => {
            cmd.naddr = 2;
            cmd.addr[0] = Addr { kind: AddrKind::Mark, mark: '<' as u32, ..Default::default() };
            cmd.addr[1] = Addr { kind: AddrKind::Mark, mark: '>' as u32, ..Default::default() };
            p += 1;
        }
        _ => {
            let (a, found, next) = parse_address(s, p);
            cmd.addr[0] = a;
            p = next;
            if found {
                cmd.naddr = 1;
            }
            loop {
                let q = skip_blanks(s, p);
                let Some(&sep @ (b',' | b';')) = s.get(q) else { break };
                if cmd.naddr == 0 {
                    cmd.addr[0].kind = AddrKind::Current;
                    cmd.naddr = 1;
                }
                cmd.semicolon = sep == b';';
                if cmd.naddr == 2 {
                    cmd.addr[0] = std::mem::take(&mut cmd.addr[1]);
                }
                let (mut a, found, next) = parse_address(s, q + 1);
                if !found {
                    a.kind = AddrKind::Current;
                }
                cmd.addr[1] = a;
                cmd.naddr = 2;
                p = next;
            }
        }
    }
    p = skip_blanks(s, p);
    // Command name
    if matches!(s.get(p), None | Some(b'|' | b'"')) {
        if s.get(p) == Some(&b'|') {
            cmd.next = Some(s[p + 1..].to_vec());
        }
        return Ok(cmd);
    }
    let name_start = p;
    match s[p] {
        b'&' => {
            p += 1;
            if s.get(p) == Some(&b'&') {
                p += 1;
            }
        }
        b'<' | b'>' | b'=' | b'!' | b'~' | b'#' => p += 1,
        _ => {
            while s.get(p).is_some_and(u8::is_ascii_alphabetic) {
                p += 1;
            }
        }
    }
    let mut typed = s[name_start..p].to_vec();
    let mut full: Option<Vec<u8>> = None;
    if matches!(typed.first(), Some(b'&' | b'<' | b'>' | b'=' | b'~' | b'!')) {
        full = Some(typed.clone());
    } else if !typed.is_empty() {
        full = expand_name(&typed).map(|n| n.as_bytes().to_vec());
        if full.is_none() && map_command(&typed, false).is_some() {
            full = Some(typed.clone()); // :nmap, :inoremap...
        }
        if full.is_none() && typed[0] == b'k' && typed.len() == 2 {
            // :ka sets mark a
            full = Some(b"mark".to_vec());
            p = name_start + 1;
            typed.truncate(1);
        }
        if full.is_none() && typed[0] == b's' && typed[1..].iter().all(|c| b"gcieInp#lr&".contains(c)) {
            // :sg, :si... are :s with flags
            full = Some(b"substitute".to_vec());
            p = name_start + 1;
            typed.truncate(1);
        }
    }
    let Some(full) = full else {
        let mut e = b"E492: Not an editor command: ".to_vec();
        e.extend_from_slice(&s[skip_blanks(s, 0)..]);
        return Err(e);
    };
    cmd.name = full;
    cmd.typed = typed;
    if s.get(p) == Some(&b'!') && cmd.name != b"!" {
        cmd.bang = true;
        p += 1;
    }
    p = skip_blanks(s, p);
    cmd.args = s[p..].to_vec();
    split_bar(&mut cmd);
    // Trailing blanks are not part of the arguments (except for :normal)
    if cmd.name != b"normal" {
        while cmd.args.last().is_some_and(|&c| crate::glib::is_space(c)) {
            cmd.args.pop();
        }
    }
    Ok(cmd)
}

/// A :s / :g argument "/pat/rep/flags": pattern, replacement and rest;
/// Err(rest) when no delimiter starts the text
#[allow(clippy::type_complexity)]
pub fn split_pattern(args: &[u8], with_replacement: bool) -> Result<(Vec<u8>, Option<Vec<u8>>, Vec<u8>), Vec<u8>> {
    let Some(&delim) = args.first() else { return Err(Vec::new()) };
    if delim.is_ascii_alphanumeric() || matches!(delim, b' ' | b'\\' | b'"' | b'|') {
        return Err(args.to_vec());
    }
    let (pat, p) = read_delimited(args, 1, delim);
    // The replacement keeps its backslashes (\1, \r, \&...) except before delim
    let (rep, p) = if with_replacement {
        let (r, p) = read_delimited(args, p, delim);
        (Some(r), p)
    } else {
        (None, p)
    };
    Ok((pat, rep, args[p..].to_vec()))
}

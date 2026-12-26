//! Vim key mappings (:nnoremap, :imap...): their commands parsed, the list
//! kept, the keys typed looked up

#![forbid(unsafe_code)]

use super::vim_error::VimError;
use super::vim_keys::{from_notation, to_display};

pub const MAP_NORMAL: u8 = 1;
pub const MAP_VISUAL: u8 = 2;
pub const MAP_PENDING: u8 = 4; // after an operator
pub const MAP_INSERT: u8 = 8;

#[derive(Clone, Debug, PartialEq)]
pub struct Mapping {
    pub modes: u8,
    pub from: Vec<u32>,
    pub to: Vec<u32>,
    pub remap: bool, // the keys of to may be mapped too
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MapKind {
    Map { remap: bool },
    Unmap,
    Clear,
}

/// The modes and the kind of a mapping command, from its name as typed
/// (None: another command, or the command line's: cmap)
pub fn map_command(name: &[u8], bang: bool) -> Option<(u8, MapKind)> {
    let name = std::str::from_utf8(name).ok()?;
    let all = if bang { MAP_INSERT } else { MAP_NORMAL | MAP_VISUAL | MAP_PENDING };
    let (modes, rest, short) = match name.as_bytes().first()? {
        _ if matches!(name, "map" | "unm" | "unma" | "unmap")
            || name.starts_with("mapc")
            || (name.len() > 1 && "noremap".starts_with(name)) =>
        {
            (all, name, 2)
        }
        b'n' => (MAP_NORMAL, &name[1..], 1),
        b'v' | b'x' => (MAP_VISUAL, &name[1..], 1),
        b'o' => (MAP_PENDING, &name[1..], 2),
        b'i' => (MAP_INSERT, &name[1..], 2),
        _ => return None,
    };
    let is = |full: &str, min: usize| rest.len() >= min && full.starts_with(rest);
    let kind = if is("map", 1) {
        MapKind::Map { remap: true }
    } else if is("noremap", short) {
        MapKind::Map { remap: false }
    } else if is("unmap", 2) {
        MapKind::Unmap
    } else if is("mapclear", 4) {
        MapKind::Clear
    } else {
        return None;
    };
    Some((modes, kind))
}

/// What the keys typed so far are
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub longest: Option<Mapping>, // the longest mapping they start with
    pub partial: bool,            // they are the start of a longer one
}

#[derive(Default)]
pub struct Maps {
    list: Vec<Mapping>,
    leader: Option<Vec<u8>>, // mapleader, as keys
}

impl Maps {
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    /// let mapleader = "...": the value in Vim notation
    pub fn set_leader(&mut self, keys: &[u8]) {
        self.leader = Some(from_notation(keys)).filter(|k| !k.is_empty());
    }

    /// Keys in Vim notation, <leader> too
    fn keys(&self, text: &[u8]) -> Result<Vec<u32>, VimError> {
        let mut out = Vec::new();
        let mut rest = text;
        while !rest.is_empty() {
            let lower = rest.to_ascii_lowercase();
            if let Some(n) = [&b"<leader>"[..], b"<localleader>"].iter().find(|n| lower.starts_with(n)) {
                out.extend_from_slice(self.leader.as_deref().unwrap_or(b"\\"));
                rest = &rest[n.len()..];
                continue;
            }
            let named = lower[0] == b'<' && lower.get(1).is_some_and(u8::is_ascii_alphabetic);
            let len = lower.iter().position(|&c| c == b'>').filter(|_| named).map_or(1, |i| i + 1);
            let key = from_notation(&rest[..len]);
            if len > 1 && key.first() == Some(&b'<') && key.len() == len {
                let bad = String::from_utf8_lossy(&rest[..len]).into_owned();
                return Err(format!("E475: Invalid argument: {bad} (key not supported)").into());
            }
            // A character of several bytes is copied byte by byte
            out.extend_from_slice(if len > 1 { &key } else { &rest[..1] });
            rest = &rest[len..];
        }
        Ok(String::from_utf8_lossy(&out).chars().map(u32::from).collect())
    }

    /// Run a mapping command; the text to show (a list of mappings), or the
    /// error message
    pub fn run(&mut self, modes: u8, kind: MapKind, args: &[u8]) -> Result<Option<Vec<u8>>, VimError> {
        let mut args = args.trim_ascii_start();
        loop {
            let lower = args.to_ascii_lowercase();
            let flags: [&[u8]; 4] = [b"<silent>", b"<buffer>", b"<nowait>", b"<unique>"];
            if lower.starts_with(b"<expr>") || lower.starts_with(b"<script>") {
                return Err("E475: Invalid argument: <expr> (not supported)".into());
            }
            let Some(flag) = flags.iter().find(|f| lower.starts_with(f)) else { break };
            args = args[flag.len()..].trim_ascii_start();
        }
        if kind == MapKind::Clear {
            self.remove(modes, None);
            return Ok(None);
        }
        let end = args.iter().position(|&c| c == b' ' || c == b'\t').unwrap_or(args.len());
        let (from, to) = (self.keys(&args[..end])?, args[end..].trim_ascii_start());
        if kind == MapKind::Unmap {
            if from.is_empty() {
                return Err("E474: Invalid argument".into());
            }
            return if self.remove(modes, Some(&from)) { Ok(None) } else { Err("E31: No such mapping".into()) };
        }
        if to.is_empty() {
            return Ok(Some(self.shown(modes, &from)));
        }
        let to = if to.eq_ignore_ascii_case(b"<nop>") { Vec::new() } else { self.keys(to)? };
        self.remove(modes, Some(&from));
        self.list.push(Mapping { modes, from, to, remap: kind == MapKind::Map { remap: true } });
        Ok(None)
    }

    /// Remove the mappings of keys (None: all) in modes; false: there were none
    fn remove(&mut self, modes: u8, from: Option<&[u32]>) -> bool {
        let mut found = false;
        for m in self.list.iter_mut().filter(|m| from.is_none_or(|f| m.from == f)) {
            found |= m.modes & modes != 0;
            m.modes &= !modes;
        }
        self.list.retain(|m| m.modes != 0);
        found
    }

    /// The mappings of modes that start with keys, a line each
    fn shown(&self, modes: u8, keys: &[u32]) -> Vec<u8> {
        let text = |keys: &[u32]| {
            let s: String = keys.iter().filter_map(|&k| char::from_u32(k)).collect();
            String::from_utf8_lossy(&to_display(s.as_bytes())).replace(' ', "<Space>")
        };
        let mut rows = Vec::new();
        for m in self.list.iter().filter(|m| m.modes & modes != 0 && m.from.starts_with(keys)) {
            let mut names = String::new();
            for (bit, name) in [(MAP_NORMAL, 'n'), (MAP_VISUAL, 'v'), (MAP_PENDING, 'o'), (MAP_INSERT, 'i')] {
                if m.modes & bit != 0 {
                    names.push(name);
                }
            }
            let to = if m.to.is_empty() { "<Nop>".to_string() } else { text(&m.to) };
            rows.push(format!("{names:3} {:12} {}{to}", text(&m.from), if m.remap { "  " } else { "* " }));
        }
        if rows.is_empty() {
            b"No mapping found".to_vec()
        } else {
            rows.join("\n").into_bytes()
        }
    }

    /// The mapping the keys start with in mode
    pub fn find(&self, mode: u8, keys: &[u32]) -> Found {
        let mut found = Found { longest: None, partial: false };
        for m in self.list.iter().filter(|m| m.modes & mode != 0) {
            if keys.starts_with(&m.from) {
                if found.longest.as_ref().is_none_or(|l| l.from.len() < m.from.len()) {
                    found.longest = Some(m.clone());
                }
            } else if m.from.starts_with(keys) {
                found.partial = true;
            }
        }
        found
    }
}

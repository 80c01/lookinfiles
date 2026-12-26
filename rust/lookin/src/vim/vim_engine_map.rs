//! Vim engine: mapped keys (vim_map), and the commands read from a vimrc

#![forbid(unsafe_code)]

use super::vim_engine::*;
use super::vim_keys::is_special;
use super::vim_map::{map_command, MapKind, MAP_INSERT, MAP_NORMAL, MAP_PENDING, MAP_VISUAL};
use crate::vim::vim_engine::VimMode;
use crate::vim_cat;
use std::collections::VecDeque;

/// Mappings run by one key before giving up (a mapping of itself)
const MAX_STEPS: usize = 1000;

impl VimEngine {
    /// The mode of the mappings for the next key (None: the key is an argument,
    /// as after f or Ctrl-R)
    fn map_mode(&self) -> Option<u8> {
        if self.confirm_pending()
            || self.mode.get() == VimMode::Cmdline
            || self.ins_ctrl_r.get()
            || self.ins_ctrl_x.get()
            || self.ins_ctrl_v.get()
        {
            return None;
        }
        if self.mode.get().is_insert() {
            return Some(MAP_INSERT);
        }
        let keys = self.pending.borrow();
        let is = |k: u32, set: &[u8]| set.iter().any(|&c| k == c as u32);
        // Counts and "x registers go before a command and before a motion
        let skip = |mut k: &[u32]| -> Option<usize> {
            let all = k.len();
            loop {
                match k {
                    [q, _, rest @ ..] if is(*q, b"\"") => k = rest,
                    [q] if is(*q, b"\"") => return None,
                    [d, rest @ ..] if is(*d, b"123456789") => {
                        let n = rest.iter().take_while(|&&c| is(c, b"0123456789")).count();
                        k = &rest[n..];
                    }
                    _ => return Some(all - k.len()),
                }
            }
        };
        let rest = &keys[skip(&keys)?..];
        if rest.is_empty() {
            return Some(if self.mode.get().is_visual() { MAP_VISUAL } else { MAP_NORMAL });
        }
        if self.mode.get().is_visual() {
            return None;
        }
        let op = match rest {
            [o, ..] if is(*o, b"dcy<>=!") => 1,
            [g, o, ..] if is(*g, b"g") && is(*o, b"~uUqwc?") => 2,
            _ => return None,
        };
        let rest = &rest[op..];
        (skip(rest)? == rest.len()).then_some(MAP_PENDING)
    }

    /// A key typed (or read from a macro): true when a mapping took or may take
    /// it, false when it is a plain key
    pub fn map_key(&self, key: u32) -> bool {
        if self.nomap.get() > 0 || self.shared.maps.borrow().is_empty() {
            return false;
        }
        let first = self.held.borrow().is_empty();
        let Some(mode) = self.map_mode() else { return false };
        self.held.borrow_mut().push(key);
        let found = self.shared.maps.borrow().find(mode, &self.held.borrow());
        if first && !found.partial && found.longest.is_none() {
            self.held.borrow_mut().clear();
            return false;
        }
        if self.shared.rec_reg.get() != 0 && self.replaying.get() == 0 {
            self.push_key(key);
        }
        self.run_held(false);
        true
    }

    /// The keys held have waited long enough, or nothing follows them
    pub fn map_timeout(&self) {
        if !self.held.borrow().is_empty() {
            self.run_held(true);
        }
    }

    /// Run the keys held, mapped or not; those that may start a longer mapping
    /// wait for the next key, unless last
    fn run_held(&self, last: bool) {
        let mut queue: VecDeque<(u32, bool)> = self.held.take().into_iter().map(|k| (k, true)).collect();
        let mut steps = 0;
        self.beeped.set(false);
        self.replaying.set(self.replaying.get() + 1);
        while !queue.is_empty() && !self.beeped.get() {
            if let Some(mode) = self.map_mode() {
                let keys: Vec<u32> = queue.iter().take_while(|k| k.1).map(|k| k.0).collect();
                let found = if keys.is_empty() { None } else { Some(self.shared.maps.borrow().find(mode, &keys)) };
                if found.as_ref().is_some_and(|f| f.partial) && !last && keys.len() == queue.len() {
                    *self.held.borrow_mut() = keys;
                    break;
                }
                if let Some(m) = found.and_then(|f| f.longest) {
                    steps += 1;
                    if steps > MAX_STEPS {
                        self.message(true, b"E223: Recursive mapping");
                        break;
                    }
                    queue.drain(..m.from.len());
                    // The mapped keys at the start of their own text are plain
                    let own = if m.to.starts_with(&m.from) { m.from.len() } else { 0 };
                    for (i, &k) in m.to.iter().enumerate().rev() {
                        queue.push_front((k, m.remap && i >= own));
                    }
                    continue;
                }
            }
            let Some((key, _)) = queue.pop_front() else { break };
            self.feed_plain(key);
        }
        self.replaying.set(self.replaying.get() - 1);
        self.host().map_wait(!self.held.borrow().is_empty());
        self.refresh_highlight();
        self.show_cmdline();
        self.state_changed();
    }

    /// A command line left open by a mapping or a macro (nmap s :%s/) goes on in
    /// the host's
    pub fn show_cmdline(&self) {
        if self.replaying.get() > 0 || self.mode.get() != VimMode::Cmdline || !self.cl_internal.get() {
            return;
        }
        let text = self.cl_text.borrow().clone();
        if self.host().cmdline_open(self.cl_prompt.get(), &text) {
            self.cl_internal.set(false);
            *self.cl_prefill.borrow_mut() = Some(text);
            self.host().cmdline_left(self.cl_left.get());
        }
    }

    /// Escape with keys held: true when it only drops them
    pub fn drop_held(&self) -> bool {
        if self.held.borrow().is_empty() {
            return false;
        }
        if self.mode.get().is_insert() {
            self.run_held(true); // typed text
            return false;
        }
        self.held.borrow_mut().clear();
        self.host().map_wait(false);
        self.state_changed();
        true
    }

    /// A key of a command line the engine reads itself: <Left> and <Right> move
    /// in it, the others go where they left the cursor; false: another key
    pub fn cmdline_key(&self, key: u32) -> bool {
        let len = String::from_utf8_lossy(&self.cl_text.borrow()).chars().count() as i32;
        match key {
            super::vim_keys::KEY_LEFT => self.cl_left.set((self.cl_left.get() + 1).min(len)),
            super::vim_keys::KEY_RIGHT => self.cl_left.set((self.cl_left.get() - 1).max(0)),
            _ if !is_special(key) || key == super::vim_keys::KEY_TAB => {
                let mut text: Vec<char> = String::from_utf8_lossy(&self.cl_text.borrow()).chars().collect();
                let at = text.len() - (self.cl_left.get() as usize).min(text.len());
                text.insert(at, if is_special(key) { '\t' } else { char::from_u32(key).unwrap_or('\u{FFFD}') });
                *self.cl_text.borrow_mut() = text.into_iter().collect::<String>().into_bytes();
            }
            _ => return false,
        }
        true
    }

    /// :map, :inoremap, :unmap...; false: another command
    pub fn ex_map(&self, name: &[u8], bang: bool, args: &[u8]) -> bool {
        let Some((modes, kind)) = map_command(name, bang) else { return false };
        let done = self.shared.maps.borrow_mut().run(modes, kind, args);
        match done {
            Ok(Some(list)) if !self.sourcing.get() => self.message(false, &list),
            Ok(_) => {}
            Err(err) => self.message(true, err.message().as_bytes()),
        }
        true
    }

    /// let mapleader = "x"
    fn let_leader(&self, line: &[u8]) -> bool {
        let Some(rest) = line.strip_prefix(b"let ") else { return false };
        let rest = rest.trim_ascii_start();
        let rest = rest.strip_prefix(b"g:").unwrap_or(rest);
        let Some(value) = rest.strip_prefix(b"mapleader").or_else(|| rest.strip_prefix(b"maplocalleader")) else {
            return false;
        };
        let Some(value) = value.trim_ascii_start().strip_prefix(b"=") else { return false };
        let value = value.trim_ascii();
        let text = match value {
            [b'"', inner @ .., b'"'] => {
                String::from_utf8_lossy(inner).replace("\\<", "<").replace("\\\\", "\\").into_bytes()
            }
            [b'\'', inner @ .., b'\''] => inner.to_vec(),
            _ => return false,
        };
        self.shared.maps.borrow_mut().set_leader(&text);
        true
    }

    /// Run the lines of a vimrc: options, mappings and mapleader, nothing else.
    /// The first line not understood (from 1) with its error.
    pub fn source(&self, text: &[u8]) -> Option<(usize, Vec<u8>)> {
        let was = self.sourcing.replace(true);
        let mut first = None;
        for (i, line) in text.split(|&c| c == b'\n').enumerate() {
            let line = line.trim_ascii();
            let line = line.strip_prefix(b":").unwrap_or(line);
            if line.is_empty() || line[0] == b'"' || self.let_leader(line) {
                continue;
            }
            let name_len = line.iter().take_while(|c| c.is_ascii_alphabetic()).count();
            let (name, rest) = line.split_at(name_len);
            *self.source_error.borrow_mut() = None;
            if matches!(name, b"set" | b"se" | b"setlocal" | b"setl" | b"setglobal" | b"setg") {
                // A comment may follow the options
                let end = rest.windows(2).position(|w| w == b" \"").unwrap_or(rest.len());
                self.ex_line(&vim_cat!(b"set", rest[..end]));
            } else if map_command(name, false).is_some_and(|(_, k)| k != MapKind::Clear || rest.is_empty()) {
                self.ex_line(line);
            } else if !matches!(name, b"syntax" | b"syn" | b"filetype" | b"scriptencoding") {
                *self.source_error.borrow_mut() = Some(vim_cat!(b"not supported: ", name));
            }
            if let Some(err) = self.source_error.take() {
                first.get_or_insert((i + 1, err));
            }
        }
        self.sourcing.set(was);
        first
    }

    /// The options of the view (:set number...) given in other files or in the
    /// vimrc, for a new tab
    pub fn apply_view_options(&self) {
        let sets = self.shared.view_sets.borrow().clone();
        for w in sets {
            host_ex(self, b"set", false, &w, false);
        }
    }
}

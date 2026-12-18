//! Back / forward history of code navigation jumps (code/jump_list.rs)

#![forbid(unsafe_code)]

use std::ffi::c_int;

/// A place in the history
#[derive(Clone, Debug, PartialEq)]
pub struct JumpLocation {
    pub path: Vec<u8>,
    pub line: c_int,
    pub column: c_int,
}

pub struct JumpList {
    items: Vec<JumpLocation>,
    pos: usize, // index of the location shown, items.len() when not walking
    max: usize,
}

impl JumpList {
    fn same_place(loc: &JumpLocation, path: &[u8], line: c_int) -> bool {
        loc.line == line && loc.path == path
    }

    fn append(&mut self, path: &[u8], line: c_int, column: c_int) {
        if self.items.last().is_some_and(|l| Self::same_place(l, path, line)) {
            self.items.pop();
        }
        self.items.push(JumpLocation { path: path.to_vec(), line, column });
        while self.items.len() > self.max {
            self.items.remove(0);
            self.pos = self.pos.saturating_sub(1);
        }
    }

    /// A history of max locations at most (at least 2)
    pub fn new(max: u32) -> JumpList {
        let max = if max > 1 { max as usize } else { 2 };
        JumpList { items: Vec::new(), pos: 0, max }
    }

    /// A jump from path: forward history dropped
    pub fn push(&mut self, path: &[u8], line: c_int, column: c_int) {
        self.items.truncate(self.pos);
        self.append(path, line, column);
        self.pos = self.items.len();
    }

    /// Leaving the live position: remember it for forward. Returns how many
    /// of the oldest locations were dropped to make room.
    fn leave_live(&mut self, path: Option<&[u8]>, line: c_int, column: c_int) -> usize {
        let mut dropped = 0;
        if self.pos >= self.items.len() {
            if let Some(path) = path {
                if !Self::same_place(&self.items[self.items.len() - 1], path, line) {
                    let before = self.items.len();
                    self.append(path, line, column);
                    dropped = before + 1 - self.items.len();
                }
            }
            self.pos = self.items.len() - 1;
        }
        dropped
    }

    /// One step back; path (None: nowhere) is where the cursor is now,
    /// remembered for forward when leaving the live position
    pub fn back(&mut self, path: Option<&[u8]>, line: c_int, column: c_int) -> Option<&JumpLocation> {
        if self.items.is_empty() {
            return None;
        }
        self.leave_live(path, line, column);
        if self.pos == 0 {
            return None;
        }
        self.pos -= 1;
        Some(&self.items[self.pos])
    }

    /// One step forward
    pub fn forward(&mut self) -> Option<&JumpLocation> {
        if self.pos + 1 >= self.items.len() {
            return None;
        }
        self.pos += 1;
        Some(&self.items[self.pos])
    }

    /// Straight to location index (as numbered before the call), path as
    /// for back(); None for the current one or out of range
    pub fn go_to(&mut self, index: u32, path: Option<&[u8]>, line: c_int, column: c_int) -> Option<&JumpLocation> {
        let index = index as usize;
        if index >= self.items.len() {
            return None;
        }
        let dropped = self.leave_live(path, line, column);
        if index < dropped || index - dropped == self.pos {
            return None;
        }
        self.pos = index - dropped;
        Some(&self.items[self.pos])
    }

    /// Location index, oldest first
    pub fn nth(&self, index: u32) -> Option<&JumpLocation> {
        self.items.get(index as usize)
    }

    pub fn len(&self) -> u32 {
        self.items.len() as u32
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Index of the location shown, len() when not walking
    pub fn position(&self) -> u32 {
        self.pos as u32
    }

    /// Drop every location in path
    pub fn forget_file(&mut self, path: &[u8]) {
        for i in (0..self.items.len()).rev() {
            if self.items[i].path == path {
                self.items.remove(i);
                if self.pos > i {
                    self.pos -= 1;
                }
            }
        }
        self.pos = self.pos.min(self.items.len());
    }
}

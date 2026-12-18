//! Undo / redo history of a Canvas note (canvas/canvas_history.rs)

#![forbid(unsafe_code)]

use std::collections::VecDeque;

pub struct CanvasHistory {
    undo: VecDeque<Vec<u8>>, // the most recent first
    redo: VecDeque<Vec<u8>>,
    limit: usize,
}

impl CanvasHistory {
    /// A history of limit steps at most each way (at least 1)
    pub fn new(limit: u32) -> CanvasHistory {
        CanvasHistory { undo: VecDeque::new(), redo: VecDeque::new(), limit: limit.max(1) as usize }
    }

    /// Forget every step
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }

    /// Forget the steps to redo
    pub fn clear_redo(&mut self) {
        self.redo.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// The state to go back to, current becoming a step to redo
    pub fn undo(&mut self, current: &[u8]) -> Option<Vec<u8>> {
        self.step(true, current)
    }

    /// The state to go forward to, current becoming a step to undo
    pub fn redo(&mut self, current: &[u8]) -> Option<Vec<u8>> {
        self.step(false, current)
    }

    fn push_limited(limit: usize, q: &mut VecDeque<Vec<u8>>, state: Vec<u8>) {
        q.push_front(state);
        q.truncate(limit);
    }

    /// A state before a change (the steps to redo are dropped)
    pub fn push(&mut self, state: &[u8]) {
        self.redo.clear();
        if self.undo.front().map(Vec::as_slice) == Some(state) {
            return;
        }
        Self::push_limited(self.limit, &mut self.undo, state.to_vec());
    }

    /// The state to restore, current becoming a step of the other side
    fn step(&mut self, undo: bool, current: &[u8]) -> Option<Vec<u8>> {
        let limit = self.limit;
        let (from, to) = if undo { (&mut self.undo, &mut self.redo) } else { (&mut self.redo, &mut self.undo) };
        if from.is_empty() {
            return None;
        }
        Self::push_limited(limit, to, current.to_vec());
        from.pop_front()
    }
}

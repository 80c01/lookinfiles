//! What the Vim engines of all the files share, as in one Vim: registers,
//! macros, last search, last change, histories and file marks (A-Z)

#![forbid(unsafe_code)]

use super::vim_ex::SearchOffset;
use super::vim_map::Maps;
use super::vim_text::Z;
use crate::vim::vim_host::VimMode;
use std::cell::{Cell, RefCell};
use std::ffi::c_int;
use std::rc::Rc;

/// What a register holds
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum RegType {
    #[default]
    Char,
    Line,
    Block,
}

/// A register: text (None: empty) and type
#[derive(Clone, Default)]
pub struct Reg {
    pub text: Option<Z>,
    pub ty: RegType,
}

/// The engine's options (:set)
#[derive(Clone, Copy, Default)]
pub struct VimOptions {
    pub ignorecase: bool,
    pub smartcase: bool,
    pub hlsearch: bool,
    pub incsearch: bool,
    pub wrapscan: bool,
    pub expandtab: bool,
    pub autoindent: bool,
    pub autoread: bool,
    pub unnamedplus: bool,
    pub shiftwidth: c_int,
    pub tabstop: c_int,
    pub softtabstop: c_int,
    pub textwidth: c_int,
    pub fixendofline: bool,
    pub scrolloff: c_int,  // lines kept above and below the cursor
    pub timeoutlen: c_int, // ms before a key that may start a mapping is a plain one
}

impl VimOptions {
    const DEFAULT: VimOptions = VimOptions {
        ignorecase: true,
        smartcase: true,
        hlsearch: true,
        incsearch: true,
        wrapscan: true,
        expandtab: true,
        autoindent: true,
        autoread: true,
        fixendofline: true,
        unnamedplus: true,
        shiftwidth: 4,
        tabstop: 8,
        softtabstop: -1,
        textwidth: 0,
        scrolloff: 0,
        timeoutlen: 1000,
    };

    /// These options with the global ones (the same in every file) of g
    fn with_globals(self, g: &VimOptions) -> VimOptions {
        VimOptions {
            ignorecase: g.ignorecase,
            smartcase: g.smartcase,
            hlsearch: g.hlsearch,
            incsearch: g.incsearch,
            wrapscan: g.wrapscan,
            unnamedplus: g.unnamedplus,
            scrolloff: g.scrolloff,
            timeoutlen: g.timeoutlen,
            ..self
        }
    }
}

/// The options of an engine: its own ones and the global ones
pub struct Options {
    own: Cell<VimOptions>,
    shared: Rc<VimShared>,
}

impl Options {
    /// Those of a new file: as the last :set left them
    pub fn new(shared: &Rc<VimShared>) -> Options {
        Options { own: Cell::new(shared.options.get()), shared: shared.clone() }
    }

    pub fn get(&self) -> VimOptions {
        self.own.get().with_globals(&self.shared.options.get())
    }

    pub fn set(&self, o: VimOptions) {
        self.own.set(o);
        self.shared.options.set(self.shared.options.get().with_globals(&o));
    }
}

/// A mark of a file: where it is, or was when its engine closed
#[derive(Clone, Debug, PartialEq)]
pub struct FileMark {
    pub path: Vec<u8>,
    pub line: c_int,
    pub index: c_int, // in bytes
    pub owner: u32,   // the engine whose text mark follows it (0: closed)
}

pub struct VimShared {
    next_id: Cell<u32>,
    pub options: Cell<VimOptions>,        // the global ones, and the others for a new file
    pub view_sets: RefCell<Vec<Vec<u8>>>, // :set of the host's options, for a new tab
    pub maps: RefCell<Maps>,

    // Registers
    pub regs: RefCell<Vec<Reg>>,                    // 128
    pub clip_own: RefCell<Option<Vec<u8>>>,         // text we put on the clipboard ourselves
    pub file_marks: RefCell<Vec<Option<FileMark>>>, // A-Z

    files: RefCell<[Vec<u8>; 2]>, // the file edited and the one before it

    // Search
    pub last_pat: RefCell<Option<Z>>,
    pub last_fwd: Cell<bool>,
    pub last_offset: Cell<SearchOffset>, // of the last / or ?
    pub last_star: Cell<bool>,           // last_pat comes from * or #: no smartcase
    pub sub_pat: RefCell<Option<Vec<u8>>>,
    pub sub_rep: RefCell<Option<Vec<u8>>>,
    pub sub_flags: RefCell<Option<Vec<u8>>>,
    pub find_char: Cell<u32>,
    pub find_kind: Cell<u32>, // f F t T

    // Dot repeat
    pub dot: RefCell<Vec<u8>>, // keys without count and register
    pub dot_count: Cell<c_int>,
    pub dot_reg: Cell<u32>,
    pub dot_visual: Cell<bool>,
    pub dot_vis_mode: Cell<VimMode>,
    pub dot_vis_lines: Cell<c_int>, // lines - 1
    pub dot_vis_cols: Cell<c_int>,  // chars (single line) / end column / block width

    // Macros and command lines
    pub rec_reg: Cell<u32>,
    pub rec: RefCell<Vec<u8>>,
    pub rec_started: Cell<bool>, // the key that started recording is not recorded
    pub last_macro: Cell<u32>,
    pub last_ex: RefCell<Option<Z>>,
    pub last_shell: RefCell<Vec<u8>>, // :! command
    pub hist_cmd: RefCell<Vec<Vec<u8>>>,
    pub hist_search: RefCell<Vec<Vec<u8>>>,
    pub hist_expr: RefCell<Vec<Vec<u8>>>,
}

impl VimShared {
    /// path is now the file edited
    pub fn visit(&self, path: &[u8]) {
        let mut files = self.files.borrow_mut();
        if files[0] != path {
            files.swap(0, 1);
            files[0] = path.to_vec();
        }
    }

    /// The file edited before current
    pub fn alternate(&self, current: Option<&[u8]>) -> Option<Vec<u8>> {
        let files = self.files.borrow();
        let other = files.iter().find(|f| !f.is_empty() && Some(f.as_slice()) != current);
        other.cloned()
    }

    pub fn new() -> Rc<VimShared> {
        Rc::new(VimShared {
            next_id: Cell::new(1),
            options: Cell::new(VimOptions::DEFAULT),
            view_sets: RefCell::new(Vec::new()),
            maps: RefCell::new(Maps::default()),
            regs: RefCell::new(vec![Reg::default(); 128]),
            clip_own: RefCell::new(None),
            file_marks: RefCell::new(vec![None; 26]),
            files: RefCell::default(),
            last_pat: RefCell::new(None),
            last_fwd: Cell::new(true),
            last_offset: Cell::default(),
            last_star: Cell::new(false),
            sub_pat: RefCell::new(None),
            sub_rep: RefCell::new(None),
            sub_flags: RefCell::new(None),
            find_char: Cell::new(0),
            find_kind: Cell::new(0),
            dot: RefCell::new(Vec::new()),
            dot_count: Cell::new(0),
            dot_reg: Cell::new(0),
            dot_visual: Cell::new(false),
            dot_vis_mode: Cell::new(VimMode::default()),
            dot_vis_lines: Cell::new(0),
            dot_vis_cols: Cell::new(0),
            rec_reg: Cell::new(0),
            rec: RefCell::new(Vec::new()),
            rec_started: Cell::new(false),
            last_macro: Cell::new(0),
            last_ex: RefCell::new(None),
            last_shell: RefCell::default(),
            hist_cmd: RefCell::new(Vec::new()),
            hist_search: RefCell::new(Vec::new()),
            hist_expr: RefCell::new(Vec::new()),
        })
    }

    /// A number for a new engine
    pub fn new_id(&self) -> u32 {
        self.next_id.replace(self.next_id.get() + 1)
    }
}

/// The slot of a file mark (None: another mark)
pub fn file_mark_slot(name: u32) -> Option<usize> {
    (b'A' as u32..=b'Z' as u32).contains(&name).then(|| (name - b'A' as u32) as usize)
}

/// The file mark when it is not in the text of engine id
pub fn file_mark_elsewhere(s: &VimShared, id: u32, name: u32) -> Option<FileMark> {
    let m = s.file_marks.borrow()[file_mark_slot(name)?].clone()?;
    (m.owner != id).then_some(m)
}

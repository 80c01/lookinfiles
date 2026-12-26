//! Vim key mappings: their commands, the lookup, and the engine running them

use crate::support::vim_typing::{buffer, shown, type_keys};
use crate::support::Suite;
use lookin::vim::vim_engine::{self as engine, VimEngine, VimHost};
use lookin::vim::vim_engine_ex_cmds::ex_line;
use lookin::vim::vim_engine_map::{map_timeout, source};
use lookin::vim::vim_engine_state::register;
use lookin::vim::vim_error::VimError;
use lookin::vim::vim_map::{map_command, MapKind, Maps, MAP_INSERT, MAP_NORMAL, MAP_PENDING, MAP_VISUAL};
use lookin::vim::vim_shared::VimShared;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "vim_map",
    display: false,
    cases: &[
        ("commands", commands),
        ("list", list),
        ("typed", typed),
        ("waiting", waiting),
        ("command_line", command_line),
        ("vimrc", vimrc),
        ("options_shared", options_shared),
    ],
    ..Suite::BASE
};

fn commands() {
    let all = MAP_NORMAL | MAP_VISUAL | MAP_PENDING;
    let map = |remap| MapKind::Map { remap };
    for (name, bang, want) in [
        ("map", false, Some((all, map(true)))),
        ("map", true, Some((MAP_INSERT, map(true)))),
        ("nn", false, Some((MAP_NORMAL, map(false)))),
        ("nnoremap", false, Some((MAP_NORMAL, map(false)))),
        ("no", false, Some((all, map(false)))),
        ("noremap", false, Some((all, map(false)))),
        ("xnoremap", false, Some((MAP_VISUAL, map(false)))),
        ("ino", false, Some((MAP_INSERT, map(false)))),
        ("imap", false, Some((MAP_INSERT, map(true)))),
        ("ounmap", false, Some((MAP_PENDING, MapKind::Unmap))),
        ("unmap", false, Some((all, MapKind::Unmap))),
        ("mapclear", false, Some((all, MapKind::Clear))),
        ("nmapclear", false, Some((MAP_NORMAL, MapKind::Clear))),
        ("normal", false, None),
        ("nohlsearch", false, None),
        ("marks", false, None),
        ("only", false, None),
        ("cmap", false, None),
        ("number", false, None),
    ] {
        assert_eq!(map_command(name.as_bytes(), bang), want, "{name}");
    }
}

fn list() {
    let mut m = Maps::default();
    let map = MapKind::Map { remap: false };
    assert!(m.run(MAP_NORMAL, map, b"<silent> <leader>w :w<CR>").unwrap().is_none());
    m.set_leader(b"<Space>");
    m.run(MAP_NORMAL, map, "<Leader>é x".as_bytes()).unwrap();
    m.run(MAP_NORMAL | MAP_VISUAL, map, b"gx <Nop>").unwrap();
    let keys = |s: &str| s.chars().map(u32::from).collect::<Vec<u32>>();
    assert!(m.find(MAP_NORMAL, &keys("\\")).partial);
    assert_eq!(m.find(MAP_NORMAL, &keys(" éz")).longest.unwrap().to, keys("x"));
    assert!(m.find(MAP_INSERT, &keys(" é")).longest.is_none());
    assert_eq!(m.run(MAP_VISUAL, map, b"").unwrap().unwrap(), b"nv  gx           * <Nop>");
    m.run(MAP_NORMAL, MapKind::Unmap, b"gx").unwrap();
    assert_eq!(m.run(MAP_NORMAL, map, b"gx").unwrap().unwrap(), b"No mapping found");
    assert!(m.find(MAP_VISUAL, &keys("gx")).longest.is_some());
    assert!(m.run(MAP_NORMAL, MapKind::Unmap, b"gx").is_err());
    assert!(m.run(MAP_NORMAL, map, b"<A-j> j").is_err());
    assert!(m.run(MAP_NORMAL, map, b"<expr> j k").is_err());
}

/// The text after keys, with mappings
fn check(maps: &[&str], text: &str, keys: &str, want: &str) {
    let e = VimEngine::new(&buffer(text), None);
    for m in maps {
        ex_line(&e, m.as_bytes());
    }
    type_keys(&e, keys);
    assert_eq!(shown(&e), want, "{maps:?} {keys}");
}

fn typed() {
    check(&["inoremap jk <Esc>"], "|", "iab jjkx", "ab| ");
    check(&["inoremap jk <Esc>"], "|x", "ijajk.", "jj|aax");
    check(&["nnoremap Y y$"], "a|bc", "YP", "ab|cbc");
    check(&["nmap a b", "nmap b x"], "|abc", "a", "|bc");
    check(&["nnoremap a x"], "|abc", "aa", "|c");
    check(&["nnoremap x dd"], "|abc\nd", "x", "|d"); // not its own keys
    check(&["nmap a b", "nmap b a"], "|abc", "ax", "|bc"); // recursive: stopped, x is typed
    check(&["onoremap q iw", "nnoremap q x"], "ab c|d", "dqhq", "a| ");
    check(&["vnoremap q <Esc>"], "|abc", "vlqx", "a|c");
    check(&["nnoremap a x"], "|xaa", "fa", "x|aa"); // an argument
    check(&["nnoremap a x"], "|abc", "2a", "|c");
    check(&["nnoremap <Space>d dd", "nnoremap - 0"], "a\n|b\nc", " dqq dq", "|a"); // in a recording too
    check(&["inoremap ( ()<Left>"], "|", "i(a", "(a|)");
    check(&["nnoremap x fzdd"], "|abc", "x", "|abc"); // an error stops the rest
    check(&["nnoremap a x", "nunmap a"], "|abc", "aZ<Esc>", "a|Zbc");
}

struct Wait {
    on: Cell<bool>,
    line: RefCell<String>,
    messages: RefCell<String>,
}

impl VimHost for Wait {
    fn map_wait(&self, on: bool) {
        self.on.set(on);
    }
    fn cmdline_open(&self, prompt: u32, text: &[u8]) -> bool {
        *self.line.borrow_mut() = format!("{}{}", char::from_u32(prompt).unwrap(), String::from_utf8_lossy(text));
        true
    }
    fn cmdline_left(&self, n: i32) {
        self.line.borrow_mut().push_str(&format!("<{n}"));
    }
    fn message(&self, text: &[u8], _error: bool) {
        self.messages.borrow_mut().push_str(&String::from_utf8_lossy(text));
    }
    fn ex_command(&self, name: &[u8], _bang: bool, args: &[u8], _want_err: bool) -> Option<(bool, Option<VimError>)> {
        self.line.borrow_mut().push_str(&format!(
            "{} {};",
            String::from_utf8_lossy(name),
            String::from_utf8_lossy(args)
        ));
        Some((!args.starts_with(b"bad"), None))
    }
}

fn hosted(text: &str, shared: &Rc<VimShared>) -> (Rc<VimEngine>, Rc<Wait>) {
    let host = Rc::new(Wait { on: Cell::new(false), line: RefCell::default(), messages: RefCell::default() });
    (VimEngine::with_shared(&buffer(text), Some(host.clone()), shared.clone()), host)
}

fn waiting() {
    let (e, host) = hosted("|abc", &VimShared::new());
    ex_line(&e, b"inoremap jk <Esc>");
    ex_line(&e, b"nnoremap gz x");
    type_keys(&e, "ij");
    assert!(host.on.get());
    assert_eq!(engine::pending_keys(&e), b"j");
    map_timeout(&e);
    assert!(!host.on.get());
    assert_eq!(shown(&e), "j|abc");
    // Escape: the text typed stays
    type_keys(&e, "j");
    assert!(!engine::cancel_pending(&e));
    type_keys(&e, "<Esc>");
    assert_eq!(shown(&e), "j|jabc");
    // ...a command is dropped
    type_keys(&e, "g");
    assert!(engine::cancel_pending(&e) && !host.on.get());
    type_keys(&e, "x");
    assert_eq!(shown(&e), "j|abc");
    // What is recorded is what was typed
    type_keys(&e, "qqijkgzq");
    assert_eq!(register(&e, 'q' as u32).unwrap().0, b"ijkgz");
}

fn command_line() {
    let (e, host) = hosted("|abc", &VimShared::new());
    ex_line(&e, b"nnoremap s :%s//g<Left><Left>");
    ex_line(&e, b"nnoremap S :s/b/<C-v>x/<CR>");
    type_keys(&e, "s");
    assert_eq!(*host.line.borrow(), ":%s//g<2");
    engine::reset(&e);
    // Internal: the keys go where <Left> left the cursor
    let e = VimEngine::new(&buffer("|abc"), None);
    ex_line(&e, b"nnoremap s :s//X/<Left><Left><Left>");
    type_keys(&e, "sb<CR>");
    assert_eq!(shown(&e), "|aXc");
}

fn vimrc() {
    let shared = VimShared::new();
    let (e, host) = hosted("|abc", &shared);
    let rc = b"\" comment\nset sw=2 noic \" why\n\nlet mapleader = \"\\<Space>\"\n:nnoremap <leader>x x\nsyntax on\nset number\nset tw=5";
    assert_eq!(source(&e, rc), None);
    assert_eq!((e.opt.get().shiftwidth, e.opt.get().ignorecase, e.opt.get().textwidth), (2, false, 5));
    type_keys(&e, " x");
    assert_eq!(shown(&e), "|bc");
    assert!(host.line.borrow().contains("set number;"));
    assert_eq!(source(&e, b"set sw=3\nset bad\nnmap <A-x> y\nset sw=5").map(|(l, _)| l), Some(2));
    assert_eq!(e.opt.get().shiftwidth, 5); // the lines after are read
    assert_eq!(source(&e, b"autocmd BufRead * x"), Some((1, b"not supported: autocmd".to_vec())));
    assert_eq!(*host.messages.borrow(), "");
}

fn options_shared() {
    let shared = VimShared::new();
    let (a, _) = hosted("|a", &shared);
    let (b, _) = hosted("|b", &shared);
    ex_line(&a, b"set noic sw=3");
    ex_line(&a, b"setlocal ts=5");
    // Search options are the same everywhere, the others for new files
    assert_eq!((b.opt.get().ignorecase, b.opt.get().shiftwidth), (false, 4));
    let (c, _) = hosted("|c", &shared);
    assert_eq!(
        (c.opt.get().ignorecase, c.opt.get().shiftwidth, c.opt.get().tabstop, a.opt.get().tabstop),
        (false, 3, 8, 5)
    );
}

//! Two Vim engines (two files) sharing registers, macros, searches, marks

use crate::support::vim_typing::{buffer, shown, type_keys};
use crate::support::Suite;
use lookin::vim::vim_engine::{VimEngine, VimHost};
use lookin::vim::vim_engine_state::register;
use lookin::vim::vim_shared::VimShared;
use std::cell::RefCell;
use std::ffi::c_int;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "vim_shared",
    display: false,
    cases: &[("shared_state", shared_state), ("macro_keys", macro_keys), ("file_marks", file_marks)],
    ..Suite::BASE
};

struct File {
    name: &'static str,
    jumps: RefCell<String>,
}

impl VimHost for File {
    fn file_name(&self) -> Option<Vec<u8>> {
        Some(self.name.into())
    }
    fn jump_file(&self, path: &[u8], line: c_int, index: c_int) -> bool {
        self.jumps.borrow_mut().push_str(&format!("{}:{line}:{index};", String::from_utf8_lossy(path)));
        true
    }
}

fn open(shared: &Rc<VimShared>, name: &'static str, text: &str) -> (Rc<VimEngine>, Rc<File>) {
    let host = Rc::new(File { name, jumps: RefCell::default() });
    (VimEngine::with_shared(&buffer(text), Some(host.clone()), shared.clone()), host)
}

fn shared_state() {
    let shared = VimShared::new();
    let (a, _) = open(&shared, "a", "|one two\nthree");
    let (b, _) = open(&shared, "b", "|x two one\ny");
    type_keys(&a, "\"qyw/two<CR>qwA!<Esc>q");
    type_keys(&b, "\"qPn");
    assert_eq!(shown(&b), "one x |two one\ny");
    type_keys(&b, "@w");
    assert_eq!(shown(&b), "one x two one|!\ny");
    type_keys(&a, "gg0dw");
    type_keys(&b, "gg0.");
    assert_eq!(shown(&b), "|x two one!\ny");
    type_keys(&b, ":s/one/1/<CR>");
    type_keys(&a, "@:");
    assert_eq!(shown(&a), "|two!\nthree"); // no "one" left there
                                           // An engine of its own shares nothing
    let c = VimEngine::new(&buffer("|z"), None);
    assert!(register(&c, 'q' as u32).is_none());
}

fn macro_keys() {
    let e = VimEngine::new(&buffer("|a\nb"), None);
    type_keys(&e, "qqAx y<C-w>z<CR>w<Tab>v<BS><Esc>jq");
    assert_eq!(
        register(&e, 'q' as u32).unwrap().0,
        lookin::vim::vim_keys::from_notation(b"Ax y<C-w>z<CR>w<Tab>v<BS><Esc>j")
    );
    type_keys(&e, "@q");
    let text = shown(&e).replace('|', "");
    assert_eq!(text, "ax z\nw   \nbx z\nw   ");
}

fn file_marks() {
    let shared = VimShared::new();
    let (a, host_a) = open(&shared, "a", "one\ntw|o");
    let (b, host_b) = open(&shared, "b", "|x\ny");
    type_keys(&a, "mAggOzero<Esc>`A");
    assert_eq!(shown(&a), "zero\none\ntw|o");
    assert_eq!(*host_a.jumps.borrow(), "");
    // The mark follows the text; ' goes to the line
    drop(a);
    type_keys(&b, "`A'A");
    assert_eq!(*host_b.jumps.borrow(), "a:2:2;a:2:0;");
    // The file opened again
    let (a, _) = open(&shared, "a", "|zero\none\ntwo");
    type_keys(&a, "`Ax");
    assert_eq!(shown(&a), "zero\none\nt|w");
    // Moved to the other file
    type_keys(&b, "jmA");
    type_keys(&a, "gg'A");
    type_keys(&b, "gg'A");
    assert_eq!(shown(&b), "x\n|y");
    // An operator does not cross files
    type_keys(&a, "ggd'A");
    assert_eq!(shown(&a), "|zero\none\ntw");
}

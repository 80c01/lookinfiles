//! code_kind_drop: the rows (every kind, then the kinds in tagbar order),
//! the mask of the row chosen, the remembered row (kept, and ignored past
//! the last row), the counts shown in the rows without moving the choice
//! or calling back, Alt+K / Alt+Shift+K stepping over the kinds without
//! matches, and the keys it leaves alone.

use crate::support::display::no_display;
use crate::support::{setenv, Suite};
use gtk4::gdk::ModifierType;
use gtk4::prelude::*;
use lookin::code::code_kind_drop::*;
use std::cell::Cell;
use std::ffi::c_uint;
use std::rc::Rc;

pub const SUITE: Suite = Suite {
    name: "code_kind_drop",
    display: true,
    cases: &[("rows", rows), ("counts", counts), ("keys", keys)],
    init: Some(init),
    ..Suite::BASE
};

// CodeSymbolKind (code/code_symbol.rs)
const CODE_SYM_FUNCTION: usize = 0;
const CODE_SYM_METHOD: usize = 1;
const CODE_SYM_MACRO: usize = 2;
const CODE_SYM_FIELD: usize = 7;
const CODE_SYM_REFERENCE: usize = 11;
const CODE_SYM_N_KINDS: usize = CODE_SYM_REFERENCE + 1;
const CODE_SYM_KINDS_ALL: c_uint = 0;

const fn kind_bit(kind: usize) -> c_uint {
    1 << kind
}

fn init() {
    setenv("LANGUAGE", "C");
}

/// A drop-down remembering its row in remembered (when given), counting
/// its calls in changed (when given)
fn new(remembered: Option<&Rc<Cell<c_uint>>>, changed: Option<&Rc<Cell<i32>>>) -> CodeKindDrop {
    let changed = changed.map(|c| {
        let c = c.clone();
        Box::new(move || c.set(c.get() + 1)) as CodeKindDropChanged
    });
    code_kind_drop_new(remembered.cloned(), changed)
}

fn row_text(kd: &CodeKindDrop, row: u32) -> String {
    let model = kd.widget().model().unwrap().downcast::<gtk4::StringList>().unwrap();
    model.string(row).unwrap().to_string()
}

fn selected(kd: &CodeKindDrop) -> u32 {
    kd.widget().selected()
}

fn select(kd: &CodeKindDrop, row: u32) {
    kd.widget().set_selected(row);
}

fn key(kd: &CodeKindDrop, keyval: u32, state: ModifierType) -> bool {
    kd.key(keyval, state)
}

fn rows() {
    if no_display() {
        return;
    }
    let remembered = Rc::new(Cell::new(3));
    let calls = Rc::new(Cell::new(0));
    let kd = new(Some(&remembered), Some(&calls));
    let w = kd.widget();
    assert_eq!(w.model().unwrap().n_items(), 13);
    assert_eq!(row_text(&kd, 0), "All kinds");
    assert_eq!(row_text(&kd, 1), "Functions");
    assert_eq!(row_text(&kd, 12), "Bibliography");
    assert_eq!(w.tooltip_text().as_deref(), Some("Kind of symbol (Alt+K / Alt+Shift+K)"));
    assert!(!w.gets_focus_on_click());
    // Row 3: macros
    assert_eq!(selected(&kd), 3);
    assert_eq!(kd.kinds(), kind_bit(CODE_SYM_MACRO));
    select(&kd, 0);
    assert_eq!(kd.kinds(), CODE_SYM_KINDS_ALL);
    assert_eq!(remembered.get(), 0);
    assert_eq!(calls.get(), 1);
    select(&kd, 12);
    assert_eq!(kd.kinds(), kind_bit(CODE_SYM_REFERENCE));
    assert_eq!(remembered.get(), 12);

    // Past the last row: every kind; no remembered row, no callback
    remembered.set(13);
    let kd = new(Some(&remembered), None);
    assert_eq!(selected(&kd), 0);
    let kd = new(None, None);
    select(&kd, 2);
    assert_eq!(kd.kinds(), kind_bit(CODE_SYM_METHOD));

    let hint = code_kind_drop_hint_new();
    assert_eq!(hint.text(), "Alt+K / Alt+Shift+K: next / previous kind");
    assert!(hint.has_css_class("dim-label"));
    assert_eq!(hint.xalign(), 1.0f32);
}

fn counts() {
    if no_display() {
        return;
    }
    let remembered = Rc::new(Cell::new(2));
    let calls = Rc::new(Cell::new(0));
    let kd = new(Some(&remembered), Some(&calls));
    let mut counts = [0; CODE_SYM_N_KINDS];
    counts[CODE_SYM_FUNCTION] = 12;
    counts[CODE_SYM_MACRO] = 3;
    counts[CODE_SYM_FIELD] = 1;
    kd.set_counts(&counts);
    assert_eq!(row_text(&kd, 0), "All kinds (16)");
    assert_eq!(row_text(&kd, 1), "Functions (12)");
    assert_eq!(row_text(&kd, 2), "Methods (0)");
    assert_eq!(row_text(&kd, 8), "Fields (1)");
    // The choice kept, nobody told
    assert_eq!(selected(&kd), 2);
    assert_eq!(remembered.get(), 2);
    assert_eq!(calls.get(), 0);
}

fn keys() {
    if no_display() {
        return;
    }
    const ALT: ModifierType = ModifierType::ALT_MASK;
    const CONTROL: ModifierType = ModifierType::CONTROL_MASK;
    const SHIFT: ModifierType = ModifierType::SHIFT_MASK;
    use gtk4::gdk::ffi::{GDK_KEY_j, GDK_KEY_k, GDK_KEY_K};
    let (k, big_k, j) = (GDK_KEY_k as u32, GDK_KEY_K as u32, GDK_KEY_j as u32);
    let remembered = Rc::new(Cell::new(0));
    let calls = Rc::new(Cell::new(0));
    let kd = new(Some(&remembered), Some(&calls));
    let kd = &kd;
    // Before any count, every row is a stop
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 1);
    assert!(key(kd, big_k, ALT | SHIFT));
    assert_eq!(selected(kd), 0);
    assert!(key(kd, big_k, ALT | SHIFT));
    assert_eq!(selected(kd), 12);
    assert_eq!(calls.get(), 3);
    // Counted: past the kinds without matches
    let mut counts = [0; CODE_SYM_N_KINDS];
    counts[CODE_SYM_MACRO] = 2;
    counts[CODE_SYM_FIELD] = 5;
    kd.set_counts(&counts);
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 0);
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 3);
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 8);
    assert!(key(kd, k, ALT));
    assert_eq!(selected(kd), 0);
    assert!(key(kd, big_k, ALT | SHIFT));
    assert_eq!(selected(kd), 8);
    assert_eq!(remembered.get(), 8);
    // Not ours: without Alt, with Control, another letter
    assert!(!key(kd, k, ModifierType::empty()));
    assert!(!key(kd, k, ALT | CONTROL));
    assert!(!key(kd, j, ALT));
    assert_eq!(selected(kd), 8);
}

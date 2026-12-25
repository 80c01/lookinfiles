//! Kind drop-down of the symbol pickers (code/code_kind_drop.rs,
//! docs/code-nav.md): every kind, or one kind (functions, macros,
//! types...), each row with how many symbols of it match; Alt+K /
//! Alt+Shift+K step through the kinds that have some.
//!
#![forbid(unsafe_code)]

use crate::code::code_outline_tree::code_outline_group_label;
use crate::code::code_symbol::SymbolKind;
use crate::gettext::{ctr, tr};
use crate::glib::{printf, Arg};
use gtk4::gdk::{Key, ModifierType};
use gtk4::glib;
use gtk4::glib::translate::IntoGlib;
use gtk4::prelude::*;
use std::cell::{Cell, RefCell};
use std::ffi::c_uint;
use std::rc::Rc;

const N_KINDS: usize = SymbolKind::COUNT;
/// Every kind
const KINDS_ALL: c_uint = 0;

/// Kinds offered, in the order of the tagbar groups; row 0 is every kind
const KIND_CHOICES: [SymbolKind; N_KINDS] = [
    SymbolKind::Function,
    SymbolKind::Method,
    SymbolKind::Macro,
    SymbolKind::Type,
    SymbolKind::Class,
    SymbolKind::Variable,
    SymbolKind::Constant,
    SymbolKind::Field,
    SymbolKind::Module,
    SymbolKind::Target,
    SymbolKind::Label,
    SymbolKind::Reference,
];
const N_ROWS: c_uint = KIND_CHOICES.len() as c_uint + 1;

/// Called when the kind chosen changes (by the user or code_kind_drop_key())
pub type CodeKindDropChanged = Box<dyn Fn()>;

/// The kind drop-down of a picker (a cheap handle)
#[derive(Clone)]
pub struct CodeKindDrop(Rc<Inner>);

struct Inner {
    drop: gtk4::DropDown,
    rows: gtk4::StringList,
    counts: RefCell<Option<[c_uint; N_KINDS]>>, // matches of each kind, last shown (None: not known)
    handler: glib::SignalHandlerId,
}

/// Label of a row: the kind, and how many symbols of it match once known
fn row_label(counts: Option<&[c_uint; N_KINDS]>, row: c_uint) -> String {
    let name = if row == 0 { tr("All kinds") } else { code_outline_group_label(KIND_CHOICES[row as usize - 1]) };
    let Some(counts) = counts else { return name.to_string_lossy().into_owned() };
    let n: c_uint = if row == 0 {
        counts.iter().fold(0u32, |a, &c| a.wrapping_add(c))
    } else {
        counts[KIND_CHOICES[row as usize - 1] as usize]
    };
    // TRANSLATORS: a kind of symbol and how many match, "Functions (12)"
    let text = printf(&ctr("symbol kind count", "%1$s (%2$u)"), &[Arg::S(name.to_bytes()), Arg::U(n)]);
    String::from_utf8_lossy(&text).into_owned()
}

/// A new drop-down on the row remembered (kept there for the next picker)
pub fn code_kind_drop_new(remembered: Option<Rc<Cell<c_uint>>>, changed: Option<CodeKindDropChanged>) -> CodeKindDrop {
    let rows = gtk4::StringList::new(&[]);
    for i in 0..N_ROWS {
        rows.append(&row_label(None, i));
    }
    let drop = gtk4::DropDown::new(Some(rows.clone()), None::<gtk4::Expression>);
    let row = remembered.as_ref().map(|r| r.get()).filter(|&r| r < N_ROWS).unwrap_or(0);
    drop.set_selected(row);
    drop.set_tooltip_text(Some(&tr("Kind of symbol (Alt+K / Alt+Shift+K)").to_string_lossy()));
    drop.set_focus_on_click(false);
    let handler = drop.connect_selected_notify(move |drop| {
        if let Some(r) = &remembered {
            r.set(drop.selected());
        }
        if let Some(changed) = &changed {
            changed();
        }
    });
    CodeKindDrop(Rc::new(Inner { drop, rows, counts: RefCell::new(None), handler }))
}

impl CodeKindDrop {
    /// The drop-down
    pub fn widget(&self) -> &gtk4::DropDown {
        &self.0.drop
    }

    /// Mask of the kinds chosen (0 for every kind)
    pub fn kinds(&self) -> c_uint {
        let row = self.0.drop.selected();
        if row == 0 || row >= N_ROWS {
            return KINDS_ALL;
        }
        1u32 << KIND_CHOICES[row as usize - 1] as u32
    }

    /// Shows counts (by SymbolKind) in the rows, the row chosen
    /// kept (nobody told)
    pub fn set_counts(&self, counts: &[c_uint]) {
        let counts: [c_uint; N_KINDS] = counts[..N_KINDS].try_into().unwrap_or([0; N_KINDS]);
        *self.0.counts.borrow_mut() = Some(counts);
        let labels: Vec<String> = (0..N_ROWS).map(|i| row_label(Some(&counts), i)).collect();
        let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
        let drop = &self.0.drop;
        let sel = drop.selected();
        drop.block_signal(&self.0.handler);
        self.0.rows.splice(0, N_ROWS, &labels);
        drop.set_selected(sel);
        drop.unblock_signal(&self.0.handler);
    }

    /// Alt+K / Alt+Shift+K: true when the key was taken
    pub fn key(&self, keyval: c_uint, state: ModifierType) -> bool {
        if state & (ModifierType::ALT_MASK | ModifierType::CONTROL_MASK) != ModifierType::ALT_MASK
            || (keyval != Key::k.into_glib() && keyval != Key::K.into_glib())
        {
            return false;
        }
        let counts = *self.0.counts.borrow();
        // Next / previous row, past the kinds no symbol matches (every kind,
        // row 0, is always a stop)
        let step = if state.contains(ModifierType::SHIFT_MASK) { N_ROWS - 1 } else { 1 };
        let drop = &self.0.drop;
        let mut row = drop.selected();
        if row >= N_ROWS {
            row = 0;
        }
        for _ in 0..N_ROWS {
            row = (row + step) % N_ROWS;
            if row == 0 || counts.is_none_or(|c| c[KIND_CHOICES[row as usize - 1] as usize] > 0) {
                break;
            }
        }
        drop.set_selected(row);
        true
    }
}

/// A dim label naming the keys, for the foot of the dialog
pub fn code_kind_drop_hint_new() -> gtk4::Label {
    let hint = gtk4::Label::new(Some(&tr("Alt+K / Alt+Shift+K: next / previous kind").to_string_lossy()));
    hint.add_css_class("dim-label");
    hint.set_xalign(1.0);
    hint
}

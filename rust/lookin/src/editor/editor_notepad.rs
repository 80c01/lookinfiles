//! Notepad editor mode (editor/editor_modes_private.rs, editor_modes.rs):
//! the find / replace, go to line and save-as bars below the view, the
//! status bar, and the Windows-style keys (with the VS Code keys of code
//! navigation and whole lines).

use crate::core::app_types::Tab;
use std::rc::{Rc, Weak};
use crate::core::vfs::vfs_file_test;
use crate::editor::editor_defs::{app_window, tab_path};
use crate::editor::editor_save::{editor_named_path, editor_save_soon};
use crate::editor::editor_modes::editor_mode_message;
use crate::editor::editor_modes::{editor_bar_label_shrinkable, editor_mode_align_text, editor_mode_goto_line,
                                editor_save_tab_as};
use crate::code::code_actions::{code_actions_format, code_actions_show};
use crate::code::code_complete::code_complete_trigger;
use crate::code::code_goto::code_goto_implementation;
use crate::code::code_help::{code_help_show, code_help_signature};
use crate::code::code_nav::{code_nav_back, code_nav_forward, code_nav_goto_definition, CodeNavMessageFunc};
use crate::code::code_problems::{code_problems_show, code_problems_step};
use crate::code::code_refs_find::code_refs_find;
use crate::code::code_rename::code_rename_start;
use crate::code::code_symbols::code_symbols_show;
use crate::code::code_workspace_symbols::code_workspace_symbols_show;
use crate::core::app_events::{app_emit, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL};
use crate::core::app_types::EditorTab;
use crate::editor::editor_info::editor_info_clear_diag_classes;
use crate::editor::editor_lines::{editor_lines_delete, editor_lines_duplicate, editor_lines_move,
                                  editor_lines_toggle_comment};
use crate::editor::editor_modes_private::{mode_state, obj_ref, tab_keep_handler, EditorModeState};
use crate::editor::editor_tagbar::editor_tagbar_toggle;
use crate::gettext::{ntr, tr};
use crate::glib::{cstring, Gboolean, FALSE, TRUE};
use crate::theme::icons::icon_button;
use crate::theme::text_tags::{text_tag_create, TagVal};
use crate::widgets::dialog::{AppDialog, APP_RESPONSE_CANCEL, APP_RESPONSE_OK};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::translate::{FromGlibPtrNone, IntoGlib};
use gtk4::prelude::*;
use gtk4::{Entry, Label, TextBuffer, TextIter, TextSearchFlags, TextTag, TextView, Widget};
use std::ffi::{c_int, c_uint, CStr};

// While the find bar is open, matches are tagged (palette roles
// editor_match and editor_match_current) rather than selected: the
// selection of an unfocused view is too faint to see. Closing the bar
// selects the match.
const NP_MATCH_TAG: &CStr = c"np-search-match";
const NP_CURRENT_TAG: &CStr = c"np-search-current";
const NP_MAX_TAGGED: c_int = 10000;

fn flags() -> TextSearchFlags {
    TextSearchFlags::TEXT_ONLY | TextSearchFlags::CASE_INSENSITIVE
}

fn key(k: c_int) -> c_uint {
    k as c_uint
}

fn message_fn() -> CodeNavMessageFunc {
    Some(crate::editor::editor_modes::mode_message)
}

/// A translated string
fn tr_text(msgid: &str) -> String {
    tr(msgid).to_string_lossy().into_owned()
}

/// The Notepad side of a tab: the tab and its mode state (both alive
/// while the bars built for them are, which hold copies of this)
#[derive(Clone, Copy)]
struct Np<'a> {
    tab: &'a Tab,
    st: *mut EditorModeState,
}

impl<'a> Np<'a> {
    /// The Notepad side of tab (None: no tab or no mode state)
    fn of(tab: &'a Tab) -> Option<Np<'a>> {
        // SAFETY: the application's widgets and open tabs, used on the GTK thread
        unsafe {
            if mode_state(tab).is_null() {
                return None;
            }
            Some(Np { tab, st: mode_state(tab) })
        }
    }

    /// A value of the mode state
    fn get<T>(&self, f: impl FnOnce(&EditorModeState) -> T) -> T {
        // SAFETY: the state is alive (Np::of()); the reference ends with f
        unsafe { f(&*self.st) }
    }

    /// Change the mode state (f calls nothing out of the module)
    fn set(&self, f: impl FnOnce(&mut EditorModeState)) {
        // SAFETY: the state is alive (Np::of()); the reference ends with f
        unsafe { f(&mut *self.st) }
    }

    /// A widget of the mode state, None while not built
    fn widget<T: IsA<Widget>>(&self, f: impl FnOnce(&EditorModeState) -> Option<Widget>) -> Option<T> {
        self.get(f).and_then(|w| w.downcast().ok())
    }

    fn buffer(&self) -> TextBuffer {
        // SAFETY: the tab is alive (Np::of()) and has its buffer
        unsafe { TextBuffer::from_glib_none(self.tab.buffer.ptr()) }
    }

    fn view(&self) -> Option<TextView> {
        // SAFETY: the tab is alive (Np::of()); its view NULL or a text view
        let v = self.tab.view.ptr();
        (!v.is_null()).then(|| unsafe { Widget::from_glib_none(v) }).and_then(|w| w.downcast().ok())
    }

    fn find_entry(&self) -> Option<Entry> {
        self.widget(|s| s.np_find_entry.clone().map(Cast::upcast))
    }

    fn find_open(&self) -> bool {
        self.widget::<Widget>(|s| s.np_find_bar.clone().map(Cast::upcast)).is_some_and(|b| b.get_visible())
    }

    fn query(&self) -> String {
        self.find_entry().map(|e| e.text().to_string()).unwrap_or_default()
    }

    fn set_match(&self, ms: c_int, me: c_int) {
        self.set(|s| {
            s.np_ms = ms;
            s.np_me = me;
        });
    }

    fn status(&self, msg: &str) {
        let Some(label) = self.widget::<Label>(|s| s.np_status_label.clone().map(Cast::upcast)) else { return };
        self.set(|s| s.diag_shown = FALSE);
        editor_info_clear_diag_classes(label.upcast_ref());
        label.set_text(msg);
    }

    fn not_found(&self) {
        self.status(&tr_text("Cannot find \"%s\"").replacen("%s", &self.query(), 1));
    }

    fn grab_view(&self) {
        if let Some(v) = self.view() {
            v.grab_focus();
        }
    }
}

fn np_tag(b: &TextBuffer, name: &CStr, bg: &CStr) -> TextTag {
    let t = text_tag_create(b, Some(name), true, &[(c"background", TagVal::S(bg))]);
    // Above the syntax highlighting
    t.set_priority(b.tag_table().size() - 1);
    t
}

fn clear_tags(b: &TextBuffer) {
    let (s, e) = b.bounds();
    for name in [NP_MATCH_TAG, NP_CURRENT_TAG] {
        if let Some(t) = b.tag_table().lookup(name.to_str().unwrap_or_default()) {
            b.remove_tag(&t, &s, &e);
        }
    }
}

/// Tag every match of the query and the current one
fn highlight(np: Np) {
    let b = np.buffer();
    clear_tags(&b);
    let q = np.query();
    if q.is_empty() {
        return;
    }
    let all = np_tag(&b, NP_MATCH_TAG, c"@editor_match");
    let mut it = b.start_iter();
    let mut n = 0;
    while n < NP_MAX_TAGGED {
        let Some((s, e)) = it.forward_search(&q, flags(), None) else { break };
        b.apply_tag(&all, &s, &e);
        it = e;
        n += 1;
    }
    let (ms, me) = np.get(|s| (s.np_ms, s.np_me));
    if ms >= 0 {
        let tag = np_tag(&b, NP_CURRENT_TAG, c"@editor_match_current");
        b.apply_tag(&tag, &b.iter_at_offset(ms), &b.iter_at_offset(me));
    }
}

/// Show the match found: tagged while the bar is open (the cursor at its
/// start), selected otherwise
fn show_match(np: Np, s: &TextIter, e: &TextIter) {
    let b = np.buffer();
    if np.find_open() {
        np.set_match(s.offset(), e.offset());
        b.place_cursor(s);
        highlight(np);
    } else {
        b.select_range(e, s);
    }
    if let Some(v) = np.view() {
        let mut at = b.iter_at_offset(s.offset());
        v.scroll_to_iter(&mut at, 0.1, false, 0.0, 0.0);
    }
}

/// Search the query from `from` (a match may start there going forward, end
/// there going backward), around the end of the text
fn search_from(np: Np, from: &TextIter, forward: bool) -> bool {
    let q = np.query();
    if q.is_empty() {
        return false;
    }
    let b = np.buffer();
    let found = if forward {
        from.forward_search(&q, flags(), None).or_else(|| b.start_iter().forward_search(&q, flags(), None))
    } else {
        from.backward_search(&q, flags(), None).or_else(|| b.end_iter().backward_search(&q, flags(), None))
    };
    let Some((s, e)) = found else {
        np.set_match(-1, -1);
        if np.find_open() {
            highlight(np);
        }
        np.not_found();
        return false;
    };
    show_match(np, &s, &e);
    np.status("");
    true
}

/// Find Next / Find Previous (F3 / Shift+F3): from the cursor, past the
/// current match or selection
fn find_again(np: Np, forward: bool) -> bool {
    let b = np.buffer();
    let (s, e, has_sel) = match b.selection_bounds() {
        Some((s, e)) => (s, e, true),
        None => {
            let c = b.iter_at_mark(&b.get_insert());
            (c, c, false)
        }
    };
    let mut from = if forward { e } else { s };
    if forward && !has_sel && np.get(|s| s.np_ms) >= 0 && from.offset() == np.get(|s| s.np_ms) {
        from.forward_char();
    }
    search_from(np, &from, forward)
}

/// Typing in the find entry: first match from where the search started
fn on_find_changed(np: Np) {
    if np.get(|s| s.np_setting) != FALSE || !np.find_open() {
        return;
    }
    let b = np.buffer();
    let origin = b.iter_at_offset(np.get(|s| s.np_origin));
    if np.query().is_empty() {
        np.set_match(-1, -1);
        clear_tags(&b);
        b.place_cursor(&origin);
        np.status("");
        return;
    }
    if !search_from(np, &origin, true) {
        b.place_cursor(&origin);
    }
}

/// The text changed under the bar (typing in the view): tags again
///
/// SAFETY: connected for the tab (notepad_build_ui()), and disconnected
/// when the tab is released (editor_view_release()): the tab is alive
/// while the handler is connected.
fn on_np_buffer_changed(tab: &Tab) {
    let Some(np) = Np::of(tab) else { return };
    if np.get(|s| s.np_replacing) != FALSE || !np.find_open() {
        return;
    }
    np.set_match(-1, -1);
    highlight(np);
}

/// The match to replace: the current one, else a selection equal to the query
fn replace_target(np: Np) -> Option<(TextIter, TextIter)> {
    let b = np.buffer();
    let (ms, me) = np.get(|s| (s.np_ms, s.np_me));
    let (s, e) = if ms >= 0 { (b.iter_at_offset(ms), b.iter_at_offset(me)) } else { b.selection_bounds()? };
    let (fs, fe) = s.forward_search(&np.query(), flags(), Some(&e))?;
    (fs == s && fe == e).then_some((s, e))
}

fn on_replace(np: Np) {
    if np.query().is_empty() {
        return;
    }
    let Some((mut s, mut e)) = replace_target(np) else {
        // Nothing to replace yet: find it first, as Notepad does
        find_again(np, true);
        return;
    };
    let r = np.widget::<Entry>(|s| s.np_replace_entry.clone().map(Cast::upcast)).map(|e| e.text()).unwrap_or_default();
    let b = np.buffer();
    np.set(|s| s.np_replacing = TRUE);
    b.begin_user_action();
    b.delete(&mut s, &mut e);
    b.insert(&mut s, &r);
    b.end_user_action();
    np.set(|s| s.np_replacing = FALSE);
    np.set_match(-1, -1);
    b.place_cursor(&s);
    if search_from(np, &s, true) {
        np.status(&tr_text("Occurrence replaced"));
    }
}

fn on_replace_all(np: Np) {
    let q = np.query();
    if q.is_empty() {
        return;
    }
    let r = np.widget::<Entry>(|s| s.np_replace_entry.clone().map(Cast::upcast)).map(|e| e.text()).unwrap_or_default();
    let b = np.buffer();
    let mut count: c_int = 0;
    np.set(|s| s.np_replacing = TRUE);
    b.begin_user_action();
    let mut it = b.start_iter();
    while let Some((mut s, mut e)) = it.forward_search(&q, flags(), None) {
        b.delete(&mut s, &mut e);
        b.insert(&mut s, &r); // s moves past the new text
        it = s;
        count += 1;
    }
    b.end_user_action();
    np.set(|s| s.np_replacing = FALSE);
    np.set_match(-1, -1);
    highlight(np);
    if count == 0 {
        np.not_found();
    } else {
        let fmt = ntr("Replaced %d occurrence", "Replaced %d occurrences", count as u64);
        np.status(&fmt.to_string_lossy().replacen("%d", &count.to_string(), 1));
    }
}

pub fn notepad_show_find(tab: &Tab, is_replace: Gboolean) {
    if let Some(np) = Np::of(tab) {
        show_find(np, is_replace != FALSE);
    }
}

fn show_find(np: Np, is_replace: bool) {
    let b = np.buffer();
    let sel = b.selection_bounds();
    let (s, e) = sel.unwrap_or_else(|| {
        let c = b.iter_at_mark(&b.get_insert());
        (c, c)
    });
    np.set(|st| st.np_origin = s.offset());
    np.set_match(-1, -1);
    let Some(entry) = np.find_entry() else { return };
    // A selection on one line becomes the text to find
    if sel.is_some() && s.line() == e.line() && e.offset() - s.offset() <= 200 {
        let text = b.text(&s, &e, false);
        np.set(|st| st.np_setting = TRUE);
        entry.set_text(&text);
        np.set(|st| st.np_setting = FALSE);
    }
    for (bar, visible) in [(np.widget::<Widget>(|s| s.np_goto_bar.clone().map(Cast::upcast)), false),
                           (np.widget(|s| s.np_find_bar.clone().map(Cast::upcast)), true),
                           (np.widget(|s| s.np_replace_box.clone().map(Cast::upcast)), is_replace)] {
        if let Some(bar) = bar {
            bar.set_visible(visible);
        }
    }
    highlight(np);
    np.status("");
    // The focus goes to the text to find, selected: typing replaces it
    entry.grab_focus();
    entry.select_region(0, -1);
}

/// Close the find bar; the current match becomes the selection
fn close_find(np: Np) {
    if !np.find_open() {
        return;
    }
    if let Some(bar) = np.widget::<Widget>(|s| s.np_find_bar.clone().map(Cast::upcast)) {
        bar.set_visible(false);
    }
    let b = np.buffer();
    clear_tags(&b);
    let (ms, me) = np.get(|s| (s.np_ms, s.np_me));
    if ms >= 0 {
        b.select_range(&b.iter_at_offset(me), &b.iter_at_offset(ms));
    }
    np.set_match(-1, -1);
}

pub fn notepad_hide_find(tab: &Tab) {
    if let Some(np) = Np::of(tab) {
        hide_find(np);
    }
}

fn hide_find(np: Np) {
    close_find(np);
    np.grab_view();
}

/// Keys of the find and replace entries: Enter (Shift: previous), F3 /
/// Shift+F3, Escape
fn on_entry_key(np: Np, entry: &Widget, keyval: c_uint, state: gtk4::gdk::ModifierType) -> bool {
    use gtk4::gdk::ModifierType as M;
    let shift = state.contains(M::SHIFT_MASK);
    let mods = state.intersects(M::CONTROL_MASK | M::ALT_MASK);
    let enter = keyval == key(gdk::GDK_KEY_Return)
        || keyval == key(gdk::GDK_KEY_KP_Enter)
        || keyval == key(gdk::GDK_KEY_ISO_Enter);
    if mods {
        return false;
    }
    if keyval == key(gdk::GDK_KEY_Escape) {
        hide_find(np);
        return true;
    }
    let is_find = np.find_entry().is_some_and(|f| f.upcast_ref::<Widget>() == entry);
    if keyval == key(gdk::GDK_KEY_F3) || (enter && (shift || is_find)) {
        find_again(np, !shift);
        return true;
    }
    if enter {
        // the replace entry
        on_replace(np);
        return true;
    }
    false
}

// ---------------------------------------------------------------------------
// Go to line and Save As bars
// ---------------------------------------------------------------------------

fn show_goto(np: Np) {
    let b = np.buffer();
    let line = b.iter_at_mark(&b.get_insert()).line() + 1;
    let Some(entry) = np.widget::<Entry>(|s| s.np_goto_entry.clone().map(Cast::upcast)) else { return };
    entry.set_text(&line.to_string());
    close_find(np);
    if let Some(bar) = np.widget::<Widget>(|s| s.np_goto_bar.clone().map(Cast::upcast)) {
        bar.set_visible(true);
    }
    entry.grab_focus();
    entry.select_region(0, -1);
}

fn hide_goto(np: Np) {
    if let Some(bar) = np.widget::<Widget>(|s| s.np_goto_bar.clone().map(Cast::upcast)) {
        bar.set_visible(false);
    }
    np.grab_view();
}

fn on_goto_confirm(np: Np) {
    let text = np.widget::<Entry>(|s| s.np_goto_entry.clone().map(Cast::upcast)).map(|e| e.text()).unwrap_or_default();
    let bytes = text.as_bytes();
    let (line, used) = crate::glib::ascii_strtoll(bytes);
    let rest = &bytes[used..];
    let blank = rest.iter().position(|&c| !crate::glib::is_space(c)).is_none();
    if used == 0 || !blank || line < 1 {
        np.status(&tr_text("Type a line number"));
        return;
    }
    let total = np.buffer().line_count();
    if line > total as i64 {
        let fmt = ntr("The file has %d line", "The file has %d lines", total as u64);
        np.status(&fmt.to_string_lossy().replacen("%d", &total.to_string(), 1));
        return;
    }
    hide_goto(np);
    editor_mode_goto_line(np.tab, line as c_int);
    np.status("");
}

fn on_save_as_confirm(np: Np) {
    let path = np.widget::<Entry>(|s| s.np_save_entry.clone().map(Cast::upcast)).map(|e| e.text()).unwrap_or_default();
    let Some(app) = np.tab.app.get().filter(|_| !path.is_empty()) else { return hide_save_as(np) };
    // One this program cannot name (a remote folder not opened): as typed, the save says why
    let path = editor_named_path(app, np.tab, path.as_bytes()).unwrap_or_else(|| path.as_bytes().to_vec());
    let is = |test: c_int| vfs_file_test(&path, test);
    if tab_path(np.tab).as_deref() != Some(&path[..])
       && is(gtk4::glib::ffi::G_FILE_TEST_EXISTS as c_int)
       && !is(gtk4::glib::ffi::G_FILE_TEST_IS_DIR as c_int)
    {
        confirm_replace(np, path);
    } else {
        save_as(np, &path);
    }
}

/// Save as path; the bar stays open when that fails, which is said
fn save_as(np: Np, path: &[u8]) {
    let Some(app) = np.tab.app.get() else { return };
    let path = cstring(path);
    // SAFETY: the tab is alive (Np::of()); its app is the application
    if unsafe { editor_save_tab_as(app, np.tab, path.as_ptr()) } != FALSE {
        hide_save_as(np);
    }
}

/// Ask before another file is replaced (Enter: no); the bar stays open
/// behind, for another name
fn confirm_replace(np: Np, path: Vec<u8>) {
    let Some(app) = np.tab.app.get() else { return };
    let dlg = AppDialog::new(Some(&tr_text("Replace File")), app_window(app).as_ref());
    dlg.add_button(&tr_text("_Cancel"), APP_RESPONSE_CANCEL);
    dlg.add_button(&tr_text("_Replace"), APP_RESPONSE_OK);
    dlg.set_default_response(APP_RESPONSE_CANCEL);
    let shown = String::from_utf8_lossy(&crate::core::remote_path::display(app, &path)).into_owned();
    let label = Label::new(Some(&tr_text("%s already exists. Replace it?").replacen("%s", &shown, 1)));
    label.set_wrap(true);
    label.set_max_width_chars(58);
    label.set_xalign(0.0);
    for margin in ["margin-top", "margin-bottom", "margin-start", "margin-end"] {
        label.set_property(margin, 16);
    }
    dlg.content_area().append(&label);
    let held = NpRef::of(np);
    dlg.connect_response(move |dlg, response| {
        dlg.destroy();
        if response == APP_RESPONSE_OK {
            held.with(|np| save_as(np, &path));
        }
    });
    dlg.present();
}

pub fn notepad_show_save_as(tab: &Tab) {
    let Some(np) = Np::of(tab) else { return };
    let name = tab.name.get().map_or("untitled.txt".into(), |n| String::from_utf8_lossy(&n).into_owned());
    let Some(entry) = np.widget::<Entry>(|s| s.np_save_entry.clone().map(Cast::upcast)) else { return };
    entry.set_text(&name);
    if let Some(bar) = np.widget::<Widget>(|s| s.np_save_bar.clone().map(Cast::upcast)) {
        bar.set_visible(true);
    }
    entry.grab_focus();
}

pub fn notepad_hide_save_as(tab: &Tab) {
    if let Some(np) = Np::of(tab) {
        hide_save_as(np);
    }
}

fn hide_save_as(np: Np) {
    if let Some(bar) = np.widget::<Widget>(|s| s.np_save_bar.clone().map(Cast::upcast)) {
        bar.set_visible(false);
    }
    np.grab_view();
}

pub fn notepad_reset(tab: &Tab) {
    let Some(np) = Np::of(tab) else { return };
    if np.get(|s| s.np_find_bar.is_none()) {
        return;
    }
    close_find(np);
    for bar in [np.widget::<Widget>(|s| s.np_goto_bar.clone().map(Cast::upcast)), np.widget(|s| s.np_save_bar.clone().map(Cast::upcast))].into_iter().flatten() {
        bar.set_visible(false);
    }
}

// ---------------------------------------------------------------------------
// Bars
// ---------------------------------------------------------------------------

/// The tab of a bar's handlers, held weakly: they do nothing once it is gone
#[derive(Clone)]
struct NpRef(Weak<EditorTab>);

impl NpRef {
    fn of(np: Np) -> NpRef {
        NpRef(Rc::downgrade(np.tab))
    }

    /// f with the Notepad side of the tab (the default without it)
    fn with<R: Default>(&self, f: impl FnOnce(Np) -> R) -> R {
        let Some(tab) = self.0.upgrade() else { return R::default() };
        Np::of(&tab).map(f).unwrap_or_default()
    }
}

fn add_entry_keys(entry: &Entry, np: Np, on_key: fn(Np, &Widget, c_uint, gtk4::gdk::ModifierType) -> bool) {
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let held = NpRef::of(np);
    keys.connect_key_pressed(move |ctrl, keyval, _code, state| {
        let Some(w) = ctrl.widget() else { return gtk4::glib::Propagation::Proceed };
        if held.with(|np| on_key(np, &w, keyval.into_glib(), state)) {
            gtk4::glib::Propagation::Stop
        } else {
            gtk4::glib::Propagation::Proceed
        }
    });
    entry.add_controller(keys);
}

/// Escape in the go to line and save as entries
fn on_bar_entry_escape(np: Np, _entry: &Widget, keyval: c_uint, _state: gtk4::gdk::ModifierType) -> bool {
    if keyval != key(gdk::GDK_KEY_Escape) {
        return false;
    }
    hide_goto(np);
    hide_save_as(np);
    true
}

fn button(label: &str, tooltip: &str, np: Np, on_click: fn(Np)) -> gtk4::Button {
    let btn = gtk4::Button::with_label(label);
    btn.set_tooltip_text(Some(tooltip));
    let held = NpRef::of(np);
    btn.connect_clicked(move |_| held.with(on_click));
    btn
}

fn close_button(tooltip: &str, np: Np, on_click: fn(Np)) -> Widget {
    let tooltip = cstring(tooltip.as_bytes());
    let btn: Widget = icon_button(c"window-close", Some(&tooltip)).upcast();
    if let Some(b) = btn.downcast_ref::<gtk4::Button>() {
        let held = NpRef::of(np);
        b.connect_clicked(move |_| held.with(on_click));
    }
    btn
}

fn align_button(label: &str, tooltip: &str, just: gtk::GtkJustification, np: Np) -> gtk4::Button {
    let btn = gtk4::Button::with_label(label);
    btn.set_tooltip_text(Some(tooltip));
    let held = NpRef::of(np);
    btn.connect_clicked(move |_| held.with(|np| editor_mode_align_text(np.tab, just, 80)));
    btn
}

fn hbox(spacing: c_int) -> gtk4::Box {
    gtk4::Box::new(gtk4::Orientation::Horizontal, spacing)
}

fn shrinkable(label: &Label, mode: gtk4::pango::ffi::PangoEllipsizeMode, xalign: f32) {
    // SAFETY: a live label
    unsafe { editor_bar_label_shrinkable(label.upcast_ref::<Widget>().as_ptr(), mode) };
    label.set_xalign(xalign);
}

fn bar(css: bool, orientation: gtk4::Orientation, spacing: c_int) -> gtk4::Box {
    let bar = gtk4::Box::new(orientation, spacing);
    if css {
        bar.add_css_class("notepad-bar");
    }
    bar.set_visible(false);
    bar
}

/// Build the notepad bars (stored in st) below the editor view
///
/// # Safety
/// `tab` is an editor tab with its buffer, `st` its mode state.
pub unsafe fn notepad_build_ui(tab: &Tab, st: *mut EditorModeState) {
    crate::gtk_glue::adopt();
    let np = Np { tab, st };
    np.set_match(-1, -1);
    let np_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);

    // Notepad Find & Replace bar
    let find_bar = bar(true, gtk4::Orientation::Vertical, 4);

    // Row 1: Find
    let row1 = hbox(6);
    let find_entry = Entry::new();
    find_entry.set_hexpand(true);
    let held = NpRef::of(np);
    find_entry.connect_changed(move |_| held.with(on_find_changed));
    add_entry_keys(&find_entry, np, on_entry_key);
    row1.append(&Label::new(Some(&tr_text("Find:"))));
    row1.append(&find_entry);
    row1.append(&button(&tr_text("Find Next"), &tr_text("Find Next (Enter / F3)"), np, |np| {
        find_again(np, true);
    }));
    row1.append(&button(&tr_text("Find Prev"), &tr_text("Find Previous (Shift+Enter / Shift+F3)"), np, |np| {
        find_again(np, false);
    }));
    row1.append(&close_button(&tr_text("Close Find Bar (Esc)"), np, hide_find));
    find_bar.append(&row1);

    // Row 2: Replace
    let row2 = hbox(6);
    let replace_entry = Entry::new();
    replace_entry.set_hexpand(true);
    add_entry_keys(&replace_entry, np, on_entry_key);
    row2.append(&Label::new(Some(&tr_text("Replace:"))));
    row2.append(&replace_entry);
    row2.append(&button(&tr_text("Replace"), &tr_text("Replace the match and find the next one (Enter)"), np, on_replace));
    row2.append(&button(&tr_text("Replace All"), &tr_text("Replace every match"), np, on_replace_all));

    // Formatting quick buttons in notepad bar
    row2.append(&align_button(&tr_text("Left"), &tr_text("Align left (Ctrl+L)"), gtk::GTK_JUSTIFY_LEFT, np));
    row2.append(&align_button(&tr_text("Center"), &tr_text("Center (Ctrl+E)"), gtk::GTK_JUSTIFY_CENTER, np));
    row2.append(&align_button(&tr_text("Right"), &tr_text("Align right (Ctrl+R)"), gtk::GTK_JUSTIFY_RIGHT, np));
    find_bar.append(&row2);
    np.set(|s| {
        s.np_find_entry = Some(find_entry.clone());
        s.np_replace_entry = Some(replace_entry.clone());
        s.np_replace_box = Some(row2.clone());
        s.np_find_bar = Some(find_bar.clone());
    });
    // Disconnected with the tab (on_np_buffer_changed())
    if let Some(buffer) = obj_ref::<gtk4::TextBuffer>(tab.buffer.ptr().cast()) {
        let held = NpRef::of(np);
        let id = buffer.connect_changed(move |_| held.with(|np| on_np_buffer_changed(np.tab)));
        tab_keep_handler(tab, &buffer, id);
    }

    // Go to line bar
    let goto_bar = bar(true, gtk4::Orientation::Horizontal, 6);
    let goto_entry = Entry::new();
    goto_entry.set_width_chars(8);
    goto_entry.set_input_purpose(gtk4::InputPurpose::Digits);
    let held = NpRef::of(np);
    goto_entry.connect_activate(move |_| held.with(on_goto_confirm));
    add_entry_keys(&goto_entry, np, on_bar_entry_escape);
    goto_bar.append(&Label::new(Some(&tr_text("Go to line:"))));
    goto_bar.append(&goto_entry);
    goto_bar.append(&button(&tr_text("Go To"), &tr_text("Go to the line (Enter)"), np, on_goto_confirm));
    goto_bar.append(&close_button(&tr_text("Close (Esc)"), np, hide_goto));
    np.set(|s| {
        s.np_goto_entry = Some(goto_entry.clone());
        s.np_goto_bar = Some(goto_bar.clone());
    });

    // Save As Bar
    let save_bar = bar(true, gtk4::Orientation::Horizontal, 6);
    let save_entry = Entry::new();
    save_entry.set_hexpand(true);
    let held = NpRef::of(np);
    save_entry.connect_activate(move |_| held.with(on_save_as_confirm));
    add_entry_keys(&save_entry, np, on_bar_entry_escape);
    let save = gtk4::Button::with_label(&tr_text("Save"));
    let held = NpRef::of(np);
    save.connect_clicked(move |_| held.with(on_save_as_confirm));
    let cancel = gtk4::Button::with_label(&tr_text("Cancel"));
    let held = NpRef::of(np);
    cancel.connect_clicked(move |_| held.with(hide_save_as));
    save_bar.append(&Label::new(Some(&tr_text("Save As:"))));
    save_bar.append(&save_entry);
    save_bar.append(&save);
    save_bar.append(&cancel);
    np.set(|s| {
        s.np_save_entry = Some(save_entry.clone());
        s.np_save_bar = Some(save_bar.clone());
    });

    // Notepad Status Bar
    let status_box = hbox(8);
    status_box.add_css_class("notepad-statusbar");
    let file_label = Label::new(Some(""));
    shrinkable(&file_label, gtk4::pango::ffi::PANGO_ELLIPSIZE_START, 0.0);
    let status_label = Label::new(Some(&tr_text("Ready")));
    shrinkable(&status_label, gtk4::pango::ffi::PANGO_ELLIPSIZE_END, 0.0);
    status_label.set_hexpand(true);
    let info_label = Label::new(Some("Ln 1, Col 1   |   100%   |   Unix (LF)   |   UTF-8"));
    shrinkable(&info_label, gtk4::pango::ffi::PANGO_ELLIPSIZE_END, 1.0);
    info_label.set_cursor_from_name(Some("pointer"));
    info_label.set_tooltip_text(Some(&tr_text("Click to open Problems panel (Ctrl+Shift+M)")));
    let info_click = gtk4::GestureClick::new();
    let held = NpRef::of(np);
    info_click.connect_released(move |_, _, _, _| {
        held.with(|np| {
            if let Some(app) = np.tab.app.get() {
                code_problems_show(app, np.tab);
            }
        })
    });
    info_label.add_controller(info_click);
    status_box.append(&file_label);
    status_box.append(&status_label);
    status_box.append(&info_label);
    np.set(|s| {
        s.np_file_label = Some(file_label.clone());
        s.np_status_label = Some(status_label.clone());
        s.np_info_label = Some(info_label.clone());
    });

    np_box.append(&find_bar);
    np_box.append(&goto_bar);
    np_box.append(&save_bar);
    np_box.append(&status_box);
    // Handed to the caller as a new widget is (floating)
    np.set(|s| s.np_box = Some(np_box));
}

fn is_modifier_keyval(keyval: c_uint) -> bool {
    [gdk::GDK_KEY_Control_L, gdk::GDK_KEY_Control_R, gdk::GDK_KEY_Shift_L, gdk::GDK_KEY_Shift_R, gdk::GDK_KEY_Alt_L,
     gdk::GDK_KEY_Alt_R, gdk::GDK_KEY_Super_L, gdk::GDK_KEY_Super_R, gdk::GDK_KEY_ISO_Level3_Shift]
        .iter()
        .any(|&k| keyval == key(k))
}

/// keyval is one of the two letters (lower and upper case)
fn letter(keyval: c_uint, lower: c_int, upper: c_int) -> bool {
    keyval == key(lower) || keyval == key(upper)
}

/// # Safety
/// `tab` is an editor tab with its Notepad bars, `st` its mode state.
pub unsafe fn notepad_handle_key(tab: &Tab, st: *mut EditorModeState, keyval: c_uint, state: c_uint)
                                 -> Gboolean {
    let np = Np { tab, st };
    let ctrl = state & gdk::GDK_CONTROL_MASK != 0;
    let shift = state & gdk::GDK_SHIFT_MASK != 0;
    let Some(app) = tab.app.get() else { return FALSE };

    if np.get(|s| s.np_chord_k) != FALSE && !is_modifier_keyval(keyval) {
        // Ctrl+K Ctrl+I: help card; Ctrl+K Ctrl+O: tagbar
        np.set(|s| s.np_chord_k = FALSE);
        np.status("");
        if ctrl && letter(keyval, gdk::GDK_KEY_i, gdk::GDK_KEY_I) {
            code_help_show(app, tab);
        } else if ctrl && letter(keyval, gdk::GDK_KEY_o, gdk::GDK_KEY_O) {
            editor_tagbar_toggle(app, tab, message_fn());
        } else if ctrl && letter(keyval, gdk::GDK_KEY_r, gdk::GDK_KEY_R) {
            code_rename_start(app, tab, message_fn());
        } else if ctrl && letter(keyval, gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
            code_actions_format(app, tab, false, message_fn()); // the selection
        } else {
            np.status("Ctrl+K: no command for this key");
        }
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
        show_find(np, false);
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_h, gdk::GDK_KEY_H) {
        show_find(np, true);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F6) && !ctrl {
        // F6 / Shift+F6: next / previous panel
        app_emit(app, if shift { APP_EVENT_FOCUS_PREV_PANEL } else { APP_EVENT_FOCUS_NEXT_PANEL });
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F3) && !ctrl {
        // F3 / Shift+F3: next / previous match; nothing to find yet opens the bar
        if np.query().is_empty() {
            show_find(np, false);
        } else {
            find_again(np, !shift);
        }
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        if tab.path.with(|p| p.is_some_and(|p| !p.is_empty())) {
            editor_save_soon(app, true, |_, _| ());
        } else {
            notepad_show_save_as(tab);
        }
        return TRUE;
    }
    if ctrl && shift && letter(keyval, gdk::GDK_KEY_s, gdk::GDK_KEY_S) {
        notepad_show_save_as(tab);
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_g, gdk::GDK_KEY_G) {
        show_goto(np);
        return TRUE;
    }
    if ctrl && !shift && letter(keyval, gdk::GDK_KEY_z, gdk::GDK_KEY_Z) {
        np.buffer().undo();
        return TRUE;
    }
    if (ctrl && !shift && letter(keyval, gdk::GDK_KEY_y, gdk::GDK_KEY_Y))
        || (ctrl && shift && letter(keyval, gdk::GDK_KEY_z, gdk::GDK_KEY_Z))
    {
        np.buffer().redo();
        return TRUE;
    }
    let aligns = [
        (gdk::GDK_KEY_l, gdk::GDK_KEY_L, gtk::GTK_JUSTIFY_LEFT),
        (gdk::GDK_KEY_e, gdk::GDK_KEY_E, gtk::GTK_JUSTIFY_CENTER),
        (gdk::GDK_KEY_r, gdk::GDK_KEY_R, gtk::GTK_JUSTIFY_RIGHT),
        (gdk::GDK_KEY_j, gdk::GDK_KEY_J, gtk::GTK_JUSTIFY_FILL),
    ];
    for (lower, upper, just) in aligns {
        if ctrl && !shift && letter(keyval, lower, upper) {
            editor_mode_align_text(tab, just, 80);
            return TRUE;
        }
    }
    // Code navigation (VS Code keys)
    let alt = state & gdk::GDK_ALT_MASK != 0;
    if ctrl && !shift && !alt && letter(keyval, gdk::GDK_KEY_k, gdk::GDK_KEY_K) {
        np.set(|s| s.np_chord_k = TRUE);
        np.status("Ctrl+K was pressed: waiting for the second key");
        return TRUE;
    }
    if ctrl && shift && !alt && letter(keyval, gdk::GDK_KEY_o, gdk::GDK_KEY_O) {
        code_symbols_show(app, tab, message_fn());
        return TRUE;
    }
    if ctrl && alt && !shift && letter(keyval, gdk::GDK_KEY_o, gdk::GDK_KEY_O) {
        code_workspace_symbols_show(app, Some(tab), message_fn());
        return TRUE;
    }
    if ctrl && shift && !alt && letter(keyval, gdk::GDK_KEY_m, gdk::GDK_KEY_M) {
        code_problems_show(app, tab);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F8) && !ctrl && !alt {
        code_problems_step(app, tab, !shift, message_fn());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F2) && shift && !ctrl && !alt {
        code_rename_start(app, tab, message_fn());
        return TRUE;
    }
    if shift && alt && !ctrl && letter(keyval, gdk::GDK_KEY_f, gdk::GDK_KEY_F) {
        code_actions_format(app, tab, false, message_fn()); // the selection, else the file
        return TRUE;
    }
    if ctrl && !shift && !alt && keyval == key(gdk::GDK_KEY_period) {
        code_actions_show(app, tab, message_fn());
        return TRUE;
    }
    // Whole lines, as in VS Code: Ctrl+/ comment, Alt+Up / Down move,
    // Shift+Alt+Up / Down copy, Ctrl+Shift+K delete
    if ctrl && !alt && (keyval == key(gdk::GDK_KEY_slash) || keyval == key(gdk::GDK_KEY_KP_Divide)) {
        if editor_lines_toggle_comment(tab) == FALSE {
            editor_mode_message(tab, tr("No comments known for this file type").as_ptr());
        }
        return TRUE;
    }
    if alt
        && !ctrl
        && (keyval == key(gdk::GDK_KEY_Up)
            || keyval == key(gdk::GDK_KEY_Down)
            || keyval == key(gdk::GDK_KEY_KP_Up)
            || keyval == key(gdk::GDK_KEY_KP_Down))
    {
        let dir = if keyval == key(gdk::GDK_KEY_Up) || keyval == key(gdk::GDK_KEY_KP_Up) { -1 } else { 1 };
        if shift {
            editor_lines_duplicate(tab, dir);
        } else {
            editor_lines_move(tab, dir);
        }
        return TRUE;
    }
    if ctrl && shift && !alt && letter(keyval, gdk::GDK_KEY_k, gdk::GDK_KEY_K) {
        editor_lines_delete(tab);
        return TRUE;
    }
    if ctrl && shift && !alt && keyval == key(gdk::GDK_KEY_space) {
        code_help_signature(app, tab);
        return TRUE;
    }
    if ctrl && !shift && !alt && keyval == key(gdk::GDK_KEY_space) {
        code_complete_trigger(app, tab);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F12) && shift && !ctrl && !alt {
        code_refs_find(app, tab, message_fn());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F12) && !shift && !alt {
        code_nav_goto_definition(app, tab, ctrl, message_fn());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_F12) && shift && ctrl && !alt {
        code_goto_implementation(app, tab, false, message_fn());
        return TRUE;
    }
    if ctrl && alt && !shift && (keyval == key(gdk::GDK_KEY_minus) || keyval == key(gdk::GDK_KEY_KP_Subtract)) {
        code_nav_back(app, tab, message_fn());
        return TRUE;
    }
    if ctrl && shift && !alt && (keyval == key(gdk::GDK_KEY_underscore) || keyval == key(gdk::GDK_KEY_minus)) {
        code_nav_forward(app, tab, message_fn());
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Escape) {
        hide_find(np);
        hide_goto(np);
        hide_save_as(np);
        return TRUE;
    }
    FALSE
}

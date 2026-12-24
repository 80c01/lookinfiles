//! Vim editor mode (editor/editor_modes_private.rs): status line,
//! command line and the host side of the Vim engine (vim_engine.rs), which
//! does the editing itself.

use crate::core::app_types::{App, Tab};
use crate::editor::editor_modes_private::WidgetPtr;
use crate::editor::editor::{editor_close_other_views, editor_open, editor_split_tab, editor_toggle_line_numbers};
use crate::editor::editor_modes::editor_modes_update_status;
use crate::editor::editor_modes::editor_modes_step_tab;
use crate::code::code_complete::{code_complete_hide, code_complete_trigger};
use crate::code::code_goto::code_goto_implementation;
use crate::code::code_help::code_help_show;
use crate::code::code_nav::{code_nav_back, code_nav_forward, code_nav_goto_definition, code_nav_goto_symbol,
                            code_nav_is_code, code_nav_jump, CodeNavMessageFunc};
use crate::code::code_problems::{code_problems_show, code_problems_step};
use crate::code::code_refs_find::code_refs_find;
use crate::core::app_events::{app_emit, APP_EVENT_FOCUS_NEXT_PANEL, APP_EVENT_FOCUS_PREV_PANEL};
use crate::core::app_types::EditorTab;
use crate::editor::editor_block_cursor::emacs_block_cursor_set;
use crate::editor::editor_defs::{app_base_dir, tab_alive, tab_buffer, tab_name, tab_path, tab_view, widget_of, EditorMoveDirection, EDITOR_MOVE_DOWN, EDITOR_MOVE_RIGHT};
use crate::editor::editor_expand::editor_expand_run;
use crate::editor::editor_fold::{editor_fold_run, EDITOR_FOLD_CLOSE, EDITOR_FOLD_CLOSE_ALL_LEVELS,
                                 EDITOR_FOLD_CLOSE_EVERYTHING, EDITOR_FOLD_NEXT, EDITOR_FOLD_OPEN,
                                 EDITOR_FOLD_OPEN_ALL_LEVELS, EDITOR_FOLD_OPEN_EVERYTHING, EDITOR_FOLD_PREVIOUS,
                                 EDITOR_FOLD_TOGGLE, EDITOR_FOLD_TOGGLE_ALL_LEVELS};
use crate::editor::editor_info::editor_info_clear_diag_classes;
use crate::editor::editor_latex::{editor_latex_env_command, editor_latex_match_pair};
use crate::editor::editor_modes_private::{with_state, EditorModeState, VimEngine};
use crate::editor::editor_mx::editor_mx_run_ex;
use crate::editor::editor_tagbar::editor_tagbar_set_vim;
use crate::editor::editor_vim_rc;
use crate::editor::editor_vim_files::{close_all, close_tab, defer_close, open_named, save_as, tab_is_modified, write, write_all, ExError};
use crate::editor::editor_watch::{editor_watch_check_tab, editor_watch_reload_tab};
use crate::editor::line_comment::{syntax, toggle_text};
use crate::explorer::nav_keys;
use crate::glib::{Gboolean, FALSE, TRUE};
use crate::theme::palette::{palette_color, PAL_HIGHLIGHT, PAL_HIGHLIGHT_FG};
use crate::vim::vim_engine::{self as engine, VimHost};
use crate::vim::vim_engine_ex::{cmdline_cancel, cmdline_changed, cmdline_history, cmdline_matches, cmdline_submit};
use crate::vim::vim_engine_state::{clipboard_changed, register};
use crate::vim::vim_keys::{ctrl, vim_key_from_gdk};
use crate::vim::vim_engine_map::map_timeout;
use crate::vim::vim_shared::VimShared;
use crate::widgets::color_column;
use crate::widgets::diff_gutter::{self, line_numbers, Relative};
use crate::widgets::filler_lines;
use crate::gtk_glue::{rust_data, set_rust_data, take_rust_data};
use gtk4::ffi as gtk;
use gtk4::ffi::GtkTextIter;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::translate::{IntoGlib, ToGlibPtr, ToGlibPtrMut};
use gtk4::prelude::*;
use std::cell::RefCell;
use std::rc::{Rc, Weak};
use std::ffi::{c_char, c_int, c_uint, CStr};
use std::ptr::null_mut;

// VimMode (vim_engine.rs)
use crate::vim::vim_engine::{VIM_MODE_CMDLINE, VIM_MODE_INSERT, VIM_MODE_NORMAL, VIM_MODE_OPERATOR_PENDING,
                             VIM_MODE_REPLACE, VIM_MODE_VISUAL, VIM_MODE_VISUAL_BLOCK, VIM_MODE_VISUAL_LINE};

// VimScroll (vim_engine.rs)
use crate::vim::vim_engine::{VIM_SCROLL_CURSOR_BOTTOM, VIM_SCROLL_CURSOR_CENTER, VIM_SCROLL_CURSOR_TOP,
                             VIM_SCROLL_LINES};

/// The views of a split file share one engine (one undo history,
/// registers, mode, like Vim's windows on a buffer): kept on the buffer
/// with its users, the focused view hosts it
const SHARED_ENGINE_KEY: &str = "vim-shared-engine";
/// The width of the pending keys
const SHOWCMD_CHARS: c_int = 10;

fn key(k: c_int) -> c_uint {
    k as c_uint
}

fn message_fn() -> CodeNavMessageFunc {
    Some(crate::editor::editor_modes::mode_message)
}

unsafe fn iter() -> GtkTextIter {
    std::mem::zeroed()
}




/// A value of the mode state of tab (the default without one)
fn get<T: Default>(tab: &Tab, f: impl FnOnce(&mut EditorModeState) -> T) -> T {
    with_state(tab, f).unwrap_or_default()
}

/// Change the mode state of tab (nothing without one)
fn set(tab: &Tab, f: impl FnOnce(&mut EditorModeState)) {
    with_state(tab, f);
}

/// The engine of a tab, if it has one (a clone: the host may release it
/// while it runs)
fn engine(tab: &Tab) -> Option<Rc<VimEngine>> {
    get(tab, |s| s.vim.clone())
}

fn cl_entry(tab: &Tab) -> Option<gtk4::Entry> {
    get(tab, |s| s.vim_cl_entry.clone())
}

fn cl_prompt(tab: &Tab) -> Option<gtk4::Label> {
    get(tab, |s| s.vim_cl_prompt.clone())
}

fn cl_echo(tab: &Tab) -> Option<gtk4::Label> {
    get(tab, |s| s.vim_cl_echo.clone())
}

fn set_echo(tab: &Tab, msg: &str, error: bool) {
    let Some(Some(echo)) = with_state(tab, |s| {
        s.diag_shown = FALSE;
        s.vim_cl_echo.clone()
    }) else {
        return;
    };
    editor_info_clear_diag_classes(echo.upcast_ref());
    crate::test_hooks::label_set_text(&echo, msg);
    if error {
        echo.add_css_class("vim-message-error");
    } else {
        echo.remove_css_class("vim-message-error");
    }
    set(tab, |s| s.vim_echo_sticky = msg.contains('\n') as Gboolean);
}

/// Show msg on the command line (tab NULL or an editor tab)
pub fn vim_echo(tab: &Tab, msg: &str) {
    set_echo(tab, msg, false);
}

/// Show msg on the command line as an error (tab NULL or an editor tab)
pub fn vim_echo_error(tab: &Tab, msg: &str) {
    set_echo(tab, msg, true);
}

/// The autoread option of the tab's engine (TRUE without one; tab NULL or
/// an editor tab)
pub fn vim_autoread_enabled(tab: &Tab) -> Gboolean {
    engine(tab).is_none_or(|e| e.opt.get().autoread != FALSE) as Gboolean
}

/// The fixendofline option of the tab's engine (tab NULL or an editor tab)
pub fn vim_fixeol_enabled(tab: &Tab) -> Gboolean {
    engine(tab).is_some_and(|e| e.opt.get().fixendofline != FALSE) as Gboolean
}

/// # Safety
/// `tab` is an editor tab, `it` an iterator to set.
pub unsafe fn vim_cursor_get(tab: &Tab, it: *mut GtkTextIter) {
    if let Some(e) = tab_engine(tab) {
        *it = *engine::cursor(&e).0.to_glib_none().0;
    } else {
        gtk::gtk_text_buffer_get_iter_at_mark(tab.buffer.ptr(), it, gtk::gtk_text_buffer_get_insert(tab.buffer.ptr()));
    }
}

/// The tab's engine inserts or replaces (tab NULL or an editor tab)
pub fn vim_is_inserting(tab: &Tab) -> Gboolean {
    let Some(e) = engine(tab) else { return FALSE };
    let m = engine::mode(&e);
    (m == VIM_MODE_INSERT || m == VIM_MODE_REPLACE) as Gboolean
}

// ---------------------------------------------------------------------------
// Status line
// ---------------------------------------------------------------------------

fn badge_text(m: c_int, label: &str) -> &'static CStr {
    let insert_label = label.contains("(insert)");
    match m {
        VIM_MODE_INSERT => {
            if insert_label {
                c"(INSERT)"
            } else {
                c"INSERT"
            }
        }
        VIM_MODE_REPLACE => c"REPLACE",
        VIM_MODE_VISUAL => c"VISUAL",
        VIM_MODE_VISUAL_LINE => c"V-LINE",
        VIM_MODE_VISUAL_BLOCK => c"V-BLOCK",
        VIM_MODE_CMDLINE => c"COMMAND",
        VIM_MODE_OPERATOR_PENDING => c"O-PENDING",
        _ => {
            if insert_label {
                c"(INSERT)"
            } else {
                c"NORMAL"
            }
        }
    }
}

fn badge_class(m: c_int) -> &'static CStr {
    match m {
        VIM_MODE_INSERT => c"vim-mode-insert",
        VIM_MODE_REPLACE => c"vim-mode-replace",
        VIM_MODE_VISUAL | VIM_MODE_VISUAL_LINE | VIM_MODE_VISUAL_BLOCK => c"vim-mode-visual",
        VIM_MODE_CMDLINE => c"vim-mode-command",
        _ => c"vim-mode-normal",
    }
}

// ---------------------------------------------------------------------------
// Wildmenu: Tab completion of the Ex command line
// ---------------------------------------------------------------------------

fn wild_free(st: &mut EditorModeState) {
    st.vim_wild = None;
    st.vim_wild_orig = None;
}

/// Show only the completion list in the statusline (show), or everything
/// but it
fn wild_show(tab: &Tab, show: bool) {
    let (line, wild) = get(tab, |s| (s.vim_statusline.clone(), s.vim_wild_label.clone()));
    let Some(line) = line else { return };
    let mut c = line.first_child();
    while let Some(w) = c {
        let is_wild = wild.as_ref().is_some_and(|l| l.upcast_ref::<gtk4::Widget>() == &w);
        w.set_visible(is_wild == show);
        c = w.next_sibling();
    }
}

/// Hide the completion list and show the statusline again
fn wild_clear(tab: &Tab) {
    let had = get(tab, |s| {
        let had = s.vim_wild.is_some();
        wild_free(s);
        had
    });
    if had {
        wild_show(tab, false);
    }
}

fn text_width(w: &gtk4::Label, text: &str) -> c_int {
    w.create_pango_layout(Some(text)).pixel_size().0
}

/// The completions that fit in the statusline, around the current one
/// ("<" / ">" mark more on either side), the current one highlighted
fn wild_render(tab: &Tab) {
    let (label, line, wild, index, mut first) =
        get(tab, |s| (s.vim_wild_label.clone(), s.vim_statusline.clone(), s.vim_wild.clone(), s.vim_wild_index, s.vim_wild_first));
    let (Some(label), Some(line), Some(wild)) = (label, line, wild) else { return };
    let n = wild.len() as c_int;
    let cur = index.max(0);
    let item = |i: c_int| String::from_utf8_lossy(&wild[i as usize]).into_owned();
    let widths: Vec<c_int> = (0..n).map(|i| text_width(&label, &item(i))).collect();
    let sep = text_width(&label, "  ");
    let arrow = text_width(&label, "< ");
    let mut avail = line.width() - 24;
    if avail <= 0 {
        avail = c_int::MAX / 2; // not allocated yet: show everything
    }

    if cur < first {
        first = cur;
    }
    loop {
        let mut w = if first > 0 { arrow } else { 0 };
        for i in first..=cur {
            w += (&widths)[i as usize] + if i > first { sep } else { 0 };
        }
        if cur < n - 1 {
            w += arrow;
        }
        if w <= avail || first == cur {
            break;
        }
        first += 1;
    }
    set(tab, |s| s.vim_wild_first = first);
    let mut used = if first > 0 { arrow } else { 0 };
    let mut last = first;
    for i in first..n {
        let more = if i < n - 1 { arrow } else { 0 };
        let w = used + (&widths)[i as usize] + if i > first { sep } else { 0 };
        if i > cur && w + more > avail {
            break;
        }
        used = w;
        last = i;
    }

    let mut markup = String::from(if first > 0 { "&lt; " } else { "" });
    for i in first..=last {
        if i > first {
            markup.push_str("  ");
        }
        let escaped = gtk4::glib::markup_escape_text(&item(i));
        if i == index {
            markup.push_str(&format!("<span background=\"{}\" foreground=\"{}\">{}</span>",
                                     palette_color(PAL_HIGHLIGHT as c_int).to_string_lossy(),
                                     palette_color(PAL_HIGHLIGHT_FG as c_int).to_string_lossy(), escaped));
        } else {
            markup.push_str(&escaped);
        }
    }
    if last < n - 1 {
        markup.push_str(" &gt;");
    }
    label.set_markup(&markup);
}

fn hide_cmdline(tab: &Tab) {
    wild_clear(tab);
    if let Some(w) = cl_prompt(tab) {
        w.set_visible(false);
    }
    if let Some(w) = cl_entry(tab) {
        w.set_visible(false);
    }
    if let Some(w) = cl_echo(tab) {
        w.set_visible(true);
    }
}

fn on_state_changed(tab: &Tab) {
    let Some(e) = engine(tab) else { return };
    let (Some(mode), Some(ruler), Some(showcmd)) =
        get(tab, |s| (s.vim_sl_mode.clone(), s.vim_sl_ruler.clone(), s.vim_sl_showcmd.clone()))
    else {
        return;
    };
    let m = engine::mode(&e);
    let label = engine::mode_label(&e);
    const CLASSES: [&str; 5] = ["vim-mode-normal", "vim-mode-insert", "vim-mode-replace", "vim-mode-visual", "vim-mode-command"];
    for c in CLASSES {
        mode.remove_css_class(c);
        ruler.remove_css_class(c);
    }
    let class = badge_class(m).to_str().unwrap_or_default();
    mode.add_css_class(class);
    ruler.add_css_class(class);
    mode.set_text(badge_text(m, label).to_str().unwrap_or_default());

    let pending = engine::pending_keys(&e);
    let rec = e.shared.rec_reg.get();
    let shown = if rec != 0 {
        crate::vim_cat!(b"recording @", [rec as u8], b"  ", pending)
    } else {
        pending
    };
    showcmd.set_text(&String::from_utf8_lossy(&shown));
    // "recording @a" needs more, where there is room
    showcmd.set_max_width_chars(if rec != 0 { 2 * SHOWCMD_CHARS } else { SHOWCMD_CHARS });

    let view = tab_view(tab);
    if m != VIM_MODE_CMDLINE && cl_entry(tab).is_some_and(|w| WidgetExt::is_visible(&w)) {
        hide_cmdline(tab);
        if let Some(v) = &view {
            v.grab_focus();
        }
    }
    let inserting = m == VIM_MODE_INSERT || m == VIM_MODE_REPLACE;
    if get(tab, |s| s.emacs_block_on != FALSE) == inserting {
        emacs_block_cursor_set(tab, (!inserting) as Gboolean);
    }
    if let Some(v) = &view {
        v.set_overwrite(m == VIM_MODE_REPLACE);
    }
    // After zt, zz or zb the cursor is on screen; their scroll may still wait
    // for the text to be measured, and this one would replace it
    let placed = get(tab, |s| std::mem::replace(&mut s.vim_cursor_placed, FALSE) != FALSE);
    if m != VIM_MODE_CMDLINE && !placed {
        if let (Some(v), Some(b)) = (&view, tab_buffer(tab)) {
            v.scroll_mark_onscreen(&b.get_insert());
            keep_margin(tab, v, &b, e.opt.get().scrolloff);
        }
    }
    editor_modes_update_status(tab);
}

/// 'scrolloff': the lines around the cursor on screen too
fn keep_margin(tab: &Tab, view: &gtk4::TextView, buffer: &gtk4::TextBuffer, lines: c_int) {
    let page = view.visible_rect().height() / line_height(tab).max(1);
    let lines = lines.min((page - 1) / 2);
    if lines <= 0 {
        return;
    }
    let cur = buffer.iter_at_mark(&buffer.get_insert());
    let mark = buffer.create_mark(None, &cur, true);
    let last = buffer.line_count() - 1;
    // The side the cursor went to last: the scroll is animated, or waits for
    // the text to be measured, and the last one asked wins
    let shown = view.visible_rect();
    let down = view.line_yrange(&cur).0 > shown.y() + shown.height() / 2;
    let (above, below) = ((cur.line() - lines).max(0), (cur.line() + lines).min(last));
    for line in if down { [above, below] } else { [below, above] } {
        // In the cursor's column: no sideways move
        let Some(mut it) = buffer.iter_at_line(line) else { continue };
        let mut end = it;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        it.set_line_offset(cur.line_offset().min(end.line_offset()));
        buffer.move_mark(&mark, &it);
        view.scroll_mark_onscreen(&mark);
    }
    buffer.delete_mark(&mark);
}

// ---------------------------------------------------------------------------
// Host callbacks
// ---------------------------------------------------------------------------

fn on_cmdline_open(tab: &Tab, prompt: u32, text: *const c_char) {
    let (Some(p), Some(entry), Some(echo)) = (cl_prompt(tab), cl_entry(tab), cl_echo(tab)) else { return };
    p.set_text(&char::from_u32(prompt).map(String::from).unwrap_or_default());
    // SAFETY: NULL or a C string of the engine
    let text = String::from_utf8_lossy(unsafe { crate::glib::cstr(text) }.unwrap_or_default()).into_owned();
    set(tab, |s| s.vim_cl_setting = TRUE);
    entry.set_text(&text);
    set(tab, |s| {
        s.vim_cl_setting = FALSE;
        s.vim_hist_prefix = None;
    });
    wild_clear(tab);
    echo.set_visible(false);
    p.set_visible(true);
    entry.set_visible(true);
    entry.grab_focus();
    entry.set_position(-1);
}

/// Splitting builds a view whose engine is this one, still running the
/// command: it waits for the main loop too
fn defer_split(tab: &Tab, dir: EditorMoveDirection) {
    let Some(app) = tab.app.get() else { return };
    let held = Rc::downgrade(tab);
    gtk4::glib::idle_add_local_once(move || {
        let Some(tab) = held.upgrade() else { return };
        if tab_alive(app, &tab) {
            editor_split_tab(app, Some(&tab), dir);
        }
    });
}

/// :only, Ctrl+W o: the other views of the file close
fn only_view(tab: &Tab) {
    let Some(app) = tab.app.get() else { return };
    if editor_close_other_views(app, tab) == 0 {
        set_echo(tab, "Already only one window", false);
    }
}

/// number and relativenumber: both, the cursor's line has its own number
/// and the others count from it. None: another option
fn set_numbers(app: App, tab: &Tab, view: &gtk4::TextView, arg: &[u8]) -> Option<bool> {
    let relative = diff_gutter::relative(view);
    let shown = line_numbers(view);
    let (mut nu, mut rnu) = (shown && relative != Relative::Yes, shown && relative != Relative::No);
    let (name, value): (_, Option<bool>) = match arg {
        [name @ .., b'!'] => (name, None),
        [name @ .., b'?'] => {
            let on = match name {
                b"number" | b"nu" => ("number", nu),
                b"relativenumber" | b"rnu" => ("relativenumber", rnu),
                _ => return None,
            };
            vim_echo(tab, &format!("  {}{}", if on.1 { "" } else { "no" }, on.0));
            return Some(true);
        }
        _ => match (arg.strip_prefix(b"no"), arg.strip_prefix(b"inv")) {
            (Some(name), _) if name != b"" => (name, Some(false)),
            (_, Some(name)) => (name, None),
            _ => (arg, Some(true)),
        },
    };
    match name {
        b"number" | b"nu" => nu = value.unwrap_or(!nu),
        b"relativenumber" | b"rnu" => rnu = value.unwrap_or(!rnu),
        _ => return None,
    }
    diff_gutter::set_relative(view, match (nu, rnu) {
        (_, false) => Relative::No,
        (true, true) => Relative::Hybrid,
        (false, true) => Relative::Yes,
    });
    if shown != (nu || rnu) {
        editor_toggle_line_numbers(app, Some(tab));
    }
    Some(true)
}

fn set_view_option(tab: &Tab, arg: &[u8]) -> bool {
    let Some(app) = tab.app.get() else { return false };
    let Some(view) = tab_view(tab) else { return false };
    let is = |names: &[&[u8]]| names.contains(&arg);
    if let Some(done) = set_numbers(app, tab, &view, arg) {
        return done;
    }
    // colorcolumn / cc: the column line of this view (one column)
    let eqp = arg.iter().position(|&c| c == b'=');
    let mut name = &arg[..eqp.unwrap_or(arg.len())];
    if let [rest @ .., b'?'] = name {
        name = rest;
    }
    if name == b"colorcolumn" || name == b"cc" {
        let Some(eqp) = eqp else {
            let col = color_column::get(&view);
            vim_echo(tab,
                &if col > 0 { format!("  colorcolumn={col}") } else { "  colorcolumn=".into() });
            return true;
        };
        let value = &arg[eqp + 1..];
        let (col, read) = crate::glib::ascii_strtoll(value);
        if !value.is_empty() && (read != value.len() || col <= 0 || col > 1000) {
            set_echo(tab, "E474: Invalid argument: colorcolumn (one column, 1 to 1000)", true);
            return true;
        }
        color_column::set(&view, if value.is_empty() { 0 } else { col as c_int });
        return true;
    }
    if arg == b"wrap" {
        view.set_wrap_mode(gtk4::WrapMode::WordChar);
        return true;
    }
    if arg == b"nowrap" {
        view.set_wrap_mode(gtk4::WrapMode::None);
        return true;
    }
    if is(&[b"wrap!", b"invwrap"]) {
        view.set_wrap_mode(if view.wrap_mode() == gtk4::WrapMode::None {
                               gtk4::WrapMode::WordChar
                           } else {
                               gtk4::WrapMode::None
                           });
        return true;
    }
    // Engine options are only notified: nothing to do in the view
    false
}

/// :w of lines (None: all), and what it wrote said
fn write_lines(tab: &Tab, lines: Option<(c_int, c_int)>, name: &[u8], bang: bool) -> Result<(), ExError> {
    let said = write(tab, lines, name, bang, vim_fixeol_enabled(tab) != FALSE)?;
    if !said.is_empty() {
        vim_echo(tab, &said);
    }
    Ok(())
}

/// An ex command of the engine the editor runs: whether handled, and the
/// error to show
fn on_ex_command(tab: &Tab, name: &[u8], bang: bool, args: &[u8]) -> (bool, Option<ExError>) {
    let Some(app) = tab.app.get() else { return (false, None) };
    let done = |r: Result<(), ExError>| (true, r.err());
    match name {
        b"set" => return (set_view_option(tab, args), None),
        _ if editor_mx_run_ex(tab, name) => return (true, None), // :Symbols, :References, :Format...
        b"Env" => {
            let a = crate::glib::cstring(args);
            let mut err: *mut c_char = null_mut();
            // SAFETY: a live tab, a C string, a place for an error (taken)
            unsafe {
                let handled = editor_latex_env_command(tab, a.as_ptr(), &mut err) != FALSE;
                return (handled, crate::glib::take(err));
            }
        }
        b"tag" => {
            // :tag {name}: its definition; :tag! {name}: its declaration
            code_nav_goto_symbol(app, tab, args, bang, message_fn());
        }
        b"source" => {
            let Some(e) = engine(tab) else { return (false, None) };
            return done(editor_vim_rc::source_file(tab, &e, args));
        }
        b"wall" => return done(write_all(tab, bang).map(|said| vim_echo(tab, &said))),
        b"qall" => return done(close_all(tab, bang)),
        b"wqall" | b"xall" => return done(write_all(tab, bang).and_then(|_| close_all(tab, bang))),
        b"write" | b"update" => {
            if name[0] == b'u' && !tab_is_modified(tab) {
                return (true, None);
            }
            return done(write_lines(tab, None, args, bang));
        }
        b"saveas" => {
            if args.is_empty() {
                return (true, Some(b"E471: Argument required".to_vec()));
            }
            return done(save_as(tab, args, bang));
        }
        b"wq" | b"xit" => {
            let needed = name[0] == b'w' || tab_is_modified(tab);
            if needed {
                if let Err(e) = write_lines(tab, None, args, bang) {
                    return (true, Some(e));
                }
            }
            // Changes written to another file only are still unsaved here
            return done(close_tab(tab, bang));
        }
        b"split" | b"vsplit" => {
            if !args.is_empty() {
                return (true, Some(b"E488: Trailing characters (the split view shows this file)".to_vec()));
            }
            defer_split(tab, if name[0] == b'v' { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_DOWN });
        }
        b"only" => only_view(tab),
        b"quit" | b"close" => return done(close_tab(tab, bang)),
        b"checktime" => editor_watch_check_tab(app, tab, true),
        b"edit" if args == b"#" => {
            let Some(path) = VIM_SHARED.with(|s| s.alternate(tab_path(tab).as_deref())) else {
                return (true, Some(b"E23: No alternate file".to_vec()));
            };
            open_named(tab, &path, None);
        }
        b"edit" if args.is_empty() => {
            if !bang && tab_is_modified(tab) {
                return (true, Some(b"E37: No write since last change (add ! to override)".to_vec()));
            }
            if let Err(e) = editor_watch_reload_tab(app, tab, false) {
                return (true, Some(e.into_bytes()));
            }
            let name = tab_name(tab)
                .map(|n| String::from_utf8_lossy(&n).into_owned()).unwrap_or_default();
            vim_echo(tab, &format!("\"{name}\" reloaded"));
        }
        b"edit" => {
            let full = if crate::glib::path_from_bytes(args).has_root() {
                args.to_vec()
            } else {
                let dir = match tab_path(tab) {
                    Some(p) => crate::glib::dirname(&p),
                    None => app_base_dir(app).unwrap_or_default(),
                };
                crate::glib::path_bytes(&crate::glib::path_from_bytes(&dir).join(crate::glib::path_from_bytes(args)))
                    .into_owned()
            };
            editor_open(app, crate::glib::basename(&full), &full);
        }
        b"tabnext" | b"tabprevious" => { editor_modes_step_tab(tab,
            if name[3] == b'n' { 1 } else { -1 }) },
        _ => return (false, None),
    }
    (true, None)
}

/// gd, gD, Ctrl-]: the code navigation lookup in code files
fn on_goto_definition(tab: &Tab, declaration: Gboolean) -> Gboolean {
    // code_nav reads the identifier at the cursor itself
    if !code_nav_is_code(tab) {
        return FALSE;
    }
    let Some(app) = tab.app.get() else { return FALSE };
    code_nav_goto_definition(app, tab, declaration != 0, message_fn()) as Gboolean
}

/// gi / gy: the implementations / the type definition in code files
fn on_goto_implementation(tab: &Tab, type_definition: Gboolean) -> Gboolean {
    (code_nav_is_code(tab)
     && tab.app.get().is_some_and(|app| code_goto_implementation(app, tab, type_definition != FALSE, message_fn()))) as Gboolean
}

/// K: the help card of the identifier under the cursor
fn on_keyword_help(tab: &Tab) -> Gboolean {
    if !code_nav_is_code(tab) {
        return FALSE;
    }
    let Some(app) = tab.app.get() else { return FALSE };
    code_help_show(app, tab);
    TRUE
}

/// gr: the References tab
fn on_references(tab: &Tab) -> Gboolean {
    let Some(app) = tab.app.get() else { return FALSE };
    code_refs_find(app, tab, message_fn()) as Gboolean
}

/// ]d / [d: next / previous diagnostic in the file
fn on_diagnostic_step(tab: &Tab, forward: Gboolean) -> Gboolean {
    let Some(app) = tab.app.get() else { return FALSE };
    code_problems_step(app, tab, forward != FALSE, message_fn()) as Gboolean
}

/// za zc zo zA zC zO zM zR zj zk: the tab's folds
fn on_fold(tab: &Tab, command: u32) -> Gboolean {
    const KEYS: [(u8, c_int); 10] = [(b'a', EDITOR_FOLD_TOGGLE),
                                     (b'c', EDITOR_FOLD_CLOSE),
                                     (b'o', EDITOR_FOLD_OPEN),
                                     (b'A', EDITOR_FOLD_TOGGLE_ALL_LEVELS),
                                     (b'C', EDITOR_FOLD_CLOSE_ALL_LEVELS),
                                     (b'O', EDITOR_FOLD_OPEN_ALL_LEVELS),
                                     (b'M', EDITOR_FOLD_CLOSE_EVERYTHING),
                                     (b'R', EDITOR_FOLD_OPEN_EVERYTHING),
                                     (b'j', EDITOR_FOLD_NEXT),
                                     (b'k', EDITOR_FOLD_PREVIOUS)];
    for (k, action) in KEYS {
        if k as u32 == command {
            return editor_fold_run(tab, action);
        }
    }
    FALSE
}

/// Ctrl-O / Tab past the buffer's jump list: the history across files
fn on_jump_history(tab: &Tab, older: Gboolean) -> Gboolean {
    let Some(app) = tab.app.get() else { return FALSE };
    if older != FALSE {
        code_nav_back(app, tab, message_fn()) as Gboolean
    } else {
        code_nav_forward(app, tab, message_fn()) as Gboolean
    }
}

fn line_height(tab: &Tab) -> c_int {
    // SAFETY: the application's widgets and open tabs, used on the GTK thread
    unsafe {
        let mut it = iter();
        gtk::gtk_text_buffer_get_iter_at_mark(tab.buffer.ptr(), &mut it, gtk::gtk_text_buffer_get_insert(tab.buffer.ptr()));
        let (mut y, mut h) = (0, 0);
        gtk::gtk_text_view_get_line_yrange(tab.view.ptr().cast(), &it, &mut y, &mut h);
        if h > 0 {
            h
        } else {
            16
        }
    }
}

fn on_scroll(tab: &Tab, how: c_int, lines: c_int) {
    // zt and zb leave the lines of 'scrolloff'
    let margin = tab_view(tab).map_or(0.0, |v| {
        let (page, line) = (v.visible_rect().height(), line_height(tab));
        let so = tab_engine(tab).map_or(0, |e| e.opt.get().scrolloff).min((page / line.max(1) - 1) / 2).max(0);
        if page > line { (so * line) as f64 / (page - line) as f64 } else { 0.0 }
    });
    // SAFETY: the hosting tab, its widgets
    unsafe {
        let v: *mut gtk::GtkTextView = tab.view.ptr().cast();
        let ins = gtk::gtk_text_buffer_get_insert(tab.buffer.ptr());
        with_state(tab, |st| st.vim_cursor_placed = (how != VIM_SCROLL_LINES) as Gboolean);
        match how {
            VIM_SCROLL_CURSOR_CENTER => gtk::gtk_text_view_scroll_to_mark(v, ins, 0.0, TRUE, 0.0, 0.5),
            VIM_SCROLL_CURSOR_TOP => gtk::gtk_text_view_scroll_to_mark(v, ins, 0.0, TRUE, 0.0, margin),
            VIM_SCROLL_CURSOR_BOTTOM => gtk::gtk_text_view_scroll_to_mark(v, ins, 0.0, TRUE, 0.0, 1.0 - margin),
            VIM_SCROLL_LINES => {
                let adj = gtk::gtk_scrolled_window_get_vadjustment(tab.scroll.ptr().cast());
                if adj.is_null() {
                    return;
                }
                let value = gtk::gtk_adjustment_get_value(adj) + lines as f64 * line_height(tab) as f64;
                let max = gtk::gtk_adjustment_get_upper(adj) - gtk::gtk_adjustment_get_page_size(adj);
                gtk::gtk_adjustment_set_value(adj, value.clamp(0.0, max.max(0.0)));
            }
            _ => {}
        }
    }
}

fn on_visible_lines(tab: &Tab, first: *mut c_int, last: *mut c_int) -> Gboolean {
    // SAFETY: the hosting tab, its widgets
    unsafe {
        let v: *mut gtk::GtkTextView = tab.view.ptr().cast();
        let mut r: gdk::GdkRectangle = std::mem::zeroed();
        gtk::gtk_text_view_get_visible_rect(v, &mut r);
        if r.height <= 0 {
            return FALSE;
        }
        let (mut a, mut b) = (iter(), iter());
        let (mut top, mut h) = (0, 0);
        gtk::gtk_text_view_get_line_at_y(v, &mut a, r.y, &mut top);
        let mut f = gtk::gtk_text_iter_get_line(&a);
        if top < r.y {
            f += 1; // only partly visible
        }
        gtk::gtk_text_view_get_line_at_y(v, &mut b, r.y + r.height - 1, &mut top);
        let mut l = gtk::gtk_text_iter_get_line(&b);
        gtk::gtk_text_view_get_line_yrange(v, &b, &mut top, &mut h);
        if top + h > r.y + r.height && l > f {
            l -= 1;
        }
        *first = f.min(l);
        *last = l;
        TRUE
    }
}

fn on_clipboard_set(tab: &Tab, text: *const c_char) {
    // SAFETY: the hosting tab, its widgets
    unsafe {
        gdk::gdk_clipboard_set_text(gtk::gtk_widget_get_clipboard(tab.view.ptr()), text);
    }
}

fn on_file_name(tab: &Tab) -> Option<Vec<u8>> {
    if !tab.path.is_set() {
        tab.name.get()
    } else {
        tab.path.get()
    }
}

/// Text copied in another application becomes the "+ register of every
/// Vim tab. One watcher reads the clipboard for all of them, one read at a
/// time: concurrent reads of the same X11 selection crash GDK (its text
/// converter runs on freed memory in worker threads). The read is never
/// cancelled and holds no tab: its result goes to the tabs watching when
/// it ends.
struct ClipWatch {
    clipboard: Option<gtk4::gdk::Clipboard>,
    handler: Option<gtk4::glib::SignalHandlerId>,
    tabs: Vec<Weak<EditorTab>>, // Vim tabs watching, newest first
    reading: bool,             // a read is in flight
    again: bool,               // the clipboard changed during that read
}

thread_local! {
    /// Registers, macros, searches... of the Vim tabs, as in one Vim
    static VIM_SHARED: Rc<VimShared> = VimShared::new();
    static CLIP_WATCH: RefCell<ClipWatch> = const {
        RefCell::new(ClipWatch { clipboard: None, handler: None, tabs: Vec::new(), reading: false, again: false })
    };
}

/// The clipboard's text read: to the "+ register of the tabs watching
fn on_clipboard_read(text: Option<gtk4::glib::GString>) {
    let tabs = CLIP_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        w.reading = false;
        w.tabs.clone()
    });
    if let Some(text) = text {
        for tab in tabs.iter().filter_map(Weak::upgrade) {
            if let Some(e) = tab_engine(&tab) {
                clipboard_changed(&e, text.as_bytes());
            }
        }
    }
    if CLIP_WATCH.with(|w| w.borrow().again) {
        read_clipboard();
    }
}

fn read_clipboard() {
    let clipboard = CLIP_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        w.again = false;
        if w.clipboard.is_none() || w.tabs.is_empty() {
            return None;
        }
        if w.reading {
            w.again = true;
            return None;
        }
        w.clipboard.clone()
    });
    let Some(clipboard) = clipboard.filter(|c| !c.is_local()) else { return };
    CLIP_WATCH.with(|w| w.borrow_mut().reading = true);
    clipboard.read_text_async(gtk4::gio::Cancellable::NONE, |res| on_clipboard_read(res.ok().flatten()));
}

fn clip_watch_add(tab: &Tab) {
    let added = CLIP_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        if w.tabs.iter().any(|t| t.as_ptr() == Rc::as_ptr(tab)) {
            return false;
        }
        w.tabs.insert(0, Rc::downgrade(tab));
        true
    });
    if !added {
        return;
    }
    if CLIP_WATCH.with(|w| w.borrow().clipboard.is_none()) {
        if let Some(view) = tab_view(tab) {
            let clipboard = view.clipboard();
            let handler = clipboard.connect_changed(|_| read_clipboard());
            CLIP_WATCH.with(|w| {
                let mut w = w.borrow_mut();
                w.clipboard = Some(clipboard);
                w.handler = Some(handler);
            });
        }
    }
    read_clipboard();
}

fn clip_watch_remove(tab: &Tab) {
    let gone = CLIP_WATCH.with(|w| {
        let mut w = w.borrow_mut();
        if let Some(i) = w.tabs.iter().position(|t| t.as_ptr() == Rc::as_ptr(tab)) {
            w.tabs.remove(i);
        }
        if w.tabs.is_empty() && w.clipboard.is_some() {
            w.again = false;
            w.clipboard.take().zip(w.handler.take())
        } else {
            None
        }
    });
    if let Some((clipboard, handler)) = gone {
        clipboard.disconnect(handler);
    }
}

// ---------------------------------------------------------------------------
// Command line entry
// ---------------------------------------------------------------------------

fn cmdline_done(tab: &Tab, submit: bool) {
    let Some(e) = engine(tab) else { return };
    if engine::mode(&e) != VIM_MODE_CMDLINE {
        return;
    }
    let text = cl_entry(tab).map(|w| w.text().to_string()).unwrap_or_default();
    hide_cmdline(tab);
    set_echo(tab, "", false);
    if let Some(v) = tab_view(tab) {
        v.grab_focus();
    }
    if submit {
        cmdline_submit(&e, text.as_bytes());
    } else {
        cmdline_cancel(&e);
    }
}

fn on_cl_activate(tab: &Tab) {
    cmdline_done(tab, true);
}

fn on_cl_changed(tab: &Tab) {
    if get(tab, |s| s.vim_cl_setting != FALSE) {
        return;
    }
    let Some(e) = engine(tab) else { return };
    set(tab, |s| s.vim_hist_prefix = None);
    wild_clear(tab);
    let text = cl_entry(tab).map(|w| w.text().to_string()).unwrap_or_default();
    cmdline_changed(&e, text.as_bytes());
}

fn set_entry_text(tab: &Tab, text: &[u8]) {
    set(tab, |s| s.vim_cl_setting = TRUE);
    if let Some(entry) = cl_entry(tab) {
        entry.set_text(&String::from_utf8_lossy(text));
        entry.set_position(-1);
    }
    set(tab, |s| s.vim_cl_setting = FALSE);
}

/// Tab: complete with the first match and list them all (Vim's wildmenu);
/// the next Tabs / Shift+Tabs cycle through them, then back to the text typed
fn wild_complete(tab: &Tab, typed: &[u8], back: bool) {
    if get(tab, |s| s.vim_wild.is_none()) {
        let Some((m, at)) = cmdline_matches(typed) else { return };
        if m.is_empty() {
            return;
        }
        if m.len() == 1 {
            let mut line = typed[..at.min(typed.len())].to_vec();
            line.extend_from_slice(&m[0]);
            set_entry_text(tab, &line);
            return;
        }
        set(tab, |s| {
            s.vim_wild = Some(m);
            s.vim_wild_orig = Some(typed.to_vec());
            s.vim_wild_at = at;
            s.vim_wild_index = -1;
            s.vim_wild_first = 0;
        });
        wild_show(tab, true);
    }
    let line = get(tab, |s| {
        let n = s.vim_wild.as_ref().map_or(0, Vec::len) as c_int;
        let mut i = s.vim_wild_index + if back { -1 } else { 1 };
        if i >= n {
            i = -1;
        } else if i < -1 {
            i = n - 1;
        }
        s.vim_wild_index = i;
        let mut line = s.vim_wild_orig.clone().unwrap_or_default();
        if i >= 0 {
            line.truncate(s.vim_wild_at);
            line.extend_from_slice(s.vim_wild.as_ref().map_or(&[][..], |w| &w[i as usize]));
        }
        line
    });
    set_entry_text(tab, &line);
    wild_render(tab);
}

fn insert_in_entry(tab: &Tab, text: &str) {
    let Some(entry) = cl_entry(tab) else { return };
    let mut pos = entry.position();
    entry.insert_text(text, &mut pos);
    entry.set_position(pos);
}

fn on_cl_key(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    let Some(e) = engine(tab) else { return FALSE };
    let ctrl_down = state & gdk::GDK_CONTROL_MASK != 0;
    let text = cl_entry(tab).map(|w| w.text().to_string()).unwrap_or_default();
    if get(tab, |s| std::mem::replace(&mut s.vim_cl_ctrl_r, FALSE) != FALSE) {
        // Ctrl-R {register}: insert the register text
        let k = vim_key_from_gdk(keyval, state);
        if k == 0 {
            return TRUE;
        }
        if k == ctrl(b'w') {
            let mut ws = engine::cursor(&e).0;
            let mut we = ws;
            if !ws.starts_word() {
                ws.backward_word_start();
            }
            we.forward_word_end();
            insert_in_entry(tab, &ws.slice(&we));
            return TRUE;
        }
        if let Some((text, _)) = register(&e, k) {
            let one = String::from_utf8_lossy(crate::glib::until_nul(&text)).into_owned();
            insert_in_entry(tab, one.trim_end_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\x0b' | '\x0c' | '\r')));
        }
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Escape)
       || (ctrl_down && (keyval == key(gdk::GDK_KEY_c) || keyval == key(gdk::GDK_KEY_bracketleft)))
    {
        cmdline_done(tab, false);
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_BackSpace) && text.is_empty() {
        cmdline_done(tab, false);
        return TRUE;
    }
    if ctrl_down && keyval == key(gdk::GDK_KEY_r) {
        set(tab, |s| s.vim_cl_ctrl_r = TRUE);
        return TRUE;
    }
    if ctrl_down && keyval == key(gdk::GDK_KEY_u) {
        wild_clear(tab);
        set_entry_text(tab, b"");
        cmdline_changed(&e, b"");
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Up)
       || keyval == key(gdk::GDK_KEY_Down)
       || (ctrl_down && (keyval == key(gdk::GDK_KEY_p) || keyval == key(gdk::GDK_KEY_n)))
    {
        wild_clear(tab);
        let prefix = get(tab, |s| s.vim_hist_prefix.get_or_insert_with(|| text.clone()).clone());
        let older = keyval == key(gdk::GDK_KEY_Up) || keyval == key(gdk::GDK_KEY_p);
        if let Some(h) = cmdline_history(&e, if older { -1 } else { 1 }, prefix.as_bytes()) {
            set_entry_text(tab, &h);
        }
        return TRUE;
    }
    if keyval == key(gdk::GDK_KEY_Tab) || keyval == key(gdk::GDK_KEY_ISO_Left_Tab) {
        if cl_prompt(tab).is_some_and(|p| p.text() == ":") {
            wild_complete(tab, text.as_bytes(), keyval == key(gdk::GDK_KEY_ISO_Left_Tab) || state & gdk::GDK_SHIFT_MASK != 0);
        }
        return TRUE;
    }
    FALSE
}

fn on_cl_focus_leave(tab: &Tab) {
    if engine(tab).is_none() || !cl_entry(tab).is_some_and(|w| WidgetExt::is_visible(&w)) {
        return;
    }
    cmdline_done(tab, false);
}

// ---------------------------------------------------------------------------
// Mode lifecycle
// ---------------------------------------------------------------------------

fn on_vim_info_clicked(tab: &Tab) {
    // The tab of the status line (vim_build_ui()), which it outlives
    if let Some(app) = tab.app.get() {
        code_problems_show(app, tab);
    }
}

/// # Safety
/// `tab` is an editor tab with its view (and window box), `st` its mode
/// state.
pub unsafe fn vim_build_ui(tab: &Tab, st: *mut EditorModeState) {
    use gtk4::pango::EllipsizeMode;
    let vim_box = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    // The focused view of a split file hosts the shared engine
    let view_focus = gtk4::EventControllerFocus::new();
    let held = Rc::downgrade(tab);
    view_focus.connect_enter(move |_| {
        if let Some(tab) = held.upgrade() {
            on_view_focus_enter(&tab);
        }
    });
    if let Some(view) = tab_view(tab) {
        view.add_controller(view_focus);
    }

    let statusline = gtk4::Box::new(gtk4::Orientation::Horizontal, 6);
    statusline.add_css_class("vim-statusline");

    let mode = gtk4::Label::new(Some("NORMAL"));
    mode.add_css_class("vim-mode-badge");
    mode.add_css_class("vim-mode-normal");
    // Wide enough for the longest badge ("O-PENDING") so switching modes
    // (NORMAL -> COMMAND) never changes the statusline's requested width
    mode.set_width_chars(9);

    let name = tab.name.get().map_or("[No Name]".into(), |n| String::from_utf8_lossy(&n).into_owned());
    let file = gtk4::Label::new(Some(&name));
    file.set_ellipsize(EllipsizeMode::Middle);
    file.set_xalign(0.0);
    file.set_hexpand(true);

    let showcmd = gtk4::Label::new(Some(""));
    showcmd.set_ellipsize(EllipsizeMode::Start);
    showcmd.add_css_class("vim-showcmd");
    // Fixed width (like Vim's showcmd column) so typing a pending key such
    // as "g" never changes the statusline's requested width
    showcmd.set_width_chars(SHOWCMD_CHARS);
    showcmd.set_max_width_chars(SHOWCMD_CHARS);

    let info = gtk4::Label::new(Some(""));
    info.set_ellipsize(EllipsizeMode::Start);
    info.set_cursor_from_name(Some("pointer"));
    let vim_info_click = gtk4::GestureClick::new();
    let held = Rc::downgrade(tab);
    vim_info_click.connect_released(move |_, _, _, _| {
        if let Some(tab) = held.upgrade() {
            on_vim_info_clicked(&tab);
        }
    });
    info.add_controller(vim_info_click);

    // The ruler in the mode's colour, as Vim airline's last section: a
    // badge as wide as its text, at the right end of a fixed-width slot
    // (the line/column text changes on every focus or cursor move and must
    // not change the statusline's requested width)
    let ruler_width = gtk4::Label::new(None);
    ruler_width.set_ellipsize(EllipsizeMode::Start);
    ruler_width.set_width_chars(30);
    ruler_width.set_max_width_chars(30);
    let ruler_slot = gtk4::Overlay::new();
    ruler_slot.set_child(Some(&ruler_width));
    let ruler = gtk4::Label::new(Some("  0% \u{2630}    1/1 \u{33d1} :  1"));
    ruler.set_ellipsize(EllipsizeMode::Start);
    ruler.set_halign(gtk4::Align::End);
    ruler.add_css_class("vim-ruler-badge");
    ruler.add_css_class("vim-mode-normal");
    ruler_slot.add_overlay(&ruler);

    statusline.append(&mode);
    statusline.append(&file);
    statusline.append(&showcmd);
    statusline.append(&info);
    statusline.append(&ruler_slot);
    let wild = gtk4::Label::new(Some(""));
    wild.set_ellipsize(EllipsizeMode::End);
    wild.set_xalign(0.0);
    wild.set_hexpand(true);
    wild.set_visible(false);
    statusline.append(&wild);

    // No spacing: the typed text follows the prompt as in Vim
    let commandline = gtk4::Box::new(gtk4::Orientation::Horizontal, 0);
    commandline.add_css_class("vim-commandline");

    let prompt = gtk4::Label::new(Some(":"));
    prompt.add_css_class("vim-commandline-prompt");
    prompt.set_visible(false);

    let entry = gtk4::Entry::new();
    entry.add_css_class("vim-commandline-entry");
    entry.add_css_class("flat");
    entry.set_hexpand(true);
    entry.set_visible(false);

    let echo = gtk4::Label::new(Some(""));
    echo.set_ellipsize(EllipsizeMode::End);
    echo.set_xalign(0.0);
    echo.set_hexpand(true);

    let held = Rc::downgrade(tab);
    entry.connect_activate(move |_| {
        if let Some(tab) = held.upgrade() {
            on_cl_activate(&tab);
        }
    });
    let held = Rc::downgrade(tab);
    entry.connect_changed(move |_| {
        if let Some(tab) = held.upgrade() {
            on_cl_changed(&tab);
        }
    });
    let keys = gtk4::EventControllerKey::new();
    keys.set_propagation_phase(gtk4::PropagationPhase::Capture);
    let held = Rc::downgrade(tab);
    keys.connect_key_pressed(move |_, keyval, _, state| {
        if held.upgrade().is_some_and(|tab| on_cl_key(&tab, keyval.into_glib(), state.bits()) != FALSE) {
            gtk4::glib::Propagation::Stop
        } else {
            gtk4::glib::Propagation::Proceed
        }
    });
    entry.add_controller(keys);
    let focus = gtk4::EventControllerFocus::new();
    let held = Rc::downgrade(tab);
    focus.connect_leave(move |_| {
        if let Some(tab) = held.upgrade() {
            on_cl_focus_leave(&tab);
        }
    });
    entry.add_controller(focus);

    commandline.append(&prompt);
    commandline.append(&entry);
    commandline.append(&echo);

    // Each window has its status line (the tagbar has its own); the
    // command line is under them all
    statusline.set_visible(false);
    let holder = widget_of::<gtk4::Box>(tab.window.ptr()).unwrap_or_else(|| vim_box.clone());
    holder.append(&statusline);
    vim_box.append(&commandline);

    let st = &mut *st;
    st.vim_sl_mode = Some(mode);
    st.vim_sl_file = Some(file);
    st.vim_sl_showcmd = Some(showcmd);
    st.vim_sl_info = Some(info);
    st.vim_sl_ruler = Some(ruler);
    st.vim_wild_label = Some(wild);
    st.vim_statusline = Some(statusline);
    st.vim_cl_prompt = Some(prompt);
    st.vim_cl_entry = Some(entry);
    st.vim_cl_echo = Some(echo);
    st.vim_commandline = Some(commandline);
    st.vim_box = Some(vim_box);
}

struct SharedEngine {
    engine: Rc<VimEngine>,
    host: Rc<TabHost>,
    tabs: RefCell<Vec<Weak<EditorTab>>>, // the tabs using it, newest first
}

/// The host side of an engine: the tab whose view has the focus (a split
/// file's views share one engine)
struct TabHost {
    tab: RefCell<Weak<EditorTab>>,
    map_timer: RefCell<Option<gtk4::glib::SourceId>>, // keys that may start a mapping
}

impl TabHost {
    /// The hosting tab (None: gone, nothing to do for the engine)
    fn tab(&self) -> Option<Tab> {
        self.tab.borrow().upgrade()
    }

    fn host(&self, tab: &Tab) {
        *self.tab.borrow_mut() = Rc::downgrade(tab);
    }
}

impl Drop for TabHost {
    fn drop(&mut self) {
        if let Some(id) = self.map_timer.take() {
            id.remove();
        }
    }
}

// The hosting tab is open while it hosts the engine (release_engine()
// hands the engine to another tab or drops it)
impl VimHost for TabHost {
    fn message(&self, text: &[u8], error: bool) {
        if let Some(tab) = self.tab() {
            set_echo(&tab, &String::from_utf8_lossy(crate::glib::until_nul(text)), error);
        }
    }
    fn state_changed(&self) {
        if let Some(tab) = self.tab() {
            on_state_changed(&tab);
        }
    }
    fn cmdline_open(&self, prompt: u32, text: &[u8]) -> bool {
        let t = crate::glib::cstring(text);
        if let Some(tab) = self.tab() {
            on_cmdline_open(&tab, prompt, t.as_ptr());
        }
        true
    }
    fn ex_command(&self, name: &[u8], bang: bool, args: &[u8], want_err: bool) -> Option<(bool, Option<Vec<u8>>)> {
        let (n, a) = (crate::glib::cstring(name), crate::glib::cstring(args));
        let (handled, err) = on_ex_command(&self.tab()?, n.to_bytes(), bang, a.to_bytes());
        Some((handled, err.filter(|_| want_err)))
    }
    fn write_lines(&self, l1: c_int, l2: c_int, name: &[u8], bang: bool) -> Result<(), Vec<u8>> {
        self.tab().map_or(Ok(()), |tab| write_lines(&tab, Some((l1, l2)), name, bang))
    }
    fn scroll(&self, how: c_int, lines: c_int) {
        if let Some(tab) = self.tab() {
            on_scroll(&tab, how, lines);
        }
    }
    fn visible_lines(&self) -> Option<(c_int, c_int)> {
        let (mut f, mut l) = (0, 0);
        (on_visible_lines(&self.tab()?, &mut f, &mut l) != FALSE).then_some((f, l))
    }
    fn clipboard_set(&self, text: &[u8]) {
        let t = crate::glib::cstring(text);
        if let Some(tab) = self.tab() {
            on_clipboard_set(&tab, t.as_ptr());
        }
    }
    fn file_name(&self) -> Option<Vec<u8>> {
        on_file_name(&self.tab()?)
    }
    fn cmdline_left(&self, n: c_int) {
        if let Some(entry) = self.tab().and_then(|t| cl_entry(&t)) {
            entry.set_position((entry.text().chars().count() as c_int - n).max(0));
        }
    }
    fn map_wait(&self, on: bool) {
        if let Some(id) = self.map_timer.take() {
            id.remove();
        }
        let Some(tab) = self.tab().filter(|_| on) else { return };
        let Some(e) = tab_engine(&tab) else { return };
        let ms = e.opt.get().timeoutlen.max(0) as u64;
        let (tab, e) = (Rc::downgrade(&tab), Rc::downgrade(&e));
        let id = gtk4::glib::timeout_add_local_once(std::time::Duration::from_millis(ms), move || {
            if let Some(shared) = tab.upgrade().and_then(|t| shared_of(&t)) {
                shared.host.map_timer.take(); // it is running: nothing to remove
            }
            if let Some(e) = e.upgrade() {
                map_timeout(&e);
            }
        });
        *self.map_timer.borrow_mut() = Some(id);
    }
    fn jump_file(&self, path: &[u8], line: c_int, index: c_int) -> bool {
        let Some(tab) = self.tab() else { return false };
        // The engine still runs its command: the other tab waits
        let (from, path) = (Rc::downgrade(&tab), path.to_vec());
        gtk4::glib::idle_add_local_once(move || {
            let Some(tab) = from.upgrade() else { return };
            let Some(app) = tab.app.get().filter(|a| tab_alive(*a, &tab)) else { return };
            if code_nav_jump(app, Some(&tab), &path, line, index).is_none() {
                set_echo(&tab, "E20: Mark not set", true);
            }
        });
        true
    }
    fn complete(&self) -> bool {
        let Some((tab, app)) = self.tab().and_then(|t| t.app.get().map(|a| (t.clone(), a))) else { return false };
        code_complete_trigger(app, &tab);
        true
    }
    fn open_file(&self, name: &[u8], line: Option<c_int>) -> bool {
        self.tab().is_some_and(|t| open_named(&t, name, line))
    }
    fn toggle_comment(&self, text: &[u8]) -> Option<Vec<u8>> {
        Some(toggle_text(text, &syntax(&on_file_name(&self.tab()?)?)?))
    }
    fn comment_mark(&self) -> Option<Vec<u8>> {
        let s = syntax(&on_file_name(&self.tab()?)?)?;
        // LaTeX, Markdown and HTML are prose; CSS is code without line comments
        let prose = s.line == Some("%") || s.open == Some("<!--");
        (!prose).then(|| s.line.unwrap_or_default().as_bytes().to_vec())
    }
    fn goto_definition(&self, _word: &[u8], declaration: bool) -> bool {
        self.tab().is_some_and(|t| on_goto_definition(&t, declaration as Gboolean) != FALSE)
    }
    fn jump_history(&self, older: bool) -> bool {
        self.tab().is_some_and(|t| on_jump_history(&t, older as Gboolean) != FALSE)
    }
    fn keyword_help(&self, _word: &[u8]) -> bool {
        self.tab().is_some_and(|t| on_keyword_help(&t) != FALSE)
    }
    fn references(&self) -> bool {
        self.tab().is_some_and(|t| on_references(&t) != FALSE)
    }
    fn diagnostic_step(&self, next: bool) -> bool {
        self.tab().is_some_and(|t| on_diagnostic_step(&t, next as Gboolean) != FALSE)
    }
    /// %: the \begin / \end of a LaTeX environment
    fn match_pair(&self, it: &mut gtk4::TextIter) -> bool {
        // SAFETY: the hosting tab; an iterator of its buffer
        self.tab().is_some_and(|t| unsafe { editor_latex_match_pair(&t,
            it.to_glib_none_mut().0) != FALSE })
    }
    /// Visual an / in: expand / shrink the selection
    fn select_node(&self, grow: bool, count: c_int) -> bool {
        self.tab().is_some_and(|t| editor_expand_run(&t, grow as Gboolean, count) != FALSE)
    }
    fn goto_implementation(&self, type_definition: bool) -> bool {
        self.tab().is_some_and(|t| on_goto_implementation(&t, type_definition as Gboolean) != FALSE)
    }
    fn fold(&self, command: u32) -> bool {
        self.tab().is_some_and(|t| on_fold(&t, command) != FALSE)
    }
}

/// The shared engine of tab's buffer (None: none)
fn shared_of(tab: &Tab) -> Option<Rc<SharedEngine>> {
    rust_data::<_, SharedEngine>(&tab_buffer(tab)?, SHARED_ENGINE_KEY)
}

/// The tab hosting tab's engine (None: none)
pub fn vim_host_tab(tab: &Tab) -> Option<Tab> {
    shared_of(tab).and_then(|s| s.host.tab())
}

/// The engine of tab (None: not in Vim mode)
fn tab_engine(tab: &Tab) -> Option<Rc<VimEngine>> {
    with_state(tab, |st| st.vim.clone()).flatten()
}

fn on_view_focus_enter(tab: &Tab) {
    let Some(shared) = shared_of(tab) else { return };
    if let Some(path) = tab_path(tab) {
        VIM_SHARED.with(|s| s.visit(&path));
    }
    if tab_engine(tab).is_none() || shared.host.tab().is_some_and(|t| Rc::ptr_eq(&t, tab)) {
        return;
    }
    shared.host.host(tab);
    on_state_changed(tab);
}

/// The Vim widgets of tab, built: the engine starts (shared with the other
/// views of its file)
pub fn vim_activate(tab: &Tab) {
    if tab_engine(tab).is_none() {
        if let Some(shared) = shared_of(tab) {
            with_state(tab, |st| st.vim = Some(shared.engine.clone()));
            shared.tabs.borrow_mut().insert(0, Rc::downgrade(tab));
            shared.host.host(tab);
        }
    }
    let mut started = false;
    if tab_engine(tab).is_none() {
        let host = Rc::new(TabHost { tab: RefCell::new(Rc::downgrade(tab)), map_timer: RefCell::new(None) });
        let Some(buffer) = tab_buffer(tab) else { return };
        let e = VimEngine::with_shared(&buffer, Some(host.clone()), VIM_SHARED.with(Rc::clone));
        with_state(tab, |st| st.vim = Some(e.clone()));
        set_rust_data(&buffer, SHARED_ENGINE_KEY, Rc::new(SharedEngine { engine: e, host,
            tabs: RefCell::new(vec![Rc::downgrade(tab)]) }));
        started = true;
    }
    clip_watch_add(tab);
    hide_cmdline(tab);
    let view = tab_view(tab);
    if let Some(v) = &view {
        v.set_overwrite(false);
        filler_lines::set(v, true);
    }
    let (statusline, commandline) = with_state(tab, |st| (st.vim_statusline.clone(),
        st.vim_commandline.clone())).unwrap_or_default();
    if let Some(s) = &statusline {
        s.set_visible(true);
    }
    tagbar_set_vim(tab, statusline.p(), commandline.p());
    if let Some(e) = tab_engine(tab) {
        engine::reset(&e);
        if started {
            if let Err(err) = editor_vim_rc::start(&e) {
                set_echo(tab, &String::from_utf8_lossy(&err), true);
            }
        }
    }
    on_state_changed(tab);
    if let Some(v) = &view {
        v.grab_focus(); // also after picking Vim in a menu
    }
}

/// The Vim status line and command line of tab shown in its tag bar
fn tagbar_set_vim(tab: &Tab, statusline: *mut gtk::GtkWidget, commandline: *mut gtk::GtkWidget) {
    // SAFETY: a live tab, its own widgets (NULL: none)
    unsafe { editor_tagbar_set_vim(tab, statusline, commandline) };
}

fn release_engine(tab: &Tab) {
    clip_watch_remove(tab);
    let engine = tab_engine(tab);
    if let Some(shared) = shared_of(tab).filter(|s| engine.as_ref().is_some_and(|e| Rc::ptr_eq(e, &s.engine))) {
        let next = {
            let mut tabs = shared.tabs.borrow_mut();
            if let Some(i) = tabs.iter().position(|t| t.as_ptr() == Rc::as_ptr(tab)) {
                tabs.remove(i);
            }
            tabs.iter().find_map(Weak::upgrade)
        };
        if let Some(next) = next {
            // Another view keeps the engine: it hosts it from now on
            if shared.host.tab().is_some_and(|t| Rc::ptr_eq(&t, tab)) {
                shared.host.host(&next);
            }
            let old = with_state(tab, |st| st.vim.take());
            drop(old);
            return;
        }
        if let Some(buffer) = tab_buffer(tab) {
            drop(take_rust_data::<_, SharedEngine>(&buffer, SHARED_ENGINE_KEY));
        }
    }
    let old = with_state(tab, |st| st.vim.take());
    drop(old); // the engine goes with its last reference
}

/// Vim mode ends for tab
pub fn vim_deactivate(tab: &Tab) {
    let Some(statusline) = with_state(tab, |st| st.vim_statusline.clone()) else { return };
    if let Some(s) = statusline {
        s.set_visible(false);
    }
    tagbar_set_vim(tab, null_mut(), null_mut());
    if tab_engine(tab).is_none() {
        return;
    }
    release_engine(tab);
    hide_cmdline(tab);
    if let Some(v) = tab_view(tab) {
        v.set_overwrite(false);
        filler_lines::set(&v, false);
        // Relative numbers are of this mode only
        if diff_gutter::relative(&v) == Relative::Yes && line_numbers(&v) {
            diff_gutter::set_line_numbers(&v, -1);
        }
        diff_gutter::set_relative(&v, Relative::No);
    }
}

/// The tab is being destroyed: its widgets may already be gone
pub fn vim_free(tab: &Tab) {
    if with_state(tab, |_| ()).is_none() {
        return;
    }
    if tab_engine(tab).is_some() {
        release_engine(tab);
    }
    with_state(tab, |st| {
        wild_free(st);
        st.vim_hist_prefix = None;
    });
}

/// Whether Vim mode takes keyval before the window's shortcuts
pub fn vim_claims_key(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    if tab_engine(tab).is_none() {
        return FALSE;
    }
    if state & gdk::GDK_CONTROL_MASK == 0 || state & (gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK) != 0 {
        return FALSE;
    }
    let k = keyval_to_lower(keyval);
    // Ctrl-R redoes, Ctrl-T indents in Insert (the window binds them otherwise)
    (k == key(gdk::GDK_KEY_r) || (k == key(gdk::GDK_KEY_t)
        && vim_is_inserting(tab) != FALSE)) as Gboolean
}

/// gdk_keyval_to_lower()
fn keyval_to_lower(keyval: c_uint) -> c_uint {
    // SAFETY: any key value
    unsafe { gdk::gdk_keyval_to_lower(keyval) }
}

fn set_ctrl_w(tab: &Tab, on: bool) {
    with_state(tab, |st| st.vim_ctrl_w = on as Gboolean);
}

/// Ctrl+W w / W / h / l...: focus another panel; Ctrl+W c: close the tab,
/// asking first when it has unsaved changes (nav_keys.rs)
fn handle_window_command(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    // Split view keys (Ctrl held or not): s / S split below, v to the
    // right, o keeps only this view, q quits it (like :q)
    if state & gdk::GDK_ALT_MASK == 0 {
        let k = keyval_to_lower(keyval);
        if k == key(gdk::GDK_KEY_s) || k == key(gdk::GDK_KEY_v) || k == key(gdk::GDK_KEY_o) || k == key(gdk::GDK_KEY_q) {
            set_ctrl_w(tab, false);
            set_echo(tab, "", false);
            if k == key(gdk::GDK_KEY_o) {
                only_view(tab);
            } else if k == key(gdk::GDK_KEY_q) {
                if let Err(err) = close_tab(tab, false) {
                    set_echo(tab, &String::from_utf8_lossy(&err), true);
                }
            } else {
                defer_split(tab, if k == key(gdk::GDK_KEY_v) { EDITOR_MOVE_RIGHT } else { EDITOR_MOVE_DOWN });
            }
            return TRUE;
        }
    }
    let mut next: c_int = nav_keys::PREFIX_NONE;
    let action = nav_keys::nav_keys_lookup(nav_keys::VIM, nav_keys::PREFIX_CTRL_W, keyval, state, Some(&mut next));
    if action == nav_keys::PENDING {
        return TRUE; // a modifier pressed alone
    }
    set_ctrl_w(tab, false);
    set_echo(tab, "", false);
    if action == nav_keys::PANEL_NEXT {
        if let Some(app) = tab.app.get() {
            app_emit(app, APP_EVENT_FOCUS_NEXT_PANEL);
        }
    } else if action == nav_keys::PANEL_PREV {
        if let Some(app) = tab.app.get() {
            app_emit(app, APP_EVENT_FOCUS_PREV_PANEL);
        }
    } else if action == nav_keys::TAB_CLOSE {
        defer_close(tab);
    }
    TRUE
}

/// Escape: a pending command (Ctrl-W, an operator...) is dropped; whether
/// there was one
pub fn vim_cancel_pending(tab: &Tab) -> Gboolean {
    let Some(mut had) = with_state(tab, |st| st.vim_ctrl_w != FALSE) else { return FALSE };
    set_ctrl_w(tab, false);
    if tab_engine(tab).is_some_and(|e| engine::cancel_pending(&e)) {
        had = true;
    }
    if had {
        set_echo(tab, "", false);
    }
    had as Gboolean
}

/// Normal mode, no command being typed, no question of :s///c
fn engine_idle(e: &VimEngine) -> bool {
    engine::mode(e) == VIM_MODE_NORMAL && !engine::confirm_pending(e) && engine::pending_keys(e).is_empty()
}

/// A key pressed in tab's view, in Vim mode: whether the engine took it
pub fn vim_handle_key(tab: &Tab, keyval: c_uint, state: c_uint) -> Gboolean {
    let Some(e) = tab_engine(tab) else { return FALSE };
    if with_state(tab, |st| st.vim_ctrl_w != FALSE).unwrap_or(false) {
        return handle_window_command(tab, keyval, state);
    }
    if vim_is_inserting(tab) != FALSE
       && state & gdk::GDK_CONTROL_MASK != 0
       && state & (gdk::GDK_SHIFT_MASK | gdk::GDK_ALT_MASK) == 0
       && keyval == key(gdk::GDK_KEY_space)
    {
        let Some(app) = tab.app.get() else { return FALSE };
        code_complete_trigger(app, tab);
        return TRUE;
    }
    let k = vim_key_from_gdk(keyval, state);
    if k == 0 {
        return FALSE;
    }
    if k == ctrl(b'w') && engine_idle(&e) {
        set_ctrl_w(tab, true);
        set_echo(tab, "^W", false);
        return TRUE;
    }
    if with_state(tab, |st| st.vim_echo_sticky != FALSE).unwrap_or(false) {
        set_echo(tab, "", false); // a listing (:reg) goes away
    }
    let handled = engine::feed(&e, k);
    if vim_is_inserting(tab) == FALSE {
        code_complete_hide(tab);
    }
    handled as Gboolean
}

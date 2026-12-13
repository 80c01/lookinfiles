//! The terminal panel with VTE (or the built-in terminal): its panes, tabs
//! and workspaces (src/terminal/terminal.h, terminal_private.h); a part of
//! terminal.rs.

use crate::core::app_events::{app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED,
                              APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::remote_path::remote_path_locate;
use crate::core::ssh_session::ssh_session_argv;
use crate::editor::editor_notebooks::editor_remove_page;
use crate::explorer::remote_store::{remote_find_by_id, remote_get_active_machine, remote_machine_target};
use crate::gettext::tr_static;
use crate::theme::fonts::{fonts_family, fonts_size};
use crate::theme::palette::palette_color;
use crate::widgets::add_button::add_button_new;
use crate::widgets::focus_route::focus_route_step_tab;
use crate::widgets::panels::{update_active_panel_highlight, wire_paned_controllers};
use crate::widgets::tab_drop::{tab_drop_attach, tab_drop_set_accept};
use gtk4::ffi as gtk;
use gtk4::gdk::ffi as gdk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use gtk4::pango::ffi as pango;
use std::cell::Cell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::{null, null_mut};

type Widget = gtk::GtkWidget;
type Notebook = gtk::GtkNotebook;
type Gboolean = gffi::gboolean;
type CPtrArray = gffi::GPtrArray;
const TRUE: Gboolean = 1;
const FALSE: Gboolean = 0;

/// VteTerminal (VTE's, or term_widget's)
#[repr(C)]
pub struct VteTerminal {
    _private: [u8; 0],
}

type SpawnCallback = unsafe extern "C" fn(*mut VteTerminal, gffi::GPid, *mut gffi::GError, *mut c_void);

extern "C" {
    fn vte_terminal_get_type() -> gffi::GType;
    fn vte_terminal_new() -> *mut Widget;
    #[allow(clippy::too_many_arguments)]
    fn vte_terminal_spawn_async(term: *mut VteTerminal, pty_flags: c_int, working_directory: *const c_char,
                                argv: *mut *mut c_char, envv: *mut *mut c_char, spawn_flags: gffi::GSpawnFlags,
                                child_setup: *const c_void, child_setup_data: *mut c_void,
                                child_setup_data_destroy: *const c_void, timeout: c_int, cancellable: *mut c_void,
                                callback: Option<SpawnCallback>, user_data: *mut c_void);
    fn vte_terminal_set_colors(term: *mut VteTerminal, fg: *const gdk::GdkRGBA, bg: *const gdk::GdkRGBA,
                               palette: *const gdk::GdkRGBA, size: usize);
    fn vte_terminal_set_color_cursor(term: *mut VteTerminal, color: *const gdk::GdkRGBA);
    fn vte_terminal_set_color_highlight(term: *mut VteTerminal, color: *const gdk::GdkRGBA);
    fn vte_terminal_set_font(term: *mut VteTerminal, font: *const pango::PangoFontDescription);
    fn vte_terminal_copy_clipboard_format(term: *mut VteTerminal, format: c_int);
    fn vte_terminal_paste_clipboard(term: *mut VteTerminal);
    fn vte_terminal_feed(term: *mut VteTerminal, data: *const c_char, length: isize);
    fn vte_terminal_feed_child(term: *mut VteTerminal, text: *const c_char, length: isize);
    #[cfg(have_builtin_term)]
    fn vte_terminal_get_termprop_string_by_id(term: *mut VteTerminal, prop: c_int, size: *mut usize) -> *const c_char;
}

const VTE_PTY_DEFAULT: c_int = 0;
const VTE_FORMAT_TEXT: c_int = 1;
/// VTE_PROPERTY_ID_XTERM_TITLE: 2 in VTE, 1 in the built-in terminal
#[cfg(not(have_builtin_term))]
const VTE_PROPERTY_ID_XTERM_TITLE: c_int = 2;
#[cfg(have_builtin_term)]
const VTE_PROPERTY_ID_XTERM_TITLE: c_int = 1;

type TermpropString = unsafe extern "C" fn(*mut VteTerminal, c_int, *mut usize) -> *const c_char;

/// vte_terminal_get_termprop_string_by_id(), of VTE 0.78 (the C used it when
/// built with 0.78 or later: VTE_CHECK_VERSION), looked up in the VTE the
/// program runs with; the built-in terminal always has it. None before 0.78:
/// the tabs keep "Terminal".
fn termprop_string() -> Option<TermpropString> {
    #[cfg(have_builtin_term)]
    {
        Some(vte_terminal_get_termprop_string_by_id)
    }
    #[cfg(not(have_builtin_term))]
    {
        thread_local!(static FOUND: Cell<Option<Option<TermpropString>>> = const { Cell::new(None) });
        FOUND.with(|f| {
            if f.get().is_none() {
                // SAFETY: a symbol of the process, of that type when present
                let p = unsafe { libc::dlsym(libc::RTLD_DEFAULT, c"vte_terminal_get_termprop_string_by_id".as_ptr()) };
                f.set(Some(if p.is_null() {
                    None
                } else {
                    // SAFETY: the function of vteterminal.h
                    Some(unsafe { std::mem::transmute::<*mut c_void, TermpropString>(p) })
                }));
            }
            f.get().flatten()
        })
    }
}

// Group name of the terminal notebooks (TERM_TABS_GROUP)
const TERM_TABS_GROUP: &CStr = c"term-tabs";

// PaneZone
const PANE_ZONE_CENTER: c_int = 0;
const PANE_ZONE_LEFT: c_int = 1;
const PANE_ZONE_RIGHT: c_int = 2;
const PANE_ZONE_BOTTOM: c_int = 4;

// AppEvent

// PaletteRole and FontRole
use crate::theme::palette::{PAL_ANSI_BLACK, PAL_BG_TERMINAL, PAL_EDITOR_SELECTION, PAL_TERM_CURSOR, PAL_TERM_FG};
const FONT_CODE: c_int = 1;

/// The terminal panel: a stack with one box of panes per workspace
struct Terminal {
    stack: *mut Widget,
}

/// Terminals of one workspace (VirtualLayout.term), private to this file
struct TermWorkspace {
    box_: *mut Widget,            // root of its panes, a child of the stack
    last_focused: *mut Widget,    // last focused terminal pane, for splitting; NULL if none
    preview_tabs: *mut CPtrArray, // its terminal tabs of the preview notebook while hidden (owned refs)
}

unsafe fn ws_term(ws: *const VirtualLayout) -> *mut TermWorkspace {
    (*ws).term as *mut TermWorkspace
}

unsafe fn cur_term(app: *mut AppData) -> *mut TermWorkspace {
    if (*app).current_ws < 0 || (*app).current_ws >= (*app).num_workspaces {
        return null_mut();
    }
    ws_term(&(&(*app).workspaces)[(*app).current_ws as usize])
}

/// Box of the shown workspace's panes, NULL before its first workspace
unsafe fn cur_box(app: *mut AppData) -> *mut Widget {
    let t = cur_term(app);
    if t.is_null() {
        null_mut()
    } else {
        (*t).box_
    }
}

/// Box of the shown workspace's panes, NULL before its first workspace
#[no_mangle]
pub unsafe extern "C" fn term_current_box(app: *mut AppData) -> *mut Widget {
    cur_box(app)
}

unsafe fn cur_focus(app: *mut AppData) -> *mut Widget {
    let t = cur_term(app);
    if t.is_null() {
        null_mut()
    } else {
        (*t).last_focused
    }
}

unsafe fn set_focus(app: *mut AppData, vte: *mut Widget) {
    let t = cur_term(app);
    if !t.is_null() {
        (*t).last_focused = vte;
    }
}

unsafe fn term_stack(app: *mut AppData) -> *mut Widget {
    let t = (*app).terminal as *mut Terminal;
    if t.is_null() {
        null_mut()
    } else {
        (*t).stack
    }
}

unsafe fn is_a(w: *mut Widget, t: gffi::GType) -> bool {
    !w.is_null() && gobject::g_type_check_instance_is_a(w.cast(), t) != 0
}

unsafe fn is_vte(w: *mut Widget) -> bool {
    is_a(w, vte_terminal_get_type())
}

unsafe fn index(a: *mut CPtrArray, i: c_uint) -> *mut Widget {
    *(*a).pdata.add(i as usize) as *mut Widget
}

unsafe fn connect(object: *mut c_void, signal: &CStr, handler: *const (), data: *mut c_void, after: bool) {
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(handler);
    gobject::g_signal_connect_data(object.cast(), signal.as_ptr(), Some(handler), data, None,
                                   if after { gobject::G_CONNECT_AFTER } else { 0 });
}

/// Terminal colours from the palette (text, background, cursor, selection
/// and the 16 ANSI colours: normal row then bright row) and the code font
unsafe fn parse_role(rgba: *mut gdk::GdkRGBA, role: usize) {
    gdk::gdk_rgba_parse(rgba, palette_color(role as c_int));
}

unsafe fn apply_terminal_theme(term: *mut VteTerminal) {
    let mut fg: gdk::GdkRGBA = std::mem::zeroed();
    let mut bg: gdk::GdkRGBA = std::mem::zeroed();
    let mut ansi: [gdk::GdkRGBA; 16] = std::mem::zeroed();
    parse_role(&mut fg, PAL_TERM_FG);
    parse_role(&mut bg, PAL_BG_TERMINAL);
    for (i, c) in ansi.iter_mut().enumerate() {
        parse_role(c, PAL_ANSI_BLACK + i);
    }
    vte_terminal_set_colors(term, &fg, &bg, ansi.as_ptr(), 16);

    let mut cursor: gdk::GdkRGBA = std::mem::zeroed();
    let mut selection: gdk::GdkRGBA = std::mem::zeroed();
    parse_role(&mut cursor, PAL_TERM_CURSOR);
    vte_terminal_set_color_cursor(term, &cursor);
    parse_role(&mut selection, PAL_EDITOR_SELECTION);
    vte_terminal_set_color_highlight(term, &selection);

    // The code font, like file contents in the preview and editors
    let font = pango::pango_font_description_new();
    pango::pango_font_description_set_family(font, fonts_family(FONT_CODE));
    pango::pango_font_description_set_absolute_size(font, (fonts_size(FONT_CODE) * pango::PANGO_SCALE) as f64);
    vte_terminal_set_font(term, font);
    pango::pango_font_description_free(font);
}

thread_local! {
    /// Every terminal (weak references), recoloured on theme changes
    static ALL_TERMINALS: Cell<*mut CPtrArray> = const { Cell::new(null_mut()) };
    /// The program terminal_open_command() runs in place of the shell, for
    /// the terminal it opens
    static PENDING_ARGV: Cell<*mut *mut c_char> = const { Cell::new(null_mut()) };
    /// The machine terminal_open_remote() opens a shell on, in place of the
    /// workspace's one, for the terminal it opens
    static PENDING_REMOTE_ID: Cell<*mut c_char> = const { Cell::new(null_mut()) };
    static CLOSE_IF_EMPTY_ID: Cell<c_uint> = const { Cell::new(0) };
}

unsafe extern "C" fn on_terminal_finalized(data: *mut c_void, where_: *mut gobject::GObject) {
    let app = data as *mut AppData;
    let all = ALL_TERMINALS.get();
    if !all.is_null() {
        gffi::g_ptr_array_remove_fast(all, where_.cast());
    }
    // No pointer to a closed terminal may stay behind
    terminal_forget(app, where_.cast());
}

/// Colours and font of every terminal again, after a theme change
#[no_mangle]
pub unsafe extern "C" fn terminal_refresh_theme() {
    let all = ALL_TERMINALS.get();
    let mut i = 0;
    while !all.is_null() && i < (*all).len {
        apply_terminal_theme(index(all, i).cast());
        i += 1;
    }
}

// Async spawn callback: report failures. VTE already watches the child (and
// hangs it up when the terminal was closed meanwhile: term is then NULL); the
// error belongs to VTE.
const TYPED_KEY: &CStr = c"lookin-term-typed"; // text to type once the shell runs
const SPAWNED_KEY: &CStr = c"lookin-term-spawned"; // the shell was started
const REMOTE_LABEL_KEY: &CStr = c"lookin-term-remote"; // remote machine label, NULL if local
const EXITED_KEY: &CStr = c"lookin-term-exited"; // failed terminal kept open until Enter

unsafe fn get_data(object: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(object.cast(), key.as_ptr())
}

unsafe fn set_data(object: *mut c_void, key: &CStr, value: *mut c_void) {
    gobject::g_object_set_data(object.cast(), key.as_ptr(), value);
}

#[cfg(have_libssh)]
unsafe fn trace(text: *mut c_char) {
    use crate::core::ssh_trace::{ssh_trace_enabled, ssh_trace_text};
    if ssh_trace_enabled() != 0 {
        ssh_trace_text(text);
    }
    gffi::g_free(text.cast());
}

/// "\r\n[ Press Enter to close ]\r\n" on term; it closes on Enter now
unsafe fn feed_close_hint(term: *mut VteTerminal) {
    let hint = gffi::g_strdup_printf(c"\r\n[ %s ]\r\n".as_ptr(), tr_static("Press Enter to close"));
    vte_terminal_feed(term, hint, -1);
    gffi::g_free(hint.cast());
    set_data(term.cast(), EXITED_KEY, 1 as *mut c_void);
}

unsafe extern "C" fn on_spawn_result(term: *mut VteTerminal, _pid: gffi::GPid, error: *mut gffi::GError, data: *mut c_void) {
    let app = data as *mut AppData;
    if !error.is_null() {
        gffi::g_printerr(c"[ Cannot start terminal shell: %s ]\n".as_ptr(), (*error).message);
        #[cfg(have_libssh)]
        trace(gffi::g_strdup_printf(c"terminal: spawn failed: %s".as_ptr(), (*error).message));
        if !app.is_null() {
            let notice = gffi::g_strdup_printf(tr_static("Cannot start terminal: %s"), (*error).message);
            app_notice(app, notice, FALSE);
            gffi::g_free(notice.cast());
        }
        if !term.is_null() {
            #[cfg(not(have_builtin_term))]
            {
                let line = gffi::g_strdup_printf(c"[ %s ]\r\n".as_ptr(), (*error).message);
                vte_terminal_feed(term, line, -1);
                gffi::g_free(line.cast());
            }
            feed_close_hint(term);
        }
        return;
    }
    if term.is_null() {
        return;
    }
    // VTE gives the terminal its pty only now: text fed before is dropped
    set_data(term.cast(), SPAWNED_KEY, 1 as *mut c_void);
    let typed = get_data(term.cast(), TYPED_KEY) as *const c_char;
    if !typed.is_null() {
        vte_terminal_feed_child(term, typed, -1);
        set_data(term.cast(), TYPED_KEY, null_mut());
    }
}

/// The shell to run: $SHELL, else bash (on Windows a Windows program:
/// $SHELL when it is one, else PowerShell 7, Windows PowerShell, then
/// %COMSPEC%, cmd.exe). Caller frees.
unsafe fn user_shell() -> *mut c_char {
    let shell = gffi::g_getenv(c"SHELL".as_ptr());
    #[cfg(windows)]
    {
        let mut found = if !shell.is_null() && *shell != 0 { gffi::g_find_program_in_path(shell) } else { null_mut() };
        let fallbacks = [c"pwsh.exe".as_ptr(), c"powershell.exe".as_ptr(), gffi::g_getenv(c"COMSPEC".as_ptr()),
                         c"cmd.exe".as_ptr()];
        for f in fallbacks {
            if found.is_null() && !f.is_null() {
                found = gffi::g_find_program_in_path(f);
            }
        }
        if found.is_null() {
            gffi::g_strdup(c"cmd.exe".as_ptr())
        } else {
            found
        }
    }
    #[cfg(not(windows))]
    {
        gffi::g_strdup(if !shell.is_null() && *shell != 0 { shell } else { c"/bin/bash".as_ptr() })
    }
}

/// A remote folder ("~/a b", "/mnt/x") for a remote shell's cd: quoted, the
/// leading "~" left out of the quotes so that the shell expands it. Caller frees.
unsafe fn remote_shell_dir(dir: *const c_char) -> *mut c_char {
    if CStr::from_ptr(dir).to_bytes().starts_with(b"~/") {
        let q = gffi::g_shell_quote(dir.add(2));
        let out = gffi::g_strconcat(c"~/".as_ptr(), q, null::<c_char>());
        gffi::g_free(q.cast());
        return out;
    }
    gffi::g_shell_quote(dir)
}

pub(super) unsafe fn set_pending_argv(argv: *const *const c_char) {
    gffi::g_strfreev(PENDING_ARGV.get());
    PENDING_ARGV.set(if argv.is_null() { null_mut() } else { gffi::g_strdupv(argv as *mut *mut c_char) });
}

pub(super) unsafe fn set_pending_remote(id: *const c_char) {
    gffi::g_free(PENDING_REMOTE_ID.get().cast());
    PENDING_REMOTE_ID.set(gffi::g_strdup(id));
}

/// Shell in cwd (NULL: the explorer's directory), or ssh to the active remote
unsafe fn spawn_shell(app: *mut AppData, term: *mut VteTerminal, cwd: *const c_char) {
    let argv = PENDING_ARGV.replace(null_mut());
    if !argv.is_null() {
        vte_terminal_spawn_async(term, VTE_PTY_DEFAULT, if cwd.is_null() { gffi::g_get_home_dir() } else { cwd },
                                 argv, null_mut(), gffi::G_SPAWN_SEARCH_PATH, null(), null_mut(), null(), -1,
                                 null_mut(), Some(on_spawn_result), app.cast());
        gffi::g_strfreev(argv);
        return;
    }
    let pending = PENDING_REMOTE_ID.get();
    let rm = if !pending.is_null() { remote_find_by_id(app, pending) } else { remote_get_active_machine(app) };
    if !rm.is_null() && !(*rm).host.is_null() && *(*rm).host != 0 {
        // Never through the OpenSSH master (its blocking writes to a slow tty
        // would stall SFTP and commands); with a libssh link, ssh_session_argv
        // uses the loopback relay whose per-channel flow control avoids that.
        let t = remote_machine_target(rm);
        let args = ssh_session_argv(std::ptr::addr_of!(t).cast(), SSH_ARGV_TTY | SSH_ARGV_NO_MUX) as *mut CPtrArray;
        let label = if !(*rm).name.is_null() && *(*rm).name != 0 { (*rm).name } else { (*rm).host };
        gobject::g_object_set_data_full(term.cast(), REMOTE_LABEL_KEY.as_ptr(), gffi::g_strdup(label).cast(),
                                        Some(gffi::g_free));

        // In the folder asked for when it is on the machine (a disk of it:
        // remote_path_locate()), else in its remote directory
        let mut remote_dir: *mut c_char = null_mut();
        if !cwd.is_null() {
            remote_path_locate(app, cwd, null_mut(), &mut remote_dir, null_mut());
        }
        if remote_dir.is_null() && !(*rm).remote_path.is_null() {
            remote_dir = gffi::g_strdup((*rm).remote_path);
        }
        if !remote_dir.is_null() && *remote_dir != 0 && gffi::g_strcmp0(remote_dir, c"~".as_ptr()) != 0 {
            let quoted = remote_shell_dir(remote_dir);
            gffi::g_ptr_array_add(args, gffi::g_strdup_printf(c"cd %s 2>/dev/null; exec $SHELL -l".as_ptr(), quoted).cast());
            gffi::g_free(quoted.cast());
        }
        gffi::g_free(remote_dir.cast());
        #[cfg(have_libssh)]
        if (*args).len > 0 && !(*(*args).pdata).is_null() {
            let prog = gffi::g_path_get_basename(*(*args).pdata as *const c_char);
            trace(gffi::g_strdup_printf(c"terminal: spawn remote=%s via=%s".as_ptr(), label, prog));
            gffi::g_free(prog.cast());
        }
        gffi::g_ptr_array_add(args, null_mut());

        vte_terminal_spawn_async(term, VTE_PTY_DEFAULT, null(), (*args).pdata as *mut *mut c_char, null_mut(),
                                 gffi::G_SPAWN_SEARCH_PATH, null(), null_mut(), null(), -1, null_mut(),
                                 Some(on_spawn_result), app.cast());
        gffi::g_ptr_array_free(args, TRUE);
        return;
    }

    let shell = user_shell();
    let mut argv: [*mut c_char; 2] = [shell, null_mut()];
    vte_terminal_spawn_async(term, VTE_PTY_DEFAULT, if cwd.is_null() { (*app).base_dir } else { cwd },
                             argv.as_mut_ptr(), null_mut(), gffi::G_SPAWN_SEARCH_PATH, null(), null_mut(), null(), -1,
                             null_mut(), Some(on_spawn_result), app.cast());
    gffi::g_free(shell.cast());
}

// SshArgvFlags
const SSH_ARGV_TTY: c_int = 1;
const SSH_ARGV_NO_MUX: c_int = 4;

#[path = "terminal_panes.rs"]
mod panes;
pub use panes::*;

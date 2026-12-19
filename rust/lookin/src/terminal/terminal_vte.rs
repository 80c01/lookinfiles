//! The terminal panel with VTE (or the built-in terminal): its panes, tabs
//! and workspaces (terminal/terminal.rs, terminal.rs); a part of
//! terminal.rs.

use crate::core::app_events::{app_emit, app_layout_begin, app_notice, APP_EVENT_CHROME_CHANGED,
                              APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{AppData, VirtualLayout};
use crate::core::remote_path::remote_path_locate;
use crate::core::ssh_session::ssh_session_argv;
use crate::editor::editor_notebooks::editor_remove_page;
use crate::explorer::remote_store::{remote_find_by_id, remote_get_active_machine, remote_machine_target};
use crate::gettext::{tr, tr_static};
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

/// The terminal widget: VTE's (vte4), or the built-in one under the same API
#[cfg(have_builtin_term)]
use crate::terminal::term_widget::{Format, PtyFlags, Terminal as Term};
#[cfg(not(have_builtin_term))]
use vte4::{prelude::*, Format, PtyFlags, Terminal as Term};

use gtk4::glib::translate::{from_glib_borrow, Borrowed, IntoGlib};
#[cfg(have_builtin_term)]
use gtk4::prelude::*; // (in vte4's prelude)

/// The terminal w (a widget of the terminal's type), borrowed
unsafe fn term_of(w: *mut Widget) -> Borrowed<Term> {
    from_glib_borrow(w.cast())
}

/// The GType of the terminals
fn term_type() -> gffi::GType {
    Term::static_type().into_glib()
}

/// VTE_PROPERTY_ID_XTERM_TITLE of VTE
#[cfg(not(have_builtin_term))]
const VTE_PROPERTY_ID_XTERM_TITLE: c_int = 2;

#[cfg(not(have_builtin_term))]
type TermpropString = unsafe extern "C" fn(*mut vte4::ffi::VteTerminal, c_int, *mut usize) -> *const c_char;

/// vte_terminal_get_termprop_string_by_id(), of VTE 0.78 (the C used it when
/// built with 0.78 or later: VTE_CHECK_VERSION), looked up in the VTE the
/// program runs with. None before 0.78: the tabs keep "Terminal".
#[cfg(not(have_builtin_term))]
fn termprop_string() -> Option<TermpropString> {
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

/// The terminal tells its xterm title (VTE 0.78 or later; the built-in
/// terminal always does)
fn has_termprops() -> bool {
    #[cfg(have_builtin_term)]
    {
        true
    }
    #[cfg(not(have_builtin_term))]
    {
        termprop_string().is_some()
    }
}

/// The title the shell set, None without one
fn xterm_title(term: &Term) -> Option<Vec<u8>> {
    #[cfg(have_builtin_term)]
    {
        term.xterm_title()
    }
    #[cfg(not(have_builtin_term))]
    {
        let get = termprop_string()?;
        // SAFETY: a live terminal; the title is copied at once
        unsafe { crate::glib::cstr(get(gtk4::glib::translate::ToGlibPtr::to_glib_none(term).0, VTE_PROPERTY_ID_XTERM_TITLE, null_mut())).map(<[u8]>::to_vec) }
    }
}

// Group name of the terminal notebooks (TERM_TABS_GROUP)
use crate::terminal::terminal::TERM_TABS_GROUP;

// PaneZone
use crate::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_CENTER, PANE_ZONE_LEFT, PANE_ZONE_RIGHT};

// AppEvent

// PaletteRole and FontRole
use crate::theme::palette::{PAL_ANSI_BLACK, PAL_BG_TERMINAL, PAL_EDITOR_SELECTION, PAL_TERM_CURSOR, PAL_TERM_FG};
use crate::theme::fonts::FONT_CODE;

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
    is_a(w, term_type())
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
fn role_rgba(role: usize) -> gtk4::gdk::RGBA {
    // A colour that does not parse stays transparent black, as the C's zeroed GdkRGBA
    gtk4::gdk::RGBA::parse(palette_color(role as c_int).as_str())
        .unwrap_or(gtk4::gdk::RGBA::new(0.0, 0.0, 0.0, 0.0))
}

fn apply_terminal_theme(term: &Term) {
    let ansi: Vec<gtk4::gdk::RGBA> = (0..16).map(|i| role_rgba(PAL_ANSI_BLACK + i)).collect();
    let ansi: Vec<&gtk4::gdk::RGBA> = ansi.iter().collect();
    term.set_colors(Some(&role_rgba(PAL_TERM_FG)), Some(&role_rgba(PAL_BG_TERMINAL)), &ansi);
    term.set_color_cursor(Some(&role_rgba(PAL_TERM_CURSOR)));
    term.set_color_highlight(Some(&role_rgba(PAL_EDITOR_SELECTION)));

    // The code font, like file contents in the preview and editors
    let mut font = gtk4::pango::FontDescription::new();
    font.set_family(&fonts_family(FONT_CODE));
    font.set_absolute_size((fonts_size(FONT_CODE) * gtk4::pango::SCALE) as f64);
    term.set_font(Some(&font));
}

thread_local! {
    /// Every terminal (weak references), recoloured on theme changes
    static ALL_TERMINALS: Cell<*mut CPtrArray> = const { Cell::new(null_mut()) };
    /// The program terminal_open_command() runs in place of the shell, for
    /// the terminal it opens
    static PENDING_ARGV: Cell<Option<Vec<Vec<u8>>>> = const { Cell::new(None) };
    /// The machine terminal_open_remote() opens a shell on, in place of the
    /// workspace's one, for the terminal it opens
    static PENDING_REMOTE_ID: Cell<Option<std::ffi::CString>> = const { Cell::new(None) };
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
pub unsafe extern "C" fn terminal_refresh_theme() {
    let all = ALL_TERMINALS.get();
    let mut i = 0;
    while !all.is_null() && i < (*all).len {
        apply_terminal_theme(&term_of(index(all, i)));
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

use crate::gtk_glue::{get_data_ptr, set_data_full, set_data_ptr};

unsafe fn get_data(object: *mut c_void, key: &CStr) -> *mut c_void {
    gobject::g_object_get_data(object.cast(), key.as_ptr())
}

unsafe fn set_data(object: *mut c_void, key: &CStr, value: *mut c_void) {
    gobject::g_object_set_data(object.cast(), key.as_ptr(), value);
}

#[cfg(have_libssh)]
fn trace(text: &str) {
    use crate::core::ssh_trace::{ssh_trace_enabled, ssh_trace_text};
    // SAFETY: a C string
    unsafe {
        if ssh_trace_enabled() != 0 {
            ssh_trace_text(crate::glib::cstring(text.as_bytes()).as_ptr());
        }
    }
}

/// "\r\n[ Press Enter to close ]\r\n" on term; it closes on Enter now
fn feed_close_hint(term: &Term) {
    term.feed(format!("\r\n[ {} ]\r\n", tr("Press Enter to close").to_string_lossy()).as_bytes());
    set_data_ptr(term, EXITED_KEY, 1 as *mut c_void);
}

/// The end of a spawn: report a failure (term None: closed meanwhile)
unsafe fn on_spawn_result(app: *mut AppData, term: Option<&Term>, error: Option<&gtk4::glib::Error>) {
    if let Some(error) = error {
        gtk4::glib::g_printerr!("[ Cannot start terminal shell: {} ]\n", error.message());
        #[cfg(have_libssh)]
        trace(&format!("terminal: spawn failed: {}", error.message()));
        if !app.is_null() {
            let notice = crate::glib::printf_strs(&tr("Cannot start terminal: %s"), &[error.message().as_bytes()]);
            app_notice(app, crate::glib::cstring(&notice).as_ptr(), FALSE);
        }
        if let Some(term) = term {
            #[cfg(not(have_builtin_term))]
            term.feed(format!("[ {} ]\r\n", error.message()).as_bytes());
            feed_close_hint(term);
        }
        return;
    }
    let Some(term) = term else { return };
    // VTE gives the terminal its pty only now: text fed before is dropped
    set_data_ptr(term, SPAWNED_KEY, 1 as *mut c_void);
    let typed = get_data_ptr(term, TYPED_KEY) as *const c_char;
    if let Some(text) = crate::glib::cstr(typed) {
        term.feed_child(text);
        set_data_ptr(term, TYPED_KEY, null_mut());
    }
}

/// Run argv in term (in cwd, None: VTE's default), reported to on_spawn_result()
unsafe fn spawn_in(app: *mut AppData, term: &Term, cwd: Option<&[u8]>, argv: &[Vec<u8>]) {
    let cwd = cwd.map(|c| String::from_utf8_lossy(c).into_owned());
    let argv: Vec<String> = argv.iter().map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let weak = term.downgrade();
    crate::gtk_glue::adopt();
    term.spawn_async(PtyFlags::DEFAULT, cwd.as_deref(), &argv, &[], gtk4::glib::SpawnFlags::SEARCH_PATH, || {}, -1,
                     gtk4::gio::Cancellable::NONE, move |result| {
                         // SAFETY: the application outlives its terminals' spawns
                         unsafe { on_spawn_result(app, weak.upgrade().as_ref(), result.err().as_ref()) }
                     });
}

/// The shell to run: $SHELL, else bash (on Windows a Windows program:
/// $SHELL when it is one, else PowerShell 7, Windows PowerShell, then
/// %COMSPEC%, cmd.exe)
fn user_shell() -> Vec<u8> {
    let shell = std::env::var_os("SHELL").filter(|s| !s.is_empty());
    #[cfg(windows)]
    {
        let found = shell
            .and_then(gtk4::glib::find_program_in_path)
            .or_else(|| gtk4::glib::find_program_in_path("pwsh.exe"))
            .or_else(|| gtk4::glib::find_program_in_path("powershell.exe"))
            .or_else(|| std::env::var_os("COMSPEC").and_then(gtk4::glib::find_program_in_path))
            .or_else(|| gtk4::glib::find_program_in_path("cmd.exe"));
        match found {
            Some(p) => crate::glib::path_bytes(&p).into_owned(),
            None => b"cmd.exe".to_vec(),
        }
    }
    #[cfg(not(windows))]
    {
        match shell {
            Some(s) => crate::glib::path_bytes(std::path::Path::new(&s)).into_owned(),
            None => b"/bin/bash".to_vec(),
        }
    }
}

/// A remote folder ("~/a b", "/mnt/x") for a remote shell's cd: quoted, the
/// leading "~" left out of the quotes so that the shell expands it
fn remote_shell_dir(dir: &[u8]) -> Vec<u8> {
    let quote = |d: &[u8]| crate::glib::path_bytes(std::path::Path::new(&gtk4::glib::shell_quote(crate::glib::path_from_bytes(d)))).into_owned();
    match dir.strip_prefix(b"~/") {
        Some(rest) => [b"~/".as_slice(), &quote(rest)].concat(),
        None => quote(dir),
    }
}

pub(super) unsafe fn set_pending_argv(argv: *const *const c_char) {
    PENDING_ARGV.set((!argv.is_null()).then(|| crate::glib::strv_items(argv as *const *mut c_char)));
}

pub(super) unsafe fn set_pending_remote(id: *const c_char) {
    PENDING_REMOTE_ID.set(crate::glib::cstr(id).map(crate::glib::cstring));
}

/// Shell in cwd (NULL: the explorer's directory), or ssh to the active remote
unsafe fn spawn_shell(app: *mut AppData, term: &Term, cwd: *const c_char) {
    if let Some(argv) = PENDING_ARGV.take() {
        let home = crate::glib::path_bytes(&gtk4::glib::home_dir()).into_owned();
        spawn_in(app, term, Some(crate::glib::cstr(cwd).unwrap_or(&home)), &argv);
        return;
    }
    let pending = PENDING_REMOTE_ID.take();
    let rm = match &pending {
        Some(id) => remote_find_by_id(app, id.as_ptr()),
        None => remote_get_active_machine(app),
    };
    PENDING_REMOTE_ID.set(pending);
    if !rm.is_null() && !(*rm).host.is_null() && *(*rm).host != 0 {
        // Never through the OpenSSH master (its blocking writes to a slow tty
        // would stall SFTP and commands); with a libssh link, ssh_session_argv
        // uses the loopback relay whose per-channel flow control avoids that.
        let t = remote_machine_target(rm);
        let args = ssh_session_argv(std::ptr::addr_of!(t).cast(), SSH_ARGV_TTY | SSH_ARGV_NO_MUX) as *mut CPtrArray;
        let mut argv: Vec<Vec<u8>> =
            (0..(*args).len).map(|i| crate::glib::cstr(index(args, i) as *const c_char).unwrap_or_default().to_vec()).collect();
        gffi::g_ptr_array_free(args, TRUE);
        let label = if !(*rm).name.is_null() && *(*rm).name != 0 { (*rm).name } else { (*rm).host };
        set_data_full(term, REMOTE_LABEL_KEY, gffi::g_strdup(label).cast(), Some(gffi::g_free));

        // In the folder asked for when it is on the machine (a disk of it:
        // remote_path_locate()), else in its remote directory
        let mut remote_dir: *mut c_char = null_mut();
        if !cwd.is_null() {
            remote_path_locate(app, cwd, null_mut(), &mut remote_dir, null_mut());
        }
        let remote_dir = crate::glib::take(remote_dir).or_else(|| crate::glib::cstr((*rm).remote_path).map(<[u8]>::to_vec));
        if let Some(dir) = remote_dir.filter(|d| !d.is_empty() && d != b"~") {
            argv.push([b"cd ".as_slice(), &remote_shell_dir(&dir), b" 2>/dev/null; exec $SHELL -l"].concat());
        }
        #[cfg(have_libssh)]
        if let Some(prog) = argv.first() {
            let label = crate::glib::cstr(label).unwrap_or_default();
            trace(&format!("terminal: spawn remote={} via={}", String::from_utf8_lossy(label),
                           String::from_utf8_lossy(crate::glib::basename(prog))));
        }
        spawn_in(app, term, None, &argv);
        return;
    }

    let dir = if cwd.is_null() { (*app).base_dir } else { cwd };
    spawn_in(app, term, crate::glib::cstr(dir), &[user_shell()]);
}

// SshArgvFlags
use crate::core::ssh_session::{SSH_ARGV_NO_MUX, SSH_ARGV_TTY};

#[path = "terminal_panes.rs"]
mod panes;
pub use panes::*;

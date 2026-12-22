//! The terminal panel with VTE (or the built-in terminal): its panes, tabs
//! and workspaces (terminal/terminal.rs, terminal.rs); a part of
//! terminal.rs.

use crate::core::app_events::{emit, layout_begin, notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_CHANGED,
                              APP_EVENT_LAYOUT_REBUILT};
use crate::core::app_types::{App, app_static, AppData, VirtualLayout};
use crate::core::remote_path;
use crate::core::ssh_session::{ssh_session_argv, SSH_ARGV_NO_MUX, SSH_ARGV_TTY};
use crate::editor::editor_notebooks::editor_remove_page;
use crate::explorer::remote_store::{active_machine, machine_copy};
use crate::gettext::tr;
use crate::glib::{cstr, cstring, strdup, Gboolean, TRUE};
use crate::gtk_glue::{adopt, borrow_c, get_data_ptr, set_data_full, set_data_ptr, to_c};
use crate::terminal::terminal::TERM_TABS_GROUP;
use crate::theme::fonts::{fonts_family, fonts_size, FONT_CODE};
use crate::theme::palette::{palette_color, PAL_ANSI_BLACK, PAL_BG_TERMINAL, PAL_EDITOR_SELECTION, PAL_TERM_CURSOR, PAL_TERM_FG};
use crate::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_CENTER, PANE_ZONE_LEFT, PANE_ZONE_RIGHT};
use crate::widgets::panels::update_active_panel_highlight;
use crate::widgets::tab_drop;
use std::rc::Rc;
use gtk4::glib::translate::{from_glib_borrow, Borrowed};
use gtk4::glib::WeakRef;
use gtk4::{gdk, glib, Notebook, Widget};
#[cfg(not(have_builtin_term))]
use std::cell::Cell;
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_uint, c_void, CStr};
use std::ptr::null_mut;

/// The terminal widget: VTE's (vte4), or the built-in one under the same API
#[cfg(have_builtin_term)]
use crate::terminal::term_widget::{Format, PtyFlags, Terminal as Term};
#[cfg(not(have_builtin_term))]
use vte4::{prelude::*, Format, PtyFlags, Terminal as Term};
#[cfg(have_builtin_term)]
use gtk4::prelude::*; // (in vte4's prelude)

type CWidget = gtk4::ffi::GtkWidget;
type CNotebook = gtk4::ffi::GtkNotebook;

/// w is a terminal
fn is_term(w: &Widget) -> bool {
    w.is::<Term>()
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

/// The widget at p, borrowed (None for NULL)
///
/// # Safety
/// `p` is NULL or a live widget.
unsafe fn widget(p: *mut CWidget) -> Option<Borrowed<Widget>> {
    (!p.is_null()).then(|| borrow_c(p))
}

/// The application's data, read (None for NULL; AppData stays raw until
/// step 6)
fn app_ref<'a>(app: *mut AppData) -> Option<&'a AppData> {
    // SAFETY: NULL or the application's data, which outlives its widgets
    unsafe { app.as_ref() }
}

/// A widget field of the application (app_ref()), None for NULL
fn app_widget(p: *mut CWidget) -> Option<Widget> {
    // SAFETY: a widget field of the application: NULL or a live widget
    unsafe { widget(p).map(|w| w.clone()) }
}

/// The raw pointer of a widget, for C-shaped callers (no reference)
fn raw<W: IsA<Widget>>(w: &W) -> *mut CWidget {
    w.upcast_ref::<Widget>().as_ptr()
}

/// The terminal panel: a stack with one box of panes per workspace (in
/// the AppData Ext, terminal_init_in() to terminal_free())
#[derive(Default)]
struct Terminal {
    stack: Option<gtk4::Stack>,
}

/// Terminals of one workspace (in its Ext, terminal_workspace_init() to its
/// removal), private to this file
#[derive(Default)]
struct TermWorkspace {
    /// root of its panes, a child of the stack
    box_: Option<gtk4::Box>,
    /// last focused terminal pane, for splitting
    last_focused: WeakRef<Widget>,
    /// its terminal tabs of the preview notebook while hidden, with their labels
    preview_tabs: Option<Vec<(Widget, Widget)>>,
}

type TermWs = Rc<RefCell<TermWorkspace>>;

/// The terminals of a workspace (NULL or a workspace of the application),
/// never borrowed across a GTK call
fn ws_term(ws: *const VirtualLayout) -> Option<TermWs> {
    // SAFETY: NULL or a workspace of the application (raw until step 6)
    unsafe { ws.as_ref() }.and_then(|w| w.ext.get::<RefCell<TermWorkspace>>())
}

/// The workspaces of the application in use
fn workspaces<'a>(app: App) -> &'a [VirtualLayout] {
    app_ref(app.as_raw()).map_or(&[], |a| &a.workspaces[..(a.num_workspaces.get().max(0) as usize).min(a.workspaces.len())])
}

/// The shown workspace
fn cur_ws<'a>(app: App) -> Option<&'a VirtualLayout> {
    let a = app_ref(app.as_raw())?;
    usize::try_from(a.current_ws.get()).ok().and_then(|i| workspaces(app).get(i))
}

fn cur_term(app: App) -> Option<TermWs> {
    ws_term(cur_ws(app)?)
}

/// Box of the shown workspace's panes, None before its first workspace
pub(crate) fn cur_box(app: *mut AppData) -> Option<gtk4::Box> {
    if app.is_null() {
        return None;
    }
    cur_term(app_static(app)).and_then(|t| t.borrow().box_.clone())
}

/// Box of the shown workspace's panes, NULL before its first workspace (app
/// the application's data)
pub fn term_current_box(app: *mut AppData) -> *mut CWidget {
    cur_box(app).map_or(null_mut(), |b| raw(&b))
}

fn cur_focus(app: App) -> Option<Widget> {
    cur_term(app).and_then(|t| t.borrow().last_focused.upgrade())
}

fn set_focus(app: App, vte: &Widget) {
    if let Some(t) = cur_term(app) {
        t.borrow().last_focused.set(Some(vte));
    }
}

fn term_stack(app: *mut AppData) -> Option<gtk4::Stack> {
    if app.is_null() {
        return None;
    }
    app_static(app).ext.get::<RefCell<Terminal>>().and_then(|t| t.borrow().stack.clone())
}

/// Terminal colours from the palette (text, background, cursor, selection
/// and the 16 ANSI colours: normal row then bright row) and the code font
fn role_rgba(role: usize) -> gdk::RGBA {
    // A colour that does not parse stays transparent black, as the C's zeroed GdkRGBA
    gdk::RGBA::parse(palette_color(role as c_int).as_str()).unwrap_or(gdk::RGBA::new(0.0, 0.0, 0.0, 0.0))
}

fn apply_terminal_theme(term: &Term) {
    let ansi: Vec<gdk::RGBA> = (0..16).map(|i| role_rgba(PAL_ANSI_BLACK + i)).collect();
    let ansi: Vec<&gdk::RGBA> = ansi.iter().collect();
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
    static ALL_TERMINALS: RefCell<Vec<WeakRef<Term>>> = const { RefCell::new(Vec::new()) };
    /// The program terminal_open_command() runs in place of the shell, for
    /// the terminal it opens
    static PENDING_ARGV: RefCell<Option<Vec<Vec<u8>>>> = const { RefCell::new(None) };
    /// The machine terminal_open_remote() opens a shell on, in place of the
    /// workspace's one, for the terminal it opens
    static PENDING_REMOTE_ID: RefCell<Option<std::ffi::CString>> = const { RefCell::new(None) };
    /// The idle of on_term_page_removed() while it is pending: it holds the
    /// app, removed by terminal_free()
    static CLOSE_IF_EMPTY_PENDING: RefCell<Option<gtk4::glib::SourceId>> = const { RefCell::new(None) };
}

/// Colours and font of every terminal again, after a theme change
pub fn terminal_refresh_theme() {
    let all: Vec<Term> = ALL_TERMINALS.with_borrow_mut(|all| {
        all.retain(|w| w.upgrade().is_some());
        all.iter().filter_map(WeakRef::upgrade).collect()
    });
    for t in &all {
        apply_terminal_theme(t);
    }
}

// Async spawn callback: report failures. VTE already watches the child (and
// hangs it up when the terminal was closed meanwhile: term is then NULL); the
// error belongs to VTE.
const TYPED_KEY: &CStr = c"lookin-term-typed"; // text to type once the shell runs
const SPAWNED_KEY: &CStr = c"lookin-term-spawned"; // the shell was started
const REMOTE_LABEL_KEY: &CStr = c"lookin-term-remote"; // remote machine label, NULL if local
const EXITED_KEY: &CStr = c"lookin-term-exited"; // failed terminal kept open until Enter

/// A string of the object, as C reads it (g_object_get_data(): a C string)
fn set_data_string<O: IsA<glib::Object>>(object: &O, key: &CStr, text: Option<&[u8]>) {
    match text {
        Some(t) => set_data_full(object, key, strdup(t).cast(), Some(glib::ffi::g_free)),
        None => set_data_ptr(object, key, null_mut()),
    }
}

/// The string of set_data_string()
fn data_string<O: IsA<glib::Object>>(object: &O, key: &CStr) -> Option<Vec<u8>> {
    // SAFETY: NULL or a C string of set_data_string(), copied at once
    unsafe { cstr(get_data_ptr(object, key) as *const c_char).map(<[u8]>::to_vec) }
}

fn has_data<O: IsA<glib::Object>>(object: &O, key: &CStr) -> bool {
    !get_data_ptr(object, key).is_null()
}

#[cfg(have_libssh)]
fn trace(text: &str) {
    crate::core::ssh_trace::ssh_trace_bytes(text.as_bytes());
}

/// "\r\n[ Press Enter to close ]\r\n" on term; it closes on Enter now
fn feed_close_hint(term: &Term) {
    term.feed(format!("\r\n[ {} ]\r\n", tr("Press Enter to close").to_string_lossy()).as_bytes());
    set_data_ptr(term, EXITED_KEY, 1 as *mut c_void);
}

/// The end of a spawn: report a failure (term None: closed meanwhile; app
/// NULL or the application's data)
fn on_spawn_result(app: *mut AppData, term: Option<&Term>, error: Option<&glib::Error>) {
    if let Some(error) = error {
        glib::g_printerr!("[ Cannot start terminal shell: {} ]\n", error.message());
        #[cfg(have_libssh)]
        trace(&format!("terminal: spawn failed: {}", error.message()));
        if !app.is_null() {
            let text = crate::glib::printf_strs(&tr("Cannot start terminal: %s"), &[error.message().as_bytes()]);
            notice(app_static(app), Some(&text), false);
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
    if let Some(text) = data_string(term, TYPED_KEY) {
        term.feed_child(&text);
        set_data_ptr(term, TYPED_KEY, null_mut());
    }
}

/// Run argv in term (in cwd, None: VTE's default), reported to
/// on_spawn_result() (app NULL or the application's data)
fn spawn_in(app: App, term: &Term, cwd: Option<&[u8]>, argv: &[Vec<u8>]) {
    let cwd = cwd.map(|c| String::from_utf8_lossy(c).into_owned());
    let argv: Vec<String> = argv.iter().map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let weak = term.downgrade();
    adopt();
    term.spawn_async(PtyFlags::DEFAULT, cwd.as_deref(), &argv, &[], glib::SpawnFlags::SEARCH_PATH, || {}, -1,
                     gtk4::gio::Cancellable::NONE, move |result| {
                         on_spawn_result(app.as_raw(), weak.upgrade().as_ref(), result.err().as_ref())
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

pub(super) fn set_pending_argv(argv: Option<Vec<Vec<u8>>>) {
    PENDING_ARGV.set(argv);
}

pub(super) fn set_pending_remote(id: Option<&[u8]>) {
    PENDING_REMOTE_ID.set(id.map(cstring));
}

/// The ssh command of a terminal on the machine rm: ssh_session_argv()
/// with a tty, never through the OpenSSH master
fn ssh_argv(rm: &crate::explorer::remote_store::RemoteMachine) -> Vec<Vec<u8>> {
    let t = rm.target();
    // SAFETY: the target borrows the machine's strings for the call; the
    // array is ours, of C strings, copied then freed
    unsafe {
        let args = ssh_session_argv(&t, SSH_ARGV_TTY | SSH_ARGV_NO_MUX);
        let argv = crate::glib::ptr_array_items::<c_void>(args.cast())
            .iter()
            .map(|&a| cstr(a as *const c_char).unwrap_or_default().to_vec())
            .collect();
        glib::ffi::g_ptr_array_free(args.cast(), TRUE);
        argv
    }
}

/// Shell in cwd (None: the explorer's directory), or ssh to the active
/// remote (app the application's data)
fn spawn_shell(app: App, term: &Term, cwd: Option<&[u8]>) {
    if let Some(argv) = PENDING_ARGV.take() {
        let home = crate::glib::path_bytes(&glib::home_dir()).into_owned();
        spawn_in(app, term, Some(cwd.unwrap_or(&home)), &argv);
        return;
    }
    let pending = PENDING_REMOTE_ID.take();
    // A copy: its target is used while the terminal starts
    let rm = match &pending {
        Some(id) => machine_copy(app.as_raw(), id.to_bytes()),
        None => active_machine(app.as_raw()).map(|m| m.borrow().clone()),
    };
    PENDING_REMOTE_ID.set(pending);
    if let Some(rm) = rm.filter(|m| m.host_bytes().is_some_and(|h| !h.is_empty())) {
        // Never through the OpenSSH master (its blocking writes to a slow tty
        // would stall SFTP and commands); with a libssh link, ssh_session_argv
        // uses the loopback relay whose per-channel flow control avoids that.
        let mut argv = ssh_argv(&rm);
        let label = rm.label().unwrap_or_default();
        let label = &label[..];
        set_data_string(term, REMOTE_LABEL_KEY, Some(label));

        // In the folder asked for when it is on the machine (a disk of it:
        // remote_path_locate()), else in its remote directory
        let remote_dir = cwd.and_then(|cwd| remote_path::locate(app, cwd)).map(|l| l.remote).or_else(|| rm.remote_path_bytes());
        if let Some(dir) = remote_dir.filter(|d| !d.is_empty() && d != b"~") {
            argv.push([b"cd ".as_slice(), &remote_shell_dir(&dir), b" 2>/dev/null; exec $SHELL -l"].concat());
        }
        #[cfg(have_libssh)]
        if let Some(prog) = argv.first() {
            trace(&format!("terminal: spawn remote={} via={}", String::from_utf8_lossy(label),
                           String::from_utf8_lossy(crate::glib::basename(prog))));
        }
        spawn_in(app, term, None, &argv);
        return;
    }

    let dir = match cwd {
        Some(c) => Some(c.to_vec()),
        // SAFETY: the application's base_dir, NULL or a C string, copied at once
        None => app_ref(app.as_raw()).and_then(|a| a.base_dir.get()),
    };
    spawn_in(app, term, dir.as_deref(), &[user_shell()]);
}

#[path = "terminal_panes.rs"]
mod panes;
pub use panes::*;

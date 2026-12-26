//! The terminal panel with VTE (or the built-in terminal): its panes, tabs
//! and workspaces (terminal/terminal.rs, terminal.rs); a part of
//! terminal.rs.

use crate::core::app_events::{
    emit, layout_begin, notice, APP_EVENT_CHROME_CHANGED, APP_EVENT_LAYOUT_CHANGED, APP_EVENT_LAYOUT_REBUILT,
};
use crate::core::app_types::{App, VirtualLayout};
use crate::core::remote_path;
use crate::core::ssh_session::{ssh_session_argv, SSH_ARGV_NO_MUX, SSH_ARGV_TTY};
use crate::editor::editor_notebooks::take_out_page;
use crate::explorer::remote_store::{active_machine, machine_copy};
use crate::gettext::tr;
use crate::glib::{cstring, Gboolean};
use crate::gtk_glue::{adopt, rust_data, set_rust_data};
use crate::terminal::terminal::TERM_TABS_GROUP;
use crate::theme::fonts::{fonts_family, fonts_size, FONT_CODE};
use crate::theme::palette::{
    palette_color, PAL_ANSI_BLACK, PAL_BG_TERMINAL, PAL_EDITOR_SELECTION, PAL_TERM_CURSOR, PAL_TERM_FG,
};
use crate::widgets::pane_geometry::{PANE_ZONE_BOTTOM, PANE_ZONE_CENTER, PANE_ZONE_LEFT, PANE_ZONE_RIGHT};
use crate::widgets::panels::update_active_panel_highlight;
use crate::widgets::tab_drop;
use gtk4::glib::WeakRef;
use gtk4::{gdk, glib, Notebook, Widget};
use std::cell::{Cell, RefCell};
use std::ffi::{c_int, c_uint};
use std::rc::Rc;

/// The terminal widget: VTE's (vte4), or the built-in one under the same API
#[cfg(have_builtin_term)]
use crate::terminal::term_widget::{Format, PtyFlags, Terminal as Term};
#[cfg(have_builtin_term)]
use gtk4::prelude::*;
#[cfg(not(have_builtin_term))]
use vte4::{prelude::*, Format, PtyFlags, Terminal as Term}; // (in vte4's prelude)

/// w is a terminal
fn is_term(w: &Widget) -> bool {
    w.is::<Term>()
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
        crate::terminal::vte_title::vte_has_title()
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
        crate::terminal::vte_title::vte_title(term)
    }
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
fn ws_term(ws: &VirtualLayout) -> Option<TermWs> {
    ws.ext.get::<RefCell<TermWorkspace>>()
}

/// The workspaces of the application in use
fn workspaces<'a>(app: App) -> &'a [VirtualLayout] {
    &app.workspaces[..(app.num_workspaces.get().max(0) as usize).min(app.workspaces.len())]
}

/// The shown workspace
fn cur_ws<'a>(app: App) -> Option<&'a VirtualLayout> {
    usize::try_from(app.current_ws.get()).ok().and_then(|i| workspaces(app).get(i))
}

fn cur_term(app: App) -> Option<TermWs> {
    ws_term(cur_ws(app)?)
}

/// Box of the shown workspace's panes, None before its first workspace
pub fn term_current_box(app: App) -> Option<gtk4::Box> {
    cur_term(app).and_then(|t| t.borrow().box_.clone())
}

fn cur_focus(app: App) -> Option<Widget> {
    cur_term(app).and_then(|t| t.borrow().last_focused.upgrade())
}

fn set_focus(app: App, vte: &Widget) {
    if let Some(t) = cur_term(app) {
        t.borrow().last_focused.set(Some(vte));
    }
}

fn term_stack(app: App) -> Option<gtk4::Stack> {
    app.ext.get::<RefCell<Terminal>>().and_then(|t| t.borrow().stack.clone())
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
const TERM_KEY: &str = "lookin-term";

/// What the panel keeps of a terminal (with its widget, dropped with it)
#[derive(Default)]
pub struct TermState {
    /// text to type once the shell runs
    pub typed: RefCell<Option<Vec<u8>>>,
    /// the shell was started
    pub spawned: Cell<bool>,
    /// remote machine label, None if local
    pub remote: RefCell<Option<Vec<u8>>>,
    /// failed terminal kept open until Enter
    pub exited: Cell<bool>,
}

/// The state of a terminal, made on first use
pub fn term_state<O: IsA<glib::Object>>(term: &O) -> Rc<TermState> {
    rust_data(term, TERM_KEY).unwrap_or_else(|| {
        let state = Rc::<TermState>::default();
        set_rust_data(term, TERM_KEY, state.clone());
        state
    })
}

#[cfg(have_libssh)]
fn trace(text: &str) {
    crate::core::ssh_trace::ssh_trace_bytes(text.as_bytes());
}

/// "\r\n[ Press Enter to close ]\r\n" on term; it closes on Enter now
fn feed_close_hint(term: &Term) {
    term.feed(format!("\r\n[ {} ]\r\n", tr("Press Enter to close").to_string_lossy()).as_bytes());
    term_state(term).exited.set(true);
}

/// The end of a spawn: report a failure (term None: closed meanwhile)
fn on_spawn_result(app: App, term: Option<&Term>, error: Option<&glib::Error>) {
    if let Some(error) = error {
        glib::g_printerr!("[ Cannot start terminal shell: {} ]\n", error.message());
        #[cfg(have_libssh)]
        trace(&format!("terminal: spawn failed: {}", error.message()));
        let text = crate::glib::printf_strs(&tr("Cannot start terminal: %s"), &[error.message().as_bytes()]);
        notice(app, Some(&text), false);
        if let Some(term) = term {
            #[cfg(not(have_builtin_term))]
            term.feed(format!("[ {} ]\r\n", error.message()).as_bytes());
            feed_close_hint(term);
        }
        return;
    }
    let Some(term) = term else { return };
    // VTE gives the terminal its pty only now: text fed before is dropped
    let state = term_state(term);
    state.spawned.set(true);
    let typed = state.typed.take();
    if let Some(text) = typed {
        term.feed_child(&text);
    }
}

/// Run argv in term (in cwd, None: VTE's default), reported to
/// on_spawn_result()
fn spawn_in(app: App, term: &Term, cwd: Option<&[u8]>, argv: &[Vec<u8>]) {
    let cwd = cwd.map(|c| String::from_utf8_lossy(c).into_owned());
    let argv: Vec<String> = argv.iter().map(|a| String::from_utf8_lossy(a).into_owned()).collect();
    let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
    let weak = term.downgrade();
    adopt();
    term.spawn_async(
        PtyFlags::DEFAULT,
        cwd.as_deref(),
        &argv,
        &[],
        glib::SpawnFlags::SEARCH_PATH,
        || {},
        -1,
        gtk4::gio::Cancellable::NONE,
        move |result| on_spawn_result(app, weak.upgrade().as_ref(), result.err().as_ref()),
    );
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
    let quote = |d: &[u8]| {
        crate::glib::path_bytes(std::path::Path::new(&gtk4::glib::shell_quote(crate::glib::path_from_bytes(d))))
            .into_owned()
    };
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
    ssh_session_argv(&rm.target(), SSH_ARGV_TTY | SSH_ARGV_NO_MUX)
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
        Some(id) => machine_copy(app, id.to_bytes()),
        None => active_machine(app).map(|m| m.borrow().clone()),
    };
    PENDING_REMOTE_ID.set(pending);
    if let Some(rm) = rm.filter(|m| m.host_bytes().is_some_and(|h| !h.is_empty())) {
        // Never through the OpenSSH master (its blocking writes to a slow tty
        // would stall SFTP and commands); with a libssh link, ssh_session_argv
        // uses the loopback relay whose per-channel flow control avoids that.
        let mut argv = ssh_argv(&rm);
        let label = rm.label().unwrap_or_default();
        let label = &label[..];
        term_state(term).remote.replace(Some(label.to_vec()));

        // In the folder asked for when it is on the machine (a disk of it:
        // remote_path::locate()), else in its remote directory
        let remote_dir =
            cwd.and_then(|cwd| remote_path::locate(app, cwd)).map(|l| l.remote).or_else(|| rm.remote_path_bytes());
        if let Some(dir) = remote_dir.filter(|d| !d.is_empty() && d != b"~") {
            argv.push([b"cd ".as_slice(), &remote_shell_dir(&dir), b" 2>/dev/null; exec $SHELL -l"].concat());
        }
        #[cfg(have_libssh)]
        if let Some(prog) = argv.first() {
            trace(&format!(
                "terminal: spawn remote={} via={}",
                String::from_utf8_lossy(label),
                String::from_utf8_lossy(crate::glib::basename(prog))
            ));
        }
        spawn_in(app, term, None, &argv);
        return;
    }

    let dir = match cwd {
        Some(c) => Some(c.to_vec()),
        None => app.base_dir.get(),
    };
    spawn_in(app, term, dir.as_deref(), &[user_shell()]);
}

#[path = "terminal_panes.rs"]
mod panes;
pub use panes::*;

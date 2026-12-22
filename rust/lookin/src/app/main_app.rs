//! The entry point of the application (src/main.c until its port), called
//! by the program (rust/lookinfiles): the helper modes started by ssh, the
//! command line over the preferences, GTK and the theme, the main window
//! (main_window.rs), the file, folder or note to open, the main loop, then
//! everything freed in order.
//!
//! The command line and the window are Rust and gtk4-rs; AppData stays a
//! raw pointer (step 6), and so do the calls of modules still on it.

use super::main_window::{main_window_build, APP_NAME, APP_VERSION};
use crate::canvas::canvas_view::canvas_view_open_dir;
use crate::chrome::ui;
use crate::workspace::workspace;
use crate::workspace::session;
use crate::chrome::{preferences, topbar};
use crate::workspace::layout_history;
use crate::chrome::sidebar::sidebar_free;
use crate::chrome::status_bar::status_bar_free;
use crate::chrome::welcome_tab::welcome_tab_show;
use crate::code::code_diag::code_diag_shutdown;
use crate::code::code_intel::code_intel_shutdown;
use crate::core::app_events::app_events_free;
use crate::core::app_paths::APP_DIR_NAME;
use crate::core::app_types::{VirtualLayout, App};
use crate::core::i18n::i18n_init;
use crate::core::profile;
use crate::core::settings_store::{settings_store_load, settings_store_path};
use crate::core::ssh_askpass::{ssh_askpass_helper_main, ssh_askpass_is_helper};
use crate::core::ui_probe::ui_probe_install;
use crate::debug::debug_session::debug_free;
use crate::editor::editor::{editor_current_tab, editor_free_tabs, editor_open_file, editor_save_all_buffers,
                            editor_set_dedicated};
use crate::editor::editor_watch::editor_watch_free;
use crate::explorer::bookmarks::bookmarks_free;
use crate::explorer::file_list::cancel_git_status_scan;
use crate::explorer::file_list_nav::toggle_notes_view;
use crate::explorer::fs_watch::fs_watch_free;
use crate::explorer::remote_session::remote_session_shutdown;
use crate::explorer::remote_store::remote_free;
use crate::explorer::tree_nav::{select_by_path, select_first_row};
use crate::gettext::tr;
use crate::git::git_state::git_state_take;
use crate::git::git_tab::git_tab_cleanup;
use crate::latex::latex_build::latex_build_free;
use crate::latex::latex_sync::latex_sync_free;
use crate::media::audio::audio_preview_free;
use crate::media::video::video_preview_free;
use crate::notes::note_types::note_type_from_filename;
use crate::notes::notes::notes_free;
use crate::notes::notes_actions::notes_find_or_create;
use crate::org::org_fold::org_fold_free;
use crate::preview::diff_tab::diff_tab_free;
use crate::preview::preview_folding::preview_folding_free;
use crate::preview::preview_location::preview_location_free;
use crate::preview::preview_state::preview_state_free;
use crate::preview::preview_sync::preview_sync_free;
use crate::search::search::search_free;
use crate::theme::theme::theme_apply_saved;
use crate::widgets::dialog;
use crate::widgets::panels::panels_free;
use gtk4::glib::ffi as gffi;
use gtk4::prelude::*;
use gtk4::glib;
use std::ffi::{c_char, c_int, CStr};
use std::io::Write;

const TRUE: c_int = 1;

use crate::core::app_types::SIDEBAR_VIEW_NOTES;
use crate::notes::note_types::NOTE_TYPE_CANVAS;
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};

#[cfg(have_vte)]
use crate::terminal::terminal::terminal_free;
use crate::tasks::task_run::task_run_free;

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_init();
}

/// The window is closed: ask about unsaved changes like Ctrl+Q, then remember
/// the workspaces for the next launch. With a dialog open, close the dialog
/// only: its nested main loop must return before the window goes away.
fn on_window_close_request(window: &gtk4::Window, app: App) -> glib::Propagation {
    if dialog::is_open(window) {
        dialog::dismiss_top(window);
        return glib::Propagation::Stop;
    }
    // SAFETY: the application, alive as long as its window
    if unsafe { ui::ui_confirm_quit(app.as_raw()) } == 0 {
        glib::Propagation::Stop
    } else {
        glib::Propagation::Proceed
    }
}

/// File given on the command line: edit it in the dedicated editor panel,
/// with the explorer and the preview hidden
///
/// # Safety
/// `app` is the application.
unsafe fn open_start_file(app: App, path: &[u8]) {
    let c_path = crate::glib::cstring(path);
    select_by_path(app.as_raw(), c_path.as_ptr());
    let name = crate::glib::cstring(crate::glib::basename(path));
    editor_open_file(app.as_raw(), name.as_ptr(), c_path.as_ptr());
    let tab = editor_current_tab(app.as_raw());
    if tab.is_null() || (*tab).path.get().as_deref() != Some(path) {
        return; // not editable (media, too large...): keep the preview
    }
    if !app.editor_dedicated.get() {
        editor_set_dedicated(app.as_raw(), TRUE);
    }
    let visible = |w: *mut gtk4::ffi::GtkWidget| !w.is_null() && crate::gtk_glue::borrow_c(w).get_visible();
    if visible(app.left_vbox.ptr()) {
        topbar::toggle_files_pill(app.as_raw());
    }
    if visible(app.viewer_box.ptr()) {
        topbar::toggle_preview_pill(app.as_raw());
    }
    if !(*tab).view.ptr().is_null() {
        crate::gtk_glue::borrow_c((*tab).view.ptr()).grab_focus();
    }
}

/// The text of print_usage(), translated, with the program name in it
fn usage_text() -> Vec<u8> {
    // TRANSLATORS: keep the option names (-h, --help...) and the metavariables
    // <file>, <folder>, <note>, WIDTHxHEIGHT untranslated, or translate the
    // metavariables everywhere they appear
    let format = tr("Usage: %s [options] [<file>|<folder>]\n\
\x20      %s [options] -n <note>\n\
\n\
Without argument, reopens the workspaces of the last session (else\n\
shows the current directory; \".\" always shows it).\n\
A folder is shown in the explorer; a file is opened in the dedicated\n\
editor panel, with the explorer and the preview hidden.\n\
With -n, the argument is a note: \"Title\" or \"Notebook/Title\"; a\n\
.org, .md or .txt extension sets the type. Missing notes are created.\n\
\n\
Options:\n\
\x20 -h, --help                       show this help and exit\n\
\x20 -V, --version                    show the version and exit\n\
\x20 -e, --editor emacs|vim|notepad   default editor mode of new tabs\n\
\x20                                  (Org files always open in Org-mode)\n\
\x20 -n, --note                       the argument is a note, not a file\n\
\x20 -f, --fullscreen                 start in fullscreen\n\
\x20 -s, --size WIDTHxHEIGHT          window size (e.g. 1920x1080)\n");
    let name = APP_DIR_NAME.as_bytes();
    crate::glib::printf_strs(&format, &[name, name])
}

/// g_printerr() of a translated format of %s and its strings
fn printerr(format: &CStr, args: &[&[u8]]) {
    glib::g_printerr!("{}", String::from_utf8_lossy(&crate::glib::printf_strs(format, args)));
}

/// print_usage(stdout) / print_usage(stderr)
fn print_usage(to_stdout: bool) {
    let text = usage_text();
    if to_stdout {
        let mut out = std::io::stdout().lock();
        let _ = out.write_all(&text);
        let _ = out.flush();
    } else {
        let _ = std::io::stderr().lock().write_all(&text);
    }
}

/// -e / --editor value: None if it is not a known editor mode
fn parse_editor_mode(val: &[u8]) -> Option<c_int> {
    if val.eq_ignore_ascii_case(b"notepad") {
        Some(EDITOR_MODE_NOTEPAD)
    } else if val.eq_ignore_ascii_case(b"vim") {
        Some(EDITOR_MODE_VIM)
    } else if val.eq_ignore_ascii_case(b"emacs") {
        Some(EDITOR_MODE_EMACS)
    } else {
        None
    }
}

/// An integer as sscanf()'s %d reads it: blanks, a sign, digits; the rest
fn scan_int(s: &[u8]) -> Option<(i64, &[u8])> {
    let s = s.trim_ascii_start();
    let (neg, digits) = match s.first() {
        Some(b'-') => (true, &s[1..]),
        Some(b'+') => (false, &s[1..]),
        _ => (false, s),
    };
    let n = digits.iter().take_while(|c| c.is_ascii_digit()).count();
    if n == 0 {
        return None;
    }
    let v = digits[..n].iter().fold(0i64, |v, &c| v.saturating_mul(10).saturating_add((c - b'0') as i64));
    Some((if neg { -v } else { v }, &digits[n..]))
}

/// -s / --size value: None if it is not WIDTHxHEIGHT (sscanf "%d %c %d %c"
/// matching 3 items, a separator x or X, both sizes positive)
fn parse_size(val: &[u8]) -> Option<(c_int, c_int)> {
    let (w, rest) = scan_int(val)?;
    let rest = rest.trim_ascii_start();
    let (&sep, rest) = rest.split_first()?;
    let (h, rest) = scan_int(rest)?;
    if !rest.trim_ascii_start().is_empty() || (sep != b'x' && sep != b'X') {
        return None;
    }
    let (w, h) = (c_int::try_from(w).ok()?, c_int::try_from(h).ok()?);
    (w > 0 && h > 0).then_some((w, h))
}

/// Value of an option written "-x VALUE", "--long VALUE" or "--long=VALUE";
/// None when `args[*i]` is not this option. Exits when the value is missing.
fn option_value<'a>(args: &'a [Vec<u8>], i: &mut usize, short_opt: &str, long_opt: &str) -> Option<&'a [u8]> {
    let arg = &args[*i][..];
    if arg == short_opt.as_bytes() || arg == long_opt.as_bytes() {
        if *i + 1 >= args.len() {
            printerr(&tr("%s: option '%s' requires an argument\n"), &[APP_DIR_NAME.as_bytes(), arg]);
            print_usage(false);
            std::process::exit(2);
        }
        *i += 1;
        return Some(&args[*i]);
    }
    let long = long_opt.as_bytes();
    if arg.starts_with(long) && arg.get(long.len()) == Some(&b'=') {
        return Some(&arg[long.len() + 1..]);
    }
    None
}

/// Large buffers (decoded images, above all) go back to the system when
/// freed. glibc raises its mmap threshold up to 32 MB after the first large
/// free, so buffers below that end up in the arena of the worker thread that
/// freed them and stay resident: browsing photos kept hundreds of MB that
/// were free (docs/performance.md). A fixed threshold also stops that raise.
fn tune_malloc() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // glibc's own variable, when set, wins (to measure another threshold)
    if std::env::var_os("MALLOC_MMAP_THRESHOLD_").is_none() {
        // SAFETY: a plain call; mallopt() takes any value
        unsafe { libc::mallopt(libc::M_MMAP_THRESHOLD, 4 * 1024 * 1024) };
    }
}

/// The entry point of the application, called by the program (rust/lookinfiles)
///
/// # Safety
/// argv holds argc NUL-terminated strings, as main() receives them.
pub unsafe extern "C" fn lookin_main(argc: c_int, argv: *mut *mut c_char) -> c_int {
    // The arguments, copied once
    let args: Vec<Vec<u8>> =
        (0..argc.max(0) as usize).map(|i| crate::glib::cstr(*argv.add(i)).unwrap_or_default().to_vec()).collect();
    // Started by ssh to ask for a password: ask the running instance, no window
    if ssh_askpass_is_helper(argc) {
        let args: Vec<&[u8]> = args.iter().map(Vec::as_slice).collect();
        return ssh_askpass_helper_main(&args);
    }
    // Started as an SSH channel relay: copy stdio to a channel of the instance
    #[cfg(have_libssh)]
    if crate::core::ssh_relay_helper::ssh_relay_is_helper(argc, argv) != 0 {
        return crate::core::ssh_relay_helper::ssh_relay_helper_main(argc, argv);
    }
    profile::init(); // LOOKIN_PROFILE: the origin of the start-up timings
    tune_malloc();
    i18n_init(if argc > 0 && !(*argv).is_null() { Some(CStr::from_ptr(*argv)) } else { None }); // before any message is printed
    let mut start_fullscreen = false;
    // A new user: no configuration folder yet (before anything writes to it)
    let first_launch = !crate::core::app_paths::app_config_path().is_dir();
    // Preferences (settings.ini), then the command line over them
    let prefs = settings_store_load(&settings_store_path());
    preferences::preferences_apply_ssh(prefs.ssh); // before any connection
    profile::mark("settings");
    let mut win_width = prefs.width;
    let mut win_height = prefs.height;
    let mut default_editor_mode = preferences::preferences_editor_mode(prefs.editor);
    let mut target: Option<&[u8]> = None; // <file> or <folder> argument
    let mut options_done = false;
    let mut target_is_note = false;
    let name = APP_DIR_NAME.as_bytes();
    let mut i: usize = 1;
    while i < args.len() {
        let arg = &args[i][..];
        let mut val: Option<&[u8]>;
        if options_done || arg.first() != Some(&b'-') || arg.len() == 1 {
            if target.is_some() {
                printerr(&tr("%s: only one file or folder can be given\n"), &[name]);
                print_usage(false);
                return 2;
            }
            target = Some(arg);
        } else if arg == b"--" {
            options_done = true;
        } else if arg == b"-h" || arg == b"--help" {
            print_usage(true);
            return 0;
        } else if arg == b"-V" || arg == b"--version" {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{} {APP_VERSION}", APP_NAME.to_string_lossy());
            let _ = out.flush();
            return 0;
        } else if arg == b"-n" || arg == b"--note" {
            target_is_note = true;
        } else if arg == b"-f" || arg == b"--fullscreen" {
            start_fullscreen = true;
        } else if {
            val = option_value(&args, &mut i, "-e", "--editor");
            val.is_some()
        } {
            let val = val.unwrap_or_default();
            match parse_editor_mode(val) {
                Some(mode) => default_editor_mode = mode,
                None => {
                    printerr(&tr("%s: unknown editor '%s' (expected emacs, vim or notepad)\n"), &[name, val]);
                    return 2;
                }
            }
        } else if {
            val = option_value(&args, &mut i, "-s", "--size");
            val.is_some()
        } {
            let val = val.unwrap_or_default();
            match parse_size(val) {
                Some((w, h)) => (win_width, win_height) = (w, h),
                None => printerr(&tr("[ Invalid size '%s': expected format WIDTHxHEIGHT (e.g. --size 1920x1080) ]\n"), &[val]),
            }
        } else {
            printerr(&tr("%s: unknown option '%s'\n"), &[name, arg]);
            print_usage(false);
            return 2;
        }
        i += 1;
    }

    if target_is_note && target.is_none() {
        printerr(&tr("%s: option '-n' needs a note name\n"), &[name]);
        print_usage(false);
        return 2;
    }

    glib::set_prgname(Some(APP_DIR_NAME));
    glib::set_application_name(&APP_NAME.to_string_lossy());

    // Force GTK 4 built-in Default dark theme to avoid GTK 3 system theme CSS errors
    let _ = glib::setenv("GTK_THEME", "Default:dark", true);

    // Prefer classic playbin in GstPlay to avoid decodebin3 collection assertions
    let _ = glib::setenv("GST_PLAY_USE_PLAYBIN3", "0", false);

    gtk4::ffi::gtk_init();
    // gtk4-rs checks its own flag before making a widget: tell it now, once
    // for the whole program
    crate::gtk_glue::adopt();
    profile::mark("gtk_init");
    ui_probe_install(); // LOOKIN_UI_PROBE: UI tests only
    #[cfg(have_gsv)]
    {
        gtk_source_init();
        profile::mark("gtk_source_init");
    }

    // The chosen theme sets the palette and fonts before any widget is
    // made; GTK's own widgets follow its dark or light kind
    let dark_theme = theme_apply_saved() != 0;
    profile::mark("theme");
    if let Some(settings) = gtk4::Settings::default() {
        settings.set_properties(&[("gtk-theme-name", &"Default"), ("gtk-application-prefer-dark-theme", &dark_theme)]);
    }

    // Get current directory
    let cwd = crate::glib::path_bytes(&glib::current_dir()).into_owned();

    // Optional CLI argument: folder to display, or file to edit (default: cwd)
    let mut start_dir = cwd.clone();
    let mut start_file: Option<Vec<u8>> = None; // absolute path of the file to edit
    if let Some(t) = target.filter(|_| !target_is_note) {
        let path = crate::glib::path_from_bytes(t);
        if path.is_dir() {
            start_dir = t.to_vec();
        } else if path.is_file() {
            let file = crate::glib::canonicalize_filename(t, Some(&cwd));
            // its parent directory is shown
            start_dir = crate::glib::dirname(&file);
            start_file = Some(file);
        } else {
            printerr(&tr("[ '%s' is not a file or a directory: showing %s instead ]\n"),
                     &[t, &cwd]);
        }
    }

    let built = main_window_build(win_width, win_height, &start_dir, default_editor_mode, &prefs,
                                  args.first().map(Vec::as_slice));
    let app = built.app;
    let window = built.window;
    let main_loop = (*app).main_loop;

    if start_fullscreen {
        window.fullscreen();
    }

    select_first_row(app.as_raw());
    built.tree_view.grab_focus();
    drop(built.tree_view); // held by its window only, as the window is
    workspace::workspace_apply_default_layout(app.as_raw()); // saved default layout (Alt+L), if any
    window.connect_close_request(move |w| on_window_close_request(w, app));
    // GTK alone holds the window now: closed, it is disposed, its "destroy"
    // quits the main loop
    drop(window);
    if target.is_none() {
        session::session_restore(app.as_raw()); // the workspaces of the last session, if any
    }
    if let Some(target) = target.filter(|_| target_is_note) {
        let spec = crate::glib::cstring(target);
        match crate::glib::take(notes_find_or_create(app.as_raw(), spec.as_ptr())) {
            Some(note_path) => {
                if (*app).sidebar_view.get() != SIDEBAR_VIEW_NOTES {
                    toggle_notes_view(app.as_raw());
                }
                if note_type_from_filename(&note_path) == NOTE_TYPE_CANVAS {
                    let c_note = crate::glib::cstring(&note_path);
                    select_by_path(app.as_raw(), c_note.as_ptr());
                    let mut title = crate::glib::basename(&note_path).to_vec();
                    // ".canvas"
                    if let Some(dot) = title.iter().rposition(|&c| c == b'.') {
                        title.truncate(dot);
                    }
                    canvas_view_open_dir(app.as_raw(), &crate::glib::path_from_bytes(&note_path),
                                         Some(&String::from_utf8_lossy(&title)));
                } else {
                    open_start_file(app, &note_path);
                }
            }
            None => printerr(&tr("[ Invalid note name '%s': expected Title or Notebook/Title ]\n"), &[target]),
        }
    } else if let Some(file) = &start_file {
        open_start_file(app, file);
    }
    layout_history::layout_history_init(app.as_raw());
    if first_launch || prefs.welcome != 0 {
        welcome_tab_show(app.as_raw());
    }
    if first_launch {
        // the next launch is not a first one
        let _ = glib::mkdir_with_parents(crate::core::app_paths::app_config_path(), 0o700);
    }

    profile::mark("main loop");
    gffi::g_main_loop_run(main_loop);
    profile::report(); // LOOKIN_PROFILE: frames, CPU time, memory at exit

    audio_preview_free(app.as_raw());
    video_preview_free(app.as_raw());
    editor_save_all_buffers(app.as_raw());
    code_intel_shutdown(app.as_raw()); // language servers: shutdown, exit
    code_diag_shutdown(app.as_raw());
    debug_free(app.as_raw()); // a debug session ended
    latex_build_free(app.as_raw()); // a running compilation stopped
    task_run_free(app.as_raw()); // a running task stopped
    latex_sync_free(app.as_raw());
    fs_watch_free(app.as_raw());
    editor_watch_free(app.as_raw());
    diff_tab_free(app.as_raw());
    git_tab_cleanup(app.as_raw());
    panels_free(app.as_raw());
    drop(git_state_take(&(*app).ext));
    (*app).expanded_paths.borrow_mut().clear();
    search_free(app.as_raw());
    bookmarks_free(app.as_raw());
    notes_free(app.as_raw());
    remote_free(app.as_raw());
    remote_session_shutdown(); // after remote_free(): its SFTP sessions go through the masters
    org_fold_free(app.as_raw());
    preview_folding_free(app.as_raw());
    preview_location_free(app.as_raw());
    preview_sync_free(app.as_raw());
    preview_state_free(app.as_raw());
    sidebar_free(app.as_raw());
    topbar::topbar_free(app.as_raw());
    layout_history::layout_history_free(app.as_raw());
    workspace::workspace_view_free(app.as_raw());
    status_bar_free(app.as_raw());
    if !(*app).dir_cancellable.ptr().is_null() {
        gtk4::gio::ffi::g_cancellable_cancel((*app).dir_cancellable.ptr());
        (*app).dir_cancellable.clear();
    }
    cancel_git_status_scan(app.as_raw());
    if !(*app).preview_cancellable.ptr().is_null() {
        gtk4::gio::ffi::g_cancellable_cancel((*app).preview_cancellable.ptr());
        (*app).preview_cancellable.clear();
    }
    for i in 0..(*app).num_workspaces.get() {
        let ws = (&raw mut (*app.as_raw()).workspaces).cast::<VirtualLayout>().add(i as usize);
        // Not detached first: the window is destroyed (its "destroy" ended
        // the main loop), the notebooks AppData points to are freed
        let mut tabs = std::mem::take(&mut *(*ws).editors.borrow_mut());
        if i == (*app).current_ws.get() {
            tabs.extend((*app).editors.borrow().iter().cloned()); // the shown workspace's
        }
        editor_free_tabs(app.as_raw(), tabs, glib::ffi::GFALSE);
        if !(*ws).editor_panel.ptr().is_null() {
            (*ws).editor_panel.clear();
        }
        (*ws).remote_id.clear();
        (*ws).remote_id.clear();
    }
    #[cfg(have_vte)]
    terminal_free(app.as_raw());
    app_events_free(app.as_raw());

    gffi::g_main_loop_unref(main_loop);

    0
}

//! The entry point of the application (src/main.c until its port), called
//! by the program (rust/lookinfiles): the helper modes started by ssh, the
//! command line over the preferences, GTK and the theme, the main window
//! (main_window.rs), the file, folder or note to open, the main loop, then
//! everything freed in order.
//!
//! Written on the C API of GTK, as the C was.

use super::main_window::{main_window_build, APP_NAME, APP_VERSION};
use crate::canvas::canvas_view::canvas_view_open;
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
use crate::core::app_types::{AppData, VirtualLayout};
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
use crate::git::git_state::{git_state_free, GitState};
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
use crate::widgets::dialog::{app_dialog_dismiss_top, app_dialog_is_open};
use crate::widgets::panels::panels_free;
use gtk4::ffi as gtk;
use gtk4::glib::ffi as gffi;
use gtk4::glib::gobject_ffi as gobject;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::io::Write;
use std::ptr::{null, null_mut};

const TRUE: c_int = 1;
const FALSE: c_int = 0;

use crate::core::app_types::SIDEBAR_VIEW_NOTES;
use crate::notes::note_types::NOTE_TYPE_CANVAS;
use crate::core::app_types::{EDITOR_MODE_EMACS, EDITOR_MODE_NOTEPAD, EDITOR_MODE_VIM};

#[cfg(have_vte)]
use crate::terminal::terminal::terminal_free;
use crate::tasks::task_run::task_run_free;

extern "C" {
    fn sscanf(s: *const c_char, format: *const c_char, ...) -> c_int;
}

#[cfg(have_gsv)]
extern "C" {
    fn gtk_source_init();
}

/// The window is closed: ask about unsaved changes like Ctrl+Q, then remember
/// the workspaces for the next launch. With a dialog open, close the dialog
/// only: its nested main loop must return before the window goes away.
unsafe extern "C" fn on_window_close_request(window: *mut gtk::GtkWindow, data: *mut c_void) -> c_int {
    if app_dialog_is_open(window) != 0 {
        app_dialog_dismiss_top(window);
        return TRUE;
    }
    (ui::ui_confirm_quit(data as *mut AppData) == 0) as c_int
}

/// File given on the command line: edit it in the dedicated editor panel,
/// with the explorer and the preview hidden
unsafe fn open_start_file(app: *mut AppData, path: *const c_char) {
    select_by_path(app, path);
    let name = gffi::g_path_get_basename(path);
    editor_open_file(app, name, path);
    gffi::g_free(name.cast());
    let tab = editor_current_tab(app);
    if tab.is_null() || gffi::g_strcmp0((*tab).path, path) != 0 {
        return; // not editable (media, too large...): keep the preview
    }
    if (*app).editor_dedicated == 0 {
        editor_set_dedicated(app, TRUE);
    }
    if !(*app).left_vbox.is_null() && gtk::gtk_widget_get_visible((*app).left_vbox) != 0 {
        topbar::on_files_pill_clicked(null_mut(), app.cast());
    }
    if !(*app).viewer_box.is_null() && gtk::gtk_widget_get_visible((*app).viewer_box) != 0 {
        topbar::on_preview_pill_clicked(null_mut(), app.cast());
    }
    if !(*tab).view.is_null() {
        gtk::gtk_widget_grab_focus((*tab).view);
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
    let name = CString::new(APP_DIR_NAME).unwrap_or_default();
    // SAFETY: a format of two %s (positional in some translations) and two strings
    unsafe {
        let text = gffi::g_strdup_printf(format.as_ptr(), name.as_ptr(), name.as_ptr());
        crate::glib::take(text).unwrap_or_default()
    }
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
unsafe fn parse_editor_mode(val: *const c_char) -> Option<c_int> {
    if gffi::g_ascii_strcasecmp(val, c"notepad".as_ptr()) == 0 {
        Some(EDITOR_MODE_NOTEPAD)
    } else if gffi::g_ascii_strcasecmp(val, c"vim".as_ptr()) == 0 {
        Some(EDITOR_MODE_VIM)
    } else if gffi::g_ascii_strcasecmp(val, c"emacs".as_ptr()) == 0 {
        Some(EDITOR_MODE_EMACS)
    } else {
        None
    }
}

/// -s / --size value: None if it is not WIDTHxHEIGHT
unsafe fn parse_size(val: *const c_char) -> Option<(c_int, c_int)> {
    let (mut w, mut h): (c_int, c_int) = (0, 0);
    let (mut sep, mut tail): (c_char, c_char) = (0, 0);
    if sscanf(val, c"%d %c %d %c".as_ptr(), &mut w, &mut sep, &mut h, &mut tail) == 3
       && (sep == b'x' as c_char || sep == b'X' as c_char)
       && w > 0
       && h > 0
    {
        return Some((w, h));
    }
    None
}

/// Value of an option written "-x VALUE", "--long VALUE" or "--long=VALUE";
/// NULL when `arg` is not this option. Exits when the value is missing.
unsafe fn option_value(argc: c_int, argv: *mut *mut c_char, i: &mut c_int, short_opt: &CStr, long_opt: &CStr)
                       -> *const c_char {
    let arg = *argv.add(*i as usize);
    if gffi::g_strcmp0(arg, short_opt.as_ptr()) == 0 || gffi::g_strcmp0(arg, long_opt.as_ptr()) == 0 {
        if *i + 1 >= argc {
            let name = CString::new(APP_DIR_NAME).unwrap_or_default();
            gffi::g_printerr(tr("%s: option '%s' requires an argument\n").as_ptr(), name.as_ptr(), arg);
            print_usage(false);
            std::process::exit(2);
        }
        *i += 1;
        return *argv.add(*i as usize);
    }
    let long = long_opt.to_bytes();
    let bytes = CStr::from_ptr(arg).to_bytes();
    if bytes.starts_with(long) && bytes.get(long.len()) == Some(&b'=') {
        return arg.add(long.len() + 1);
    }
    null()
}

/// Large buffers (decoded images, above all) go back to the system when
/// freed. glibc raises its mmap threshold up to 32 MB after the first large
/// free, so buffers below that end up in the arena of the worker thread that
/// freed them and stay resident: browsing photos kept hundreds of MB that
/// were free (docs/performance.md). A fixed threshold also stops that raise.
fn tune_malloc() {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    // SAFETY: plain calls; mallopt() takes any value
    unsafe {
        // glibc's own variable, when set, wins (to measure another threshold)
        if gffi::g_getenv(c"MALLOC_MMAP_THRESHOLD_".as_ptr()).is_null() {
            libc::mallopt(libc::M_MMAP_THRESHOLD, 4 * 1024 * 1024);
        }
    }
}

/// The entry point of the application, called by the program (rust/lookinfiles)
///
/// # Safety
/// argv holds argc NUL-terminated strings, as main() receives them.
pub unsafe extern "C" fn lookin_main(argc: c_int, argv: *mut *mut c_char) -> c_int {
    // Started by ssh to ask for a password: ask the running instance, no window
    if ssh_askpass_is_helper(argc) {
        let args: Vec<&[u8]> = (0..argc.max(0) as usize).map(|i| crate::glib::cstr(*argv.add(i)).unwrap_or_default()).collect();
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
    let mut config_dir = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_config_path()));
    let first_launch = gffi::g_file_test(config_dir, gffi::G_FILE_TEST_IS_DIR) == 0;
    gffi::g_free(config_dir.cast());
    // Preferences (settings.ini), then the command line over them
    let prefs = settings_store_load(&settings_store_path());
    preferences::preferences_apply_ssh(prefs.ssh); // before any connection
    profile::mark("settings");
    let mut win_width = prefs.width;
    let mut win_height = prefs.height;
    let mut default_editor_mode = preferences::preferences_editor_mode(prefs.editor);
    let mut target: *const c_char = null(); // <file> or <folder> argument
    let mut options_done = false;
    let mut target_is_note = false;
    let name = CString::new(APP_DIR_NAME).unwrap_or_default();
    let mut i: c_int = 1;
    while i < argc {
        let arg = *argv.add(i as usize);
        let bytes = CStr::from_ptr(arg).to_bytes();
        let mut val: *const c_char;
        if options_done || bytes.first() != Some(&b'-') || bytes.len() == 1 {
            if !target.is_null() {
                gffi::g_printerr(tr("%s: only one file or folder can be given\n").as_ptr(), name.as_ptr());
                print_usage(false);
                return 2;
            }
            target = arg;
        } else if bytes == b"--" {
            options_done = true;
        } else if bytes == b"-h" || bytes == b"--help" {
            print_usage(true);
            return 0;
        } else if bytes == b"-V" || bytes == b"--version" {
            let mut out = std::io::stdout().lock();
            let _ = writeln!(out, "{} {APP_VERSION}", APP_NAME.to_string_lossy());
            let _ = out.flush();
            return 0;
        } else if bytes == b"-n" || bytes == b"--note" {
            target_is_note = true;
        } else if bytes == b"-f" || bytes == b"--fullscreen" {
            start_fullscreen = true;
        } else if {
            val = option_value(argc, argv, &mut i, c"-e", c"--editor");
            !val.is_null()
        } {
            match parse_editor_mode(val) {
                Some(mode) => default_editor_mode = mode,
                None => {
                    gffi::g_printerr(tr("%s: unknown editor '%s' (expected emacs, vim or notepad)\n").as_ptr(),
                                     name.as_ptr(), val);
                    return 2;
                }
            }
        } else if {
            val = option_value(argc, argv, &mut i, c"-s", c"--size");
            !val.is_null()
        } {
            match parse_size(val) {
                Some((w, h)) => (win_width, win_height) = (w, h),
                None => gffi::g_printerr(
                    tr("[ Invalid size '%s': expected format WIDTHxHEIGHT (e.g. --size 1920x1080) ]\n").as_ptr(), val),
            }
        } else {
            gffi::g_printerr(tr("%s: unknown option '%s'\n").as_ptr(), name.as_ptr(), arg);
            print_usage(false);
            return 2;
        }
        i += 1;
    }

    if target_is_note && target.is_null() {
        gffi::g_printerr(tr("%s: option '-n' needs a note name\n").as_ptr(), name.as_ptr());
        print_usage(false);
        return 2;
    }

    gffi::g_set_prgname(name.as_ptr());
    let app_name = APP_NAME.to_owned();
    gffi::g_set_application_name(app_name.as_ptr());

    // Force GTK 4 built-in Default dark theme to avoid GTK 3 system theme CSS errors
    gffi::g_setenv(c"GTK_THEME".as_ptr(), c"Default:dark".as_ptr(), TRUE);

    // Prefer classic playbin in GstPlay to avoid decodebin3 collection assertions
    gffi::g_setenv(c"GST_PLAY_USE_PLAYBIN3".as_ptr(), c"0".as_ptr(), FALSE);

    gtk::gtk_init();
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
    let dark_theme = theme_apply_saved();
    profile::mark("theme");
    let settings = gtk::gtk_settings_get_default();
    if !settings.is_null() {
        gobject::g_object_set(settings.cast(), c"gtk-theme-name".as_ptr(), c"Default".as_ptr(),
                              c"gtk-application-prefer-dark-theme".as_ptr(), dark_theme, null::<c_char>());
    }

    // Get current directory
    let cwd_alloc = gffi::g_get_current_dir();
    let mut cwd: *const c_char = if !cwd_alloc.is_null() { cwd_alloc } else { gffi::g_get_home_dir() };
    if cwd.is_null() {
        cwd = c"/".as_ptr();
    }

    // Optional CLI argument: folder to display, or file to edit (default: cwd)
    let mut start_dir: *const c_char = cwd;
    let mut target_dir: *mut c_char = null_mut(); // parent directory of the file to edit
    let mut start_file: *mut c_char = null_mut(); // absolute path of the file to edit
    if !target.is_null() && !target_is_note {
        if gffi::g_file_test(target, gffi::G_FILE_TEST_IS_DIR) != 0 {
            start_dir = target;
        } else if gffi::g_file_test(target, gffi::G_FILE_TEST_IS_REGULAR) != 0 {
            start_file = gffi::g_canonicalize_filename(target, cwd);
            target_dir = gffi::g_path_get_dirname(start_file);
            start_dir = target_dir;
        } else {
            gffi::g_printerr(tr("[ '%s' is not a file or a directory: showing %s instead ]\n").as_ptr(), target, cwd);
        }
    }

    let built = main_window_build(win_width, win_height, start_dir, default_editor_mode, &prefs,
                                  if argc > 0 { *argv } else { null_mut() });
    let app = built.app;
    let window = built.window;
    let main_loop = (*app).main_loop;

    if start_fullscreen {
        gtk::gtk_window_fullscreen(window.cast());
    }

    select_first_row(app);
    gtk::gtk_widget_grab_focus(built.tree_view);
    workspace::workspace_apply_default_layout(app); // saved default layout (Alt+L), if any
    let handler = std::mem::transmute::<*const (), unsafe extern "C" fn()>(on_window_close_request as *const ());
    gobject::g_signal_connect_data(window.cast(), c"close-request".as_ptr(), Some(handler), app.cast(), None, 0);
    if target.is_null() {
        session::session_restore(app); // the workspaces of the last session, if any
    }
    if target_is_note {
        let note_path = notes_find_or_create(app, target);
        if !note_path.is_null() {
            if (*app).sidebar_view != SIDEBAR_VIEW_NOTES {
                toggle_notes_view(app);
            }
            if note_type_from_filename(crate::glib::cstr(note_path).unwrap_or_default()) == NOTE_TYPE_CANVAS {
                select_by_path(app, note_path);
                let title = gffi::g_path_get_basename(note_path);
                // ".canvas"
                if let Some(dot) = CStr::from_ptr(title).to_bytes().iter().rposition(|&c| c == b'.') {
                    *title.add(dot) = 0;
                }
                canvas_view_open(app, note_path, title);
                gffi::g_free(title.cast());
            } else {
                open_start_file(app, note_path);
            }
            gffi::g_free(note_path.cast());
        } else {
            gffi::g_printerr(tr("[ Invalid note name '%s': expected Title or Notebook/Title ]\n").as_ptr(), target);
        }
    } else if !start_file.is_null() {
        open_start_file(app, start_file);
    }
    gffi::g_free(start_file.cast());
    gffi::g_free(target_dir.cast());
    gffi::g_free(cwd_alloc.cast());
    layout_history::layout_history_init(app);
    if first_launch || prefs.welcome != 0 {
        welcome_tab_show(app);
    }
    if first_launch {
        config_dir = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_config_path()));
        gffi::g_mkdir_with_parents(config_dir, 0o700); // the next launch is not a first one
        gffi::g_free(config_dir.cast());
    }

    profile::mark("main loop");
    gffi::g_main_loop_run(main_loop);
    profile::report(); // LOOKIN_PROFILE: frames, CPU time, memory at exit

    audio_preview_free(app);
    video_preview_free(app);
    editor_save_all_buffers(app);
    code_intel_shutdown(app); // language servers: shutdown, exit
    code_diag_shutdown(app);
    debug_free(app); // a debug session ended
    latex_build_free(app); // a running compilation stopped
    task_run_free(app); // a running task stopped
    latex_sync_free(app);
    fs_watch_free(app);
    editor_watch_free(app);
    diff_tab_free(app);
    git_tab_cleanup(app);
    panels_free(app);
    if !(*app).git_state.is_null() {
        git_state_free((*app).git_state as *mut GitState);
        (*app).git_state = null_mut();
    }
    if !(*app).expanded_paths.is_null() {
        gffi::g_hash_table_destroy((*app).expanded_paths);
        (*app).expanded_paths = null_mut();
    }
    search_free(app);
    bookmarks_free(app);
    notes_free(app);
    remote_free(app);
    remote_session_shutdown(); // after remote_free(): its SFTP sessions go through the masters
    org_fold_free(app);
    preview_folding_free(app);
    preview_location_free(app);
    preview_sync_free(app);
    preview_state_free(app);
    sidebar_free(app);
    topbar::topbar_free(app);
    layout_history::layout_history_free(app);
    workspace::workspace_view_free(app);
    status_bar_free(app);
    if !(*app).dir_cancellable.is_null() {
        gtk4::gio::ffi::g_cancellable_cancel((*app).dir_cancellable);
        gobject::g_object_unref((*app).dir_cancellable.cast());
        (*app).dir_cancellable = null_mut();
    }
    cancel_git_status_scan(app);
    if !(*app).preview_cancellable.is_null() {
        gtk4::gio::ffi::g_cancellable_cancel((*app).preview_cancellable);
        gobject::g_object_unref((*app).preview_cancellable.cast());
        (*app).preview_cancellable = null_mut();
    }
    for i in 0..(*app).num_workspaces {
        let ws = (&raw mut (*app).workspaces).cast::<VirtualLayout>().add(i as usize);
        editor_free_tabs(app, (*ws).editors, (i == (*app).current_ws) as c_int);
        (*ws).editors = null_mut();
        if !(*ws).editor_panel.is_null() {
            let panel = (*ws).editor_panel;
            (*ws).editor_panel = null_mut();
            gobject::g_object_unref(panel.cast());
        }
        gffi::g_free((*ws).remote_id.cast());
        (*ws).remote_id = null_mut();
    }
    #[cfg(have_vte)]
    terminal_free(app);
    app_events_free(app);

    gffi::g_main_loop_unref(main_loop);

    0
}

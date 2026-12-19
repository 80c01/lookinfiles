//! The start of a debug session (debug_session.rs, split for its size):
//! the adapter launched and configured, its events, the configurations,
//! the program asked, the build first, Python.

use super::*;

// --- Starting ---

pub(super) unsafe fn on_breakpoints_set(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    let s = (*r).s;
    let path = (*r).data as *const c_char;
    if !msg.is_some_and(|m| m.success) {
        report_failure(s, msg, tr_static("The breakpoints could not be set"));
        return;
    }
    let flags = dap_parse_breakpoints(msg.and_then(|m| m.body()));
    let mut k = 0usize;
    for &bp in &(*s).breakpoints {
        if libc::strcmp((*bp).path, path) != 0 {
            continue;
        }
        if let Some(&(verified, _)) = flags.get(k) {
            (*bp).verified = verified;
        }
        k += 1;
    }
    diff_gutter_queue_draw_all();
}

pub(super) unsafe fn send_breakpoints(s: S, path: *const c_char) {
    let mut lines: Vec<c_int> = Vec::new();
    for &bp in &(*s).breakpoints {
        if libc::strcmp((*bp).path, path) != 0 {
            continue;
        }
        lines.push(line_of(bp));
        (*bp).verified = false;
    }
    let p = String::from_utf8_lossy(crate::glib::cstr(path).unwrap_or_default()).into_owned();
    request(s, "setBreakpoints", Some(dap_args_set_breakpoints(&p, &lines, &[])),
            on_breakpoints_set, gffi::g_strdup(path).cast(), Some(free_g));
}

pub(super) unsafe fn on_configured(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    if !msg.is_some_and(|m| m.success) {
        report_failure((*r).s, msg, tr_static("The debug adapter refused the configuration"));
    }
}

/// initialized: the breakpoints of each file, then configurationDone
pub(super) unsafe fn configure(s: S) {
    let mut paths: Vec<&CStr> = Vec::new();
    let bps = (*s).breakpoints.clone();
    for bp in bps {
        let path = CStr::from_ptr((*bp).path);
        if !paths.contains(&path) {
            paths.push(path);
            send_breakpoints(s, (*bp).path);
        }
    }
    if (*s).caps.configuration_done {
        request(s, "configurationDone", None, on_configured, null_mut(), None);
    }
    if (*s).state == DEBUG_STATE_STARTING {
        set_state(s, DEBUG_STATE_RUNNING, (*s).program);
    }
}

pub(super) fn is(ev: &[u8], name: &[u8]) -> bool {
    ev == name
}

/// An event of the session's adapter (the session outlives its client)
pub(super) fn on_event(s: S, c: &DapClient, msg: &DapMessage) {
    // SAFETY: the session of the client, alive while it runs
    unsafe {
        if !(*s).client.as_ref().is_some_and(|own| own.is(c)) {
            return;
        }
        let ev = msg.event.as_deref().unwrap_or("").as_bytes();
        if is(ev, b"initialized") {
            configure(s);
        } else if is(ev, b"stopped") {
            on_stopped(s, msg.body());
        } else if is(ev, b"continued") {
            if (*s).state == DEBUG_STATE_STOPPED {
                set_state(s, DEBUG_STATE_RUNNING, (*s).program);
                clear_current(s);
            }
        } else if is(ev, b"output") {
            let (text, category) = dap_parse_output(msg.body());
            let category = category.as_deref();
            if let Some(text) = text.filter(|_| category != Some("telemetry")) {
                let kind = match category {
                    Some("stderr") => DEBUG_OUT_ERROR,
                    Some("console" | "important") => DEBUG_OUT_INFO,
                    _ => DEBUG_OUT_PROGRAM,
                };
                let text = crate::glib::cstring(text.as_bytes());
                debug_tab_append((*s).app, text.as_ptr(), kind);
            }
        } else if is(ev, b"exited") {
            let format = tr("The program exited with code %d\n");
            let text = gffi::g_strdup_printf(format.as_ptr(), dap_parse_exited(msg.body()));
            debug_tab_append((*s).app, text, DEBUG_OUT_INFO);
            gffi::g_free(text.cast());
        } else if is(ev, b"breakpoint") {
            // A breakpoint resolved later (GDB: once the program's symbols load)
            if let Some(ev) = dap_parse_breakpoint_event(msg.body()).filter(|e| e.line > 0) {
                if let Some(path) = &ev.path {
                    let path = crate::glib::cstring(path.as_bytes());
                    let canon = gffi::g_canonicalize_filename(path.as_ptr(), null());
                    for &bp in &(*s).breakpoints {
                        if libc::strcmp((*bp).path, canon) == 0 && line_of(bp) == ev.line {
                            (*bp).verified = ev.verified;
                        }
                    }
                    gffi::g_free(canon.cast());
                    diff_gutter_queue_draw_all();
                }
            }
        } else if is(ev, b"terminated") {
            end_session(s, tr_static("The debug session ended"));
        }
    }
}

pub(super) fn on_error_text(s: S, c: &DapClient, text: &str) {
    // SAFETY: as on_event()
    unsafe {
        if (*s).client.as_ref().is_some_and(|own| own.is(c)) {
            let text = crate::glib::cstring(text.as_bytes());
            debug_tab_append((*s).app, text.as_ptr(), DEBUG_OUT_ERROR);
        }
    }
}

pub(super) fn on_gone(s: S, c: &DapClient) {
    // SAFETY: as on_event()
    unsafe {
        if (*s).client.as_ref().is_some_and(|own| own.is(c)) {
            end_session(s, tr_static("The debug adapter ended"));
        }
    }
}

pub(super) unsafe fn on_launched(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    if !msg.is_some_and(|m| m.success) {
        report_failure((*r).s, msg, tr_static("The program could not be started"));
        debug_stop((*(*r).s).app);
    }
}

pub(super) unsafe fn on_initialized(msg: Option<&DapMessage>, r: *mut Req) {
    if !req_current(r) {
        return;
    }
    let s = (*r).s;
    if !msg.is_some_and(|m| m.success) {
        report_failure(s, msg, tr_static("The debug adapter did not start"));
        debug_stop((*s).app);
        return;
    }
    (*s).caps = dap_parse_capabilities(msg.and_then(|m| m.body()));
    let args = crate::glib::cstr((*s).launch_args).map(|a| String::from_utf8_lossy(a).into_owned());
    request(s, "launch", args, on_launched, null_mut(), None);
}

/// Start the adapter of the session's argv with its launch arguments
pub(super) unsafe fn launch(s: S) {
    debug_tab_show((*s).app, TRUE);
    debug_tab_clear((*s).app);
    (*s).generation = (*s).generation.wrapping_add(1);
    let mut argv: Vec<&std::ffi::OsStr> = Vec::new();
    let mut p = (*s).adapter_argv as *const *mut c_char;
    while !p.is_null() && !(*p).is_null() {
        argv.push(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(CStr::from_ptr(*p).to_bytes()));
        p = p.add(1);
    }
    let cwd = crate::glib::cstr((*s).cwd).map(|c| std::path::Path::new(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(c)));
    let started = dap_client_new(&argv, cwd,
                                 Some(Box::new(move |c: &DapClient, msg: &DapMessage| on_event(s, c, msg))),
                                 Some(Box::new(move |c: &DapClient, text: &str| on_error_text(s, c, text))),
                                 Some(Box::new(move |c: &DapClient| on_gone(s, c))));
    match started {
        Ok(c) => (*s).client = Some(c),
        Err(err) => {
            let format = tr("%s could not start: %s\n");
            let message = crate::glib::cstring(err.message().as_bytes());
            let text = gffi::g_strdup_printf(format.as_ptr(), (*s).adapter_name, message.as_ptr());
            debug_tab_append((*s).app, text, DEBUG_OUT_ERROR);
            gffi::g_free(text.cast());
            set_state(s, DEBUG_STATE_IDLE, null());
            return;
        }
    }
    (*s).caps = DapCapabilities::default();
    (*s).thread_id = 0;
    let format = tr("Debugging %s with %s\n");
    let text = gffi::g_strdup_printf(format.as_ptr(), (*s).program, (*s).adapter_name);
    debug_tab_append((*s).app, text, DEBUG_OUT_INFO);
    gffi::g_free(text.cast());
    set_state(s, DEBUG_STATE_STARTING, (*s).program);
    let name = String::from_utf8_lossy(crate::glib::cstr((*s).adapter_name).unwrap_or_default()).into_owned();
    request(s, "initialize", Some(dap_args_initialize(&name)), on_initialized, null_mut(), None);
}

/// A file of the configuration folder. Caller frees.
pub(super) unsafe fn config_file(name: &CStr) -> *mut c_char {
    let dir = crate::glib::strdup(&crate::glib::path_bytes(&crate::core::app_paths::app_config_path()));
    let path = gffi::g_build_filename(dir, name.as_ptr(), null::<c_char>());
    gffi::g_free(dir.cast());
    path
}

pub(super) unsafe fn save_configs(s: S) {
    let saved = (*s).configs.borrow().save();
    if let Err(err) = saved {
        let format = tr("The debug configuration was not saved: %s");
        let message = crate::glib::cstring(err.message().as_bytes());
        let text = gffi::g_strdup_printf(format.as_ptr(), message.as_ptr());
        app_notice((*s).app, text, FALSE);
        gffi::g_free(text.cast());
    }
}

pub(super) unsafe fn is_program(full: *const c_char) -> bool {
    !full.is_null() && gffi::g_file_test(full, FILE_TEST_IS_EXECUTABLE) != FALSE
        && gffi::g_file_test(full, FILE_TEST_IS_DIR) == FALSE
}

/// The program of a compiled project and its arguments, asked (the ones of
/// the project's configuration, else its newest executable, offered); FALSE
/// when cancelled
pub(super) unsafe fn ask_program(s: S, root: *const c_char, program: &mut *mut c_char, args: &mut *mut *mut c_char) -> bool {
    let cfg = (*s).configs.borrow_mut().get(&c_text(root)).clone();
    let prog_text = if !cfg.program.is_empty() {
        crate::glib::strdup(cfg.program.as_bytes())
    } else {
        let found = debug_launch_programs(crate::glib::cstr(root), 1);
        crate::glib::strdup(found.first().map_or(&b""[..], |p| p))
    };
    let dlg = app_dialog_new_empty(tr_static("Debug a Program"), (*(*s).app).window);
    app_dialog_add_button(dlg.cast(), tr_static("_Cancel"), APP_RESPONSE_CANCEL);
    app_dialog_add_button(dlg.cast(), tr_static("_Debug"), APP_RESPONSE_OK);
    app_dialog_set_width(dlg.cast(), 520);
    app_dialog_set_default_response(dlg.cast(), APP_RESPONSE_OK);
    let grid = gtk::gtk_grid_new();
    gtk::gtk_grid_set_row_spacing(grid.cast(), 8);
    gtk::gtk_grid_set_column_spacing(grid.cast(), 10);
    gtk::gtk_widget_set_margin_top(grid, 14);
    gtk::gtk_widget_set_margin_bottom(grid, 14);
    gtk::gtk_widget_set_margin_start(grid, 16);
    gtk::gtk_widget_set_margin_end(grid, 16);
    let l1 = gtk::gtk_label_new_with_mnemonic(tr_static("_Program"));
    gtk::gtk_label_set_xalign(l1.cast(), 0.0);
    let e1 = gtk::gtk_entry_new();
    gtk::gtk_editable_set_text(e1.cast(), prog_text);
    gtk::gtk_entry_set_activates_default(e1.cast(), TRUE);
    gtk::gtk_widget_set_hexpand(e1, TRUE);
    gtk::gtk_label_set_mnemonic_widget(l1.cast(), e1);
    let l2 = gtk::gtk_label_new_with_mnemonic(tr_static("_Arguments"));
    gtk::gtk_label_set_xalign(l2.cast(), 0.0);
    let e2 = gtk::gtk_entry_new();
    let cfg_args = crate::glib::cstring(cfg.args.as_bytes());
    gtk::gtk_editable_set_text(e2.cast(), cfg_args.as_ptr());
    gtk::gtk_entry_set_activates_default(e2.cast(), TRUE);
    gtk::gtk_label_set_mnemonic_widget(l2.cast(), e2);
    let note = gtk::gtk_label_new(tr_static("The program built with debugging information (-g), relative to the project folder or absolute; the arguments as a shell would split them. The Configuration of the Debug tab sets the rest."));
    gtk::gtk_label_set_wrap(note.cast(), TRUE);
    gtk::gtk_label_set_xalign(note.cast(), 0.0);
    gtk::gtk_widget_add_css_class(note, c"dim-label".as_ptr());
    gtk::gtk_grid_attach(grid.cast(), l1, 0, 0, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), e1, 1, 0, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), l2, 0, 1, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), e2, 1, 1, 1, 1);
    gtk::gtk_grid_attach(grid.cast(), note, 0, 2, 2, 1);
    gtk::gtk_box_append(app_dialog_get_content_area(dlg.cast()).cast(), grid);
    gffi::g_free(prog_text.cast());
    let mut ok = false;
    while app_dialog_run(dlg.cast(), e1) == APP_RESPONSE_OK {
        let p = gtk::gtk_editable_get_text(e1.cast());
        let a = gtk::gtk_editable_get_text(e2.cast());
        let (p, a) = (c_text(p), c_text(a));
        let full = c_path(debug_config_path(crate::glib::cstr(root), &p));
        let mut argv: *mut *mut c_char = null_mut();
        if !is_program(full) {
            gtk::gtk_widget_add_css_class(e1, c"error".as_ptr());
        } else {
            match debug_config_split_args(&a) {
                Ok(v) => argv = c_strv(&v),
                Err(_) => gtk::gtk_widget_add_css_class(e2, c"error".as_ptr()),
            }
        }
        if !argv.is_null() {
            *program = gffi::g_strdup(full);
            *args = argv;
            {
                let mut store = (*s).configs.borrow_mut();
                let c = store.get(&c_text(root));
                c.program = p;
                c.args = a;
            }
            save_configs(s);
            ok = true;
        }
        gffi::g_free(full.cast());
        if ok {
            break;
        }
    }
    app_dialog_destroy(dlg.cast());
    ok
}

/// The program's environment: the pairs of the configuration, the virtual
/// environment of the Python that runs it active (as `activate` does);
/// GDB replaces the whole environment: the window's with them. NULL with a
/// notice when the pairs are wrong.
pub(super) unsafe fn program_env(s: S, adapter: c_int, cfg: &DebugConfig, python: *const c_char) -> *mut *mut c_char {
    let mut pairs = match debug_config_split_env(&cfg.env) {
        Ok(p) => p,
        Err(err) => {
            let format = tr("The environment of the debug configuration is wrong: %s");
            let message = crate::glib::cstring(err.message().as_bytes());
            let text = gffi::g_strdup_printf(format.as_ptr(), message.as_ptr());
            app_notice((*s).app, text, FALSE);
            gffi::g_free(text.cast());
            return null_mut();
        }
    };
    let venv = crate::glib::cstr(python).and_then(ipynb_python::venv_of);
    if let Some(venv) = venv {
        let active = ipynb_python::venv_environ(&venv, None);
        let mut all: Vec<String> = Vec::new();
        for keep in [&b"VIRTUAL_ENV"[..], b"PATH"] {
            if let Some(v) = ipynb_python::environ_getenv(&active, keep) {
                all.push(String::from_utf8_lossy(&[keep, b"=", v].concat()).into_owned());
            }
        }
        all.append(&mut pairs); // theirs win
        pairs = all;
    }
    if adapter == DEBUG_ADAPTER_GDB && !pairs.is_empty() {
        let merged = debug_config_merge_env(gtk4::glib::environ(), &pairs);
        return c_strv(&merged.iter().map(|v| v.as_encoded_bytes()).collect::<Vec<&[u8]>>());
    }
    c_strv(&pairs)
}

/// The adapter's command and the program to launch, then the session (the
/// arguments taken; python: the Python that runs a Python program)
#[allow(clippy::too_many_arguments)]
pub(super) unsafe fn launch_program(s: S, adapter: c_int, argv: *mut *mut c_char, name: *mut c_char, root: *mut c_char,
                         program: *const c_char, args: *mut *mut c_char, cfg: &DebugConfig,
                         python: *const c_char, debuggee: *const c_char) {
    let cwd = c_path(debug_config_path(crate::glib::cstr(root), &cfg.cwd));
    let mut env: *mut *mut c_char = null_mut();
    if !cwd.is_null() && gffi::g_file_test(cwd, FILE_TEST_IS_DIR) == FALSE {
        let format = tr("The folder of the debug configuration is not there: %s");
        let text = gffi::g_strdup_printf(format.as_ptr(), cwd);
        app_notice((*s).app, text, FALSE);
        gffi::g_free(text.cast());
    } else {
        env = program_env(s, adapter, cfg, python);
    }
    if env.is_null() {
        gffi::g_free(cwd.cast());
        gffi::g_strfreev(argv);
        gffi::g_free(name.cast());
        gffi::g_free(root.cast());
        gffi::g_strfreev(args);
        return;
    }
    gffi::g_strfreev((*s).adapter_argv);
    (*s).adapter_argv = argv;
    gffi::g_free((*s).adapter_name.cast());
    (*s).adapter_name = name;
    (*s).adapter = adapter;
    gffi::g_free((*s).cwd.cast());
    (*s).cwd = root;
    let module = adapter == DEBUG_ADAPTER_DEBUGPY && !cfg.module.is_empty();
    let module_c = crate::glib::cstring(cfg.module.as_bytes());
    let (args_v, env_v) = (strv_vec(args), strv_vec(env));
    let l = DebugLaunch {
        program: crate::glib::cstr(program).unwrap_or_default(),
        module: if module { Some(&cfg.module) } else { None },
        args: &args_v,
        cwd: crate::glib::cstr(if cwd.is_null() { root } else { cwd }),
        env: &env_v,
        python: crate::glib::cstr(debuggee),
        stop_on_entry: cfg.stop_on_entry,
        all_code: !cfg.just_my_code,
    };
    gffi::g_free((*s).launch_args.cast());
    (*s).launch_args = crate::glib::strdup(&debug_launch_arguments(adapter, &l));
    gffi::g_free((*s).program.cast());
    (*s).program = if module {
        gffi::g_strdup_printf(c"-m %s".as_ptr(), module_c.as_ptr())
    } else {
        gffi::g_path_get_basename(program)
    };
    gffi::g_strfreev(args);
    gffi::g_strfreev(env);
    gffi::g_free(cwd.cast());
    launch(s);
}

/// The program of the project's configuration, when it is still there
pub(super) unsafe fn remembered_program(s: S, root: *const c_char, program: &mut *mut c_char, args: &mut *mut *mut c_char)
                             -> bool {
    let cfg = (*s).configs.borrow_mut().get(&c_text(root)).clone();
    let full = c_path(debug_config_path(crate::glib::cstr(root), &cfg.program));
    let argv = if is_program(full) { debug_config_split_args(&cfg.args).map_or(null_mut(), |v| c_strv(&v)) } else { null_mut() };
    if argv.is_null() {
        gffi::g_free(full.cast());
        return false;
    }
    *program = full;
    *args = argv;
    true
}

// The build before debugging a compiled program: its program is asked when
// none is remembered for the project (or Ctrl+F5) once it is built

pub(super) struct Built {
    app: *mut AppData,
    result: c_int,
}

/// After the task module's own end of the task: the dialog may run a loop
pub(super) unsafe extern "C" fn built_idle(data: *mut c_void) -> Gboolean {
    let b = Box::from_raw(data as *mut Built);
    built(b.app, b.result);
    gffi::G_SOURCE_REMOVE
}

pub(super) unsafe extern "C" fn on_built(app: *mut AppData, result: c_int, _data: *mut c_void) {
    let b = Box::into_raw(Box::new(Built { app, result }));
    gffi::g_idle_add(Some(built_idle), b.cast());
}

pub(super) unsafe fn built(app: *mut AppData, result: c_int) {
    let s = session_of(app); // gone at exit
    if s.is_null() || (*s).pending_root.is_null() {
        return;
    }
    let argv = std::mem::replace(&mut (*s).pending_argv, null_mut());
    let name = std::mem::replace(&mut (*s).pending_name, null_mut());
    let root = std::mem::replace(&mut (*s).pending_root, null_mut());
    let ask = (*s).pending_ask;
    if result == TASK_RUN_FAILED {
        app_notice(app, tr_static("The build failed or was stopped: not debugging (Build tab)"), FALSE);
        gffi::g_strfreev(argv);
        gffi::g_free(name.cast());
        gffi::g_free(root.cast());
        return;
    }
    let mut program: *mut c_char = null_mut();
    let mut args: *mut *mut c_char = null_mut();
    if (ask || !remembered_program(s, root, &mut program, &mut args)) && !ask_program(s, root, &mut program, &mut args) {
        gffi::g_strfreev(argv);
        gffi::g_free(name.cast());
        gffi::g_free(root.cast());
        return;
    }
    let cfg = (*s).configs.borrow_mut().get(&c_text(root)).clone();
    launch_program(s, (*s).pending_adapter, argv, name, root, program, args, &cfg, null(), null());
    gffi::g_free(program.cast());
}

/// A Python program: the configuration's script or module, else the file of
/// the tab, run by the configuration's Python (else the one found)
pub(super) unsafe fn start_python(s: S, tab: *mut EditorTab, root: *mut c_char) {
    if gtk::gtk_text_buffer_get_modified((*tab).buffer) != FALSE && tab == editor_current_tab((*s).app) {
        editor_save_current((*s).app);
    }
    let cfg = (*s).configs.borrow_mut().get(&c_text(root)).clone();
    let dir = gffi::g_path_get_dirname((*tab).path);
    let choices = config_file(c"jupyter.ini");
    let cfg_python = crate::glib::cstring(cfg.python.as_bytes());
    let python = c_path(debug_launch_python(crate::glib::cstr(cfg_python.as_ptr()), crate::glib::cstr(root),
                                            crate::glib::cstr(dir), crate::glib::cstr(choices), &debug_find_in_path));
    gffi::g_free(choices.cast());
    gffi::g_free(dir.cast());
    let found = debug_launch_python_adapter(crate::glib::cstr(python), &debug_find_in_path);
    let adapter = found.adapter;
    let argv = if adapter == DEBUG_ADAPTER_NONE { null_mut() } else { c_strv(&found.argv) };
    let name = if adapter == DEBUG_ADAPTER_NONE { null_mut() } else { crate::glib::strdup(found.name.as_bytes()) };
    let debuggee = c_path(found.debuggee);
    let mut program = if !cfg.module.is_empty() { null_mut() } else { c_path(debug_config_path(crate::glib::cstr(root), &cfg.program)) };
    if cfg.module.is_empty() && program.is_null() {
        program = gffi::g_strdup((*tab).path);
    }
    let args = debug_config_split_args(&cfg.args).map_or(null_mut(), |v| c_strv(&v));
    let problem = if adapter == DEBUG_ADAPTER_NONE {
        tr_static("Debugging Python needs python3 with debugpy (pip install debugpy)")
    } else if !program.is_null() && gffi::g_file_test(program, FILE_TEST_IS_REGULAR) == FALSE {
        tr_static("The script of the debug configuration is not there")
    } else if args.is_null() {
        tr_static("The arguments of the debug configuration have an open quote")
    } else {
        null()
    };
    if !problem.is_null() {
        msg_tab((*s).app, tab, problem);
        gffi::g_strfreev(argv);
        gffi::g_free(name.cast());
        gffi::g_free(root.cast());
        gffi::g_strfreev(args);
    } else {
        let runs = if debuggee.is_null() { python } else { debuggee };
        launch_program(s, adapter, argv, name, root, program, args, &cfg, runs, debuggee);
    }
    gffi::g_free(program.cast());
    gffi::g_free(python.cast());
    gffi::g_free(debuggee.cast());
}

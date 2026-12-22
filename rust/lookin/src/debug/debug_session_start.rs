//! The start of a debug session (debug_session.rs, split for its size):
//! the adapter launched and configured, its events, the configurations,
//! the program asked, the build first, Python.

use crate::core::app_types::App;
use crate::core::app_types::app_static;
use super::*;
use crate::widgets::dialog::{window_of, AppDialog};

// --- Starting ---

pub(super) fn on_breakpoints_set(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let s = &r.s;
    let path = r.text().unwrap_or_default();
    if !msg.is_some_and(|m| m.success) {
        report_failure(s, msg, tr_cstr("The breakpoints could not be set"));
        return;
    }
    let flags = dap_parse_breakpoints(msg.and_then(|m| m.body()));
    let mut k = 0usize;
    for bp in s.breakpoints.borrow_mut().iter_mut() {
        if bp.path != path {
            continue;
        }
        if let Some(&(verified, _)) = flags.get(k) {
            bp.verified = verified;
        }
        k += 1;
    }
    crate::widgets::diff_gutter::queue_draw_all();
}

pub(super) fn send_breakpoints(s: &S, path: &[u8]) {
    let mut lines: Vec<c_int> = Vec::new();
    for bp in s.breakpoints.borrow_mut().iter_mut() {
        if bp.path != path {
            continue;
        }
        lines.push(bp.line_now());
        bp.verified = false;
    }
    let p = String::from_utf8_lossy(path).into_owned();
    request(s, "setBreakpoints", Some(dap_args_set_breakpoints(&p, &lines, &[])), on_breakpoints_set,
            ReqData::Text(path.to_vec()));
}

pub(super) fn on_configured(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    if !msg.is_some_and(|m| m.success) {
        report_failure(&r.s, msg, tr_cstr("The debug adapter refused the configuration"));
    }
}

/// initialized: the breakpoints of each file, then configurationDone
pub(super) fn configure(s: &S) {
    let mut paths: Vec<Vec<u8>> = Vec::new();
    let bps: Vec<Vec<u8>> = s.breakpoints.borrow().iter().map(|bp| bp.path.clone()).collect();
    for path in bps {
        if !paths.contains(&path) {
            send_breakpoints(s, &path);
            paths.push(path);
        }
    }
    if s.caps.get().configuration_done {
        request(s, "configurationDone", None, on_configured, ReqData::None);
    }
    if s.state.get() == DEBUG_STATE_STARTING {
        set_state_program(s, DEBUG_STATE_RUNNING);
    }
}

pub(super) fn is(ev: &[u8], name: &[u8]) -> bool {
    ev == name
}

/// An event of the session's adapter
pub(super) fn on_event(s: &S, c: &DapClient, msg: &DapMessage) {
    if !s.owns(c) {
        return;
    }
    let ev = msg.event.as_deref().unwrap_or("").as_bytes();
    if is(ev, b"initialized") {
        configure(s);
    } else if is(ev, b"stopped") {
        on_stopped(s, msg.body());
    } else if is(ev, b"continued") {
        if s.state.get() == DEBUG_STATE_STOPPED {
            set_state_program(s, DEBUG_STATE_RUNNING);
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
            append(s, text.as_bytes(), kind);
        }
    } else if is(ev, b"exited") {
        let text = printf(&tr("The program exited with code %d\n"), &[Arg::D(dap_parse_exited(msg.body()))]);
        append(s, &text, DEBUG_OUT_INFO);
    } else if is(ev, b"breakpoint") {
        // A breakpoint resolved later (GDB: once the program's symbols load)
        if let Some(ev) = dap_parse_breakpoint_event(msg.body()).filter(|e| e.line > 0) {
            if let Some(path) = &ev.path {
                let canon = crate::glib::canonicalize_filename(path.as_bytes(), None);
                for bp in s.breakpoints.borrow_mut().iter_mut() {
                    if bp.path == canon && bp.line_now() == ev.line {
                        bp.verified = ev.verified;
                    }
                }
                crate::widgets::diff_gutter::queue_draw_all();
            }
        }
    } else if is(ev, b"terminated") {
        end_session(s, Some(tr_cstr("The debug session ended")));
    }
}

pub(super) fn on_error_text(s: &S, c: &DapClient, text: &str) {
    if s.owns(c) {
        append(s, text.as_bytes(), DEBUG_OUT_ERROR);
    }
}

pub(super) fn on_gone(s: &S, c: &DapClient) {
    if s.owns(c) {
        end_session(s, Some(tr_cstr("The debug adapter ended")));
    }
}

pub(super) fn on_launched(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    if !msg.is_some_and(|m| m.success) {
        report_failure(&r.s, msg, tr_cstr("The program could not be started"));
        debug_stop(app_static(r.s.app.as_raw()));
    }
}

pub(super) fn on_initialized(msg: Option<&DapMessage>, r: &Req) {
    if !req_current(r) {
        return;
    }
    let s = &r.s;
    if !msg.is_some_and(|m| m.success) {
        report_failure(s, msg, tr_cstr("The debug adapter did not start"));
        debug_stop(app_static(s.app.as_raw()));
        return;
    }
    s.caps.set(dap_parse_capabilities(msg.and_then(|m| m.body())));
    let args = s.launch_args.borrow().clone();
    request(s, "launch", args, on_launched, ReqData::None);
}

/// Start the adapter of the session's argv with its launch arguments
pub(super) fn launch(s: &S) {
    debug_tab_show(app_static(s.app.as_raw()), true);
    debug_tab_clear(app_static(s.app.as_raw()));
    s.generation.set(s.generation.get().wrapping_add(1));
    let argv_v = s.adapter_argv.borrow().clone();
    let argv_p: Vec<std::path::PathBuf> = argv_v.iter().map(|a| crate::glib::path_from_bytes(a)).collect();
    let argv: Vec<&std::ffi::OsStr> = argv_p.iter().map(|a| a.as_os_str()).collect();
    let cwd_v = s.cwd.borrow().clone();
    let cwd_p = cwd_v.as_deref().map(crate::glib::path_from_bytes);
    let cwd = cwd_p.as_deref();
    let (w1, w2, w3) = (Rc::downgrade(s), Rc::downgrade(s), Rc::downgrade(s));
    let started = dap_client_new(&argv, cwd,
                                 Some(Box::new(move |c: &DapClient, msg: &DapMessage| {
                                     if let Some(s) = w1.upgrade() {
                                         on_event(&s, c, msg);
                                     }
                                 })),
                                 Some(Box::new(move |c: &DapClient, text: &str| {
                                     if let Some(s) = w2.upgrade() {
                                         on_error_text(&s, c, text);
                                     }
                                 })),
                                 Some(Box::new(move |c: &DapClient| {
                                     if let Some(s) = w3.upgrade() {
                                         on_gone(&s, c);
                                     }
                                 })));
    match started {
        Ok(c) => {
            s.client.replace(Some(c));
        }
        Err(err) => {
            let name = s.adapter_name.borrow().clone();
            let text = printf_strs(&tr("%s could not start: %s\n"), &[name.as_bytes(), err.message().as_bytes()]);
            append(s, &text, DEBUG_OUT_ERROR);
            set_state(s, DEBUG_STATE_IDLE, None);
            return;
        }
    }
    s.caps.set(DapCapabilities::default());
    s.thread_id.set(0);
    let program = s.program.borrow().clone().unwrap_or_else(|| b"(null)".to_vec());
    let name = s.adapter_name.borrow().clone();
    let text = printf_strs(&tr("Debugging %s with %s\n"), &[&program, name.as_bytes()]);
    append(s, &text, DEBUG_OUT_INFO);
    set_state_program(s, DEBUG_STATE_STARTING);
    request(s, "initialize", Some(dap_args_initialize(&name)), on_initialized, ReqData::None);
}

/// A file of the configuration folder
pub(super) fn config_file(name: &str) -> std::path::PathBuf {
    let dir = crate::glib::path_bytes(&crate::core::app_paths::app_config_path()).into_owned();
    crate::glib::path_from_bytes(&crate::glib::build_filename(&dir, name.as_bytes()))
}

pub(super) fn save_configs(s: &S) {
    let saved = s.configs.borrow().save();
    if let Err(err) = saved {
        let text = printf_strs(&tr("The debug configuration was not saved: %s"), &[err.message().as_bytes()]);
        notice(app_static(s.app.as_raw()), Some(&text), false);
    }
}

pub(super) fn is_program(full: Option<&[u8]>) -> bool {
    full.is_some_and(|f| file_test(f, TEST_IS_EXECUTABLE) && !file_test(f, TEST_IS_DIR))
}

/// A program and its arguments
pub(super) type Program = (Vec<u8>, Vec<Vec<u8>>);

fn args_bytes(v: Vec<String>) -> Vec<Vec<u8>> {
    v.into_iter().map(String::into_bytes).collect()
}

/// The program of a compiled project and its arguments, asked (the ones of
/// the project's configuration, else its newest executable, offered); None
/// when cancelled
pub(super) fn ask_program(s: &S, root: &[u8]) -> Option<Program> {
    let key = root_text(Some(root));
    let cfg = s.configs.borrow_mut().get(&key).clone();
    let prog_text = if !cfg.program.is_empty() {
        cfg.program.clone()
    } else {
        let found = debug_launch_programs(Some(root), 1);
        String::from_utf8_lossy(found.first().map_or(&b""[..], |p| p)).into_owned()
    };
    // SAFETY: the session's application; its window NULL or a live window
    let window = unsafe { window_of((*s.app).window.ptr()) };
    let dlg = AppDialog::new(Some(&tr("Debug a Program").to_string_lossy()), window.as_deref());
    dlg.add_button(&tr("_Cancel").to_string_lossy(), APP_RESPONSE_CANCEL);
    dlg.add_button(&tr("_Debug").to_string_lossy(), APP_RESPONSE_OK);
    dlg.set_width(520);
    dlg.set_default_response(APP_RESPONSE_OK);
    let grid = gtk4::Grid::new();
    grid.set_row_spacing(8);
    grid.set_column_spacing(10);
    grid.set_margin_top(14);
    grid.set_margin_bottom(14);
    grid.set_margin_start(16);
    grid.set_margin_end(16);
    let l1 = gtk4::Label::with_mnemonic(&tr("_Program").to_string_lossy());
    l1.set_xalign(0.0);
    let e1 = gtk4::Entry::new();
    e1.set_text(&prog_text);
    e1.set_activates_default(true);
    e1.set_hexpand(true);
    l1.set_mnemonic_widget(Some(&e1));
    let l2 = gtk4::Label::with_mnemonic(&tr("_Arguments").to_string_lossy());
    l2.set_xalign(0.0);
    let e2 = gtk4::Entry::new();
    e2.set_text(&cfg.args);
    e2.set_activates_default(true);
    l2.set_mnemonic_widget(Some(&e2));
    let note = gtk4::Label::new(Some(&tr("The program built with debugging information (-g), relative to the project folder or absolute; the arguments as a shell would split them. The Configuration of the Debug tab sets the rest.").to_string_lossy()));
    note.set_wrap(true);
    note.set_xalign(0.0);
    note.add_css_class("dim-label");
    grid.attach(&l1, 0, 0, 1, 1);
    grid.attach(&e1, 1, 0, 1, 1);
    grid.attach(&l2, 0, 1, 1, 1);
    grid.attach(&e2, 1, 1, 1, 1);
    grid.attach(&note, 0, 2, 2, 1);
    dlg.content_area().append(&grid);
    let mut chosen = None;
    while dlg.run(Some(&e1)) == APP_RESPONSE_OK {
        let (p, a) = (e1.text().to_string(), e2.text().to_string());
        let full = debug_config_path(Some(root), &p);
        let mut argv = None;
        if !is_program(full.as_deref()) {
            e1.add_css_class("error");
        } else {
            match debug_config_split_args(&a) {
                Ok(v) => argv = Some(args_bytes(v)),
                Err(_) => e2.add_css_class("error"),
            }
        }
        if let (Some(argv), Some(full)) = (argv, full) {
            {
                let mut store = s.configs.borrow_mut();
                let c = store.get(&key);
                c.program = p;
                c.args = a;
            }
            save_configs(s);
            chosen = Some((full, argv));
            break;
        }
    }
    dlg.destroy();
    chosen
}

/// The program's environment: the pairs of the configuration, the virtual
/// environment of the Python that runs it active (as `activate` does);
/// GDB replaces the whole environment: the window's with them. None with a
/// notice when the pairs are wrong.
pub(super) fn program_env(s: &S, adapter: c_int, cfg: &DebugConfig, python: Option<&[u8]>) -> Option<Vec<Vec<u8>>> {
    let mut pairs = match debug_config_split_env(&cfg.env) {
        Ok(p) => p,
        Err(err) => {
            let text = printf_strs(&tr("The environment of the debug configuration is wrong: %s"),
                                   &[err.message().as_bytes()]);
            notice(app_static(s.app.as_raw()), Some(&text), false);
            return None;
        }
    };
    let venv = python.and_then(ipynb_python::venv_of);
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
        let merged = debug_config_merge_env(glib::environ(), &pairs);
        return Some(merged.iter().map(|v| v.as_encoded_bytes().to_vec()).collect());
    }
    Some(args_bytes(pairs))
}

/// The adapter, its command and its name
pub(super) struct Adapter {
    pub(super) adapter: c_int,
    pub(super) argv: Vec<Vec<u8>>,
    pub(super) name: String,
}

/// The adapter's command and the program to launch, then the session
/// (python: the Python that runs a Python program)
#[allow(clippy::too_many_arguments)]
pub(super) fn launch_program(s: &S, adapter: Adapter, root: Option<Vec<u8>>, program: Option<&[u8]>,
                                    args: &[Vec<u8>], cfg: &DebugConfig, python: Option<&[u8]>,
                                    debuggee: Option<&[u8]>) {
    let cwd = debug_config_path(root.as_deref(), &cfg.cwd);
    let env = match &cwd {
        Some(cwd) if !file_test(cwd, TEST_IS_DIR) => {
            let text = printf_strs(&tr("The folder of the debug configuration is not there: %s"), &[cwd]);
            notice(app_static(s.app.as_raw()), Some(&text), false);
            None
        }
        _ => program_env(s, adapter.adapter, cfg, python),
    };
    let Some(env) = env else { return };
    s.adapter_argv.replace(adapter.argv);
    s.adapter_name.replace(adapter.name);
    s.adapter.set(adapter.adapter);
    let module = adapter.adapter == DEBUG_ADAPTER_DEBUGPY && !cfg.module.is_empty();
    let l = DebugLaunch {
        program: program.unwrap_or_default(),
        module: if module { Some(&cfg.module) } else { None },
        args,
        cwd: cwd.as_deref().or(root.as_deref()),
        env: &env,
        python: debuggee,
        stop_on_entry: cfg.stop_on_entry,
        all_code: !cfg.just_my_code,
    };
    s.launch_args.replace(Some(String::from_utf8_lossy(&debug_launch_arguments(adapter.adapter, &l)).into_owned()));
    s.cwd.replace(root);
    s.program.replace(Some(if module {
        format!("-m {}", cfg.module).into_bytes()
    } else {
        program.map_or_else(|| b"(null)".to_vec(), |p| crate::glib::basename(p).to_vec())
    }));
    launch(s);
}

/// The program of the project's configuration, when it is still there
pub(super) fn remembered_program(s: &S, root: &[u8]) -> Option<Program> {
    let cfg = s.configs.borrow_mut().get(&root_text(Some(root))).clone();
    let full = debug_config_path(Some(root), &cfg.program).filter(|f| is_program(Some(f)))?;
    let argv = debug_config_split_args(&cfg.args).ok()?;
    Some((full, args_bytes(argv)))
}

// The build before debugging a compiled program: its program is asked when
// none is remembered for the project (or Ctrl+F5) once it is built

pub(super) unsafe fn on_built(app: App, result: c_int, _data: *mut c_void) {
    // After the task module's own end of the task: the dialog may run a loop
    glib::idle_add_local_once(move || built(app, result));
}

pub(super) fn built(app: App, result: c_int) {
    let Some(s) = session_of(app) else { return }; // gone at exit
    let Some(p) = s.pending.take() else { return };
    if result == TASK_RUN_FAILED {
        msg_tab(app, tr_cstr("The build failed or was stopped: not debugging (Build tab)"));
        return;
    }
    let chosen = if p.ask { None } else { remembered_program(&s, &p.root) };
    let Some((program, args)) = chosen.or_else(|| ask_program(&s, &p.root)) else { return };
    let cfg = s.configs.borrow_mut().get(&root_text(Some(&p.root))).clone();
    let adapter = Adapter { adapter: p.adapter, argv: p.argv, name: p.name };
    launch_program(&s, adapter, Some(p.root), Some(&program), &args, &cfg, None, None);
}

/// A Python program: the configuration's script or module, else the file of
/// the tab, run by the configuration's Python (else the one found)
pub(super) fn start_python(s: &S, tab: *mut EditorTab, path: &[u8], root: Option<Vec<u8>>) {
    let (_, buffer) = tab_info(tab);
    if buffer.is_some_and(|b| b.is_modified()) && tab == current_tab(app_static(s.app.as_raw())) {
        editor_save_current(app_static(s.app.as_raw()));
    }
    let cfg = s.configs.borrow_mut().get(&root_text(root.as_deref())).clone();
    let path = path.to_vec();
    let dir = crate::glib::dirname(&path);
    let choices = crate::glib::path_bytes(&config_file("jupyter.ini")).into_owned();
    let python = debug_launch_python(Some(cfg.python.as_bytes()), root.as_deref(), Some(&dir), Some(&choices),
                                     &debug_find_in_path);
    let found = debug_launch_python_adapter(python.as_deref(), &debug_find_in_path);
    let debuggee = found.debuggee.clone();
    let mut program = if !cfg.module.is_empty() { None } else { debug_config_path(root.as_deref(), &cfg.program) };
    if cfg.module.is_empty() && program.is_none() {
        program = Some(path);
    }
    let args = debug_config_split_args(&cfg.args).ok().map(args_bytes);
    let problem = if found.adapter == DEBUG_ADAPTER_NONE {
        Some(tr_cstr("Debugging Python needs python3 with debugpy (pip install debugpy)"))
    } else if program.as_deref().is_some_and(|p| !file_test(p, TEST_IS_REGULAR)) {
        Some(tr_cstr("The script of the debug configuration is not there"))
    } else if args.is_none() {
        Some(tr_cstr("The arguments of the debug configuration have an open quote"))
    } else {
        None
    };
    if let Some(problem) = problem {
        msg_tab(app_static(s.app.as_raw()), problem);
        return;
    }
    let runs = debuggee.as_deref().or(python.as_deref());
    let adapter = Adapter { adapter: found.adapter, argv: found.argv, name: found.name };
    launch_program(s, adapter, root, program.as_deref(), &args.unwrap_or_default(), &cfg, runs, debuggee.as_deref());
}

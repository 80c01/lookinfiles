//! The GObject types of ssh_channel.rs: SshChannelInputStream (stdout and
//! stderr), SshChannelOutputStream (stdin) and SshChannel (GIOStream), and
//! the public entry points.

use super::*;

/// The three types, registered by glib-rs (`glib::subclass`): their instance
/// data is the Imp struct, freed when the object is finalized. The vfuncs are
/// the extern "C" functions below, set in the class structures of gio-sys.
mod gobj {
    use super::super::{core_owner_release, Core};
    use gio::subclass::prelude::*;
    use glib::translate::IntoGlib;
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicBool, AtomicPtr, Ordering};

    // Set once at creation, read from any thread (GIO streams are)

    /// SshChannelInputStream: stdout or stderr
    #[derive(Default)]
    pub struct InputImp {
        pub core: AtomicPtr<Core>,
        pub is_stderr: AtomicBool,
    }

    /// SshChannelOutputStream: stdin
    #[derive(Default)]
    pub struct OutputImp {
        pub core: AtomicPtr<Core>,
    }

    /// SshChannel (GIOStream)
    #[derive(Default)]
    pub struct ChannelImp {
        pub core: AtomicPtr<Core>,
        pub input: AtomicPtr<c_void>,
        pub output: AtomicPtr<c_void>,
        pub err: AtomicPtr<c_void>,
    }

    // Finalize (glib-rs drops the Imp, then chains up): the core loses an owner
    impl Drop for InputImp {
        fn drop(&mut self) {
            unsafe { core_owner_release(self.core.swap(null_mut(), Ordering::AcqRel)) }
        }
    }

    impl Drop for OutputImp {
        fn drop(&mut self) {
            unsafe { core_owner_release(self.core.swap(null_mut(), Ordering::AcqRel)) }
        }
    }

    impl Drop for ChannelImp {
        fn drop(&mut self) {
            unsafe { core_owner_release(self.core.swap(null_mut(), Ordering::AcqRel)) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for InputImp {
        const NAME: &'static str = "SshChannelInputStream";
        type Type = InputObj;
        type ParentType = gio::InputStream;
        fn class_init(klass: &mut Self::Class) {
            unsafe { super::input_class_init((klass as *mut Self::Class).cast()) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for OutputImp {
        const NAME: &'static str = "SshChannelOutputStream";
        type Type = OutputObj;
        type ParentType = gio::OutputStream;
        fn class_init(klass: &mut Self::Class) {
            unsafe { super::output_class_init((klass as *mut Self::Class).cast()) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ChannelImp {
        const NAME: &'static str = "SshChannel";
        type Type = ChannelObj;
        type ParentType = gio::IOStream;
        fn class_init(klass: &mut Self::Class) {
            unsafe { super::channel_class_init((klass as *mut Self::Class).cast()) }
        }
    }

    impl ObjectImpl for InputImp {}
    impl ObjectImpl for OutputImp {}
    impl ObjectImpl for ChannelImp {}
    impl InputStreamImpl for InputImp {}
    impl OutputStreamImpl for OutputImp {}
    impl IOStreamImpl for ChannelImp {}

    glib::wrapper! {
        pub struct InputObj(ObjectSubclass<InputImp>) @extends gio::InputStream;
    }
    glib::wrapper! {
        pub struct OutputObj(ObjectSubclass<OutputImp>) @extends gio::OutputStream;
    }
    glib::wrapper! {
        pub struct ChannelObj(ObjectSubclass<ChannelImp>) @extends gio::IOStream;
    }

    pub fn input_type() -> usize {
        InputImp::type_().into_glib()
    }

    pub fn output_type() -> usize {
        OutputImp::type_().into_glib()
    }

    pub fn channel_type() -> usize {
        ChannelImp::type_().into_glib()
    }

    /// GIOStream's class (chaining up dispose)
    pub fn channel_parent_class() -> *mut glib::gobject_ffi::GObjectClass {
        unsafe { ChannelImp::type_data().as_ref().parent_class().cast() }
    }

    /// The instance data of an object of the type
    /// # Safety
    /// `p` an SshChannelInputStream.
    pub unsafe fn input<'a>(p: *mut c_void) -> &'a InputImp {
        (*p.cast::<<InputImp as ObjectSubclass>::Instance>()).imp()
    }

    /// # Safety
    /// `p` an SshChannelOutputStream.
    pub unsafe fn output<'a>(p: *mut c_void) -> &'a OutputImp {
        (*p.cast::<<OutputImp as ObjectSubclass>::Instance>()).imp()
    }

    /// # Safety
    /// `p` an SshChannel.
    pub unsafe fn channel<'a>(p: *mut c_void) -> &'a ChannelImp {
        (*p.cast::<<ChannelImp as ObjectSubclass>::Instance>()).imp()
    }
}

/// SshChannel, for C an opaque GIOStream (G_DECLARE_FINAL_TYPE in the header)
#[repr(C)]
pub struct SshChannel {
    _opaque: [u8; 0],
}

/// Set a vfunc of a gio-sys class structure to one of the functions here
/// (same C signature, with void pointers for the objects)
macro_rules! vfunc {
    ($f:expr) => {{
        #[allow(clippy::missing_transmute_annotations)] // the type of the slot it fills
        let f = std::mem::transmute::<*const (), _>($f as *const ());
        f
    }};
}

unsafe fn in_core(stream: *mut c_void) -> *mut Core {
    gobj::input(stream).core.load(Ordering::Acquire)
}

unsafe fn out_core(stream: *mut c_void) -> *mut Core {
    gobj::output(stream).core.load(Ordering::Acquire)
}

unsafe fn ch_core(ch: *mut SshChannel) -> *mut Core {
    gobj::channel(ch.cast()).core.load(Ordering::Acquire)
}

unsafe fn new_task(
    source: *mut c_void,
    cancel: *mut c_void,
    cb: AsyncReady,
    ud: *mut c_void,
    tag: *const c_void,
) -> *mut c_void {
    let task = g_task_new(source, cancel, cb, ud);
    g_task_set_source_tag(task, tag);
    g_task_set_check_cancellable(task, 0);
    task
}

// ---------------------------------------------------------------------------
// SshChannelInputStream (stdout and stderr)
// ---------------------------------------------------------------------------

unsafe extern "C" fn input_read_sync(
    stream: *mut c_void,
    buffer: *mut c_void,
    count: usize,
    cancel: *mut c_void,
    error: *mut *mut GError,
) -> isize {
    let core = in_core(stream);
    let is_stderr = gobj::input(stream).is_stderr.load(Ordering::Acquire);
    if !check(!is_main_thread(), c"input_read_sync", c"!is_main_thread()") {
        return -1;
    }
    if !check(
        g_main_context_is_owner((*core).driver.context) == 0,
        c"input_read_sync",
        c"!g_main_context_is_owner(self->core->driver.context)",
    ) {
        return -1;
    }
    if g_cancellable_set_error_if_cancelled(cancel, error) != 0 {
        return -1;
    }
    let mut serr = null_mut();
    if core_is_stopped(core, &mut serr) {
        if !serr.is_null() {
            g_propagate_error(error, serr);
            return -1;
        }
        return 0;
    }
    let w = sync_waiter();
    let r = req_new(core, null_mut(), &w, cancel);
    (*r).rbuf = buffer.cast();
    (*r).count = count;
    (*r).is_stderr = is_stderr;
    req_post(core, invoke_read, r);
    sync_wait(&w, error)
}

unsafe extern "C" fn input_read_async(
    stream: *mut c_void,
    buffer: *mut c_void,
    count: usize,
    _prio: c_int,
    cancel: *mut c_void,
    cb: AsyncReady,
    ud: *mut c_void,
) {
    let core = in_core(stream);
    let is_stderr = gobj::input(stream).is_stderr.load(Ordering::Acquire);
    let task = new_task(stream, cancel, cb, ud, input_read_async as *const c_void);
    let mut err = null_mut();
    if g_cancellable_set_error_if_cancelled(cancel, &mut err) != 0 {
        g_task_return_error(task, err);
        glib::g_object_unref(task);
        return;
    }
    if core_is_stopped(core, &mut err) {
        if err.is_null() {
            g_task_return_int(task, 0);
        } else {
            g_task_return_error(task, err);
        }
        glib::g_object_unref(task);
        return;
    }
    let r = req_new(core, task, std::ptr::null(), cancel);
    (*r).rbuf = buffer.cast();
    (*r).count = count;
    (*r).is_stderr = is_stderr;
    req_post(core, invoke_read, r);
}

unsafe extern "C" fn input_read_finish(_s: *mut c_void, res: *mut c_void, e: *mut *mut GError) -> isize {
    g_task_propagate_int(res, e)
}

unsafe extern "C" fn input_close_sync(_s: *mut c_void, _c: *mut c_void, _e: *mut *mut GError) -> Gboolean {
    1
}

unsafe extern "C" fn input_close_async(s: *mut c_void, _prio: c_int, c: *mut c_void, cb: AsyncReady, ud: *mut c_void) {
    let t = g_task_new(s, c, cb, ud);
    g_task_return_boolean(t, 1);
    glib::g_object_unref(t);
}

unsafe extern "C" fn task_finish_boolean(_s: *mut c_void, res: *mut c_void, e: *mut *mut GError) -> Gboolean {
    g_task_propagate_boolean(res, e)
}

unsafe fn input_class_init(k: *mut ::gio::ffi::GInputStreamClass) {
    (*k).read_fn = vfunc!(input_read_sync);
    (*k).read_async = vfunc!(input_read_async);
    (*k).read_finish = vfunc!(input_read_finish);
    (*k).close_fn = vfunc!(input_close_sync);
    (*k).close_async = vfunc!(input_close_async);
    (*k).close_finish = vfunc!(task_finish_boolean);
}

// ---------------------------------------------------------------------------
// SshChannelOutputStream (stdin)
// ---------------------------------------------------------------------------

unsafe extern "C" fn output_write_sync(
    stream: *mut c_void,
    buffer: *const c_void,
    count: usize,
    cancel: *mut c_void,
    error: *mut *mut GError,
) -> isize {
    let core = out_core(stream);
    if !check(!is_main_thread(), c"output_write_sync", c"!is_main_thread()") {
        return -1;
    }
    if !check(
        g_main_context_is_owner((*core).driver.context) == 0,
        c"output_write_sync",
        c"!g_main_context_is_owner(self->core->driver.context)",
    ) {
        return -1;
    }
    if g_cancellable_set_error_if_cancelled(cancel, error) != 0 {
        return -1;
    }
    let mut serr = null_mut();
    if core_is_stopped(core, &mut serr) {
        g_propagate_error(error, if serr.is_null() { make_closed_error(core) } else { serr });
        return -1;
    }
    let w = sync_waiter();
    let r = req_new(core, null_mut(), &w, cancel);
    (*r).wbuf = buffer.cast();
    (*r).count = count;
    req_post(core, invoke_write, r);
    sync_wait(&w, error)
}

unsafe extern "C" fn output_write_async(
    stream: *mut c_void,
    buffer: *const c_void,
    count: usize,
    _prio: c_int,
    cancel: *mut c_void,
    cb: AsyncReady,
    ud: *mut c_void,
) {
    let core = out_core(stream);
    let task = new_task(stream, cancel, cb, ud, output_write_async as *const c_void);
    let mut err = null_mut();
    if g_cancellable_set_error_if_cancelled(cancel, &mut err) != 0 {
        g_task_return_error(task, err);
        glib::g_object_unref(task);
        return;
    }
    if core_is_stopped(core, &mut err) {
        g_task_return_error(task, if err.is_null() { make_closed_error(core) } else { err });
        glib::g_object_unref(task);
        return;
    }
    let r = req_new(core, task, std::ptr::null(), cancel);
    (*r).wbuf = buffer.cast();
    (*r).count = count;
    req_post(core, invoke_write, r);
}

unsafe extern "C" fn output_write_finish(_s: *mut c_void, res: *mut c_void, e: *mut *mut GError) -> isize {
    g_task_propagate_int(res, e)
}

unsafe extern "C" fn output_close_finish(_s: *mut c_void, res: *mut c_void, e: *mut *mut GError) -> Gboolean {
    (g_task_propagate_int(res, e) >= 0) as Gboolean
}

unsafe extern "C" fn output_close_sync(stream: *mut c_void, _cancel: *mut c_void, error: *mut *mut GError) -> Gboolean {
    let core = out_core(stream);
    if core_is_stopped(core, null_mut()) {
        return 1;
    }
    if is_main_thread() || g_main_context_is_owner((*core).driver.context) != 0 {
        req_post(core, invoke_close_out, req_new(core, null_mut(), std::ptr::null(), null_mut()));
        return 1;
    }
    let w = sync_waiter();
    req_post(core, invoke_close_out, req_new(core, null_mut(), &w, null_mut()));
    sync_wait(&w, error);
    1
}

unsafe extern "C" fn output_close_async(
    stream: *mut c_void,
    _prio: c_int,
    cancel: *mut c_void,
    cb: AsyncReady,
    ud: *mut c_void,
) {
    let core = out_core(stream);
    let task = new_task(stream, cancel, cb, ud, output_close_async as *const c_void);
    if core_is_stopped(core, null_mut()) {
        g_task_return_int(task, 1);
        glib::g_object_unref(task);
        return;
    }
    req_post(core, invoke_close_out, req_new(core, task, std::ptr::null(), null_mut()));
}

unsafe fn output_class_init(k: *mut ::gio::ffi::GOutputStreamClass) {
    (*k).write_fn = vfunc!(output_write_sync);
    (*k).write_async = vfunc!(output_write_async);
    (*k).write_finish = vfunc!(output_write_finish);
    (*k).close_fn = vfunc!(output_close_sync);
    (*k).close_async = vfunc!(output_close_async);
    (*k).close_finish = vfunc!(output_close_finish);
}

// ---------------------------------------------------------------------------
// SshChannel (GIOStream)
// ---------------------------------------------------------------------------

/// # Safety
/// Plain GType registration.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_get_type() -> usize {
    gobj::channel_type()
}

unsafe extern "C" fn channel_get_input_stream(s: *mut c_void) -> *mut c_void {
    gobj::channel(s).input.load(Ordering::Acquire)
}

unsafe extern "C" fn channel_get_output_stream(s: *mut c_void) -> *mut c_void {
    gobj::channel(s).output.load(Ordering::Acquire)
}

unsafe extern "C" fn channel_close_sync(s: *mut c_void, _c: *mut c_void, _e: *mut *mut GError) -> Gboolean {
    ssh_channel_force_close(s.cast());
    1
}

unsafe extern "C" fn channel_close_async(
    s: *mut c_void,
    _prio: c_int,
    c: *mut c_void,
    cb: AsyncReady,
    ud: *mut c_void,
) {
    ssh_channel_force_close(s.cast());
    let t = g_task_new(s, c, cb, ud);
    g_task_return_boolean(t, 1);
    glib::g_object_unref(t);
}

/// GIOStream's dispose first (as the C did), then the streams go
unsafe extern "C" fn channel_dispose(obj: *mut ::glib::gobject_ffi::GObject) {
    if let Some(f) = (*gobj::channel_parent_class()).dispose {
        f(obj);
    }
    let imp = gobj::channel(obj.cast());
    for cell in [&imp.input, &imp.output, &imp.err] {
        let mut p = cell.swap(null_mut(), Ordering::AcqRel);
        clear_object(&mut p);
    }
}

unsafe fn channel_class_init(k: *mut ::gio::ffi::GIOStreamClass) {
    (*k).parent_class.dispose = Some(channel_dispose);
    (*k).get_input_stream = vfunc!(channel_get_input_stream);
    (*k).get_output_stream = vfunc!(channel_get_output_stream);
    (*k).close_fn = vfunc!(channel_close_sync);
    (*k).close_async = vfunc!(channel_close_async);
    (*k).close_finish = vfunc!(task_finish_boolean);
}

// ---------------------------------------------------------------------------
// Public and driver entry points
// ---------------------------------------------------------------------------

unsafe fn new_object(gtype: usize) -> *mut c_void {
    g_object_new_with_properties(gtype, 0, std::ptr::null(), std::ptr::null())
}

/// # Safety
/// `driver` a driver; `arg` NULL or a C string; `open_task` NULL or a
/// GTask; `out_core` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_create(
    driver: *const Driver,
    kind: c_int,
    arg: *const c_char,
    cols: c_int,
    rows: c_int,
    open_task: *mut c_void,
    out_core: *mut *mut Core,
) -> *mut SshChannel {
    let d = *driver;
    if !d.context.is_null() {
        g_main_context_ref(d.context);
    }
    if let (Some(r), false) = (d.link_ref, d.link.is_null()) {
        r(d.link);
    }
    let core = Box::into_raw(Box::new(Core {
        refs: AtomicI32::new(1),
        owner_refs: AtomicI32::new(4), // SshChannel + in + out + err
        driver: d,
        kind,
        arg: glib::cstr(arg).map(glib::cstring),
        cols,
        rows,
        mu: Mutex::new(Shared { stopped: false, has_exit: false, exit_status: -1, final_error: null_mut() }),
        state: State::WaitAttach,
        raw: None,
        cb: std::mem::zeroed(),
        cb_installed: false,
        open_channel: null_mut(),
        open_task: null_mut(),
        open_cancel_id: 0,
        remote_eof: false,
        remote_closed: false,
        stdin_closed: false,
        want_send_eof: false,
        eof_sent: false,
        local_closed: false,
        dead: false,
        resize_pending: false,
        resize_cols: 0,
        resize_rows: 0,
        pending_read: [null_mut(); 2],
        pending_write: null_mut(),
        pending_close_out: null_mut(),
        exit_waiters: None,
    }));
    let ch = new_object(gobj::channel_type()).cast::<SshChannel>();
    let imp = gobj::channel(ch.cast());
    imp.core.store(ssh_channel_core_ref(core), Ordering::Release);
    let input = new_object(gobj::input_type());
    gobj::input(input).core.store(ssh_channel_core_ref(core), Ordering::Release);
    imp.input.store(input, Ordering::Release);
    let err = new_object(gobj::input_type());
    let e = gobj::input(err);
    e.core.store(ssh_channel_core_ref(core), Ordering::Release);
    e.is_stderr.store(true, Ordering::Release);
    imp.err.store(err, Ordering::Release);
    let out = new_object(gobj::output_type());
    gobj::output(out).core.store(ssh_channel_core_ref(core), Ordering::Release);
    imp.output.store(out, Ordering::Release);
    if !open_task.is_null() {
        (*core).open_task = g_object_ref(open_task);
        (*core).open_channel = g_object_ref(ch.cast());
    }
    if out_core.is_null() {
        ssh_channel_core_unref(core);
    } else {
        *out_core = core;
    }
    ch
}

unsafe fn is_channel(ch: *mut SshChannel) -> bool {
    !ch.is_null() && g_type_check_instance_is_a(ch.cast(), ssh_channel_get_type()) != 0
}

/// # Safety
/// `ch` an SshChannel.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_get_stderr(ch: *mut SshChannel) -> *mut c_void {
    if !check(is_channel(ch), c"ssh_channel_get_stderr", c"SSH_IS_CHANNEL(ch)") {
        return null_mut();
    }
    gobj::channel(ch.cast()).err.load(Ordering::Acquire)
}

/// # Safety
/// `ch` an SshChannel.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_resize_pty(ch: *mut SshChannel, cols: c_int, rows: c_int) {
    if !check(is_channel(ch), c"ssh_channel_resize_pty", c"SSH_IS_CHANNEL(ch)") {
        return;
    }
    if cols <= 0 || rows <= 0 || core_is_stopped(ch_core(ch), null_mut()) {
        return;
    }
    let core = ch_core(ch);
    let rc = Box::into_raw(Box::new(ResizeCall { core: ssh_channel_core_ref(core), cols, rows }));
    g_main_context_invoke((*core).driver.context, invoke_resize, rc.cast());
}

/// # Safety
/// `ch` an SshChannel.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_force_close(ch: *mut SshChannel) {
    if !check(is_channel(ch), c"ssh_channel_force_close", c"SSH_IS_CHANNEL(ch)") {
        return;
    }
    let core = ch_core(ch);
    if core_is_stopped(core, null_mut()) {
        return;
    }
    g_main_context_invoke((*core).driver.context, invoke_force_close, ssh_channel_core_ref(core).cast());
}

/// # Safety
/// `ch` an SshChannel; `status` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_exit_status(ch: *mut SshChannel, status: *mut c_int) -> Gboolean {
    if !check(is_channel(ch), c"ssh_channel_exit_status", c"SSH_IS_CHANNEL(ch)") {
        return 0;
    }
    let (has, code) = {
        let sh = shared(ch_core(ch));
        (sh.has_exit, sh.exit_status)
    };
    if has && !status.is_null() {
        *status = code;
    }
    has as Gboolean
}

/// # Safety
/// `ch` an SshChannel; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_wait_exit_async(
    ch: *mut SshChannel,
    cancel: *mut c_void,
    done: AsyncReady,
    data: *mut c_void,
) {
    if !check(is_channel(ch), c"ssh_channel_wait_exit_async", c"SSH_IS_CHANNEL(ch)") {
        return;
    }
    let task = new_task(ch.cast(), cancel, done, data, ssh_channel_wait_exit_async as *const c_void);
    let mut err = null_mut();
    let mut status: c_int = -1;
    if g_cancellable_set_error_if_cancelled(cancel, &mut err) != 0 {
        g_task_return_error(task, err);
        glib::g_object_unref(task);
        return;
    }
    if ssh_channel_exit_status(ch, &mut status) != 0 {
        g_task_return_int(task, status as isize);
        glib::g_object_unref(task);
        return;
    }
    if core_is_stopped(ch_core(ch), &mut err) {
        if err.is_null() {
            g_task_return_int(task, -1);
        } else {
            g_task_return_error(task, err);
        }
        glib::g_object_unref(task);
        return;
    }
    req_post(ch_core(ch), invoke_wait_exit, req_new(ch_core(ch), task, std::ptr::null(), cancel));
}

/// # Safety
/// `ch` an SshChannel; `result` its GTask; `error` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_wait_exit_finish(
    ch: *mut SshChannel,
    result: *mut c_void,
    error: *mut *mut GError,
) -> c_int {
    if !check(is_channel(ch), c"ssh_channel_wait_exit_finish", c"SSH_IS_CHANNEL(ch)") {
        return -1;
    }
    g_task_propagate_int(result, error) as c_int
}

/// # Safety
/// `ch` an SshChannel; worker threads only.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_wait_exit_sync(
    ch: *mut SshChannel,
    cancel: *mut c_void,
    status: *mut c_int,
    error: *mut *mut GError,
) -> Gboolean {
    if !check(is_channel(ch), c"ssh_channel_wait_exit_sync", c"SSH_IS_CHANNEL(ch)")
        || !check(!is_main_thread(), c"ssh_channel_wait_exit_sync", c"!is_main_thread()")
    {
        return 0;
    }
    let core = ch_core(ch);
    if !check(
        g_main_context_is_owner((*core).driver.context) == 0,
        c"ssh_channel_wait_exit_sync",
        c"!g_main_context_is_owner(ch->core->driver.context)",
    ) {
        return 0;
    }
    if g_cancellable_set_error_if_cancelled(cancel, error) != 0 {
        return 0;
    }
    let mut code: c_int = -1;
    if ssh_channel_exit_status(ch, &mut code) != 0 {
        if !status.is_null() {
            *status = code;
        }
        return 1;
    }
    let mut serr = null_mut();
    if core_is_stopped(core, &mut serr) {
        if !serr.is_null() {
            g_propagate_error(error, serr);
            return 0;
        }
        if !status.is_null() {
            *status = -1;
        }
        return 1;
    }
    let w = sync_waiter();
    req_post(core, invoke_wait_exit, req_new(core, null_mut(), &w, cancel));
    let mut err = null_mut();
    let res = sync_wait(&w, &mut err);
    if !err.is_null() {
        g_propagate_error(error, err);
        return 0;
    }
    if !status.is_null() {
        *status = res as c_int;
    }
    1
}

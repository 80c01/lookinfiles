//! The GObject types of ssh_channel.rs: SshChannelInputStream (stdout and
//! stderr), SshChannelOutputStream (stdin) and SshChannel (GIOStream), and
//! the public entry points.

use super::*;

/// GObject (instance)
#[repr(C)]
struct ObjectInstance {
    g_class: *mut c_void,
    ref_count: c_uint,
    qdata: *mut c_void,
}

/// GInputStream, GOutputStream, GIOStream (instances): a GObject and a private pointer
#[repr(C)]
struct StreamInstance {
    object: ObjectInstance,
    private: *mut c_void,
}

/// GObjectClass
#[repr(C)]
struct ObjectClass {
    g_type: usize,
    construct_properties: *mut c_void,
    constructor: *const c_void,
    set_property: *const c_void,
    get_property: *const c_void,
    dispose: Option<unsafe extern "C" fn(*mut c_void)>,
    finalize: Option<unsafe extern "C" fn(*mut c_void)>,
    dispatch_properties_changed: *const c_void,
    notify: *const c_void,
    constructed: *const c_void,
    flags: usize,
    n_construct_properties: usize,
    pspecs: *mut c_void,
    n_pspecs: usize,
    pdummy: [*mut c_void; 3],
}

/// GInputStreamClass
#[repr(C)]
struct InputStreamClass {
    parent: ObjectClass,
    read_fn: *const c_void,
    skip: *const c_void,
    close_fn: *const c_void,
    read_async: *const c_void,
    read_finish: *const c_void,
    skip_async: *const c_void,
    skip_finish: *const c_void,
    close_async: *const c_void,
    close_finish: *const c_void,
    reserved: [*const c_void; 5],
}

/// GOutputStreamClass
#[repr(C)]
struct OutputStreamClass {
    parent: ObjectClass,
    write_fn: *const c_void,
    splice: *const c_void,
    flush: *const c_void,
    close_fn: *const c_void,
    write_async: *const c_void,
    write_finish: *const c_void,
    splice_async: *const c_void,
    splice_finish: *const c_void,
    flush_async: *const c_void,
    flush_finish: *const c_void,
    close_async: *const c_void,
    close_finish: *const c_void,
    writev_fn: *const c_void,
    writev_async: *const c_void,
    writev_finish: *const c_void,
    reserved: [*const c_void; 5],
}

/// GIOStreamClass
#[repr(C)]
struct IoStreamClass {
    parent: ObjectClass,
    get_input_stream: *const c_void,
    get_output_stream: *const c_void,
    close_fn: *const c_void,
    close_async: *const c_void,
    close_finish: *const c_void,
    reserved: [*const c_void; 10],
}

#[repr(C)]
struct InputStream {
    parent: StreamInstance,
    core: *mut Core,
    is_stderr: bool,
}

#[repr(C)]
struct OutputStream {
    parent: StreamInstance,
    core: *mut Core,
}

/// SshChannel
#[repr(C)]
pub struct SshChannel {
    parent: StreamInstance,
    core: *mut Core,
    input: *mut c_void,
    output: *mut c_void,
    err: *mut c_void,
}

/// A type registered once: its GType and its parent's class
struct TypeSlot {
    once: Once,
    gtype: AtomicUsize,
    parent_class: AtomicUsize,
}

impl TypeSlot {
    const fn new() -> TypeSlot {
        TypeSlot { once: Once::new(), gtype: AtomicUsize::new(0), parent_class: AtomicUsize::new(0) }
    }

    /// The parent class (G_DEFINE_TYPE's parent_class)
    fn parent(&self) -> *mut ObjectClass {
        self.parent_class.load(Ordering::Acquire) as *mut ObjectClass
    }

    /// Register it the first time: the class and instance layouts here
    /// must be those of the parent type
    unsafe fn get(&self, parent: unsafe extern "C" fn() -> usize, name: &CStr, class_size: usize, instance_size: usize, class_init: unsafe extern "C" fn(*mut c_void, *mut c_void)) -> usize {
        self.once.call_once(|| {
            let ptype = parent();
            let mut q: TypeQuery = std::mem::zeroed();
            g_type_query(ptype, &mut q);
            assert!(q.class_size as usize == class_size && q.instance_size as usize == std::mem::size_of::<StreamInstance>(), "ssh_channel: GIO layouts differ");
            let t = g_type_register_static_simple(ptype, name.as_ptr(), class_size as c_uint, class_init, instance_size as c_uint, None, 0);
            self.gtype.store(t, Ordering::Release);
        });
        self.gtype.load(Ordering::Acquire)
    }
}

static INPUT_TYPE: TypeSlot = TypeSlot::new();
static OUTPUT_TYPE: TypeSlot = TypeSlot::new();
static CHANNEL_TYPE: TypeSlot = TypeSlot::new();

unsafe fn chain_finalize(slot: &TypeSlot, obj: *mut c_void) {
    if let Some(f) = (*slot.parent()).finalize {
        f(obj);
    }
}

unsafe fn new_task(source: *mut c_void, cancel: *mut c_void, cb: AsyncReady, ud: *mut c_void, tag: *const c_void) -> *mut c_void {
    let task = g_task_new(source, cancel, cb, ud);
    g_task_set_source_tag(task, tag);
    g_task_set_check_cancellable(task, 0);
    task
}

// ---------------------------------------------------------------------------
// SshChannelInputStream (stdout and stderr)
// ---------------------------------------------------------------------------

unsafe fn input_type() -> usize {
    INPUT_TYPE.get(g_input_stream_get_type, c"SshChannelInputStream", std::mem::size_of::<InputStreamClass>(), std::mem::size_of::<InputStream>(), input_class_init)
}

unsafe extern "C" fn input_finalize(obj: *mut c_void) {
    let s = obj.cast::<InputStream>();
    core_owner_release(std::mem::replace(&mut (*s).core, null_mut()));
    chain_finalize(&INPUT_TYPE, obj);
}

unsafe extern "C" fn input_read_sync(stream: *mut c_void, buffer: *mut c_void, count: usize, cancel: *mut c_void, error: *mut *mut GError) -> isize {
    let s = stream.cast::<InputStream>();
    if !check(!is_main_thread(), c"input_read_sync", c"!is_main_thread()") {
        return -1;
    }
    if !check(g_main_context_is_owner((*(*s).core).driver.context) == 0, c"input_read_sync", c"!g_main_context_is_owner(self->core->driver.context)") {
        return -1;
    }
    if g_cancellable_set_error_if_cancelled(cancel, error) != 0 {
        return -1;
    }
    let mut serr = null_mut();
    if core_is_stopped((*s).core, &mut serr) {
        if !serr.is_null() {
            g_propagate_error(error, serr);
            return -1;
        }
        return 0;
    }
    let w = sync_waiter();
    let r = req_new((*s).core, null_mut(), &w, cancel);
    (*r).rbuf = buffer.cast();
    (*r).count = count;
    (*r).is_stderr = (*s).is_stderr;
    req_post((*s).core, invoke_read, r);
    sync_wait(&w, error)
}

unsafe extern "C" fn input_read_async(stream: *mut c_void, buffer: *mut c_void, count: usize, _prio: c_int, cancel: *mut c_void, cb: AsyncReady, ud: *mut c_void) {
    let s = stream.cast::<InputStream>();
    let task = new_task(stream, cancel, cb, ud, input_read_async as *const c_void);
    let mut err = null_mut();
    if g_cancellable_set_error_if_cancelled(cancel, &mut err) != 0 {
        g_task_return_error(task, err);
        glib::g_object_unref(task);
        return;
    }
    if core_is_stopped((*s).core, &mut err) {
        if err.is_null() {
            g_task_return_int(task, 0);
        } else {
            g_task_return_error(task, err);
        }
        glib::g_object_unref(task);
        return;
    }
    let r = req_new((*s).core, task, std::ptr::null(), cancel);
    (*r).rbuf = buffer.cast();
    (*r).count = count;
    (*r).is_stderr = (*s).is_stderr;
    req_post((*s).core, invoke_read, r);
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

unsafe extern "C" fn input_class_init(klass: *mut c_void, _data: *mut c_void) {
    INPUT_TYPE.parent_class.store(g_type_class_peek_parent(klass) as usize, Ordering::Release);
    let k = klass.cast::<InputStreamClass>();
    (*k).parent.finalize = Some(input_finalize);
    (*k).read_fn = input_read_sync as *const c_void;
    (*k).read_async = input_read_async as *const c_void;
    (*k).read_finish = input_read_finish as *const c_void;
    (*k).close_fn = input_close_sync as *const c_void;
    (*k).close_async = input_close_async as *const c_void;
    (*k).close_finish = task_finish_boolean as *const c_void;
}

// ---------------------------------------------------------------------------
// SshChannelOutputStream (stdin)
// ---------------------------------------------------------------------------

unsafe fn output_type() -> usize {
    OUTPUT_TYPE.get(g_output_stream_get_type, c"SshChannelOutputStream", std::mem::size_of::<OutputStreamClass>(), std::mem::size_of::<OutputStream>(), output_class_init)
}

unsafe extern "C" fn output_finalize(obj: *mut c_void) {
    let s = obj.cast::<OutputStream>();
    core_owner_release(std::mem::replace(&mut (*s).core, null_mut()));
    chain_finalize(&OUTPUT_TYPE, obj);
}

unsafe extern "C" fn output_write_sync(stream: *mut c_void, buffer: *const c_void, count: usize, cancel: *mut c_void, error: *mut *mut GError) -> isize {
    let s = stream.cast::<OutputStream>();
    if !check(!is_main_thread(), c"output_write_sync", c"!is_main_thread()") {
        return -1;
    }
    if !check(g_main_context_is_owner((*(*s).core).driver.context) == 0, c"output_write_sync", c"!g_main_context_is_owner(self->core->driver.context)") {
        return -1;
    }
    if g_cancellable_set_error_if_cancelled(cancel, error) != 0 {
        return -1;
    }
    let mut serr = null_mut();
    if core_is_stopped((*s).core, &mut serr) {
        g_propagate_error(error, if serr.is_null() { make_closed_error((*s).core) } else { serr });
        return -1;
    }
    let w = sync_waiter();
    let r = req_new((*s).core, null_mut(), &w, cancel);
    (*r).wbuf = buffer.cast();
    (*r).count = count;
    req_post((*s).core, invoke_write, r);
    sync_wait(&w, error)
}

unsafe extern "C" fn output_write_async(stream: *mut c_void, buffer: *const c_void, count: usize, _prio: c_int, cancel: *mut c_void, cb: AsyncReady, ud: *mut c_void) {
    let s = stream.cast::<OutputStream>();
    let task = new_task(stream, cancel, cb, ud, output_write_async as *const c_void);
    let mut err = null_mut();
    if g_cancellable_set_error_if_cancelled(cancel, &mut err) != 0 {
        g_task_return_error(task, err);
        glib::g_object_unref(task);
        return;
    }
    if core_is_stopped((*s).core, &mut err) {
        g_task_return_error(task, if err.is_null() { make_closed_error((*s).core) } else { err });
        glib::g_object_unref(task);
        return;
    }
    let r = req_new((*s).core, task, std::ptr::null(), cancel);
    (*r).wbuf = buffer.cast();
    (*r).count = count;
    req_post((*s).core, invoke_write, r);
}

unsafe extern "C" fn output_write_finish(_s: *mut c_void, res: *mut c_void, e: *mut *mut GError) -> isize {
    g_task_propagate_int(res, e)
}

unsafe extern "C" fn output_close_finish(_s: *mut c_void, res: *mut c_void, e: *mut *mut GError) -> Gboolean {
    (g_task_propagate_int(res, e) >= 0) as Gboolean
}

unsafe extern "C" fn output_close_sync(stream: *mut c_void, _cancel: *mut c_void, error: *mut *mut GError) -> Gboolean {
    let core = (*stream.cast::<OutputStream>()).core;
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

unsafe extern "C" fn output_close_async(stream: *mut c_void, _prio: c_int, cancel: *mut c_void, cb: AsyncReady, ud: *mut c_void) {
    let core = (*stream.cast::<OutputStream>()).core;
    let task = new_task(stream, cancel, cb, ud, output_close_async as *const c_void);
    if core_is_stopped(core, null_mut()) {
        g_task_return_int(task, 1);
        glib::g_object_unref(task);
        return;
    }
    req_post(core, invoke_close_out, req_new(core, task, std::ptr::null(), null_mut()));
}

unsafe extern "C" fn output_class_init(klass: *mut c_void, _data: *mut c_void) {
    OUTPUT_TYPE.parent_class.store(g_type_class_peek_parent(klass) as usize, Ordering::Release);
    let k = klass.cast::<OutputStreamClass>();
    (*k).parent.finalize = Some(output_finalize);
    (*k).write_fn = output_write_sync as *const c_void;
    (*k).write_async = output_write_async as *const c_void;
    (*k).write_finish = output_write_finish as *const c_void;
    (*k).close_fn = output_close_sync as *const c_void;
    (*k).close_async = output_close_async as *const c_void;
    (*k).close_finish = output_close_finish as *const c_void;
}

// ---------------------------------------------------------------------------
// SshChannel (GIOStream)
// ---------------------------------------------------------------------------

/// # Safety
/// Plain GType registration.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_get_type() -> usize {
    CHANNEL_TYPE.get(g_io_stream_get_type, c"SshChannel", std::mem::size_of::<IoStreamClass>(), std::mem::size_of::<SshChannel>(), channel_class_init)
}

unsafe extern "C" fn channel_get_input_stream(s: *mut c_void) -> *mut c_void {
    (*s.cast::<SshChannel>()).input
}

unsafe extern "C" fn channel_get_output_stream(s: *mut c_void) -> *mut c_void {
    (*s.cast::<SshChannel>()).output
}

unsafe extern "C" fn channel_close_sync(s: *mut c_void, _c: *mut c_void, _e: *mut *mut GError) -> Gboolean {
    ssh_channel_force_close(s.cast());
    1
}

unsafe extern "C" fn channel_close_async(s: *mut c_void, _prio: c_int, c: *mut c_void, cb: AsyncReady, ud: *mut c_void) {
    ssh_channel_force_close(s.cast());
    let t = g_task_new(s, c, cb, ud);
    g_task_return_boolean(t, 1);
    glib::g_object_unref(t);
}

unsafe extern "C" fn channel_dispose(obj: *mut c_void) {
    if let Some(f) = (*CHANNEL_TYPE.parent()).dispose {
        f(obj);
    }
    let ch = obj.cast::<SshChannel>();
    clear_object(&mut (*ch).input);
    clear_object(&mut (*ch).output);
    clear_object(&mut (*ch).err);
}

unsafe extern "C" fn channel_finalize(obj: *mut c_void) {
    let ch = obj.cast::<SshChannel>();
    core_owner_release(std::mem::replace(&mut (*ch).core, null_mut()));
    chain_finalize(&CHANNEL_TYPE, obj);
}

unsafe extern "C" fn channel_class_init(klass: *mut c_void, _data: *mut c_void) {
    CHANNEL_TYPE.parent_class.store(g_type_class_peek_parent(klass) as usize, Ordering::Release);
    let k = klass.cast::<IoStreamClass>();
    (*k).parent.dispose = Some(channel_dispose);
    (*k).parent.finalize = Some(channel_finalize);
    (*k).get_input_stream = channel_get_input_stream as *const c_void;
    (*k).get_output_stream = channel_get_output_stream as *const c_void;
    (*k).close_fn = channel_close_sync as *const c_void;
    (*k).close_async = channel_close_async as *const c_void;
    (*k).close_finish = task_finish_boolean as *const c_void;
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
pub unsafe extern "C" fn ssh_channel_create(driver: *const Driver, kind: c_int, arg: *const c_char, cols: c_int, rows: c_int, open_task: *mut c_void, out_core: *mut *mut Core) -> *mut SshChannel {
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
        raw: null_mut(),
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
    let ch = new_object(ssh_channel_get_type()).cast::<SshChannel>();
    (*ch).core = ssh_channel_core_ref(core);
    let input = new_object(input_type()).cast::<InputStream>();
    (*input).core = ssh_channel_core_ref(core);
    (*input).is_stderr = false;
    (*ch).input = input.cast();
    let err = new_object(input_type()).cast::<InputStream>();
    (*err).core = ssh_channel_core_ref(core);
    (*err).is_stderr = true;
    (*ch).err = err.cast();
    let out = new_object(output_type()).cast::<OutputStream>();
    (*out).core = ssh_channel_core_ref(core);
    (*ch).output = out.cast();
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
    (*ch).err
}

/// # Safety
/// `ch` an SshChannel.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_resize_pty(ch: *mut SshChannel, cols: c_int, rows: c_int) {
    if !check(is_channel(ch), c"ssh_channel_resize_pty", c"SSH_IS_CHANNEL(ch)") {
        return;
    }
    if cols <= 0 || rows <= 0 || core_is_stopped((*ch).core, null_mut()) {
        return;
    }
    let core = (*ch).core;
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
    let core = (*ch).core;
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
        let sh = shared((*ch).core);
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
pub unsafe extern "C" fn ssh_channel_wait_exit_async(ch: *mut SshChannel, cancel: *mut c_void, done: AsyncReady, data: *mut c_void) {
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
    if core_is_stopped((*ch).core, &mut err) {
        if err.is_null() {
            g_task_return_int(task, -1);
        } else {
            g_task_return_error(task, err);
        }
        glib::g_object_unref(task);
        return;
    }
    req_post((*ch).core, invoke_wait_exit, req_new((*ch).core, task, std::ptr::null(), cancel));
}

/// # Safety
/// `ch` an SshChannel; `result` its GTask; `error` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_wait_exit_finish(ch: *mut SshChannel, result: *mut c_void, error: *mut *mut GError) -> c_int {
    if !check(is_channel(ch), c"ssh_channel_wait_exit_finish", c"SSH_IS_CHANNEL(ch)") {
        return -1;
    }
    g_task_propagate_int(result, error) as c_int
}

/// # Safety
/// `ch` an SshChannel; worker threads only.
#[no_mangle]
pub unsafe extern "C" fn ssh_channel_wait_exit_sync(ch: *mut SshChannel, cancel: *mut c_void, status: *mut c_int, error: *mut *mut GError) -> Gboolean {
    if !check(is_channel(ch), c"ssh_channel_wait_exit_sync", c"SSH_IS_CHANNEL(ch)") || !check(!is_main_thread(), c"ssh_channel_wait_exit_sync", c"!is_main_thread()") {
        return 0;
    }
    let core = (*ch).core;
    if !check(g_main_context_is_owner((*core).driver.context) == 0, c"ssh_channel_wait_exit_sync", c"!g_main_context_is_owner(ch->core->driver.context)") {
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

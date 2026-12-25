//! ssh_link.rs: opening channels on the link (the channel module drives
//! them once attached on the link thread).

use super::super::ssh_channel::{ssh_channel_attach, ssh_channel_create, Driver, SshChannel};
use super::*;

unsafe extern "C" fn driver_link_ref(data: *mut c_void) {
    ssh_link_ref(data.cast());
}

unsafe extern "C" fn driver_link_unref(data: *mut c_void) {
    ssh_link_unref(data.cast());
}

unsafe extern "C" fn driver_poke(data: *mut c_void) {
    let l = data.cast::<SshLink>();
    if (*l).state == LinkState::Ready {
        link_pump_ready(l);
    } else {
        prune_dead_channels(l);
    }
}

struct AttachCall {
    link: *mut SshLink,
    core: *mut Core,
}

unsafe fn link_fail_open_channel(core: *mut Core, code: c_int, msg: &str) {
    let err = g_error_new_literal(g_io_error_quark(), code, glib::cstring(msg.as_bytes()).as_ptr());
    ssh_channel_fail(core, err);
    glib::g_error_free(err);
    ssh_channel_core_unref(core);
}

unsafe extern "C" fn attach_call_free(data: *mut c_void) {
    let ac = Box::from_raw(data.cast::<AttachCall>());
    if !ac.core.is_null() {
        link_fail_open_channel(ac.core, IO_ERROR_CONNECTION_CLOSED, &tr("the SSH connection was closed"));
    }
    ssh_link_unref(ac.link);
}

unsafe extern "C" fn on_attach_channel(data: *mut c_void) -> Gboolean {
    let ac = data.cast::<AttachCall>();
    let l = (*ac).link;
    let core = std::mem::replace(&mut (*ac).core, null_mut());
    if (*l).state != LinkState::Ready || (*l).session.is_none() || ssh_is_connected((*l).session_ptr()) == 0 {
        link_fail_open_channel(core, IO_ERROR_NOT_CONNECTED, &tr("the SSH connection to the machine is not open"));
        return 0;
    }
    let raw = ssh_channel_new((*l).session_ptr());
    if raw.is_null() {
        link_fail_open_channel(core, IO_ERROR_FAILED, &tr("could not allocate an SSH channel"));
        return 0;
    }
    if let Some(channels) = (*l).channels.as_mut() {
        channels.push(core);
    }
    ssh_channel_attach(core, raw);
    link_pump_ready(l);
    0
}

unsafe fn not_open_error() -> *mut GError {
    g_error_new_literal(
        g_io_error_quark(),
        IO_ERROR_NOT_CONNECTED,
        glib::cstring(tr("the SSH connection to the machine is not open").as_bytes()).as_ptr(),
    )
}

unsafe fn open_channel_common(
    l: *mut SshLink,
    kind: c_int,
    arg: *const c_char,
    cols: c_int,
    rows: c_int,
    open_task: *mut c_void,
    error: *mut *mut GError,
) -> *mut SshChannel {
    if ssh_link_is_up(l) == 0 {
        let err = not_open_error();
        if open_task.is_null() {
            g_propagate_error(error, err);
        } else {
            g_task_return_error(open_task, err);
        }
        return null_mut();
    }
    let driver = Driver {
        link: l.cast(),
        context: (*l).ctx.as_ptr().cast(),
        link_ref: Some(driver_link_ref),
        link_unref: Some(driver_link_unref),
        poke: Some(driver_poke),
    };
    let mut core: *mut Core = null_mut();
    let ch = ssh_channel_create(&driver, kind, arg, cols, rows, open_task, &mut core);
    let ac = Box::new(AttachCall { link: ssh_link_ref(l), core });
    g_main_context_invoke_full(
        (*l).ctx.as_ptr().cast(),
        PRIORITY_DEFAULT,
        on_attach_channel,
        Box::into_raw(ac).cast(),
        Some(attach_call_free),
    );
    ch
}

/// # Safety
/// `link` NULL or a link; `arg` NULL or a C string; `error` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_open_channel(
    link: *mut SshLink,
    kind: c_int,
    arg: *const c_char,
    cols: c_int,
    rows: c_int,
    error: *mut *mut GError,
) -> *mut SshChannel {
    open_channel_common(link, kind, arg, cols, rows, null_mut(), error)
}

/// # Safety
/// `link` NULL or a link; `arg` NULL or a C string; `cancel` NULL or a GCancellable.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_open_channel_async(
    link: *mut SshLink,
    kind: c_int,
    arg: *const c_char,
    cols: c_int,
    rows: c_int,
    cancel: *mut c_void,
    done: AsyncReady,
    data: *mut c_void,
) {
    let task = g_task_new(null_mut(), cancel, done, data);
    g_task_set_source_tag(task, ssh_link_open_channel_async as *const c_void);
    let ch = open_channel_common(link, kind, arg, cols, rows, task, null_mut());
    if !ch.is_null() {
        g_object_unref(ch.cast());
    }
    g_object_unref(task);
}

/// # Safety
/// `result` the GTask of ssh_link_open_channel_async(); `error` NULL or a location.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_open_channel_finish(
    _link: *mut SshLink,
    result: *mut c_void,
    error: *mut *mut GError,
) -> *mut SshChannel {
    g_task_propagate_pointer(result, error).cast()
}

struct SyncOpen {
    done: bool,
    ch: *mut SshChannel,
    err: *mut GError,
}

unsafe extern "C" fn on_sync_open_done(_src: *mut c_void, res: *mut c_void, data: *mut c_void) {
    let so = data.cast::<SyncOpen>();
    (*so).ch = g_task_propagate_pointer(res, &mut (*so).err).cast();
    (*so).done = true;
}

/// # Safety
/// As ssh_link_open_channel_async(); not on the main thread.
#[no_mangle]
pub unsafe extern "C" fn ssh_link_open_channel_sync(
    link: *mut SshLink,
    kind: c_int,
    arg: *const c_char,
    cols: c_int,
    rows: c_int,
    cancel: *mut c_void,
    error: *mut *mut GError,
) -> *mut SshChannel {
    if !check(
        g_main_context_is_owner(g_main_context_default()) == 0,
        "ssh_link_open_channel_sync",
        "!g_main_context_is_owner(g_main_context_default())",
    ) {
        return null_mut();
    }
    if !link.is_null()
        && !check(
            g_main_context_is_owner((*link).ctx.as_ptr().cast()) == 0,
            "ssh_link_open_channel_sync",
            "!g_main_context_is_owner(link->ctx)",
        )
    {
        return null_mut();
    }
    if g_cancellable_set_error_if_cancelled(cancel, error) != 0 {
        return null_mut();
    }
    if ssh_link_is_up(link) == 0 {
        g_propagate_error(error, not_open_error());
        return null_mut();
    }
    let tmp_ctx = gtk4::glib::MainContext::new();
    let tmp = tmp_ctx.as_ptr().cast::<c_void>();
    g_main_context_push_thread_default(tmp);
    let mut so = SyncOpen { done: false, ch: null_mut(), err: null_mut() };
    ssh_link_open_channel_async(
        link,
        kind,
        arg,
        cols,
        rows,
        cancel,
        Some(on_sync_open_done),
        (&mut so as *mut SyncOpen).cast(),
    );
    while !std::ptr::read_volatile(&so.done) {
        g_main_context_iteration(tmp, 1);
    }
    g_main_context_pop_thread_default(tmp);
    drop(tmp_ctx);
    if !so.err.is_null() {
        g_propagate_error(error, so.err);
        return null_mut();
    }
    so.ch
}

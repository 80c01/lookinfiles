//! GIO streams over Rust code that answers later, from any thread
//! (core/async_stream.rs): gio-rs has no binding for the asynchronous
//! virtual functions, and without them GIO would keep a thread blocked for
//! every read that waits. The code behind implements StreamSource or
//! StreamSink and answers each request through its Reply.

use gtk4::gio;
use gtk4::glib;
use std::sync::{mpsc, Arc};

/// The most a single write hands to a StreamSink
pub const WRITE_CHUNK_MAX: usize = 32768;

/// Where the answer of a request goes, once, from any thread. Dropped
/// without an answer, it gives a "closed" error: nobody waits for ever.
pub struct Reply<T>(Option<Box<dyn FnOnce(Result<T, glib::Error>) + Send>>);

impl<T: Send + 'static> Reply<T> {
    pub fn new(f: impl FnOnce(Result<T, glib::Error>) + Send + 'static) -> Reply<T> {
        Reply(Some(Box::new(f)))
    }

    /// Make a request with a reply and wait for its answer
    pub fn wait(request: impl FnOnce(Reply<T>)) -> Result<T, glib::Error> {
        let (tx, rx) = mpsc::channel();
        request(Reply::new(move |r| {
            let _ = tx.send(r);
        }));
        rx.recv().unwrap_or_else(|_| Err(closed_error()))
    }
}

impl<T> Reply<T> {
    pub fn send(mut self, answer: Result<T, glib::Error>) {
        if let Some(f) = self.0.take() {
            f(answer);
        }
    }
}

impl<T> Drop for Reply<T> {
    fn drop(&mut self) {
        if let Some(f) = self.0.take() {
            f(Err(closed_error()));
        }
    }
}

fn closed_error() -> glib::Error {
    // G_IO_ERROR_CONNECTION_CLOSED is G_IO_ERROR_BROKEN_PIPE
    crate::glib::io_error(gio::IOErrorEnum::BrokenPipe, crate::gettext::tr("the SSH connection was closed").to_bytes())
}

/// What an input stream reads from
pub trait StreamSource: Send + Sync {
    /// Read at most `max` bytes; an empty answer is the end
    fn read(&self, max: usize, cancel: Option<gio::Cancellable>, reply: Reply<Vec<u8>>);
    /// An error when the calling thread may not wait for an answer
    fn may_wait(&self) -> Result<(), glib::Error>;
}

/// What an output stream writes to
pub trait StreamSink: Send + Sync {
    /// Write some of `data`: how much
    fn write(&self, data: Vec<u8>, cancel: Option<gio::Cancellable>, reply: Reply<usize>);
    fn close(&self, reply: Reply<()>);
    /// An error when the calling thread may not wait for an answer
    fn may_wait(&self) -> Result<(), glib::Error>;
}

glib::wrapper! {
    pub struct SourceStream(ObjectSubclass<imp::Source>) @extends gio::InputStream;
}

glib::wrapper! {
    pub struct SinkStream(ObjectSubclass<imp::Sink>) @extends gio::OutputStream;
}

// SAFETY: a GObject, its reference count is atomic; its data is set once, at
// creation, and Send + Sync. As any GIO stream it takes one operation at a
// time, hence not Sync.
unsafe impl Send for SourceStream {}
unsafe impl Send for SinkStream {}

impl SourceStream {
    pub fn new(source: Arc<dyn StreamSource>) -> SourceStream {
        let stream: SourceStream = glib::Object::new();
        imp::set_source(&stream, source);
        stream
    }
}

impl SinkStream {
    pub fn new(sink: Arc<dyn StreamSink>) -> SinkStream {
        let stream: SinkStream = glib::Object::new();
        imp::set_sink(&stream, sink);
        stream
    }
}

mod imp {
    use super::{Reply, StreamSink, StreamSource, WRITE_CHUNK_MAX};
    use gtk4::gio::ffi as gi;
    use gtk4::gio::{self, prelude::*, subclass::prelude::*};
    use gtk4::glib::translate::{from_glib_none, IntoGlibPtr};
    use gtk4::glib::{self, ffi as gl, gobject_ffi as go};
    use std::ffi::{c_int, c_void};
    use std::sync::{Arc, OnceLock};

    #[derive(Default)]
    pub struct Source(OnceLock<Arc<dyn StreamSource>>);

    #[derive(Default)]
    pub struct Sink(OnceLock<Arc<dyn StreamSink>>);

    pub fn set_source(stream: &super::SourceStream, source: Arc<dyn StreamSource>) {
        let _ = stream.imp().0.set(source);
    }

    pub fn set_sink(stream: &super::SinkStream, sink: Arc<dyn StreamSink>) {
        let _ = stream.imp().0.set(sink);
    }

    fn unset() -> glib::Error {
        glib::Error::new(gio::IOErrorEnum::Closed, "a stream without its source")
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Source {
        const NAME: &'static str = "LookinSourceStream";
        type Type = super::SourceStream;
        type ParentType = gio::InputStream;

        fn class_init(class: &mut Self::Class) {
            // SAFETY: the class structure starts with its parent's
            let class = unsafe { &mut *(class as *mut Self::Class).cast::<gi::GInputStreamClass>() };
            class.read_async = Some(read_async);
            class.read_finish = Some(read_finish);
            class.close_async = Some(input_close_async);
            class.close_finish = Some(input_close_finish);
        }
    }

    impl ObjectImpl for Source {}

    impl InputStreamImpl for Source {
        fn read(&self, buffer: &mut [u8], cancel: Option<&gio::Cancellable>) -> Result<usize, glib::Error> {
            let source = self.0.get().ok_or_else(unset)?;
            source.may_wait()?;
            let data = Reply::wait(|reply| source.read(buffer.len(), cancel.cloned(), reply))?;
            let n = data.len().min(buffer.len());
            buffer[..n].copy_from_slice(&data[..n]);
            Ok(n)
        }

        fn close(&self, _cancel: Option<&gio::Cancellable>) -> Result<(), glib::Error> {
            Ok(())
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Sink {
        const NAME: &'static str = "LookinSinkStream";
        type Type = super::SinkStream;
        type ParentType = gio::OutputStream;

        fn class_init(class: &mut Self::Class) {
            // SAFETY: the class structure starts with its parent's
            let class = unsafe { &mut *(class as *mut Self::Class).cast::<gi::GOutputStreamClass>() };
            class.write_async = Some(write_async);
            class.write_finish = Some(write_finish);
            class.close_async = Some(output_close_async);
            class.close_finish = Some(output_close_finish);
        }
    }

    impl ObjectImpl for Sink {}

    impl OutputStreamImpl for Sink {
        fn write(&self, buffer: &[u8], cancel: Option<&gio::Cancellable>) -> Result<usize, glib::Error> {
            let sink = self.0.get().ok_or_else(unset)?;
            sink.may_wait()?;
            Reply::wait(|reply| sink.write(chunk(buffer), cancel.cloned(), reply))
        }

        fn close(&self, _cancel: Option<&gio::Cancellable>) -> Result<(), glib::Error> {
            let sink = self.0.get().ok_or_else(unset)?;
            if sink.may_wait().is_err() {
                sink.close(Reply::new(|_| {})); // closed soon, not waited for
                return Ok(());
            }
            Reply::wait(|reply| sink.close(reply))
        }
    }

    fn chunk(buffer: &[u8]) -> Vec<u8> {
        buffer[..buffer.len().min(WRITE_CHUNK_MAX)].to_vec()
    }

    // --- The asynchronous virtual functions ------------------------------

    /// A GTask not answered yet (its reference is ours)
    struct Task(*mut gi::GTask);

    // SAFETY: g_task_return_*() and the reference count take any thread
    unsafe impl Send for Task {}

    unsafe extern "C" fn drop_box<T>(p: *mut c_void) {
        drop(Box::from_raw(p.cast::<T>()));
    }

    impl Task {
        /// # Safety
        /// The arguments of an asynchronous GIO call.
        unsafe fn new(
            object: *mut go::GObject,
            cancel: *mut gi::GCancellable,
            done: gi::GAsyncReadyCallback,
            data: gl::gpointer,
        ) -> Task {
            let task = gi::g_task_new(object, cancel, done, data);
            gi::g_task_set_check_cancellable(task, gl::GFALSE); // the answer says it
            Task(task)
        }

        /// The callback then runs in the main context of the caller
        fn finish<T: Send>(self, answer: Result<T, glib::Error>) {
            // SAFETY: our task, answered once; the value goes with its destructor
            unsafe {
                match answer {
                    Ok(v) => gi::g_task_return_pointer(self.0, Box::into_raw(Box::new(v)).cast(), Some(drop_box::<T>)),
                    Err(e) => gi::g_task_return_error(self.0, e.into_glib_ptr()),
                }
                go::g_object_unref(self.0.cast());
            }
        }
    }

    /// The answer of a finished task, None with `error` set
    ///
    /// # Safety
    /// `result` a task finish() answered with a T; `error` NULL or a location.
    unsafe fn propagate<T>(result: *mut gi::GAsyncResult, error: *mut *mut gl::GError) -> Option<T> {
        let p = gi::g_task_propagate_pointer(result.cast(), error).cast::<T>();
        (!p.is_null()).then(|| *Box::from_raw(p))
    }

    /// Where a read puts its bytes: the caller keeps the buffer until it
    /// has called read_finish()
    struct Buffer {
        start: *mut u8,
        len: usize,
    }

    unsafe extern "C" fn read_async(
        stream: *mut gi::GInputStream,
        buffer: *mut u8,
        count: usize,
        _priority: c_int,
        cancel: *mut gi::GCancellable,
        done: gi::GAsyncReadyCallback,
        data: gl::gpointer,
    ) {
        let task = Task::new(stream.cast(), cancel, done, data);
        let buffer = Box::new(Buffer { start: buffer, len: count });
        gi::g_task_set_task_data(task.0, Box::into_raw(buffer).cast(), Some(drop_box::<Buffer>));
        let stream: gio::InputStream = from_glib_none(stream);
        match stream.downcast_ref::<super::SourceStream>().and_then(|s| s.imp().0.get()) {
            Some(source) => source.read(count, from_glib_none(cancel), Reply::new(move |r| task.finish(r))),
            None => task.finish::<Vec<u8>>(Err(unset())),
        }
    }

    unsafe extern "C" fn read_finish(
        _stream: *mut gi::GInputStream,
        result: *mut gi::GAsyncResult,
        error: *mut *mut gl::GError,
    ) -> isize {
        let Some(data) = propagate::<Vec<u8>>(result, error) else { return -1 };
        let buffer = &*gi::g_task_get_task_data(result.cast()).cast::<Buffer>();
        let n = data.len().min(buffer.len);
        std::ptr::copy_nonoverlapping(data.as_ptr(), buffer.start, n);
        n as isize
    }

    unsafe extern "C" fn input_close_async(
        stream: *mut gi::GInputStream,
        _priority: c_int,
        cancel: *mut gi::GCancellable,
        done: gi::GAsyncReadyCallback,
        data: gl::gpointer,
    ) {
        Task::new(stream.cast(), cancel, done, data).finish(Ok(()));
    }

    unsafe extern "C" fn input_close_finish(
        _stream: *mut gi::GInputStream,
        result: *mut gi::GAsyncResult,
        error: *mut *mut gl::GError,
    ) -> gl::gboolean {
        propagate::<()>(result, error).is_some() as gl::gboolean
    }

    unsafe extern "C" fn write_async(
        stream: *mut gi::GOutputStream,
        buffer: *mut u8,
        count: usize,
        _priority: c_int,
        cancel: *mut gi::GCancellable,
        done: gi::GAsyncReadyCallback,
        data: gl::gpointer,
    ) {
        let task = Task::new(stream.cast(), cancel, done, data);
        let bytes = if count == 0 { &[] } else { std::slice::from_raw_parts(buffer, count) };
        let stream: gio::OutputStream = from_glib_none(stream);
        match stream.downcast_ref::<super::SinkStream>().and_then(|s| s.imp().0.get()) {
            Some(sink) => sink.write(chunk(bytes), from_glib_none(cancel), Reply::new(move |r| task.finish(r))),
            None => task.finish::<usize>(Err(unset())),
        }
    }

    unsafe extern "C" fn write_finish(
        _stream: *mut gi::GOutputStream,
        result: *mut gi::GAsyncResult,
        error: *mut *mut gl::GError,
    ) -> isize {
        propagate::<usize>(result, error).map_or(-1, |n| n as isize)
    }

    unsafe extern "C" fn output_close_async(
        stream: *mut gi::GOutputStream,
        _priority: c_int,
        cancel: *mut gi::GCancellable,
        done: gi::GAsyncReadyCallback,
        data: gl::gpointer,
    ) {
        let task = Task::new(stream.cast(), cancel, done, data);
        let stream: gio::OutputStream = from_glib_none(stream);
        match stream.downcast_ref::<super::SinkStream>().and_then(|s| s.imp().0.get()) {
            Some(sink) => sink.close(Reply::new(move |r| task.finish(r))),
            None => task.finish::<()>(Err(unset())),
        }
    }

    unsafe extern "C" fn output_close_finish(
        _stream: *mut gi::GOutputStream,
        result: *mut gi::GAsyncResult,
        error: *mut *mut gl::GError,
    ) -> gl::gboolean {
        propagate::<()>(result, error).is_some() as gl::gboolean
    }
}

//! async_stream: GIO streams over a source and a sink that answer from
//! another thread, late, with errors, or never.

use crate::support::Suite;

#[cfg(have_libssh)]
pub const SUITE: Suite = Suite {
    name: "async_stream",
    display: false,
    cases: &[("read", t::read), ("write_and_close", t::write_and_close), ("errors", t::errors)],
    ..Suite::BASE
};

#[cfg(not(have_libssh))]
pub const SUITE: Suite = Suite { name: "async_stream", display: false, cases: &[], ..Suite::BASE };

#[cfg(have_libssh)]
mod t {
    use gtk4::prelude::*;
    use lookin::core::async_stream::{Reply, SinkStream, SourceStream, StreamSink, StreamSource, WRITE_CHUNK_MAX};
    use std::cell::RefCell;
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    const NO: Option<&gio::Cancellable> = None;

    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Answer,
        Fail,
        Forget,
    }

    /// Gives its bytes three at a time, takes what is written
    struct Pipe {
        data: Mutex<Vec<u8>>,
        mode: Mode,
        may_wait: bool,
        closed: Mutex<bool>,
    }

    fn pipe(data: &[u8], mode: Mode) -> Arc<Pipe> {
        Arc::new(Pipe { data: Mutex::new(data.to_vec()), mode, may_wait: true, closed: Mutex::new(false) })
    }

    fn answer<T: Send + 'static>(mode: Mode, reply: Reply<T>, value: T) {
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(1));
            match mode {
                Mode::Answer => reply.send(Ok(value)),
                Mode::Fail => reply.send(Err(glib::Error::new(gio::IOErrorEnum::TimedOut, "late"))),
                Mode::Forget => drop(reply),
            }
        });
    }

    impl Pipe {
        fn wait_allowed(&self) -> Result<(), glib::Error> {
            if self.may_wait {
                Ok(())
            } else {
                Err(glib::Error::new(gio::IOErrorEnum::WouldBlock, "no"))
            }
        }
    }

    impl StreamSource for Pipe {
        fn read(&self, max: usize, _cancel: Option<gio::Cancellable>, reply: Reply<Vec<u8>>) {
            let mut data = self.data.lock().unwrap();
            let n = data.len().min(max).min(3);
            answer(self.mode, reply, data.drain(..n).collect());
        }

        fn may_wait(&self) -> Result<(), glib::Error> {
            self.wait_allowed()
        }
    }

    impl StreamSink for Pipe {
        fn write(&self, data: Vec<u8>, _cancel: Option<gio::Cancellable>, reply: Reply<usize>) {
            assert!(data.len() <= WRITE_CHUNK_MAX);
            self.data.lock().unwrap().extend_from_slice(&data);
            answer(self.mode, reply, data.len());
        }

        fn close(&self, reply: Reply<()>) {
            *self.closed.lock().unwrap() = true;
            answer(self.mode, reply, ());
        }

        fn may_wait(&self) -> Result<(), glib::Error> {
            self.wait_allowed()
        }
    }

    /// The answer of an asynchronous call, given to its callback
    fn wait<T: 'static>(call: impl FnOnce(Box<dyn FnOnce(T)>)) -> T {
        let slot: Rc<RefCell<Option<T>>> = Rc::default();
        let s = Rc::clone(&slot);
        call(Box::new(move |v| drop(s.replace(Some(v)))));
        assert!(slot.borrow().is_none()); // never before the call returns
        while slot.borrow().is_none() {
            glib::MainContext::default().iteration(true);
        }
        slot.take().unwrap()
    }

    pub fn read() {
        // Blocking, then asynchronous: whole, and never past the buffer
        let s = SourceStream::new(pipe(b"0123456789", Mode::Answer));
        let mut buf = [b'.'; 12];
        assert_eq!(s.read(&mut buf[..2], NO).unwrap(), 2);
        assert_eq!(&buf, b"01..........");
        let (n, error) = s.read_all(&mut buf[2..], NO).unwrap();
        assert!(error.is_none());
        assert_eq!((n, &buf[..]), (8, &b"0123456789.."[..]));

        let s = SourceStream::new(pipe(b"abcdefgh", Mode::Answer));
        let (buf, n, error) = wait(|done| s.read_all_async(vec![b'.'; 10], glib::Priority::DEFAULT, NO, done))
            .map_err(|(_, e)| e)
            .unwrap();
        assert!(error.is_none());
        assert_eq!((n, &buf[..]), (8, &b"abcdefgh.."[..]));
        wait(|done| s.close_async(glib::Priority::DEFAULT, NO, done)).unwrap();
    }

    pub fn write_and_close() {
        let big = vec![7u8; WRITE_CHUNK_MAX * 2 + 5];
        let p = pipe(b"", Mode::Answer);
        let s = SinkStream::new(p.clone());
        assert_eq!(s.write_all(&big, NO).unwrap().0, big.len());
        s.close(NO).unwrap();
        assert!(*p.data.lock().unwrap() == big && *p.closed.lock().unwrap());

        let p = pipe(b"", Mode::Answer);
        let s = SinkStream::new(p.clone());
        let b = big.clone();
        let (_, n, error) =
            wait(|done| s.write_all_async(b, glib::Priority::DEFAULT, NO, done)).map_err(|(_, e)| e).unwrap();
        assert!(error.is_none() && n == big.len());
        wait(|done| s.close_async(glib::Priority::DEFAULT, NO, done)).unwrap();
        assert!(*p.data.lock().unwrap() == big && *p.closed.lock().unwrap());
    }

    pub fn errors() {
        for (mode, code) in [(Mode::Fail, gio::IOErrorEnum::TimedOut), (Mode::Forget, gio::IOErrorEnum::BrokenPipe)] {
            let (input, output) = (SourceStream::new(pipe(b"abc", mode)), SinkStream::new(pipe(b"", mode)));
            assert!(input.read(&mut [0u8; 4][..], NO).unwrap_err().matches(code));
            let e = wait(|done| input.read_async(vec![0u8; 4], glib::Priority::DEFAULT, NO, done))
                .map(|_| ())
                .unwrap_err()
                .1;
            assert!(e.matches(code));
            assert!(output.write(b"x", NO).unwrap_err().matches(code));
            let e = wait(|done| output.write_async(b"x", glib::Priority::DEFAULT, NO, done)).map(|_| ()).unwrap_err().1;
            assert!(e.matches(code));
            assert!(output.close(NO).unwrap_err().matches(code));
        }
        // A thread that may not wait: refused, but a close still goes
        let p =
            Arc::new(Pipe { data: Mutex::default(), mode: Mode::Answer, may_wait: false, closed: Mutex::new(false) });
        assert!(SourceStream::new(p.clone())
            .read(&mut [0u8; 4][..], NO)
            .unwrap_err()
            .matches(gio::IOErrorEnum::WouldBlock));
        let out = SinkStream::new(p.clone());
        assert!(out.write(b"x", NO).unwrap_err().matches(gio::IOErrorEnum::WouldBlock));
        out.close(NO).unwrap();
        assert!(*p.closed.lock().unwrap());
    }
}

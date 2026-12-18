//! ssh_trace: the LOOKINFILES_SSH_LOG debug log, read once per process
//! (set before the first case, in init).

use crate::support::Suite;

#[cfg(have_libssh)]
pub const SUITE: Suite = Suite {
    name: "ssh_trace",
    display: false,
    cases: &[("log", imp::log), ("sample", imp::sample), ("session", imp::session)],
    init: Some(imp::init),
    fini: Some(imp::fini),
};

// The C test was only built with libssh
#[cfg(not(have_libssh))]
pub const SUITE: Suite = Suite { name: "ssh_trace", display: false, cases: &[], ..Suite::BASE };

#[cfg(have_libssh)]
mod imp {
    use crate::support::{borrowed, cstr, setenv, tmp_dir};
    use lookin::core::ssh_trace::{
        ssh_trace_enabled, ssh_trace_sample, ssh_trace_session, ssh_trace_setup, ssh_trace_text, ssh_trace_thread,
    };
    use std::cell::RefCell;
    use std::ffi::{c_char, c_int, c_uint, c_void};
    use std::path::PathBuf;

    /// ssh_logging_callback of libssh/callbacks.h
    type LogCallback = Option<unsafe extern "C" fn(c_int, *const c_char, *const c_char, *mut c_void)>;

    // ssh_options_e of libssh/libssh.h
    const SSH_OPTIONS_HOST: c_int = 0;
    const SSH_OPTIONS_PORT: c_int = 1;
    const SSH_OPTIONS_USER: c_int = 4;

    extern "C" {
        fn ssh_get_log_callback() -> LogCallback;
        fn ssh_new() -> *mut c_void;
        fn ssh_free(session: *mut c_void);
        fn ssh_options_set(session: *mut c_void, kind: c_int, value: *const c_void) -> c_int;
        fn ssh_version(req: c_int) -> *const c_char;
    }

    thread_local! {
        static LOG_PATH: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    }

    pub fn init() {
        let dir = tmp_dir("ssh_trace_test_XXXXXX");
        let path = dir.join("ssh.log");
        setenv("LOOKINFILES_SSH_LOG", path.to_str().unwrap());
        LOG_PATH.set(Some(path));
        ssh_trace_setup();
    }

    pub fn fini() {
        if let Some(path) = LOG_PATH.take() {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_dir(path.parent().unwrap());
        }
    }

    /// ssh_trace() of ssh_trace.rs (a static inline wrapper of the C)
    fn ssh_trace(text: &str) {
        if ssh_trace_enabled() == 0 {
            return;
        }
        let t = cstr(text);
        // SAFETY: a C string
        unsafe { ssh_trace_text(t.as_ptr()) };
    }

    /// The log's lines without their time and thread ("12:00:00.000000 [0x..] ")
    fn lines() -> String {
        let path = LOG_PATH.with_borrow(|p| p.clone().unwrap());
        let text = std::fs::read_to_string(path).expect("the log");
        let mut out = String::new();
        for l in text.split('\n') {
            if l.is_empty() {
                continue;
            }
            let rest = l.find("] ").map(|i| &l[i + 2..]);
            assert!(rest.is_some());
            assert_eq!(l.find(' ').unwrap(), 15); // %H:%M:%S.%f
            out.push_str(rest.unwrap());
            out.push('\n');
        }
        out
    }

    pub fn log() {
        assert!(ssh_trace_enabled() != 0);
        ssh_trace(&format!("step {} [{}]", "one", 7));
        // libssh messages: repeats folded into one count
        ssh_trace_thread();
        // SAFETY: libssh's callback getter
        let cb = unsafe { ssh_get_log_callback() };
        assert!(cb.is_some());
        let cb = cb.unwrap();
        // SAFETY: the callback with C strings or NULL, as libssh calls it
        unsafe {
            for _ in 0..3 {
                cb(2, c"ssh_connect".as_ptr(), c"again".as_ptr(), std::ptr::null_mut());
            }
            cb(1, std::ptr::null(), std::ptr::null(), std::ptr::null_mut());
        }
        let got = lines();
        assert_eq!(
            got,
            "---- ssh log started\n\
             step one [7]\n\
             libssh(2) ssh_connect: again\n\
             libssh: (previous message 2 more times)\n\
             libssh(1) : \n"
        );
        // Read once: another path later changes nothing
        setenv("LOOKINFILES_SSH_LOG", "/nonexistent-dir/x.log");
        ssh_trace_setup();
        assert!(ssh_trace_enabled() != 0);
    }

    /// The first 300 calls, then one in a thousand
    pub fn sample() {
        let mut counter: c_uint = 0;
        let mut yes: c_uint = 0;
        for _ in 0..3000 {
            // SAFETY: a counter of ours
            yes += unsafe { ssh_trace_sample(&mut counter) } as c_uint;
        }
        assert_eq!(counter, 3000);
        assert_eq!(yes, 300 + 3); // 1000, 2000, 3000
    }

    pub fn session() {
        // SAFETY: a libssh session of ours, set with valid values, freed
        unsafe {
            let s = ssh_new();
            ssh_options_set(s, SSH_OPTIONS_HOST, c"example.org".as_ptr().cast());
            ssh_options_set(s, SSH_OPTIONS_USER, c"alice".as_ptr().cast());
            let port: c_uint = 2222;
            ssh_options_set(s, SSH_OPTIONS_PORT, (&port as *const c_uint).cast());
            ssh_trace_session(s);
            ssh_free(s);
        }
        let got = lines();
        // SAFETY: libssh's static version string
        let version = unsafe { borrowed(ssh_version(0)) }.unwrap_or("(null)");
        let want = format!("connect alice@example.org port 2222 proxy=none (libssh {version})\n");
        assert!(got.ends_with(&want));
    }
}

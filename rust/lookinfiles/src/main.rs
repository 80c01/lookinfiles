//! The LookinFiles program: hands its arguments to the entry point of the
//! application (lookin_main, src/main.c until it is ported).

use std::ffi::{c_char, c_int, CString};

extern "C" {
    fn lookin_main(argc: c_int, argv: *mut *mut c_char) -> c_int;
}

fn main() {
    // The ported modules are reached from C: keep the library linked
    lookin::link();
    let args: Vec<CString> = std::env::args_os()
        .map(|a| {
            #[cfg(unix)]
            let bytes = std::os::unix::ffi::OsStrExt::as_bytes(a.as_os_str()).to_vec();
            #[cfg(not(unix))]
            let bytes = a.to_string_lossy().into_owned().into_bytes();
            CString::new(bytes).unwrap_or_default()
        })
        .collect();
    let mut argv: Vec<*mut c_char> = args.iter().map(|a| a.as_ptr() as *mut c_char).collect();
    let argc = argv.len() as c_int;
    argv.push(std::ptr::null_mut());
    // SAFETY: argv holds argc NUL-terminated strings and a final NULL, alive
    // until the process exits (std::process::exit does not drop them)
    let status = unsafe { lookin_main(argc, argv.as_mut_ptr()) };
    std::process::exit(status);
}

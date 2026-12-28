//! PostScript, DVI and DjVu files previewed as PDF (preview/ps_convert.rs)

#![forbid(unsafe_code)]

use crate::gettext::tr;
use crate::glib::{self, Arg};
use gtk4::gio;
use gtk4::gio::prelude::{CancellableExt, CancellableExtManual};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// The format converted to PDF
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PsSource {
    Postscript,
    Dvi,
    Djvu,
}

const CACHE_KEEP: usize = 16;

/// The arguments of gs
pub fn gs_args(gs: &[u8], input: &[u8], output: &[u8], eps: bool, last_page: i32) -> Vec<Vec<u8>> {
    let mut argv: Vec<Vec<u8>> =
        [gs, b"-q", b"-dSAFER", b"-dBATCH", b"-dNOPAUSE", b"-sDEVICE=pdfwrite"].iter().map(|a| a.to_vec()).collect();
    if eps {
        argv.push(b"-dEPSCrop".to_vec());
    }
    if last_page > 0 {
        argv.push(format!("-dLastPage={last_page}").into_bytes());
    }
    argv.push([b"-sOutputFile=", output].concat());
    argv.push(input.to_vec());
    argv
}

/// The arguments of dvips
pub fn dvips_args(dvips: &[u8], input: &[u8], output: &[u8], last_page: i32) -> Vec<Vec<u8>> {
    let mut argv: Vec<Vec<u8>> = vec![dvips.to_vec(), b"-q".to_vec(), b"-R2".to_vec()];
    if last_page > 0 {
        argv.push(format!("-l={last_page}").into_bytes());
    }
    argv.extend([b"-o".to_vec(), output.to_vec(), input.to_vec()]);
    argv
}

/// The arguments of ddjvu
pub fn ddjvu_args(ddjvu: &[u8], input: &[u8], output: &[u8], last_page: i32) -> Vec<Vec<u8>> {
    let mut argv: Vec<Vec<u8>> = [ddjvu, b"-format=pdf", b"-quality=85"].iter().map(|a| a.to_vec()).collect();
    if last_page > 0 {
        argv.push(format!("-page=1-{last_page}").into_bytes());
    }
    argv.extend([input.to_vec(), output.to_vec()]);
    argv
}

/// The path of a program in PATH
fn find_program(name: &str) -> Option<Vec<u8>> {
    ::glib::find_program_in_path(name).map(|p| glib::path_bytes(&p).into_owned())
}

impl PsSource {
    pub fn can_convert(self) -> bool {
        self.missing_program().is_none()
    }

    /// The program of the conversion that is not installed
    fn missing_program(self) -> Option<&'static str> {
        let needed: &[(&str, &str)] = match self {
            PsSource::Postscript => &[("gs", "ghostscript (gs)")],
            PsSource::Dvi => &[("gs", "ghostscript (gs)"), ("dvips", "dvips")],
            PsSource::Djvu => &[("ddjvu", "djvulibre (ddjvu)")],
        };
        needed.iter().find(|(program, _)| find_program(program).is_none()).map(|(_, name)| *name)
    }
}

/// Remove the oldest conversions beyond CACHE_KEEP
fn prune_cache(dir: &[u8]) {
    let Ok(entries) = std::fs::read_dir(glib::path_from_bytes(dir)) else { return };
    let mut files: Vec<std::path::PathBuf> = entries.flatten().map(|e| e.path()).collect();
    while files.len() > CACHE_KEEP {
        let mtime = |p: &std::path::PathBuf| {
            std::fs::metadata(p).ok().and_then(|m| m.modified().ok()).map_or(0, |t| {
                match t.duration_since(std::time::UNIX_EPOCH) {
                    Ok(d) => d.as_secs() as i64,
                    Err(e) => -(e.duration().as_secs_f64().ceil() as i64),
                }
            })
        };
        let mut oldest = 0;
        let mut oldest_time = i64::MAX;
        for (i, f) in files.iter().enumerate() {
            let t = mtime(f);
            if t < oldest_time {
                oldest_time = t;
                oldest = i;
            }
        }
        let _ = std::fs::remove_file(&files[oldest]);
        files.swap_remove(oldest);
    }
}

/// First useful line of a tool's error output
fn first_error_line(text: &[u8]) -> Option<Vec<u8>> {
    text.split(|&c| c == b'\n').map(glib::strip).find(|l| !l.is_empty()).map(glib::make_valid)
}

/// The "Error: ..." line of a ghostscript output
fn gs_error_line(text: &[u8]) -> Option<Vec<u8>> {
    let start = text.windows(7).position(|w| w == b"Error: ")?;
    let rest = &text[start..];
    let line = &rest[..rest.iter().position(|&c| c == b'\n').unwrap_or(rest.len())];
    Some(glib::make_valid(glib::strip(line)))
}

/// A GIOError with a message
fn failed(code: gio::IOErrorEnum, message: Vec<u8>) -> ::glib::Error {
    glib::io_error(code, &message)
}

/// How long a conversion may take, and the size of the file it may write: a
/// PostScript file is a program, which may never end
const MAX_TIME: Duration = Duration::from_secs(120);
const MAX_OUTPUT: u64 = 1 << 30;

/// Runs f, whose cancellable is cancelled with cancel, or when the tool takes
/// too long or writes too much; whether it is one of these
fn watched<T>(
    output: Option<&[u8]>,
    time: Duration,
    cancel: Option<&gio::Cancellable>,
    f: impl FnOnce(&gio::Cancellable) -> T,
) -> (T, bool) {
    let stop = gio::Cancellable::new();
    let linked = cancel.and_then(|c| {
        let stop = stop.clone();
        c.connect_cancelled(move |_| stop.cancel()).map(|id| (c, id))
    });
    let (running, done) = mpsc::channel::<()>();
    let end = Instant::now() + time;
    let ends = &stop;
    let result = std::thread::scope(|scope| {
        let watch = scope.spawn(move || {
            while let Err(mpsc::RecvTimeoutError::Timeout) = done.recv_timeout(Duration::from_millis(250).min(time)) {
                let size = output.and_then(stat).map_or(0, |s| s.0 as u64);
                if Instant::now() >= end || size > MAX_OUTPUT {
                    ends.cancel();
                    return true;
                }
            }
            false
        });
        let result = f(&stop);
        drop(running);
        (result, watch.join().unwrap_or(false))
    });
    if let Some((c, id)) = linked {
        c.disconnect_cancelled(id);
    }
    result
}

/// Runs argv in cwd; with output set, a tool that exits with an error but
/// wrote that file counts as successful (dvips on a missing figure)
fn run_tool(
    argv: &[Vec<u8>],
    cwd: &[u8],
    output: Option<&[u8]>,
    written: &[u8],
    time: Duration,
    cancel: Option<&gio::Cancellable>,
) -> Result<(), ::glib::Error> {
    let launcher = gio::SubprocessLauncher::new(gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_PIPE);
    launcher.set_cwd(glib::path_from_bytes(cwd));
    let args: Vec<std::ffi::OsString> = argv.iter().map(|a| glib::path_from_bytes(a).into_os_string()).collect();
    let args: Vec<&std::ffi::OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    #[cfg(target_os = "linux")]
    launcher.set_child_setup(|| {
        // Not left running by a crash
        let _ = nix::sys::prctl::set_pdeathsig(nix::sys::signal::Signal::SIGTERM);
    });
    let proc_ = launcher.spawn(&args)?;
    let (result, too_long) = watched(Some(written), time, cancel, |stop| proc_.communicate_utf8(None, Some(stop)));
    if too_long {
        proc_.force_exit();
        return Err(failed(gio::IOErrorEnum::TimedOut, glib::printf_s(&tr("%s took too long"), &argv[0])));
    }
    let (out, err) = match result {
        Ok(r) => r,
        Err(e) => {
            proc_.force_exit();
            return Err(e);
        }
    };
    if proc_.is_successful() || output.is_some_and(|o| glib::path_from_bytes(o).is_file()) {
        return Ok(());
    }
    // gs prints the reason ("Error: /undefinedfilename in ...") on stdout
    // and only "Unrecoverable error" on stderr; dvips uses stderr
    let o = out.as_ref().map_or(&b""[..], |s| s.as_bytes());
    let e = err.as_ref().map(|s| s.as_bytes()).filter(|e| !e.is_empty());
    let detail = gs_error_line(o).or_else(|| first_error_line(e.unwrap_or(o)));
    let status = proc_.exit_status();
    let program = &argv[0][..];
    let message = match detail {
        Some(d) => {
            glib::printf(&tr("%1$s exited with code %2$d: %3$s"), &[Arg::S(program), Arg::D(status), Arg::S(&d)])
        }
        None => glib::printf(&tr("%1$s exited with code %2$d"), &[Arg::S(program), Arg::D(status)]),
    };
    Err(failed(gio::IOErrorEnum::Failed, message))
}

/// The size and the modification time (seconds) of a file, as stat() gives them
fn stat(path: &[u8]) -> Option<(i64, i64)> {
    let m = std::fs::metadata(glib::path_from_bytes(path)).ok()?;
    #[cfg(unix)]
    let mtime = std::os::unix::fs::MetadataExt::mtime(&m);
    #[cfg(not(unix))]
    let mtime =
        m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64);
    Some((m.len() as i64, mtime))
}

/// The folder of the conversions, created (mode 0700)
fn cache_dir() -> Vec<u8> {
    let dir = ::glib::user_cache_dir().join("lookinfiles").join("convert");
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
    let _ = builder.create(&dir);
    glib::path_bytes(&dir).into_owned()
}

/// Marks a file as most recently used (its times set to now)
fn touch(path: &[u8]) {
    let now = std::time::SystemTime::now();
    if let Ok(f) = std::fs::File::options().write(true).open(glib::path_from_bytes(path)) {
        let _ = f.set_times(std::fs::FileTimes::new().set_accessed(now).set_modified(now));
    }
}

/// The text of the first last_page pages of a DjVu file; None when it has
/// none, or without djvutxt
pub fn djvu_page_texts(path: &[u8], last_page: i32, cancel: &gio::Cancellable) -> Option<Vec<Vec<u8>>> {
    let abs = glib::canonicalize_filename(path, None);
    let argv = [find_program("djvutxt")?, format!("-page=1-{last_page}").into_bytes(), abs];
    let args: Vec<std::ffi::OsString> = argv.iter().map(|a| glib::path_from_bytes(a).into_os_string()).collect();
    let args: Vec<&std::ffi::OsStr> = args.iter().map(|a| a.as_os_str()).collect();
    let flags = gio::SubprocessFlags::STDOUT_PIPE | gio::SubprocessFlags::STDERR_SILENCE;
    let process = gio::Subprocess::newv(&args, flags).ok()?;
    let (result, _) = watched(None, MAX_TIME, Some(cancel), |stop| process.communicate(None, Some(stop)));
    let Ok((Some(out), _)) = result else {
        process.force_exit();
        return None;
    };
    // A form feed ends each page
    let mut pages: Vec<Vec<u8>> = out.split(|&c| c == 0x0c).map(glib::make_valid).collect();
    if pages.last().is_some_and(|p| glib::strip(p).is_empty()) {
        pages.pop();
    }
    pages.iter().any(|p| !glib::strip(p).is_empty()).then_some(pages)
}

/// The PDF conversion of the PostScript, DVI or DjVu file at path (its first
/// last_page pages, all when 0), cached: the path of the PDF
pub fn ps_convert_to_pdf(
    path: &[u8],
    source: PsSource,
    last_page: i32,
    cancel: Option<&gio::Cancellable>,
) -> Result<Vec<u8>, ::glib::Error> {
    let Some((size, mtime)) = stat(path) else {
        return Err(failed(gio::IOErrorEnum::NotFound, glib::printf_s(&tr("cannot read %s"), path)));
    };
    if let Some(missing) = source.missing_program() {
        return Err(failed(
            gio::IOErrorEnum::NotFound,
            glib::printf_s(
                &tr("%s is not installed (the Diagnostics tab of the + menu gives the command)"),
                missing.as_bytes(),
            ),
        ));
    }

    let dir = cache_dir();
    let key = [path, format!("|{size}|{mtime}|{last_page}").as_bytes()].concat();
    let sum = ::glib::compute_checksum_for_data(::glib::ChecksumType::Sha1, &key)
        .map(|s| s.as_bytes().to_vec())
        .unwrap_or_default();
    let out = glib::build_filename(&dir, &[&sum[..], b".pdf"].concat());

    if glib::path_from_bytes(&out).is_file() {
        touch(&out); // most recently used
        return Ok(out);
    }
    // Keep the .pdf extension: the AppArmor profile of gs (Ubuntu) only lets
    // it create files with known extensions in the home folder
    let part = [&out[..out.len() - 4], b".part.pdf"].concat();
    let abs = glib::canonicalize_filename(path, None);
    let dir_of_input = glib::dirname(&abs);
    let mut result = Ok(());
    let mut gs_input = abs.clone();
    let mut ps_path = None;
    if source == PsSource::Dvi {
        let ps = [&out[..], b".ps"].concat();
        let _ = std::fs::remove_file(glib::path_from_bytes(&ps)); // a leftover must not pass for this run's output
        let argv = dvips_args(&find_program("dvips").unwrap_or_default(), &abs, &ps, last_page);
        result = run_tool(&argv, &dir_of_input, Some(&ps), &ps, MAX_TIME, cancel);
        gs_input = ps.clone();
        ps_path = Some(ps);
    }
    if source == PsSource::Djvu {
        let ddjvu = find_program("ddjvu").unwrap_or_default();
        result = run_tool(&ddjvu_args(&ddjvu, &abs, &part, last_page), &dir_of_input, None, &part, MAX_TIME, cancel);
    } else if result.is_ok() {
        let gs = find_program("gs").unwrap_or_default();
        let lower = abs.to_ascii_lowercase();
        let eps = lower.ends_with(b".eps") || lower.ends_with(b".epsf") || lower.ends_with(b".epsi");
        let argv = gs_args(&gs, &gs_input, &part, eps, if source == PsSource::Dvi { 0 } else { last_page });
        result = run_tool(&argv, &dir_of_input, None, &part, MAX_TIME, cancel);
    }
    if let Some(ps) = &ps_path {
        let _ = std::fs::remove_file(glib::path_from_bytes(ps));
    }
    let result =
        result.and_then(|()| match std::fs::rename(glib::path_from_bytes(&part), glib::path_from_bytes(&out)) {
            Ok(()) => {
                prune_cache(&dir);
                Ok(out)
            }
            Err(_) => Err(failed(gio::IOErrorEnum::Failed, tr("cannot store the converted file").into_bytes())),
        });
    if result.is_err() {
        let _ = std::fs::remove_file(glib::path_from_bytes(&part));
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A tool that never ends is ended
    #[test]
    #[cfg(unix)]
    fn endless() {
        let argv = [b"/bin/sh".to_vec(), b"-c".to_vec(), b"while :; do :; done".to_vec()];
        let start = Instant::now();
        let e = run_tool(&argv, b"/", None, b"/none", Duration::from_millis(100), None).unwrap_err();
        assert!(e.matches(gio::IOErrorEnum::TimedOut), "{e}");
        assert!(start.elapsed() < Duration::from_secs(20));
        let quick = [b"/bin/sh".to_vec(), b"-c".to_vec(), b"exit 0".to_vec()];
        assert!(run_tool(&quick, b"/", None, b"/none", MAX_TIME, None).is_ok());
    }
}

//! profile: the performance probe.

use crate::support::{tmp_dir, Suite};
use lookin::core::profile::{self as p, ProfileFramePhases, ProfileFrameStats};
#[cfg(target_env = "gnu")]
use std::ffi::CStr;

pub const SUITE: Suite = Suite {
    name: "profile",
    display: false,
    cases: &[
        ("ms", ms),
        ("thread_group", thread_group),
        ("frame_stats", frame_stats),
        ("parse_status", parse_status),
        ("cpu_and_memory", cpu_and_memory),
        ("output", output),
    ],
    ..Suite::BASE
};

/// PROFILE_SLOW_FRAME_US of core/profile.rs
const PROFILE_SLOW_FRAME_US: i64 = 16667;

/// glibc 2.33 or later (the C tested __GLIBC__ / __GLIBC_MINOR__): the
/// malloc counters of the sample and the report
fn glibc_2_33() -> bool {
    #[cfg(target_env = "gnu")]
    {
        // SAFETY: glibc's static version string
        let v = unsafe { CStr::from_ptr(libc::gnu_get_libc_version()) }.to_str().unwrap_or("");
        let mut it = v.split('.').map(|p| p.parse::<u32>().unwrap_or(0));
        let (major, minor) = (it.next().unwrap_or(0), it.next().unwrap_or(0));
        major > 2 || (major == 2 && minor >= 33)
    }
    #[cfg(not(target_env = "gnu"))]
    false
}

fn frame_stats() {
    let mut s = ProfileFrameStats::default();
    p::frame_stats_add(&mut s, 4000, true);
    p::frame_stats_add(&mut s, PROFILE_SLOW_FRAME_US, true); // not over: not slow
    p::frame_stats_add(&mut s, PROFILE_SLOW_FRAME_US + 1, true); // slow
    p::frame_stats_add(&mut s, 2000, false); // nothing drawn
    assert_eq!(s.count, 3);
    assert_eq!(s.unpainted, 1);
    assert_eq!(s.slow, 1);
    assert_eq!(s.worst_us, PROFILE_SLOW_FRAME_US + 1);
    assert_eq!(s.total_us, 4000 + PROFILE_SLOW_FRAME_US + PROFILE_SLOW_FRAME_US + 1 + 2000);
}

fn parse(text: Option<&str>, rss: &mut i64, peak: &mut i64) -> bool {
    (*rss, *peak) = p::parse_status(text.map(str::as_bytes));
    *rss >= 0
}

fn parse_status() {
    let (mut rss, mut peak) = (0i64, 0i64);
    let text = "Name:\tlookinfiles\nVmPeak:\t  900000 kB\nVmHWM:\t   61234 kB\n\
                VmRSS:\t   51200 kB\nThreads:\t8\n";
    assert!(parse(Some(text), &mut rss, &mut peak));
    assert_eq!(rss, 51200);
    assert_eq!(peak, 61234);

    // VmRSSX is not VmRSS; no peak
    assert!(!parse(Some("VmRSSX: 5 kB\n"), &mut rss, &mut peak));
    assert_eq!(rss, -1);
    assert_eq!(peak, -1);
    assert!(!parse(None, &mut rss, &mut peak));
}

fn cpu_and_memory() {
    #[cfg(unix)]
    assert!(p::cpu_us() >= 0);
    #[cfg(target_os = "linux")]
    {
        let (rss, peak) = p::memory();
        assert!(rss > 0);
        assert!(peak >= rss);
    }
}

/// profile_done() of the C: the label formatted after the time is taken
fn done(start_us: i64, label: &str) {
    if start_us == 0 || !p::enabled() {
        return;
    }
    let elapsed = glib::monotonic_time() - start_us;
    p::done_text(elapsed, label.as_bytes());
}

fn output() {
    let dir = tmp_dir("test_profile_XXXXXX");
    let path = dir.join("profile.log");

    assert!(!p::enabled());
    assert_eq!(p::start(), 0); // off: nothing measured
    p::mark("ignored");

    // A locale with a decimal comma, when installed: the lines keep a dot
    // SAFETY: setlocale on the suite's only thread
    let fr = unsafe { libc::setlocale(libc::LC_NUMERIC, c"fr_FR.UTF-8".as_ptr()) };
    if fr.is_null() {
        eprintln!("fr_FR.UTF-8 not installed: decimal comma not tested");
    }
    p::init_file(Some(path.as_os_str()));
    p::init_file(None); // only the first call counts
    assert!(p::enabled());
    p::mark("first step");
    let start = p::start();
    assert!(start > 0);
    done(start, &format!("scan {}", "dir"));
    done(0, "never written");
    p::frame(1000, true, None); // start-up frame
    p::startup_done();
    p::startup_done(); // once
    let phases = ProfileFramePhases { update_us: 1000, layout_us: 5000, paint_us: PROFILE_SLOW_FRAME_US - 6000 + 1 };
    p::frame(PROFILE_SLOW_FRAME_US + 1, true, Some(&phases)); // slow, after the start-up
    p::frame(2000, true, Some(&phases)); // fast: no phases shown
    p::frame(500, false, None);
    p::log(format!("note {}", 7).as_bytes());
    p::sample();
    p::report();

    let text = std::fs::read_to_string(&path).expect("the profile log");
    let mut lines: Vec<&str> = text.split('\n').collect();
    #[cfg(unix)]
    {
        // The threads line comes before the report: drop it to keep the indices
        assert!(lines[9].starts_with("profile: threads main="));
        lines.remove(9);
    }
    assert_eq!(lines.len(), 11); // 10 lines + the empty end
    assert!(lines[0].starts_with("profile: mark "));
    assert!(lines[0].ends_with(" first step"));
    assert!(lines[1].starts_with("profile: time "));
    assert!(lines[1].ends_with(" ms scan dir"));
    assert!(lines[2].starts_with("profile: frame "));
    assert!(lines[2].ends_with(" ms")); // fast, painted
    assert!(lines[3].ends_with(" startup done"));
    assert!(lines[4].ends_with(" ms slow (update 1.0, layout 5.0, paint 10.7)"));
    assert!(lines[5].starts_with("profile: frame "));
    assert!(lines[5].ends_with(" ms"));
    assert!(lines[6].ends_with(" ms unpainted"));
    assert!(lines[6].contains(" ms at "));
    assert_eq!(lines[7], "profile: note 7");
    // The frames since the start-up (the sample starts there)
    assert!(lines[8].starts_with("profile: sample at "));
    assert!(lines[8].contains(" frames=2 unpainted=1 slow=1 worst_ms=16.7"));
    assert!(lines[8].contains(" cpu="));
    if glibc_2_33() {
        assert!(lines[8].contains(" malloc_used_mb="));
        assert!(lines[8].contains(" malloc_free_mb="));
    }
    assert!(lines[9].starts_with("profile: report "));
    assert!(lines[9].contains(" startup_frames=1 startup_slow=0 "));
    assert!(lines[9].contains(" frames=2 unpainted=1 slow=1 "));
    assert!(!lines[9].contains(',')); // no decimal comma
    if glibc_2_33() {
        assert!(lines[9].contains(" malloc_big_mb="));
    }
    assert_eq!(lines[10], "");

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_dir(&dir);
}

fn ms_of(us: i64, decimals: u32) -> String {
    p::ms(us, decimals)
}

fn ms() {
    assert_eq!(ms_of(12345, 1), "12.3");
    assert_eq!(ms_of(0, 1), "0.0");
    assert_eq!(ms_of(999949, 1), "999.9");
    assert_eq!(ms_of(999950, 1), "1000.0"); // rounded up
    assert_eq!(ms_of(2860, 2), "2.86");
    assert_eq!(ms_of(1500, 0), "2");
    assert_eq!(ms_of(7, 3), "0.007");
    assert_eq!(ms_of(-1500, 1), "-1.5");
    assert_eq!(ms_of(-10, 1), "0.0"); // no "-0.0"
    assert_eq!(ms_of(1234567, 9), "1234.567"); // at most 3 decimals
    assert_eq!(ms_of(1589379000000, 0), "1589379000");
}

fn group(comm: &str, is_main: bool) -> String {
    String::from_utf8(p::thread_group(comm.as_bytes(), is_main, 64)).unwrap()
}

fn thread_group() {
    assert_eq!(group("lookinfiles", true), "main");
    assert_eq!(group("llvmpipe-3", false), "llvmpipe-");
    assert_eq!(group("pool-12", false), "pool-");
    assert_eq!(group("gmain", false), "gmain");
    assert_eq!(group("7", false), "7"); // never empty
    assert_eq!(group("", false), "main");
}

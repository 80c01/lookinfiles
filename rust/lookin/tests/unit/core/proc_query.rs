//! proc_query: the process list filter.

use crate::support::Suite;
use lookin::core::proc_query::{parse, ProcQueryRow};

pub const SUITE: Suite = Suite {
    name: "proc_query",
    display: false,
    cases: &[("empty", empty), ("words", words), ("cpu", cpu), ("mem", mem), ("threads", threads), ("mixed", mixed)],
    ..Suite::BASE
};

/// A row and the strings it points to
struct Row {
    name: String,
    user: String,
    pid: i32,
    cpu: f64,
    rss: u64,
    threads: u32,
}

impl Row {
    fn row(&self) -> ProcQueryRow<'_> {
        ProcQueryRow {
            name: self.name.as_bytes(),
            user: self.user.as_bytes(),
            pid: self.pid,
            cpu: self.cpu,
            rss: self.rss,
            threads: self.threads,
        }
    }
}

fn row(name: &str, user: &str, pid: i32, cpu: f64, rss: u64, threads: u32) -> Row {
    Row { name: name.to_string(), user: user.to_string(), pid, cpu, rss, threads }
}

/// Words and values both match (no query: everything)
fn matches(text: &str, r: &Row) -> bool {
    parse(text.as_bytes()).is_none_or(|q| q.match_words(&r.row()) && q.match_values(&r.row()))
}

fn has_conditions(text: &str) -> bool {
    parse(text.as_bytes()).is_some_and(|q| q.has_conditions())
}

fn empty() {
    assert!(parse(b"").is_none());
    assert!(parse(b"  \t ").is_none());
    assert!(parse(b"cpu>").is_none()); // being typed: left out
    let r = row("bash", "dev", 12, 0.0, 0, 1);
    assert!(matches("", &r));
    assert!(!has_conditions(""));
}

fn words() {
    let r = row("Firefox", "dev", 4321, 3.0, 500000000, 80);
    assert!(matches("fire", &r));
    assert!(matches("FIREFOX dev", &r));
    assert!(matches("432", &r));
    assert!(!matches("firefox root", &r));
    assert!(!matches("chrome", &r));
    assert!(!has_conditions("firefox dev"));
}

fn cpu() {
    let busy = row("cc1", "dev", 1, 55.5, 0, 1);
    let idle = row("sshd", "root", 2, 0.0, 0, 1);
    assert!(matches("cpu>10", &busy));
    assert!(!matches("cpu>10", &idle));
    assert!(matches("cpu>10%", &busy));
    assert!(matches("CPU>=55.5", &busy));
    assert!(!matches("cpu>55.5", &busy));
    assert!(matches("cpu<1", &idle));
    assert!(matches("cpu<=0", &idle));
    assert!(matches("cpu>55,4", &busy)); // decimal comma
    assert!(has_conditions("cpu>10"));
}

fn mem() {
    let r = row("java", "dev", 3, 0.0, 150000000, 40); // 150 MB
    assert!(matches("mem>100M", &r));
    assert!(matches("mem>100", &r)); // no unit: MB
    assert!(!matches("mem>200", &r));
    assert!(matches("mem>100mb", &r));
    assert!(matches("mem>100Mo", &r));
    assert!(matches("mem<1G", &r));
    assert!(!matches("mem>0.2g", &r));
    assert!(matches("mem>1,5k", &r));
    assert!(matches("mem<1T", &r));
    assert!(matches("mem>149999999b", &r));
}

fn threads() {
    let r = row("java", "dev", 3, 0.0, 0, 40);
    assert!(matches("threads>=40", &r));
    assert!(!matches("threads>40", &r));
    assert!(matches("threads<41", &r));
}

fn mixed() {
    let fx = row("firefox", "dev", 10, 12.0, 800000000, 90);
    let small = row("firefox", "dev", 11, 0.5, 50000000, 20);
    assert!(matches("firefox mem>500M", &fx));
    assert!(!matches("firefox mem>500M", &small));
    assert!(matches("cpu>10 mem>500", &fx));
    assert!(!matches("cpu>10 mem>900", &fx));
    // A condition being typed is left out, the rest still filters
    assert!(matches("firefox mem>", &small));
    assert!(matches("firefox mem>1x", &small));
    assert!(!matches("firefox cpu>1.", &small)); // cpu>1. reads as 1
                                                 // Not a condition: a word
    assert!(!matches("cpus", &fx));
    assert!(!matches("memory", &fx));
}

//! Graphviz diagrams drawn as SVG by its program dot, when it is installed
//! (markup/graphviz.rs): the blocks of a Markdown document, the .gv files.

#![forbid(unsafe_code)]

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// A larger source is not drawn: dot would take minutes
const MAX_SOURCE: usize = 64 * 1024;
const MAX_SVG: u64 = 8 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(5);
/// Diagrams kept, so that a document shown again does not run dot again
const KEPT: usize = 32;

type Drawn = (Vec<u8>, Option<Arc<Vec<u8>>>);

static DRAWN: Mutex<Vec<Drawn>> = Mutex::new(Vec::new());

/// The diagram as SVG; None when dot is not installed, refuses the source or
/// takes too long. The UI thread only gets the diagrams already drawn.
pub fn graphviz_svg(source: &[u8]) -> Option<Arc<Vec<u8>>> {
    if source.len() > MAX_SOURCE || source.iter().all(u8::is_ascii_whitespace) {
        return None;
    }
    let kept = || DRAWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, svg)) = kept().iter().find(|d| d.0 == source) {
        return svg.clone();
    }
    if gtk4::is_initialized_main_thread() {
        return None;
    }
    let program = gtk4::glib::find_program_in_path("dot")?;
    let svg = run(&program, source).map(Arc::new);
    let mut all = kept();
    if all.len() >= KEPT {
        all.remove(0);
    }
    all.push((source.to_vec(), svg.clone()));
    svg
}

fn run(program: &std::path::Path, source: &[u8]) -> Option<Vec<u8>> {
    let mut child = Command::new(program)
        .arg("-Tsvg")
        // As on a web server: dot then opens none of the files that a
        // diagram names (pictures)
        .env("SERVER_NAME", "localhost")
        .env_remove("GV_FILE_PATH")
        .current_dir(std::env::temp_dir())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let (stdin, stdout) = (child.stdin.take(), child.stdout.take());
    let source = source.to_vec();
    // Both ends in threads: neither can block the wait below
    let writer = std::thread::spawn(move || stdin.map(|mut s| s.write_all(&source)));
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let read = stdout.map(|s| s.take(MAX_SVG).read_to_end(&mut out));
        read.is_some_and(|r| r.is_ok()).then_some(out)
    });
    let end = Instant::now() + TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break None;
            }
        }
    };
    let _ = writer.join();
    let svg = reader.join().ok().flatten()?;
    let whole = (svg.len() as u64) < MAX_SVG && svg.windows(5).any(|w| w == b"<svg ");
    (status?.success() && whole).then_some(svg)
}

/// The SVG of dot, zoom times as large
pub fn svg_zoomed(svg: &[u8], zoom: f64) -> Vec<u8> {
    let text = String::from_utf8_lossy(svg);
    let Some(tag) = text.find("<svg ") else { return svg.to_vec() };
    let head_end = text[tag..].find('>').map_or(text.len(), |i| tag + i);
    let mut head = text[tag..head_end].to_owned();
    for name in ["width=\"", "height=\""] {
        let Some(at) = head.find(name).map(|i| i + name.len()) else { continue };
        let Some(len) = head[at..].find("pt\"") else { continue };
        if let Ok(v) = head[at..at + len].parse::<f64>() {
            head.replace_range(at..at + len, &format!("{:.0}", v * zoom));
        }
    }
    [&text[..tag], &head, &text[head_end..]].concat().into_bytes()
}

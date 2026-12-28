//! Preview benchmark and coverage report (no display needed): the program
//! of `rust/lookin/examples/preview_tool.rs`.
//!
//!   preview_tool bench DIR...     time the structured preview of every file
//!                                 (the viewer's worker-thread part) and fail
//!                                 when one exceeds its budget (docs/previews.md rule 1)
//!   preview_tool coverage DIR...  how many files end at each fidelity level,
//!                                 and which extensions still end at the hex
//!                                 dump (L0)
//!   preview_tool show FILE...     the text of the structured previews
//!
//! Built by `make bench-preview` / `make preview-coverage`.

#![forbid(unsafe_code)]

use crate::core::file_types::FileKind;
use crate::core::file_types::{file_content_is_text, file_extension, file_kind_detect, file_kind_of_path, SNIFF_BYTES};
use crate::glib::path_bytes;
use crate::preview::preview_formats::preview_format_build_file;
use std::collections::HashMap;
use std::ffi::CString;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Same text limit as the viewer reads for files up to PREVIEW_THRESHOLD
const TEXT_LIMIT: usize = 512 * 1024;

/// Budgets in milliseconds (docs/previews.md): text formats, binary / rendered formats
const BUDGET_TEXT_MS: f64 = 50.0;
const BUDGET_BINARY_MS: f64 = 150.0;

/// Files of the directories, recursively (hidden entries skipped, links not
/// followed), at most max
fn collect(path: &Path, files: &mut Vec<PathBuf>, max: usize) {
    if files.len() >= max {
        return;
    }
    if !path.is_dir() {
        if path.is_file() {
            files.push(path.to_path_buf());
        }
        return;
    }
    let Ok(dir) = std::fs::read_dir(path) else { return };
    let names: Vec<_> =
        dir.flatten().map(|e| e.file_name()).filter(|n| !path_bytes(Path::new(n)).starts_with(b".")).collect();
    for name in names {
        let child = path.join(name);
        if !child.is_symlink() {
            collect(&child, files, max);
        }
    }
}

fn c_path(path: &Path) -> CString {
    CString::new(path_bytes(path)).unwrap_or_default()
}

fn c_name(path: &Path) -> String {
    path.file_name().map_or(String::new(), |n| n.to_string_lossy().into_owned())
}

/// The label of a kind
fn label(kind: FileKind) -> String {
    kind.label().map_or_else(|| "Text".into(), |l| l.to_string())
}

fn run_bench(files: &[PathBuf]) -> i32 {
    let mut times: Vec<Vec<f64>> = vec![Vec::new(); FileKind::ALL.len()];
    let mut status = 0;
    println!("{:<14} {:>9}  file", "kind", "ms");
    for path in files {
        let (cpath, name) = (c_path(path), c_name(path));
        let mut kind = file_kind_of_path(cpath.as_bytes(), name.as_bytes());
        if !kind.has_builder() {
            continue;
        }
        let t0 = Instant::now();
        let doc =
            preview_format_build_file(cpath.to_bytes(), name.as_bytes(), TEXT_LIMIT, false, None, Some(&mut kind));
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let budget = if kind.is_text() { BUDGET_TEXT_MS } else { BUDGET_BINARY_MS };
        times[kind as usize].push(ms);
        let failed = match &doc {
            Err(error) => format!("  (failed: {error})"),
            Ok(_) => String::new(),
        };
        println!("{:<14} {:>9.1}  {}{}", label(kind), ms, path.display(), failed);
        if ms > budget {
            println!("  OVER BUDGET: {ms:.1} ms > {budget:.0} ms");
            status = 1;
        }
        drop(doc);
    }
    println!("\n{:<14} {:>6} {:>9} {:>9}", "kind", "files", "p95 ms", "max ms");
    for (kind, t) in times.iter_mut().enumerate() {
        if !t.is_empty() {
            t.sort_by(f64::total_cmp);
            let p95 = ((t.len() - 1) as f64 * 0.95) as usize;
            println!("{:<14} {:>6} {:>9.1} {:>9.1}", label(FileKind::ALL[kind]), t.len(), t[p95], t[t.len() - 1]);
        }
    }
    println!("\nbench-preview: {}", if status == 0 { "OK" } else { "FAIL (over budget)" });
    status
}

/// Fidelity level a kind reaches today (see docs/previews.md, "Fidelity ladder")
fn kind_level(kind: FileKind, text: bool) -> u32 {
    if kind == FileKind::Binary {
        return 0;
    }
    if text || kind.is_media() || kind.has_builder() {
        return 1; // at least a summary or the text itself
    }
    0 // known binary format without a builder: hex dump
}

fn run_coverage(files: &[PathBuf]) -> i32 {
    let mut per_kind = vec![0u32; FileKind::ALL.len()];
    let mut l0 = 0u32;
    let mut l0_ext: HashMap<String, u32> = HashMap::new();
    for path in files {
        let name = c_name(path);
        let mut head = [0u8; SNIFF_BYTES];
        let mut len = 0;
        if let Ok(mut f) = std::fs::File::open(path) {
            while len < head.len() {
                match f.read(&mut head[len..]) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => len += n,
                }
            }
        }
        let kind = file_kind_detect(name.as_bytes(), &head[..len]);
        per_kind[kind as usize] += 1;
        if kind_level(kind, file_content_is_text(&head[..len])) == 0 {
            l0 += 1;
            let ext = String::from_utf8_lossy(file_extension(name.as_bytes())).to_ascii_lowercase();
            *l0_ext.entry(if ext.is_empty() { "(none)".into() } else { ext }).or_insert(0) += 1;
        }
    }
    println!("{:<14} {:>8}", "kind", "files");
    for (kind, &n) in per_kind.iter().enumerate() {
        if n > 0 {
            let kind = FileKind::ALL[kind];
            let none = kind_level(kind, kind.is_text()) == 0;
            println!("{:<14} {:>8}{}", label(kind), n, if none { "  (no builder yet)" } else { "" });
        }
    }
    let share = if files.is_empty() { 0.0 } else { 100.0 * f64::from(l0) / files.len() as f64 };
    println!("\nL0 (hex dump): {l0} of {} files ({share:.2} %)", files.len());
    if l0 > 0 {
        println!("Most common extensions at L0:");
        let mut exts: Vec<_> = l0_ext.into_iter().collect();
        exts.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (ext, n) in exts.into_iter().take(15) {
            println!("  {ext:<12} {n:>6}");
        }
    }
    0
}

/// Print the text of the structured preview of each file
fn run_show(files: &[PathBuf]) -> i32 {
    let mut status = 0;
    for path in files {
        let (c_path, name) = (c_path(path), c_name(path));
        let mut kind = FileKind::Text;
        let built =
            preview_format_build_file(c_path.as_bytes(), name.as_bytes(), TEXT_LIMIT, false, None, Some(&mut kind));
        println!("== {} ({kind:?})", path.display());
        match built {
            Ok(doc) => println!("{}", String::from_utf8_lossy(doc.text())),
            Err(e) => {
                println!("no preview: {e}");
                status = 1;
            }
        }
    }
    status
}

/// The tool: args as in `std::env::args()`; the exit status
pub fn main(args: &[String]) -> i32 {
    if args.len() < 3 || !["bench", "coverage", "show"].contains(&args[1].as_str()) {
        eprintln!("usage: {} bench|coverage|show DIR...", args.first().map_or("preview_tool", String::as_str));
        return 2;
    }
    let mut files = Vec::new();
    for dir in &args[2..] {
        collect(Path::new(dir), &mut files, 200_000);
    }
    match args[1].as_str() {
        "bench" => run_bench(&files),
        "show" => run_show(&files),
        _ => run_coverage(&files),
    }
}

//! Preview benchmark and coverage report (no display needed): the program
//! of `rust/lookin/examples/preview_tool.rs`.
//!
//!   preview_tool bench DIR...     time the structured preview of every file
//!                                 (the viewer's worker-thread part) and fail
//!                                 when one exceeds its budget (docs/previews.md rule 1)
//!   preview_tool coverage DIR...  how many files end at each fidelity level,
//!                                 and which extensions still end at the hex
//!                                 dump (L0)
//!
//! Built by `make bench-preview` / `make preview-coverage`.

use crate::core::file_types::{
    file_content_is_text, file_extension, file_kind_detect, file_kind_is_media, file_kind_is_text,
    file_kind_label, file_kind_of_path, BINARY, PARQUET, SNIFF_BYTES,
};
use crate::preview::preview_doc::preview_doc_free;
use crate::preview::preview_formats::{preview_format_build_file, preview_format_has_builder};
use std::collections::HashMap;
use std::ffi::{c_int, c_void, CStr, CString};
use std::io::Read;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;
use std::time::Instant;

/// Same text limit as the viewer reads for files up to PREVIEW_THRESHOLD
const TEXT_LIMIT: usize = 512 * 1024;

/// Budgets in milliseconds (docs/previews.md): text formats, binary / rendered formats
const BUDGET_TEXT_MS: f64 = 50.0;
const BUDGET_BINARY_MS: f64 = 150.0;

/// The last FileKind
const KIND_LAST: c_int = PARQUET;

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
    let names: Vec<_> = dir
        .flatten()
        .map(|e| e.file_name())
        .filter(|n| !n.as_bytes().starts_with(b"."))
        .collect();
    for name in names {
        let child = path.join(name);
        if !child.is_symlink() {
            collect(&child, files, max);
        }
    }
}

fn c_path(path: &Path) -> CString {
    CString::new(path.as_os_str().as_bytes()).unwrap_or_default()
}

fn c_name(path: &Path) -> CString {
    CString::new(path.file_name().map_or(&b""[..], |n| n.as_bytes())).unwrap_or_default()
}

/// The label of a kind
fn label(kind: c_int) -> String {
    let l = file_kind_label(kind);
    if l.is_null() {
        return "Text".into();
    }
    // SAFETY: file_kind_label() returns NULL or a static C string
    unsafe { CStr::from_ptr(l) }.to_string_lossy().into_owned()
}

fn run_bench(files: &[PathBuf]) -> i32 {
    let mut times: Vec<Vec<f64>> = vec![Vec::new(); KIND_LAST as usize + 1];
    let mut status = 0;
    println!("{:<14} {:>9}  file", "kind", "ms");
    for path in files {
        let (cpath, name) = (c_path(path), c_name(path));
        // SAFETY: two C strings
        let mut kind = unsafe { file_kind_of_path(cpath.as_ptr(), name.as_ptr()) };
        if preview_format_has_builder(kind) == 0 {
            continue;
        }
        let mut error: *mut c_void = null_mut();
        let t0 = Instant::now();
        // SAFETY: C strings, no cancellable, kind and error to fill
        let doc = unsafe {
            preview_format_build_file(cpath.as_ptr(), name.as_ptr(), TEXT_LIMIT, 0, null_mut(), &mut kind, &mut error)
        };
        let ms = t0.elapsed().as_secs_f64() * 1000.0;
        let budget = if file_kind_is_text(kind) != 0 { BUDGET_TEXT_MS } else { BUDGET_BINARY_MS };
        times[kind as usize].push(ms);
        let failed = if doc.is_null() {
            let message = if error.is_null() {
                String::new()
            } else {
                // SAFETY: a GError set by the call
                unsafe { CStr::from_ptr((*(error as *mut gtk4::glib::ffi::GError)).message) }.to_string_lossy().into_owned()
            };
            format!("  (failed: {message})")
        } else {
            String::new()
        };
        println!("{:<14} {:>9.1}  {}{}", label(kind), ms, path.display(), failed);
        if ms > budget {
            println!("  OVER BUDGET: {ms:.1} ms > {budget:.0} ms");
            status = 1;
        }
        if !error.is_null() {
            // SAFETY: the GError of the call, freed once
            unsafe { gtk4::glib::ffi::g_error_free(error.cast()) };
        }
        // SAFETY: the document of the call, or NULL
        unsafe { preview_doc_free(doc) };
    }
    println!("\n{:<14} {:>6} {:>9} {:>9}", "kind", "files", "p95 ms", "max ms");
    for (kind, t) in times.iter_mut().enumerate() {
        if !t.is_empty() {
            t.sort_by(f64::total_cmp);
            let p95 = ((t.len() - 1) as f64 * 0.95) as usize;
            println!("{:<14} {:>6} {:>9.1} {:>9.1}", label(kind as c_int), t.len(), t[p95], t[t.len() - 1]);
        }
    }
    println!("\nbench-preview: {}", if status == 0 { "OK" } else { "FAIL (over budget)" });
    status
}

/// Fidelity level a kind reaches today (see docs/previews.md, "Fidelity ladder")
fn kind_level(kind: c_int, text: bool) -> u32 {
    if kind == BINARY {
        return 0;
    }
    if text || file_kind_is_media(kind) != 0 || preview_format_has_builder(kind) != 0 {
        return 1; // at least a summary or the text itself
    }
    0 // known binary format without a builder: hex dump
}

fn run_coverage(files: &[PathBuf]) -> i32 {
    let mut per_kind = vec![0u32; KIND_LAST as usize + 1];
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
        // SAFETY: a C string and len bytes of head
        let kind = unsafe { file_kind_detect(name.as_ptr(), head.as_ptr(), len) };
        per_kind[kind as usize] += 1;
        // SAFETY: len bytes of head
        if kind_level(kind, unsafe { file_content_is_text(head.as_ptr(), len) } != 0) == 0 {
            l0 += 1;
            // SAFETY: a C string; the extension points into it
            let ext = unsafe { CStr::from_ptr(file_extension(name.as_ptr())) }.to_string_lossy().to_ascii_lowercase();
            *l0_ext.entry(if ext.is_empty() { "(none)".into() } else { ext }).or_insert(0) += 1;
        }
    }
    println!("{:<14} {:>8}", "kind", "files");
    for (kind, &n) in per_kind.iter().enumerate() {
        if n > 0 {
            let kind = kind as c_int;
            let none = kind_level(kind, file_kind_is_text(kind) != 0) == 0;
            println!("{:<14} {:>8}{}", label(kind), n, if none { "  (no builder yet)" } else { "" });
        }
    }
    let share = if files.is_empty() { 0.0 } else { 100.0 * f64::from(l0) / files.len() as f64 };
    println!("\nL0 (hex dump): {l0} of {} files ({share:.2} %)", files.len());
    if l0 > 0 {
        println!("Most common extensions at L0:");
        let mut exts: Vec<_> = l0_ext.into_iter().collect();
        exts.sort_by(|a, b| b.1.cmp(&a.1));
        for (ext, n) in exts.into_iter().take(15) {
            println!("  {ext:<12} {n:>6}");
        }
    }
    0
}

/// The tool: args as in `std::env::args()`; the exit status
pub fn main(args: &[String]) -> i32 {
    if args.len() < 3 || (args[1] != "bench" && args[1] != "coverage") {
        eprintln!("usage: {} bench|coverage DIR...", args.first().map_or("preview_tool", String::as_str));
        return 2;
    }
    let mut files = Vec::new();
    for dir in &args[2..] {
        collect(Path::new(dir), &mut files, 200_000);
    }
    if args[1] == "bench" {
        run_bench(&files)
    } else {
        run_coverage(&files)
    }
}

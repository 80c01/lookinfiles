//! Explorer benchmark (make bench-scan, docs/performance.md; no display
//! needed): the program of `rust/lookin/examples/bench_tool.rs`.
//!
//!   bench_tool scan DIR [N]   time the listing of DIR (made with N entries,
//!                             default 100000, when it does not hold them)
//!                             in each sort order, then the rows the explorer
//!                             makes of it and the memory they take; fails
//!                             when a result exceeds its budget.
//!
//!   bench_tool slides         time the preview of a presentation full of
//!                             photos (slide_render): 20 slides, each with a
//!                             3000 x 2000 photo over the same 1920 x 1080
//!                             background picture, like a .ppt of a few MB.
//!
//! Budgets (environment, to tighten or loosen): BENCH_SCAN_MS (listing sorted
//! by name), BENCH_ROWS_MS (rows of the listing), BENCH_ROW_BYTES (heap per
//! row, listing included), BENCH_SLIDES_MS (preview of the presentation).

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
use crate::core::profile::profile_memory;
use crate::glib;
use crate::explorer::dir_scan::{dir_scan_node_free, dir_scan_read, DirScanEntry, SORT_DATE, SORT_EXT, SORT_NAME, SORT_SIZE};
use crate::explorer::explorer_row::{
    explorer_row_append, explorer_row_insert_rows, explorer_row_new_child, explorer_row_new_root, explorer_row_set_badge,
    explorer_row_set_glyph, explorer_row_set_icon_name, explorer_row_set_loaded,
};
use crate::office::pptx::Slide;
use crate::office::pptx_build::SlideShape;
use crate::office::slide_render::{
    slide_deck_free, slide_deck_new, slide_deck_preview, slide_new, slide_render_png, slide_shape_new,
};
use crate::preview::preview_doc::preview_doc_free;
use gtk4::gdk_pixbuf::{Colorspace, Pixbuf, PixbufLoader};
use gtk4::glib::ffi as gffi;
use gtk4::glib::translate::from_glib_none;
use gtk4::prelude::PixbufLoaderExt;
use std::ffi::{c_void, CStr, CString};
use std::io::Write;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;
use std::ptr::null_mut;
use std::time::Instant;

const DEFAULT_ENTRIES: u32 = 100_000;
const RUNS: usize = 3;

/// Default budgets for 100 000 entries
const BUDGET_SCAN_MS: f64 = 300.0;
const BUDGET_ROWS_MS: f64 = 100.0;
const BUDGET_ROW_BYTES: f64 = 700.0;
const BUDGET_SLIDES_MS: f64 = 700.0;

const EXTS: [&str; 8] = [".c", ".h", ".txt", ".md", ".png", ".json", "", ".tar.gz"];

/// Bytes allocated on the heap (glibc), else the resident memory
fn heap_bytes() -> i64 {
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    {
        // SAFETY: mallinfo2() only reads the allocator's counters
        let mi = unsafe { libc::mallinfo2() };
        mi.uordblks as i64 + mi.hblkhd as i64
    }
    #[cfg(not(all(target_os = "linux", target_env = "gnu")))]
    {
        let (mut rss, mut peak) = (-1i64, -1i64);
        // SAFETY: two i64 to fill
        unsafe { profile_memory(&mut rss, &mut peak) };
        rss * 1024
    }
}

fn budget(var: &str, fallback: f64) -> f64 {
    match std::env::var(var) {
        Ok(v) if !v.is_empty() => v.trim().parse().unwrap_or(0.0),
        _ => fallback,
    }
}

/// Entries of dir: the count of names
fn count_entries(dir: &Path) -> u32 {
    std::fs::read_dir(dir).map_or(0, |d| d.count() as u32)
}

/// dir with n entries: one folder in 50, files of mixed extensions and sizes
fn make_corpus(dir: &Path, n: u32) -> bool {
    if count_entries(dir) == n {
        return true;
    }
    println!("bench: making {n} entries in {}", dir.display());
    let _ = std::fs::create_dir_all(dir);
    for i in 0..n {
        if i % 50 == 0 {
            let _ = std::fs::create_dir(dir.join(format!("Folder {i:06}")));
        } else {
            let name = format!("file_{:06}{}", (i.wrapping_mul(7919)) % n, EXTS[i as usize % EXTS.len()]);
            let Ok(mut f) = std::fs::File::create(dir.join(name)) else { return false };
            if f.write_all(&b"xxxxxx"[..(i % 7) as usize]).is_err() {
                return false;
            }
        }
    }
    count_entries(dir) >= n
}

/// Median of RUNS listings of dir in sort order, in ms, and the entries
fn time_scan(dir: &CStr, sort: i32) -> (f64, u32) {
    let mut t = [0.0; RUNS];
    let mut entries = 0;
    for slot in &mut t {
        let start = Instant::now();
        // SAFETY: a C string; no expanded table, no cancellable
        let node = unsafe { dir_scan_read(dir.as_ptr(), 0, sort, null_mut(), null_mut()) };
        *slot = start.elapsed().as_secs_f64() * 1000.0;
        // SAFETY: the node of the call, or NULL
        entries = unsafe { if node.is_null() || (*node).entries.is_null() { 0 } else { (*(*node).entries).len } };
        // SAFETY: the node of the call
        unsafe { dir_scan_node_free(node) };
    }
    t.sort_by(f64::total_cmp);
    (t[RUNS / 2], entries)
}

/// The rows file_list makes of a listing (make_entry_row(), without git)
///
/// # Safety
/// `root` is a root row, `node` a listing of dir_scan_read().
unsafe fn make_rows(root: *mut c_void, node: *const crate::explorer::dir_scan::DirScanNode) {
    unsafe {
        let entries = (*node).entries;
        let n = (*entries).len;
        let rows = glib::g_ptr_array_new_with_free_func(Some(glib::g_object_unref));
        for i in 0..n as usize {
            let e = &*((*entries).data as *const DirScanEntry).add(i);
            let full = gffi::g_build_filename((*node).dirname, e.name, null_mut::<c_void>());
            let kind = if e.is_dir != 0 { c"dir" } else { c"file" };
            let row = explorer_row_new_child(root.cast(), e.is_dir, kind.as_ptr(), e.name, e.name, full);
            if e.is_dir != 0 {
                explorer_row_set_glyph(row, c"folder".as_ptr());
                explorer_row_set_loaded(row, 0);
                explorer_row_append(row, c"-".as_ptr(), c"".as_ptr(), c"...".as_ptr(), c"".as_ptr());
            } else {
                explorer_row_set_icon_name(row, e.name);
            }
            explorer_row_set_badge(row, c"".as_ptr());
            glib::g_ptr_array_add(rows, row.cast());
            glib::g_free(full.cast());
        }
        explorer_row_insert_rows(root.cast(), u32::MAX, rows);
        glib::g_ptr_array_unref(rows);
    }
}

fn bench_scan(dir: &Path, n: u32) -> i32 {
    if !make_corpus(dir, n) {
        eprintln!("bench: cannot make {}", dir.display());
        return 1;
    }
    let cdir = CString::new(dir.as_os_str().as_bytes()).unwrap_or_default();
    let sorts = [(SORT_NAME, "name"), (SORT_DATE, "date"), (SORT_SIZE, "size"), (SORT_EXT, "extension")];
    let mut scan_name_ms = 0.0;
    for (s, (sort, name)) in sorts.iter().enumerate() {
        let (t, entries) = time_scan(&cdir, *sort);
        if s == 0 {
            scan_name_ms = t;
        }
        println!("  scan, by {name:<9} {t:>8.1} ms  ({entries} entries, median of {RUNS})");
    }

    let heap0 = heap_bytes();
    // SAFETY: a C string; no expanded table, no cancellable
    let node = unsafe { dir_scan_read(cdir.as_ptr(), 0, SORT_NAME, null_mut(), null_mut()) };
    let heap_listing = heap_bytes();
    // SAFETY: a new root row
    let root = unsafe { explorer_row_new_root() };
    let start = Instant::now();
    // SAFETY: the root and the listing just made
    unsafe { make_rows(root.cast(), node) };
    let rows_ms = start.elapsed().as_secs_f64() * 1000.0;
    let heap_rows = heap_bytes();
    // SAFETY: the listing just made
    let count = unsafe { (*(*node).entries).len };
    let per = |bytes: i64| if count > 0 { bytes as f64 / f64::from(count) } else { 0.0 };
    let (listing_bytes, row_bytes) = (per(heap_listing - heap0), per(heap_rows - heap_listing));
    println!("  rows               {rows_ms:>8.1} ms  ({count} rows)");
    println!(
        "  memory per entry   {:>8.0} B    (listing {listing_bytes:.0} B + row {row_bytes:.0} B)",
        listing_bytes + row_bytes
    );
    let start = Instant::now();
    // SAFETY: the root row and the listing, each freed once
    unsafe {
        glib::g_object_unref(root.cast());
        dir_scan_node_free(node);
    }
    println!("  free               {:>8.1} ms", start.elapsed().as_secs_f64() * 1000.0);

    // Budgets scale with the number of entries
    let scale = f64::from(count) / f64::from(DEFAULT_ENTRIES);
    let max_scan = budget("BENCH_SCAN_MS", BUDGET_SCAN_MS) * scale;
    let max_rows = budget("BENCH_ROWS_MS", BUDGET_ROWS_MS) * scale;
    let max_bytes = budget("BENCH_ROW_BYTES", BUDGET_ROW_BYTES);
    let mut status = 0;
    if scan_name_ms > max_scan {
        println!("bench: FAIL - scan {scan_name_ms:.1} ms > budget {max_scan:.1} ms");
        status = 1;
    }
    if rows_ms > max_rows {
        println!("bench: FAIL - rows {rows_ms:.1} ms > budget {max_rows:.1} ms");
        status = 1;
    }
    if listing_bytes + row_bytes > max_bytes {
        println!("bench: FAIL - {:.0} B per entry > budget {max_bytes:.0} B", listing_bytes + row_bytes);
        status = 1;
    }
    if status == 0 {
        println!("bench-scan: OK (budgets: scan {max_scan:.0} ms, rows {max_rows:.0} ms, {max_bytes:.0} B per entry)");
    }
    status
}

/// A JPEG of w x h with a gradient and noise (seed varies it), as a photo,
/// as a new GBytes
fn photo_jpeg(w: i32, h: i32, seed: u32) -> *mut gffi::GBytes {
    let Some(pix) = Pixbuf::new(Colorspace::Rgb, false, 8, w, h) else { return null_mut() };
    let stride = pix.rowstride() as usize;
    // SAFETY: GRand of GLib, the same noise as the C tool
    let rnd = unsafe { gffi::g_rand_new_with_seed(seed) };
    // SAFETY: no other reference to the pixels while they are written
    let px = unsafe { pix.pixels() };
    for y in 0..h {
        for x in 0..w {
            let p = &mut px[y as usize * stride + x as usize * 3..][..3];
            // SAFETY: the GRand made above
            let n = unsafe { gffi::g_rand_int_range(rnd, -24, 24) };
            p[0] = (x * 255 / w + n).clamp(0, 255) as u8;
            p[1] = (y * 255 / h + n).clamp(0, 255) as u8;
            p[2] = ((seed.wrapping_mul(37) % 256) as i32 + n).clamp(0, 255) as u8;
        }
    }
    // SAFETY: the GRand made above, freed once
    unsafe { gffi::g_rand_free(rnd) };
    let Ok(buf) = pix.save_to_bufferv("jpeg", &[("quality", "85")]) else { return null_mut() };
    // SAFETY: a copy of the bytes
    unsafe { gffi::g_bytes_new(buf.as_ptr().cast(), buf.len()) }
}

fn since_ms(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

fn bench_slides() -> i32 {
    const N: u32 = 20;
    let background = photo_jpeg(1920, 1080, 1);
    // SAFETY: the deck, slides and shapes are made and filled here, then
    // freed with the deck; each GBytes is referenced by what holds it
    unsafe {
        let deck = slide_deck_new(720.0, 405.0);
        let mut bytes = gffi::g_bytes_get_size(background);
        for i in 0..N {
            let slide = slide_new();
            (*slide).background_picture = gffi::g_bytes_ref(background).cast();
            let shape = slide_shape_new();
            (*shape).x = 60.0;
            (*shape).y = 60.0;
            (*shape).w = 600.0;
            (*shape).h = f64::from(400 * 600) / 600.0 * 0.66;
            let picture = photo_jpeg(3000, 2000, i + 2);
            (*shape).picture = picture.cast();
            bytes += gffi::g_bytes_get_size(picture);
            glib::g_ptr_array_add((*slide).shapes, shape.cast());
            glib::g_ptr_array_add((*deck).slides, slide.cast());
        }
        println!("  presentation       {N} slides, {:.1} MB of pictures", bytes as f64 / 1_048_576.0);

        // One picture decoded alone, for scale
        let start = Instant::now();
        let first = *(*(*deck).slides).pdata as *const Slide;
        let shape = *(*(*first).shapes).pdata as *const SlideShape;
        let loader = PixbufLoader::new();
        let data: gtk4::glib::Bytes = from_glib_none((*shape).picture as *mut gffi::GBytes);
        let _ = loader.write_bytes(&data);
        let _ = loader.close();
        drop(loader);
        println!("  one photo decoded  {:>8.1} ms  (3000 x 2000 JPEG)", since_ms(start));

        // BENCH_SLIDES_DUMP=<file>: the first slide as drawn, to compare renders
        if let Ok(dump) = std::env::var("BENCH_SLIDES_DUMP") {
            if !dump.is_empty() {
                let png = slide_render_png(deck, first, 960) as *mut gffi::GBytes;
                if !png.is_null() {
                    let mut len = 0;
                    let data = gffi::g_bytes_get_data(png, &mut len);
                    let _ = std::fs::write(&dump, std::slice::from_raw_parts(data as *const u8, len));
                    gffi::g_bytes_unref(png);
                }
            }
        }

        let start = Instant::now();
        let doc = slide_deck_preview(deck, c"Bench".as_ptr(), c"".as_ptr(), N, 1.0);
        let total = since_ms(start);
        println!(
            "  preview            {total:>8.1} ms  ({:.1} ms per slide, {} pictures)",
            total / f64::from(N),
            (*(*doc).images).len
        );
        preview_doc_free(doc);
        slide_deck_free(deck);
        gffi::g_bytes_unref(background);

        let max_ms = budget("BENCH_SLIDES_MS", BUDGET_SLIDES_MS);
        if total > max_ms {
            println!("bench: FAIL - presentation preview {total:.1} ms > budget {max_ms:.1} ms");
            return 1;
        }
        println!("bench-slides: OK (budget {max_ms:.0} ms)");
    }
    0
}

/// The tool: args as in `std::env::args()`; the exit status
pub fn main(args: &[String]) -> i32 {
    if args.len() >= 3 && args[1] == "scan" {
        let n = args.get(3).map_or(DEFAULT_ENTRIES, |a| a.trim().parse().unwrap_or(0));
        return bench_scan(Path::new(&args[2]), if n > 0 { n } else { DEFAULT_ENTRIES });
    }
    if args.len() >= 2 && args[1] == "slides" {
        return bench_slides();
    }
    eprintln!("usage: {} scan DIR [ENTRIES] | slides", args.first().map_or("bench_tool", String::as_str));
    2
}

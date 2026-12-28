//! Fuzzing of the file readers (make fuzz; no display needed): the program
//! of `rust/lookin/examples/fuzz_tool.rs`.
//!
//!   fuzz_tool run OUT SECONDS JOBS SEED DIR...
//!                          alter the files of the directories at random and
//!                          give them to the readers for SECONDS, in JOBS
//!                          processes; an input that ends a reader (panic,
//!                          overflow, memory) or keeps it over SLOW is saved
//!                          in OUT, and the tool fails
//!   fuzz_tool read FILE... give the files to the readers, as `run` does
//!
//! A process handles its inputs one after the other and writes each one in a
//! file first: what a crash leaves there is the input that made it.

use crate::core::file_types::FileKind;
use crate::formats::zip_reader::ZipReader;
use crate::glib::path_bytes;
use crate::preview::preview_formats::preview_format_build_file;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// The text the viewer reads of a file
const TEXT_LIMIT: usize = 512 * 1024;
/// An input over this size is not kept as a seed
const SEED_MAX: u64 = 1024 * 1024;
/// A reader that takes longer than this on one small input hangs
const SLOW: Duration = Duration::from_secs(10);
/// The part of a ZIP file read to alter it
const PART_MAX: usize = 4 * 1024 * 1024;

/// A small generator (xorshift64*): the same seed gives the same inputs
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1)
    }

    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    /// A number under n (0 when n is 0)
    fn below(&mut self, n: usize) -> usize {
        ((self.next() >> 11) % n.max(1) as u64) as usize
    }
}

/// Bytes that upset readers: limits of the integers, delimiters
const NASTY: [&[u8]; 24] = [
    b"\xff\xff\xff\xff",
    b"\xff\xff\xff\x7f",
    b"\x7f\xff\xff\xff",
    b"\x00\x00\x00\x80",
    b"\x80\x00\x00\x00",
    b"\xff\xff",
    b"\x00\x00\x00\x00",
    b"\xff\xff\xff\xff\xff\xff\xff\xff",
    b"\xff\xff\xff\xff\xff\xff\xff\x7f",
    b"-1",
    b"0",
    b"99999999999999999999",
    b"2147483647",
    b"-2147483648",
    b"1e999",
    b"\n",
    b"\"",
    b"<",
    b">",
    b"&#x110000;",
    b"{[",
    b"\xc3",
    b"\xe2\x82\xac",
    b"%",
];

/// d altered in a few places
fn mutate(d: &mut Vec<u8>, other: &[u8], rng: &mut Rng) {
    for _ in 0..1 + rng.below(6) {
        let at = rng.below(d.len());
        let len = match rng.below(3) {
            0 => 1 + rng.below(4),
            1 => 1 + rng.below(32),
            _ => 1 + rng.below(d.len() / 2 + 1),
        };
        let end = (at + len).min(d.len());
        match rng.below(9) {
            0 if !d.is_empty() => d[at] ^= 1 << rng.below(8),
            1 if !d.is_empty() => d[at] = rng.next() as u8,
            2 => {
                let n = NASTY[rng.below(NASTY.len())];
                let end = (at + n.len()).min(d.len());
                d.splice(at..end, n.iter().copied());
            }
            3 => {
                d.splice(at..at, NASTY[rng.below(NASTY.len())].iter().copied());
            }
            4 => drop(d.drain(at..end)),
            5 if d.len() < SEED_MAX as usize => {
                let copy = d[at..end].to_vec();
                let copies = if copy.len() < 64 { 1 + rng.below(200) } else { 1 };
                let to = rng.below(d.len());
                d.splice(to..to, copy.repeat(copies));
            }
            6 if !other.is_empty() => {
                let from = rng.below(other.len());
                let piece = &other[from..(from + len).min(other.len())];
                d.splice(at..end, piece.iter().copied());
            }
            7 if rng.below(4) == 0 => d.truncate(at),
            // A number of the text, or a 32-bit length, a little off
            _ if !d.is_empty() => d[at] = d[at].wrapping_add([1, 255, 16, 128][rng.below(4)]),
            _ => {}
        }
    }
}

/// CRC-32 of a ZIP entry
fn crc32(d: &[u8]) -> u32 {
    !d.iter().fold(!0u32, |mut c, &b| {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 != 0 { (c >> 1) ^ 0xedb8_8320 } else { c >> 1 };
        }
        c
    })
}

/// A ZIP file of these parts, stored
fn zip_of(parts: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let (mut out, mut central) = (Vec::new(), Vec::new());
    for (name, data) in parts {
        let mut fields = vec![20, 0, 0, 0, 0, 0, 0, 0, 0, 0];
        fields.extend_from_slice(&crc32(data).to_le_bytes());
        fields.extend_from_slice(&(data.len() as u32).to_le_bytes());
        fields.extend_from_slice(&(data.len() as u32).to_le_bytes());
        fields.extend_from_slice(&(name.len() as u16).to_le_bytes());
        fields.extend_from_slice(&[0, 0]);
        central.extend_from_slice(b"PK\x01\x02\x14\x00");
        central.extend_from_slice(&fields);
        central.extend_from_slice(&[0; 10]);
        central.extend_from_slice(&(out.len() as u32).to_le_bytes());
        central.extend_from_slice(name);
        out.extend_from_slice(b"PK\x03\x04");
        out.extend_from_slice(&fields);
        out.extend_from_slice(name);
        out.extend_from_slice(data);
    }
    let start = out.len() as u32;
    out.extend_from_slice(&central);
    out.extend_from_slice(b"PK\x05\x06\0\0\0\0");
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&(parts.len() as u16).to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&start.to_le_bytes());
    out.extend_from_slice(&[0, 0]);
    out
}

/// A file to alter: its name (the readers go by its extension), its bytes
/// and, for a ZIP file (Office, EPUB...), its parts
struct Seed {
    name: String,
    data: Vec<u8>,
    parts: Vec<(Vec<u8>, Vec<u8>)>,
}

impl Seed {
    fn read(path: &Path) -> Option<Seed> {
        let data = std::fs::read(path).ok().filter(|d| !d.is_empty())?;
        let zip = data.starts_with(b"PK").then(|| ZipReader::from_bytes(&::glib::Bytes::from(&data)).ok()).flatten();
        let parts = zip.map_or(Vec::new(), |z| {
            let names = (0..z.n_entries()).filter_map(|i| z.name(i)).map(|n| n.to_vec());
            names.filter_map(|n| z.read(&n, PART_MAX).ok().map(|d| (n, d))).collect()
        });
        let name = path.file_name()?.to_string_lossy().into_owned();
        Some(Seed { name, data, parts })
    }

    /// A new input made of the seed, with pieces of another one
    fn altered(&self, other: &Seed, rng: &mut Rng) -> Vec<u8> {
        if self.parts.is_empty() || rng.below(5) == 0 {
            let mut d = self.data.clone();
            mutate(&mut d, &other.data, rng);
            return d;
        }
        // The archive stays readable: its parts are altered
        let mut parts = self.parts.clone();
        for _ in 0..1 + rng.below(2) {
            let i = rng.below(parts.len());
            let from = rng.below(self.parts.len());
            mutate(&mut parts[i].1, &self.parts[from].1, rng);
        }
        zip_of(&parts)
    }
}

/// The files of a directory, recursively
fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            collect(&path, out);
        } else if path.metadata().is_ok_and(|m| m.len() <= SEED_MAX) {
            out.push(path);
        }
    }
}

/// Give a file to the readers: its preview as the viewer builds it, then the
/// parsers the viewer calls elsewhere (mail, media, text)
fn read_all(path: &Path, name: &str, data: &[u8]) {
    let full = path_bytes(path);
    let mut kind = FileKind::Text;
    for raw in [false, true] {
        let _ = preview_format_build_file(&full, name.as_bytes(), TEXT_LIMIT, raw, None, Some(&mut kind));
    }
    let _ = crate::media::exif::exif_parse(data);
    let _ = crate::media::media_tags::media_tags_read_file(&full);
    if let Ok(mut gif) = crate::media::gif_decoder::GifDecoder::new(&::glib::Bytes::from(data)) {
        for _ in 0..gif.frame_count().min(8) {
            let _ = gif.next_frame();
        }
    }
    let _ = crate::mail::mail_message::mail_message_parse(data, PART_MAX);
    let _ = crate::mail::mail_box::mail_box_scan(data);
    let _ = crate::mail::mail_tnef::mail_tnef_read(data, PART_MAX);
    let _ = crate::office::ole_props::ole_properties_parse(data, &mut Default::default());
    if data.len() < 256 * 1024 {
        read_text(crate::glib::until_nul(String::from_utf8_lossy(data).as_bytes()));
    }
}

/// The parsers of text (valid UTF-8, as the callers give it)
fn read_text(text: &[u8]) {
    for lang in crate::code::code_symbol::CodeLang::ALL {
        let _ = crate::code::code_scan::code_scan_text(text, lang, None);
    }
    let _ = crate::code::code_scan_tex::code_outline_tex(text);
    let _ = crate::markup::html_grid::html_grid_split(text, 500);
    let _ = crate::markup::html_grid::html_grid_markdown(text, 500);
    let _ = crate::markup::html_text::strip(text);
    let _ = crate::markup::markdown_parse::markdown_parse(text, None, false, None, 0, true);
    for kind in [FileKind::Rst, FileKind::AsciiDoc] {
        let _ = crate::markup::light_markup::light_markup_parse(kind, text, None, false, None, 0);
    }
    let _ = crate::markup::html::html_parse(text, None, false, None, 0);
    let _ = crate::latex::latex_log::parse(text);
    let _ = crate::tasks::task_config::task_config_parse(text, b"/");
    let _ = crate::theme::theme_store::theme_parse(text, None);
    let _ = crate::code::lsp_protocol::lsp_message_parse(text);
    let _ = crate::debug::dap_protocol::dap_message_parse(text);
    let _ = crate::org::org_doc::org_lines_new(text);
    for line in text.split(|&c| c == b'\n').take(200) {
        let _ = crate::markup::tex_math::tex_math_parse(&line[..line.len().min(2000)]);
        let _ = crate::org::org_doc::org_heading_parse(line, None);
        let _ = crate::org::org_list::org_item_parse(line);
        let _ = crate::org::org_time::org_timestamp_parse(line, &mut Default::default());
        let _ = crate::code::code_tags::code_tags_parse_line(line);
        let _ = crate::code::code_scan::code_scan_parameter_range(line, 1);
        let _ = crate::formats::card_view::vformat_parse_time(line);
        let _ = crate::mail::mail_message::mail_decode_header(line);
        let _ = crate::mail::mail_message::mail_parse_date(line);
    }
}

/// When the input being read was started, in ms since the start (0: none)
static STARTED: AtomicU64 = AtomicU64::new(0);

/// End the process when one input takes longer than SLOW
fn watch_slow(start: Instant) {
    std::thread::spawn(move || loop {
        std::thread::sleep(Duration::from_millis(200));
        let since = STARTED.load(Ordering::Relaxed);
        if since > 0 && start.elapsed().as_millis() as u64 > since + SLOW.as_millis() as u64 {
            eprintln!("fuzz: slow input, over {} s", SLOW.as_secs());
            std::process::abort();
        }
    });
}

/// A process of `run`: inputs one after the other, in the file dir/<name>
fn worker(dir: &Path, seconds: u64, seed: u64, dirs: &[String]) -> i32 {
    let mut files = Vec::new();
    dirs.iter().for_each(|d| collect(Path::new(d), &mut files));
    files.sort();
    let seeds: Vec<Seed> = files.iter().filter_map(|p| Seed::read(p)).collect();
    let mut rng = Rng::new(seed);
    let start = Instant::now();
    watch_slow(start);
    let mut count = 0u64;
    while start.elapsed().as_secs() < seconds {
        let (s, other) = (&seeds[rng.below(seeds.len())], &seeds[rng.below(seeds.len())]);
        let data = s.altered(other, &mut rng);
        let path = dir.join(&s.name);
        if std::fs::write(&path, &data).is_err() {
            eprintln!("fuzz: cannot write {}", path.display());
            return 2;
        }
        STARTED.store(1 + start.elapsed().as_millis() as u64, Ordering::Relaxed);
        read_all(&path, &s.name, &data);
        STARTED.store(0, Ordering::Relaxed);
        let _ = std::fs::remove_file(&path);
        count += 1;
    }
    println!("{count}");
    0
}

/// The processes of `run`, started again after each crash
fn run(out: &Path, seconds: u64, jobs: u64, seed: u64, dirs: &[String]) -> i32 {
    let Ok(exe) = std::env::current_exe() else { return 2 };
    let start = Instant::now();
    let spawn = |job: u64, round: u64| -> Option<(Child, PathBuf, PathBuf)> {
        let dir = out.join(format!("job-{job}"));
        std::fs::create_dir_all(&dir).ok()?;
        let log = out.join(format!("job-{job}.log"));
        let left = seconds.saturating_sub(start.elapsed().as_secs());
        let child = Command::new(&exe)
            .arg("worker")
            .arg(&dir)
            .args([left.to_string(), (seed + job + round * 1000).to_string()])
            .args(dirs)
            .stdin(Stdio::null())
            .stdout(Stdio::inherit())
            .stderr(std::fs::File::create(&log).ok()?)
            .spawn()
            .ok()?;
        Some((child, dir, log))
    };
    let mut crashes = 0;
    let mut running: Vec<(u64, u64, Child, PathBuf, PathBuf)> = Vec::new();
    for job in 0..jobs {
        let Some((c, d, l)) = spawn(job, 0) else { return 2 };
        running.push((job, 0, c, d, l));
    }
    while !running.is_empty() {
        std::thread::sleep(Duration::from_millis(50));
        let mut i = 0;
        while i < running.len() {
            let Ok(Some(status)) = running[i].2.try_wait() else {
                i += 1;
                continue;
            };
            let (job, round, _, dir, log) = running.swap_remove(i);
            if status.success() {
                continue;
            }
            // Its input and what it said, side by side in OUT
            crashes += 1;
            for file in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
                let name = format!("crash-{crashes}-{}", file.file_name().to_string_lossy());
                let _ = std::fs::rename(file.path(), out.join(&name));
                let _ = std::fs::copy(&log, out.join(format!("{name}.log")));
            }
            if start.elapsed().as_secs() < seconds {
                if let Some((c, d, l)) = spawn(job, round + 1) {
                    running.push((job, round + 1, c, d, l));
                }
            }
        }
    }
    println!("fuzz: {crashes} crashes (seed {seed}, {})", out.display());
    i32::from(crashes > 0)
}

/// The tool: args as in `std::env::args()`; the exit status
pub fn main(args: &[String]) -> i32 {
    let number = |i: usize| args.get(i).and_then(|a| a.parse::<u64>().ok());
    match args.get(1).map(String::as_str) {
        Some("run") if args.len() > 6 => match (number(3), number(4), number(5)) {
            (Some(seconds), Some(jobs), Some(seed)) => run(Path::new(&args[2]), seconds, jobs, seed, &args[6..]),
            _ => 2,
        },
        Some("worker") if args.len() > 5 => {
            worker(Path::new(&args[2]), number(3).unwrap_or(0), number(4).unwrap_or(0), &args[5..])
        }
        Some("read") => {
            for path in args[2..].iter().map(Path::new) {
                let Ok(data) = std::fs::read(path) else { return 2 };
                read_all(path, &path.file_name().unwrap_or_default().to_string_lossy(), &data);
            }
            0
        }
        _ => {
            eprintln!("usage: fuzz_tool run OUT SECONDS JOBS SEED DIR... | fuzz_tool read FILE...");
            2
        }
    }
}

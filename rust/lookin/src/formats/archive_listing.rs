//! Archive listings for the preview (formats/archive_listing.rs): ZIP
//! (zip_reader), tar plain or gzipped, ar and single gzipped files are read
//! here; with libarchive (`have_libarchive`) every other format it knows.
//! The streams are GIO's, as in C (gzip through GZlibDecompressor).

use crate::formats::zip_reader;
use crate::gettext::{tr, tr_found, N_};
use crate::glib;
use gtk4::gio::{self, prelude::*, Cancellable, IOErrorEnum};
use gtk4::glib::{Error, SeekType};
use std::ffi::{c_int, c_uint, CStr, CString};

pub const ARCHIVE_ENTRY_DIR: c_int = 1;

const TAR_BLOCK: usize = 512;
/// A compressed tar is read for at most this long / this many bytes
const GZIP_TAR_MAX_US: i64 = 120 * 1000;
const GZIP_TAR_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// ARCHIVE_INNER_HEAD (archive_listing.rs)
const INNER_HEAD: usize = 64 * 1024;

/// ArchiveEntryType (archive_listing.rs)
const ENTRY_FILE: c_int = 0;
const ENTRY_DIR: c_int = 1;
const ENTRY_SYMLINK: c_int = 2;
const ENTRY_HARDLINK: c_int = 3;
const ENTRY_OTHER: c_int = 4;

/// An entry of an archive
pub struct ArchiveEntry {
    /// As the archive names it
    pub path: Vec<u8>,
    /// ENTRY_FILE, ARCHIVE_ENTRY_DIR...
    pub kind: c_int,
    pub size: u64,
    /// Compressed size, -1 when unknown
    pub packed: i64,
    /// Unix time, -1 when unknown
    pub mtime: i64,
    /// Target of a link
    pub link: Option<Vec<u8>>,
    pub encrypted: bool,
}

/// What an archive holds
pub struct ArchiveListing {
    /// The untranslated name of the format ("ZIP archive", "xz-compressed
    /// tar archive"): archive_listing_format_label() translates it
    pub format: CString,
    /// The first entries (max_entries of archive_list())
    pub entries: Vec<ArchiveEntry>,
    /// Every entry counted
    pub n_entries: c_uint,
    pub n_files: c_uint,
    pub n_dirs: c_uint,
    pub total_size: u64,
    pub total_packed: u64,
    /// The archive was not read to its end
    pub incomplete: bool,
    /// A single compressed file (gzip...), not an archive
    pub single: bool,
    /// Its name in the gzip header
    pub inner_name: Option<Vec<u8>>,
    /// Its size from the gzip trailer, -1 when unknown
    pub inner_size: i64,
    /// Its first decompressed bytes (INNER_HEAD at most)
    pub inner_head: Vec<u8>,
    /// The main attributes of a JAR manifest
    pub manifest: Option<Vec<u8>>,
}

/// The bytes before the first NUL
fn until_nul(b: &[u8]) -> &[u8] {
    glib::until_nul(b)
}

fn has(head: &[u8], off: usize, magic: &[u8]) -> bool {
    head.len() >= off + magic.len() && &head[off..off + magic.len()] == magic
}

/// strtol(field, &end, 8) of a NUL-terminated field: none when no digit
fn strtol_octal(field: &[u8]) -> Option<i64> {
    let field = until_nul(field);
    let mut i = 0;
    while i < field.len() && glib::c_isspace(field[i]) {
        i += 1;
    }
    let negative = field.get(i) == Some(&b'-');
    if matches!(field.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let start = i;
    let mut v: i64 = 0;
    while let Some(&c) = field.get(i).filter(|c| (b'0'..=b'7').contains(c)) {
        v = v.wrapping_mul(8).wrapping_add((c - b'0') as i64);
        i += 1;
    }
    (i > start).then_some(if negative { v.wrapping_neg() } else { v })
}

/// Header checksum of a tar block (ustar or old V7 tar)
fn tar_checksum_ok(block: &[u8]) -> bool {
    let Some(expected) = strtol_octal(&block[148..156]) else { return false };
    let sum: i64 = block[..TAR_BLOCK].iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { b' ' as i64 } else { b as i64 }).sum();
    sum == expected
}

fn is_tar(head: &[u8]) -> bool {
    head.len() >= TAR_BLOCK && (has(head, 257, b"ustar") || tar_checksum_ok(head))
}

fn format_name(head: &[u8]) -> Option<&'static CStr> {
    let h = |m: &[u8]| has(head, 0, m);
    Some(if h(b"PK\x03\x04") || h(b"PK\x05\x06") {
        N_(c"ZIP archive")
    } else if h(b"\x1F\x8B") {
        N_(c"gzip-compressed file")
    } else if h(b"BZh") {
        N_(c"bzip2-compressed file")
    } else if h(b"\xFD7zXZ") {
        N_(c"xz-compressed file")
    } else if h(b"\x28\xB5\x2F\xFD") {
        N_(c"Zstandard-compressed file")
    } else if h(b"LZIP") {
        N_(c"lzip-compressed file")
    } else if h(b"7z\xBC\xAF\x27\x1C") {
        N_(c"7-Zip archive")
    } else if h(b"Rar!\x1A\x07") {
        N_(c"RAR archive")
    } else if h(b"!<arch>\n") {
        N_(c"ar archive")
    } else if h(b"\xED\xAB\xEE\xDB") {
        N_(c"RPM package")
    } else if h(b"MSCF") {
        N_(c"Cabinet archive")
    } else if is_tar(head) {
        N_(c"tar archive")
    } else {
        return None;
    })
}

/// The format of the first bytes of a file ("ZIP archive", untranslated),
/// none when it is not an archive
pub fn archive_listing_format_name(head: &[u8]) -> Option<&'static CStr> {
    format_name(head)
}

/// The first bytes are of an archive archive_list() reads
pub fn archive_listing_can_list(head: &[u8]) -> bool {
    let h = |m: &[u8]| has(head, 0, m);
    if cfg!(have_libarchive) && (format_name(head).is_some() || h(b"\xED\xAB\xEE\xDB") || h(b"MSCF")) {
        return true;
    }
    h(b"PK\x03\x04") || h(b"PK\x05\x06") || h(b"\x1F\x8B") || h(b"!<arch>\n") || is_tar(head)
}

impl ArchiveListing {
    fn new(format: &CStr) -> Self {
        ArchiveListing {
            format: format.to_owned(),
            entries: Vec::new(),
            n_entries: 0,
            n_files: 0,
            n_dirs: 0,
            total_size: 0,
            total_packed: 0,
            incomplete: false,
            single: false,
            inner_name: None,
            inner_size: -1,
            inner_head: Vec::new(),
            manifest: None,
        }
    }

    /// Count an entry, and keep it while there is room
    fn add(&mut self, max_entries: c_uint, entry: ArchiveEntry) {
        self.n_entries = self.n_entries.wrapping_add(1);
        if entry.kind == ENTRY_DIR {
            self.n_dirs = self.n_dirs.wrapping_add(1);
        } else {
            self.n_files = self.n_files.wrapping_add(1);
            self.total_size = self.total_size.wrapping_add(entry.size);
            if entry.packed >= 0 {
                self.total_packed = self.total_packed.wrapping_add(entry.packed as u64);
            }
        }
        if self.entries.len() < max_entries as usize {
            self.entries.push(entry);
        }
    }
}

// --- ZIP ---

/// Main attributes of a JAR manifest (the lines before the first blank line)
fn manifest_attributes(data: &[u8]) -> Option<Vec<u8>> {
    let text = glib::make_valid(data);
    let mut out: Vec<u8> = Vec::new();
    for line in until_nul(&text).split(|&c| c == b'\n') {
        let line = &line[..line.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |i| i + 1)];
        if line.is_empty() {
            break;
        }
        if line[0] == b' ' && !out.is_empty() {
            out.extend_from_slice(&line[1..]); // continuation line
            continue;
        }
        if !out.is_empty() {
            out.push(b'\n');
        }
        out.extend_from_slice(line);
    }
    (!out.is_empty()).then_some(out)
}

/// An entry of a ZIP archive
struct ZipItem {
    name: Vec<u8>,
    is_dir: bool,
    size: u64,
    compressed_size: u64,
    mtime: i64,
    encrypted: bool,
}

/// The entries of a ZIP archive, and the content of one of them (at most
/// max bytes) when it has it: through the C-shaped API of zip_reader,
/// until it has a safe one
fn zip_list(path: &[u8], wanted: &CStr, max: usize) -> Result<(Vec<ZipItem>, Option<Vec<u8>>), Error> {
    use gtk4::glib::translate::from_glib_full;
    use std::ptr::null_mut;
    let path = glib::cstring(path);
    let mut error: *mut std::ffi::c_void = null_mut();
    // SAFETY: a C string and a GError location; a reader freed here
    let zip = unsafe { zip_reader::zip_reader_open(path.as_ptr(), &mut error) };
    if zip.is_null() {
        return Err(if error.is_null() {
            Error::new(IOErrorEnum::Failed, "")
        } else {
            // SAFETY: the error set, handed over
            unsafe { from_glib_full(error.cast::<gtk4::glib::ffi::GError>()) }
        });
    }
    let mut items = Vec::new();
    // SAFETY: a reader; its entries are read in its life; zip_reader_read()
    // gives a GBytes or NULL
    unsafe {
        for i in 0..zip_reader::zip_reader_get_n_entries(zip) {
            let mut info = std::mem::MaybeUninit::<zip_reader::ZipEntryInfo>::zeroed();
            if zip_reader::zip_reader_get_info(zip, i, info.as_mut_ptr()) == 0 {
                break;
            }
            let info = info.assume_init();
            items.push(ZipItem {
                name: glib::cstr(info.name).unwrap_or_default().to_vec(),
                is_dir: info.is_dir != 0,
                size: info.size,
                compressed_size: info.compressed_size,
                mtime: info.mtime,
                encrypted: info.encrypted != 0,
            });
        }
        let data = zip_reader::zip_reader_read(zip, wanted.as_ptr(), max, null_mut());
        let content = (!data.is_null()).then(|| from_glib_full::<_, gtk4::glib::Bytes>(data.cast::<gtk4::glib::ffi::GBytes>()).to_vec());
        zip_reader::zip_reader_free(zip);
        Ok((items, content))
    }
}

fn list_zip(path: &[u8], max_entries: c_uint) -> Result<ArchiveListing, Error> {
    let (entries, manifest) = zip_list(path, c"META-INF/MANIFEST.MF", 64 * 1024)?;
    let mut l = ArchiveListing::new(N_(c"ZIP archive"));
    for e in entries {
        let kind = if e.is_dir { ENTRY_DIR } else { ENTRY_FILE };
        l.add(max_entries, ArchiveEntry { path: e.name, kind, size: e.size, packed: e.compressed_size as i64, mtime: e.mtime, link: None, encrypted: e.encrypted });
    }
    l.manifest = manifest.as_deref().and_then(manifest_attributes);
    Ok(l)
}

// --- tar ---

/// Octal (or GNU base-256) number field
fn tar_number(field: &[u8]) -> u64 {
    if field[0] & 0x80 != 0 {
        return field[1..].iter().fold((field[0] & 0x7F) as u64, |v, &b| (v << 8) | b as u64);
    }
    let start = field.iter().position(|&c| c != b' ' && c != 0).unwrap_or(field.len());
    field[start..].iter().take_while(|c| (b'0'..=b'7').contains(c)).fold(0u64, |v, &c| v.wrapping_mul(8).wrapping_add((c - b'0') as u64))
}

fn tar_string(field: &[u8]) -> Vec<u8> {
    glib::make_valid(until_nul(field))
}

/// Value of a pax extended header record ("27 path=dir/name\n"); `data`
/// holds len bytes and a NUL. The C read past the record (a length shorter
/// than its own digits, "1 path=x") or before it (a length that wrapped
/// pos + rec, "-1 path=x"): such records are not taken.
fn pax_value(data: &[u8], len: usize, key: &[u8]) -> Option<Vec<u8>> {
    let mut pos = 0usize;
    while pos < len {
        // strtoul(data + pos, &end, 10)
        let (rec, read) = glib::ascii_strtoull(until_nul(&data[pos..]), 10);
        let rec = rec as usize;
        if read == 0 || rec == 0 || rec > len - pos {
            return None;
        }
        let kv = pos + read + 1;
        let rec_end = pos + rec;
        if kv <= rec_end && rec_end - kv > key.len() + 1 && &data[kv..kv + key.len()] == key && data[kv + key.len()] == b'=' {
            let v = kv + key.len() + 1;
            let mut vlen = rec_end - v;
            if vlen > 0 && data[v + vlen - 1] == b'\n' {
                vlen -= 1;
            }
            return Some(glib::make_valid(&data[v..v + vlen]));
        }
        pos += rec;
    }
    None
}

/// g_input_stream_read_all() into buf: (ok, bytes read, the error)
fn read_all(input: &gio::InputStream, buf: &mut [u8], cancellable: Option<&Cancellable>) -> (bool, usize, Option<Error>) {
    match input.read_all(buf, cancellable) {
        Ok((got, None)) => (true, got, None),
        Ok((got, Some(e))) => (false, got, Some(e)),
        Err(e) => (false, 0, Some(e)),
    }
}

fn read_block(input: &gio::InputStream, buf: &mut [u8; TAR_BLOCK], cancellable: Option<&Cancellable>) -> bool {
    let (ok, got, _) = read_all(input, buf, cancellable);
    ok && got == TAR_BLOCK
}

/// Skip n bytes: seek on files, read through on decompressed streams (their
/// skip() loses data)
fn skip_bytes(input: &gio::InputStream, mut n: u64, cancellable: Option<&Cancellable>) -> bool {
    if let Some(seekable) = input.dynamic_cast_ref::<gio::Seekable>().filter(|s| s.can_seek()) {
        return seekable.seek(n as i64, SeekType::Cur, cancellable).is_ok();
    }
    let mut buf = [0u8; 16384];
    while n > 0 {
        let want = n.min(buf.len() as u64) as usize;
        match input.read(&mut buf[..want], cancellable) {
            Ok(k) if k > 0 => n -= k as u64,
            _ => return false,
        }
    }
    true
}

fn is_cancelled(cancellable: Option<&Cancellable>) -> bool {
    cancellable.is_some_and(|c| c.is_cancelled())
}

/// Round up to whole tar blocks (wrapping as the C guint64)
fn padded(size: u64) -> u64 {
    size.wrapping_add(TAR_BLOCK as u64 - 1) / TAR_BLOCK as u64 * TAR_BLOCK as u64
}

/// Read the content of a special entry (long name, pax header), bounded:
/// the bytes and a NUL after `size`
fn read_entry_data(input: &gio::InputStream, size: u64, cancellable: Option<&Cancellable>) -> Option<Vec<u8>> {
    let padded = padded(size);
    if size > 1024 * 1024 {
        skip_bytes(input, padded, cancellable);
        return None;
    }
    let mut data = vec![0u8; padded as usize + 1];
    let (ok, got, _) = read_all(input, &mut data[..padded as usize], cancellable);
    if !ok || got as u64 != padded {
        return None;
    }
    data.truncate(size as usize);
    data.push(0);
    Some(data)
}

fn list_tar_stream(l: &mut ArchiveListing, input: &gio::InputStream, max_entries: c_uint, bounded: bool, cancellable: Option<&Cancellable>) {
    let mut block = [0u8; TAR_BLOCK];
    let mut long_name: Option<Vec<u8>> = None;
    let mut long_link: Option<Vec<u8>> = None;
    let mut pax_path: Option<Vec<u8>> = None;
    let start = gtk4::glib::monotonic_time();
    let mut read: u64 = 0;
    let mut zero_blocks = 0;
    while read_block(input, &mut block, cancellable) {
        read = read.wrapping_add(TAR_BLOCK as u64);
        if block[0] == 0 {
            zero_blocks += 1;
            if zero_blocks == 2 {
                break; // end of archive
            }
            continue;
        }
        zero_blocks = 0;
        if !tar_checksum_ok(&block) {
            break; // damaged or not a tar header
        }
        let size = tar_number(&block[124..136]);
        let padded = padded(size);
        let flag = block[156];
        if matches!(flag, b'L' | b'K' | b'x' | b'g') {
            let data = read_entry_data(input, size, cancellable);
            read = read.wrapping_add(padded);
            let valid = |d: &Option<Vec<u8>>| d.as_ref().map(|d| glib::make_valid(until_nul(d)));
            if flag == b'L' {
                long_name = valid(&data);
            } else if flag == b'K' {
                long_link = valid(&data);
            } else if flag == b'x' {
                if let Some(d) = &data {
                    pax_path = pax_value(d, size as usize, b"path");
                }
            }
            continue;
        }

        let path = if let Some(p) = pax_path.take() {
            p
        } else if let Some(p) = long_name.take() {
            p
        } else {
            let name = tar_string(&block[..100]);
            let prefix = if has(&block, 257, b"ustar") { tar_string(&block[345..500]) } else { Vec::new() };
            if prefix.is_empty() {
                name
            } else {
                [&prefix[..], b"/", &name].concat()
            }
        };
        let mut link = long_link.take();
        let mut kind = ENTRY_FILE;
        // The path was a C string
        if flag == b'5' || until_nul(&path).ends_with(b"/") {
            kind = ENTRY_DIR;
        } else if flag == b'2' || flag == b'1' {
            kind = if flag == b'2' { ENTRY_SYMLINK } else { ENTRY_HARDLINK };
            if link.is_none() {
                link = Some(tar_string(&block[157..257]));
            }
        } else if matches!(flag, b'3' | b'4' | b'6') {
            kind = ENTRY_OTHER;
        }
        let mtime = tar_number(&block[136..148]) as i64;
        let size = if kind == ENTRY_FILE { size } else { 0 };
        l.add(max_entries, ArchiveEntry { path, kind, size, packed: -1, mtime, link, encrypted: false });
        if padded > 0 && !skip_bytes(input, padded, cancellable) {
            break;
        }
        read = read.wrapping_add(padded);
        if bounded && (gtk4::glib::monotonic_time() - start > GZIP_TAR_MAX_US || read > GZIP_TAR_MAX_BYTES) {
            l.incomplete = true;
            break;
        }
        if is_cancelled(cancellable) {
            break;
        }
    }
}

// --- gzip ---

/// Original name from the gzip header (FNAME)
fn gzip_name(head: &[u8]) -> Option<Vec<u8>> {
    let len = head.len();
    if len < 10 || head[3] & 0x08 == 0 {
        return None;
    }
    let mut pos = 10usize;
    if head[3] & 0x04 != 0 {
        // FEXTRA
        if pos + 2 > len {
            return None;
        }
        pos += 2 + (head[pos] as usize | (head[pos + 1] as usize) << 8);
    }
    if pos >= len {
        return None;
    }
    let n = until_nul(&head[pos..]).len();
    (pos + n < len).then(|| glib::make_valid(&head[pos..pos + n]))
}

/// Original size from the gzip trailer (modulo 4 GiB)
fn gzip_size(file: &gio::FileInputStream) -> i64 {
    let mut tail = [0u8; 4];
    if file.seek(-4, SeekType::End, Cancellable::NONE).is_err() {
        return -1;
    }
    let (ok, got, _) = read_all(file.upcast_ref(), &mut tail, None);
    if !ok || got != 4 {
        return -1;
    }
    let _ = file.seek(0, SeekType::Set, Cancellable::NONE);
    u32::from_le_bytes(tail) as i64
}

/// A gzip decompressing stream over file
fn gunzip(file: &gio::FileInputStream) -> gio::ConverterInputStream {
    let dec = gio::ZlibDecompressor::new(gio::ZlibCompressorFormat::Gzip);
    gio::ConverterInputStream::new(file, &dec)
}

fn list_gzip(file: &gio::FileInputStream, head: &[u8], max_entries: c_uint, cancellable: Option<&Cancellable>) -> Result<ArchiveListing, Error> {
    let inner_size = gzip_size(file);
    let input = gunzip(file);
    // The file is read again from the start for a tar
    input.set_close_base_stream(false);
    let mut first = vec![0u8; INNER_HEAD];
    let got = match input.read_all(&mut first[..], cancellable) {
        Ok((got, _)) => got,
        Err(e) => return Err(e),
    };
    first.truncate(got);

    let mut l;
    if got >= TAR_BLOCK && is_tar(&first) {
        l = ArchiveListing::new(N_(c"gzip-compressed tar archive"));
        // Restart from the beginning of the decompressed data
        drop(input);
        let _ = file.seek(0, SeekType::Set, Cancellable::NONE);
        let input = gunzip(file);
        list_tar_stream(&mut l, input.upcast_ref(), max_entries, true, cancellable);
    } else {
        l = ArchiveListing::new(N_(c"gzip-compressed file"));
        l.single = true;
        l.inner_name = gzip_name(head);
        l.inner_size = inner_size;
        l.inner_head = first;
    }
    Ok(l)
}

// --- ar ---

/// A field of an ar header as a C string
fn field<const N: usize>(h: &[u8]) -> [u8; N] {
    let mut f = [0u8; N];
    f[..N - 1].copy_from_slice(&h[..N - 1]);
    f
}

/// Up to n bytes of the stream, read in pieces (the C allocated n + 1 bytes
/// at once: a BSD name length of "#1/99999999999" aborted the program)
fn read_up_to(input: &gio::InputStream, n: u64, cancellable: Option<&Cancellable>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    while (out.len() as u64) < n {
        let want = (n - out.len() as u64).min(chunk.len() as u64) as usize;
        let (ok, got, _) = read_all(input, &mut chunk[..want], cancellable);
        out.extend_from_slice(&chunk[..got]);
        if !ok || got < want {
            break;
        }
    }
    out
}

fn list_ar(input: &gio::InputStream, max_entries: c_uint, cancellable: Option<&Cancellable>) -> ArchiveListing {
    let mut l = ArchiveListing::new(N_(c"ar archive"));
    skip_bytes(input, 8, cancellable);
    let mut names: Option<Vec<u8>> = None; // GNU long name table ("//")
    let mut h = [0u8; 60];
    loop {
        let (ok, got, _) = read_all(input, &mut h, cancellable);
        if !ok || got != h.len() || h[58] != b'`' || h[59] != b'\n' {
            break;
        }
        let size_field = field::<11>(&h[48..]);
        let mut size = glib::ascii_strtoull(until_nul(&size_field), 10).0;
        let mtime_field = field::<13>(&h[16..]);
        let mtime = glib::ascii_strtoll(until_nul(&mtime_field)).0;
        let name_field = field::<17>(&h[..]);
        let mut name_bytes = until_nul(&name_field);
        name_bytes = &name_bytes[..name_bytes.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |i| i + 1)];
        let mut data_size = size.wrapping_add(size & 1);
        let mut name: Option<Vec<u8>> = None;
        if name_bytes == b"/" || name_bytes == b"/SYM64/" || name_bytes == b"__.SYMDEF" {
            skip_bytes(input, data_size, cancellable); // symbol table
            continue;
        }
        if name_bytes == b"//" {
            let mut table = vec![0u8; size.min(4 * 1024 * 1024) as usize];
            let (_, got, _) = read_all(input, &mut table, cancellable);
            table.truncate(got);
            skip_bytes(input, data_size.wrapping_sub(got as u64), cancellable);
            names = Some(table);
            continue;
        }
        if name_bytes.first() == Some(&b'/') && name_bytes.get(1).is_some_and(u8::is_ascii_digit) && names.is_some() {
            let table = names.as_deref().unwrap_or_default();
            let off = glib::ascii_strtoull(&name_bytes[1..], 10).0;
            if off < table.len() as u64 {
                let rest = &table[off as usize..];
                let n = rest.iter().position(|&c| c == b'/' || c == b'\n' || c == 0).unwrap_or(rest.len());
                name = Some(glib::make_valid(&rest[..n]));
            }
        } else if name_bytes.starts_with(b"#1/") {
            // BSD: the name is at the start of the data
            let n = glib::ascii_strtoull(&name_bytes[3..], 10).0;
            let buf = read_up_to(input, n, cancellable);
            name = Some(glib::make_valid(until_nul(&buf)));
            size -= size.min(n);
            data_size -= data_size.min(n);
        }
        let name = name.unwrap_or_else(|| {
            let mut n = name_bytes;
            if n.len() > 1 && n.ends_with(b"/") {
                n = &n[..n.len() - 1];
            }
            glib::make_valid(until_nul(n))
        });
        l.add(max_entries, ArchiveEntry { path: name, kind: ENTRY_FILE, size, packed: -1, mtime, link: None, encrypted: false });
        if !skip_bytes(input, data_size, cancellable) && data_size > 0 {
            break;
        }
    }
    l
}

/// The translated name of a format ("ZIP archive"), composed for the ones
/// libarchive names ("xz-compressed tar archive")
pub fn archive_listing_format_label(format: &CStr) -> Vec<u8> {
    let f = format.to_bytes();
    if let Some(translated) = tr_found(f) {
        return translated.into_bytes();
    }
    // "xz-compressed tar archive" composed from a libarchive filter
    const SEP: &[u8] = b"-compressed ";
    if let Some(dash) = f.windows(SEP.len()).position(|w| w == SEP) {
        let rest = &f[dash + SEP.len()..];
        let rest = tr_found(rest).map_or_else(|| rest.to_vec(), CString::into_bytes);
        // TRANSLATORS: "xz-compressed tar archive": %1$s is the filter, %2$s the archive format
        let label = tr("%1$s-compressed %2$s");
        return glib::printf_strs(&label, &[&f[..dash], &rest]);
    }
    f.to_vec()
}

#[cfg(have_libarchive)]
#[path = "archive_listing_libarchive.rs"]
mod libarchive;

/// What the archive at path holds, its first max_entries entries kept; or
/// why it cannot be listed (NOT_SUPPORTED: a format not read here)
pub fn archive_list(path: &[u8], max_entries: c_uint, cancellable: Option<&Cancellable>) -> Result<ArchiveListing, Error> {
    let file = gio::File::for_path(glib::path_from_bytes(path));
    let stream = file.read(cancellable)?;
    let mut head = [0u8; TAR_BLOCK];
    let (ok, len, error) = read_all(stream.upcast_ref(), &mut head, cancellable);
    if !ok {
        return Err(error.unwrap_or_else(|| Error::new(IOErrorEnum::Failed, "")));
    }
    let head = &head[..len];
    let _ = stream.seek(0, SeekType::Set, Cancellable::NONE);

    if has(head, 0, b"PK\x03\x04") || has(head, 0, b"PK\x05\x06") {
        drop(stream);
        return list_zip(path, max_entries);
    }
    if has(head, 0, b"\x1F\x8B") {
        list_gzip(&stream, head, max_entries, cancellable)
    } else if has(head, 0, b"!<arch>\n") {
        Ok(list_ar(stream.upcast_ref(), max_entries, cancellable))
    } else if is_tar(head) {
        let mut l = ArchiveListing::new(N_(c"tar archive"));
        list_tar_stream(&mut l, stream.upcast_ref(), max_entries, false, cancellable);
        Ok(l)
    } else {
        #[cfg(have_libarchive)]
        {
            drop(stream);
            libarchive::list(path, max_entries, cancellable)
        }
        #[cfg(not(have_libarchive))]
        {
            let message = match format_name(head) {
                Some(f) => tr_found(f.to_bytes()).unwrap_or_else(|| f.to_owned()),
                None => tr("unknown archive format"),
            };
            Err(glib::io_error(IOErrorEnum::NotSupported, message.as_bytes()))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers() {
        assert_eq!(tar_number(b"  0000644\0"), 0o644);
        assert_eq!(tar_number(&[0x80, 0, 0, 1, 0]), 256);
        assert_eq!(padded(0), 0);
        assert_eq!(padded(1), 512);
        assert_eq!(padded(512), 512);
    }
}

//! Archive listings for the preview (formats/archive_listing.rs): ZIP
//! (zip_reader), tar plain or gzipped, ar and single gzipped files are read
//! here; with libarchive (`have_libarchive`) every other format it knows.
//! The streams are GIO's, as in C (gzip through GZlibDecompressor).

use crate::formats::zip_reader;
use crate::gettext::{tr, N_};
use crate::glib::{self, cstr, cstring, Gboolean, GArray};
use std::ffi::{c_char, c_int, c_long, c_uint, c_ulong, c_void, CStr};
use std::ptr::{null, null_mut};

pub const ARCHIVE_ENTRY_DIR: c_int = 1;

type GError = *mut c_void;

const TAR_BLOCK: usize = 512;
/// A compressed tar is read for at most this long / this many bytes
const GZIP_TAR_MAX_US: i64 = 120 * 1000;
const GZIP_TAR_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// ARCHIVE_INNER_HEAD (archive_listing.rs)
const INNER_HEAD: usize = 64 * 1024;

/// G_IO_ERROR_NOT_SUPPORTED
use gtk4::gio::ffi::G_IO_ERROR_NOT_SUPPORTED as IO_ERROR_NOT_SUPPORTED;
/// GSeekType
use gtk4::glib::ffi::G_SEEK_CUR as SEEK_CUR;
use gtk4::glib::ffi::G_SEEK_SET as SEEK_SET;
use gtk4::glib::ffi::G_SEEK_END as SEEK_END;
/// G_ZLIB_COMPRESSOR_FORMAT_GZIP
const ZLIB_GZIP: c_int = 1;

/// ArchiveEntryType (archive_listing.rs)
const ENTRY_FILE: c_int = 0;
const ENTRY_DIR: c_int = 1;
const ENTRY_SYMLINK: c_int = 2;
const ENTRY_HARDLINK: c_int = 3;
const ENTRY_OTHER: c_int = 4;

/// ArchiveEntry (archive_listing.rs)
#[repr(C)]
#[derive(Clone, Copy)]
pub struct ArchiveEntry {
    pub path: *mut c_char,
    pub kind: c_int,
    pub size: u64,
    pub packed: i64,
    pub mtime: i64,
    pub link: *mut c_char,
    pub encrypted: Gboolean,
}

/// ArchiveListing (archive_listing.rs)
#[repr(C)]
pub struct ArchiveListing {
    pub format: *const c_char,
    pub entries: *mut GArray,
    pub n_entries: c_uint,
    pub n_files: c_uint,
    pub n_dirs: c_uint,
    pub total_size: u64,
    pub total_packed: u64,
    pub incomplete: Gboolean,
    pub single: Gboolean,
    pub inner_name: *mut c_char,
    pub inner_size: i64,
    pub inner_head: *mut c_void,
    pub manifest: *mut c_char,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut GError, domain: u32, code: c_int, message: *const c_char);
    fn g_propagate_error(dest: *mut GError, src: GError);
    fn g_error_free(error: GError);
    fn g_array_set_clear_func(array: *mut GArray, clear: unsafe extern "C" fn(*mut c_void));
    fn g_array_free(array: *mut GArray, free_segment: Gboolean) -> *mut c_char;
    fn g_bytes_get_data(bytes: *mut c_void, size: *mut usize) -> *const c_void;
    fn g_bytes_get_size(bytes: *mut c_void) -> usize;
    fn g_bytes_unref(bytes: *mut c_void);
    fn g_get_monotonic_time() -> i64;
    fn g_cancellable_is_cancelled(cancellable: *mut c_void) -> Gboolean;
    fn g_ascii_strtoull(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> u64;
    fn g_ascii_strtoll(s: *const c_char, end: *mut *mut c_char, base: c_uint) -> i64;
    fn strtol(s: *const c_char, end: *mut *mut c_char, base: c_int) -> c_long;
    fn strtoul(s: *const c_char, end: *mut *mut c_char, base: c_int) -> c_ulong;

    fn g_object_unref(object: *mut c_void);
    fn g_file_new_for_path(path: *const c_char) -> *mut c_void;
    fn g_file_read(file: *mut c_void, cancellable: *mut c_void, error: *mut GError) -> *mut c_void;
    fn g_input_stream_read_all(stream: *mut c_void, buffer: *mut c_void, count: usize, bytes_read: *mut usize, cancellable: *mut c_void, error: *mut GError) -> Gboolean;
    fn g_input_stream_read(stream: *mut c_void, buffer: *mut c_void, count: usize, cancellable: *mut c_void, error: *mut GError) -> isize;
    fn g_seekable_get_type() -> usize;
    fn g_type_check_instance_is_a(instance: *mut c_void, iface: usize) -> Gboolean;
    fn g_seekable_can_seek(seekable: *mut c_void) -> Gboolean;
    fn g_seekable_seek(seekable: *mut c_void, offset: i64, kind: c_int, cancellable: *mut c_void, error: *mut GError) -> Gboolean;
    fn g_zlib_decompressor_new(format: c_int) -> *mut c_void;
    fn g_converter_input_stream_new(base: *mut c_void, converter: *mut c_void) -> *mut c_void;
    fn g_filter_input_stream_set_close_base_stream(stream: *mut c_void, close: Gboolean);
}

unsafe fn set_error(error: *mut GError, code: c_int, message: *const c_char) {
    g_set_error_literal(error, g_io_error_quark(), code, message);
}

/// g_utf8_make_valid() of bytes (a C string to g_free)
unsafe fn make_valid(b: &[u8]) -> *mut c_char {
    let p = if b.is_empty() { c"".as_ptr() } else { b.as_ptr().cast() };
    glib::g_utf8_make_valid(p, b.len() as isize)
}

/// The bytes before the first NUL
fn until_nul(b: &[u8]) -> &[u8] {
    &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())]
}

fn has(head: &[u8], off: usize, magic: &[u8]) -> bool {
    head.len() >= off + magic.len() && &head[off..off + magic.len()] == magic
}

/// Header checksum of a tar block (ustar or old V7 tar)
fn tar_checksum_ok(block: &[u8]) -> bool {
    let mut field = [0u8; 9];
    field[..8].copy_from_slice(&block[148..156]);
    let mut end = null_mut();
    // SAFETY: field is NUL-terminated
    let expected = unsafe { strtol(field.as_ptr().cast(), &mut end, 8) };
    if end.cast_const() == field.as_ptr().cast() {
        return false;
    }
    let sum: c_long = block[..TAR_BLOCK].iter().enumerate().map(|(i, &b)| if (148..156).contains(&i) { b' ' as c_long } else { b as c_long }).sum();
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

unsafe fn head_bytes<'a>(head: *const u8, len: usize) -> &'a [u8] {
    if head.is_null() || len == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(head, len)
    }
}

/// # Safety
/// `head` holds `len` bytes (or is NULL with 0).
pub unsafe extern "C" fn archive_listing_format_name(head: *const u8, len: usize) -> *const c_char {
    format_name(head_bytes(head, len)).map_or(null(), CStr::as_ptr)
}

/// # Safety
/// `head` holds `len` bytes (or is NULL with 0).
pub unsafe extern "C" fn archive_listing_can_list(head: *const u8, len: usize) -> Gboolean {
    let head = head_bytes(head, len);
    let h = |m: &[u8]| has(head, 0, m);
    if cfg!(have_libarchive) && (format_name(head).is_some() || h(b"\xED\xAB\xEE\xDB") || h(b"MSCF")) {
        return 1;
    }
    (h(b"PK\x03\x04") || h(b"PK\x05\x06") || h(b"\x1F\x8B") || h(b"!<arch>\n") || is_tar(head)) as Gboolean
}

unsafe extern "C" fn entry_clear(data: *mut c_void) {
    let e = &mut *(data as *mut ArchiveEntry);
    glib::g_free(e.path.cast());
    glib::g_free(e.link.cast());
}

fn listing_new(format: *const c_char) -> *mut ArchiveListing {
    // SAFETY: a new GArray of ArchiveEntry, its clear function frees them
    let entries = unsafe {
        let a = glib::g_array_new(0, 1, std::mem::size_of::<ArchiveEntry>() as u32);
        g_array_set_clear_func(a, entry_clear);
        a
    };
    Box::into_raw(Box::new(ArchiveListing {
        format,
        entries,
        n_entries: 0,
        n_files: 0,
        n_dirs: 0,
        total_size: 0,
        total_packed: 0,
        incomplete: 0,
        single: 0,
        inner_name: null_mut(),
        inner_size: -1,
        inner_head: null_mut(),
        manifest: null_mut(),
    }))
}

/// # Safety
/// `listing` is NULL or a listing of archive_list().
pub unsafe extern "C" fn archive_listing_free(listing: *mut ArchiveListing) {
    if listing.is_null() {
        return;
    }
    let l = Box::from_raw(listing);
    g_array_free(l.entries, 1);
    glib::g_free(l.inner_name.cast());
    glib::g_free(l.manifest.cast());
    if !l.inner_head.is_null() {
        g_bytes_unref(l.inner_head);
    }
}

/// Count an entry, and keep it while there is room (takes path and link)
#[allow(clippy::too_many_arguments)]
unsafe fn add_entry(l: *mut ArchiveListing, max_entries: c_uint, path: *mut c_char, kind: c_int, size: u64, packed: i64, mtime: i64, link: *mut c_char, encrypted: Gboolean) {
    let l = &mut *l;
    l.n_entries = l.n_entries.wrapping_add(1);
    if kind == ENTRY_DIR {
        l.n_dirs = l.n_dirs.wrapping_add(1);
    } else {
        l.n_files = l.n_files.wrapping_add(1);
        l.total_size = l.total_size.wrapping_add(size);
        if packed >= 0 {
            l.total_packed = l.total_packed.wrapping_add(packed as u64);
        }
    }
    if (*l.entries).len < max_entries {
        let e = ArchiveEntry { path, kind, size, packed, mtime, link, encrypted };
        glib::g_array_append_vals(l.entries, (&e as *const ArchiveEntry).cast(), 1);
    } else {
        glib::g_free(path.cast());
        glib::g_free(link.cast());
    }
}

// --- ZIP ---

/// Main attributes of a JAR manifest (the lines before the first blank line)
unsafe fn read_manifest(zip: *mut zip_reader::ZipReader) -> *mut c_char {
    let data = zip_reader::zip_reader_read(zip, c"META-INF/MANIFEST.MF".as_ptr(), 64 * 1024, null_mut());
    if data.is_null() {
        return null_mut();
    }
    let text = glib::take(glib::g_utf8_make_valid(g_bytes_get_data(data, null_mut()).cast(), g_bytes_get_size(data) as isize));
    g_bytes_unref(data);
    let text = text.unwrap_or_default();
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
    if out.is_empty() {
        null_mut()
    } else {
        glib::strdup(&out)
    }
}

unsafe fn list_zip(path: *const c_char, max_entries: c_uint, error: *mut GError) -> *mut ArchiveListing {
    let zip = zip_reader::zip_reader_open(path, error);
    if zip.is_null() {
        return null_mut();
    }
    let l = listing_new(N_(c"ZIP archive").as_ptr());
    let n = zip_reader::zip_reader_get_n_entries(zip);
    for i in 0..n {
        let mut info = std::mem::MaybeUninit::<zip_reader::ZipEntryInfo>::zeroed();
        if zip_reader::zip_reader_get_info(zip, i, info.as_mut_ptr()) == 0 {
            break;
        }
        let info = info.assume_init();
        add_entry(l, max_entries, glib::g_strdup(info.name), if info.is_dir != 0 { ENTRY_DIR } else { ENTRY_FILE }, info.size, info.compressed_size as i64, info.mtime, null_mut(), info.encrypted);
    }
    (*l).manifest = read_manifest(zip);
    zip_reader::zip_reader_free(zip);
    l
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

unsafe fn tar_string(field: &[u8]) -> *mut c_char {
    make_valid(until_nul(field))
}

/// Value of a pax extended header record ("27 path=dir/name\n"); `data`
/// holds len bytes and a NUL. The C read past the record (a length shorter
/// than its own digits, "1 path=x") or before it (a length that wrapped
/// pos + rec, "-1 path=x"): such records are not taken.
unsafe fn pax_value(data: &[u8], len: usize, key: &[u8]) -> *mut c_char {
    let base = data.as_ptr();
    let mut pos = 0usize;
    while pos < len {
        let mut end = null_mut();
        let rec = strtoul(base.add(pos).cast(), &mut end, 10) as usize;
        let end = end.cast::<u8>().cast_const();
        if end == base.add(pos) || rec == 0 || rec > len - pos {
            return null_mut();
        }
        let kv = end.offset_from(base) as usize + 1;
        let rec_end = pos + rec;
        if kv <= rec_end && rec_end - kv > key.len() + 1 && &data[kv..kv + key.len()] == key && data[kv + key.len()] == b'=' {
            let v = kv + key.len() + 1;
            let mut vlen = rec_end - v;
            if vlen > 0 && data[v + vlen - 1] == b'\n' {
                vlen -= 1;
            }
            return make_valid(&data[v..v + vlen]);
        }
        pos += rec;
    }
    null_mut()
}

/// g_input_stream_read_all() into buf: (ok, bytes read)
unsafe fn read_all(input: *mut c_void, buf: &mut [u8], cancellable: *mut c_void, error: *mut GError) -> (bool, usize) {
    let mut got = 0usize;
    let ok = g_input_stream_read_all(input, buf.as_mut_ptr().cast(), buf.len(), &mut got, cancellable, error) != 0;
    (ok, got)
}

unsafe fn read_block(input: *mut c_void, buf: &mut [u8; TAR_BLOCK], cancellable: *mut c_void) -> bool {
    let (ok, got) = read_all(input, buf, cancellable, null_mut());
    ok && got == TAR_BLOCK
}

/// Skip n bytes: seek on files, read through on decompressed streams (their
/// skip() loses data)
unsafe fn skip_bytes(input: *mut c_void, mut n: u64, cancellable: *mut c_void) -> bool {
    if g_type_check_instance_is_a(input, g_seekable_get_type()) != 0 && g_seekable_can_seek(input) != 0 {
        return g_seekable_seek(input, n as i64, SEEK_CUR, cancellable, null_mut()) != 0;
    }
    let mut buf = [0u8; 16384];
    while n > 0 {
        let k = g_input_stream_read(input, buf.as_mut_ptr().cast(), n.min(buf.len() as u64) as usize, cancellable, null_mut());
        if k <= 0 {
            return false;
        }
        n -= k as u64;
    }
    true
}

/// Round up to whole tar blocks (wrapping as the C guint64)
fn padded(size: u64) -> u64 {
    size.wrapping_add(TAR_BLOCK as u64 - 1) / TAR_BLOCK as u64 * TAR_BLOCK as u64
}

/// Read the content of a special entry (long name, pax header), bounded:
/// the bytes and a NUL after `size`
unsafe fn read_entry_data(input: *mut c_void, size: u64, cancellable: *mut c_void) -> Option<Vec<u8>> {
    let padded = padded(size);
    if size > 1024 * 1024 {
        skip_bytes(input, padded, cancellable);
        return None;
    }
    let mut data = vec![0u8; padded as usize + 1];
    let (ok, got) = read_all(input, &mut data[..padded as usize], cancellable, null_mut());
    if !ok || got as u64 != padded {
        return None;
    }
    data.truncate(size as usize);
    data.push(0);
    Some(data)
}

unsafe fn list_tar_stream(l: *mut ArchiveListing, input: *mut c_void, max_entries: c_uint, bounded: bool, cancellable: *mut c_void) {
    let mut block = [0u8; TAR_BLOCK];
    let mut long_name: *mut c_char = null_mut();
    let mut long_link: *mut c_char = null_mut();
    let mut pax_path: *mut c_char = null_mut();
    let start = g_get_monotonic_time();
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
            let valid = |d: &Option<Vec<u8>>| d.as_ref().map_or(null_mut(), |d| make_valid(until_nul(d)));
            if flag == b'L' {
                glib::g_free(long_name.cast());
                long_name = valid(&data);
            } else if flag == b'K' {
                glib::g_free(long_link.cast());
                long_link = valid(&data);
            } else if flag == b'x' {
                if let Some(d) = &data {
                    glib::g_free(pax_path.cast());
                    pax_path = pax_value(d, size as usize, b"path");
                }
            }
            continue;
        }

        let path = if !pax_path.is_null() {
            std::mem::replace(&mut pax_path, null_mut())
        } else if !long_name.is_null() {
            std::mem::replace(&mut long_name, null_mut())
        } else {
            let name = glib::take(tar_string(&block[..100])).unwrap_or_default();
            let prefix = if has(&block, 257, b"ustar") { glib::take(tar_string(&block[345..500])).unwrap_or_default() } else { Vec::new() };
            if prefix.is_empty() {
                glib::strdup(&name)
            } else {
                glib::strdup(&[&prefix[..], b"/", &name].concat())
            }
        };
        let mut link = std::mem::replace(&mut long_link, null_mut());
        let mut kind = ENTRY_FILE;
        if flag == b'5' || cstr(path).unwrap_or_default().ends_with(b"/") {
            kind = ENTRY_DIR;
        } else if flag == b'2' || flag == b'1' {
            kind = if flag == b'2' { ENTRY_SYMLINK } else { ENTRY_HARDLINK };
            if link.is_null() {
                link = tar_string(&block[157..257]);
            }
        } else if matches!(flag, b'3' | b'4' | b'6') {
            kind = ENTRY_OTHER;
        }
        let mtime = tar_number(&block[136..148]) as i64;
        add_entry(l, max_entries, path, kind, if kind == ENTRY_FILE { size } else { 0 }, -1, mtime, link, 0);
        if padded > 0 && !skip_bytes(input, padded, cancellable) {
            break;
        }
        read = read.wrapping_add(padded);
        if bounded && (g_get_monotonic_time() - start > GZIP_TAR_MAX_US || read > GZIP_TAR_MAX_BYTES) {
            (*l).incomplete = 1;
            break;
        }
        if g_cancellable_is_cancelled(cancellable) != 0 {
            break;
        }
    }
    glib::g_free(long_name.cast());
    glib::g_free(long_link.cast());
    glib::g_free(pax_path.cast());
}

// --- gzip ---

/// Original name from the gzip header (FNAME), or NULL
unsafe fn gzip_name(head: &[u8]) -> *mut c_char {
    let len = head.len();
    if len < 10 || head[3] & 0x08 == 0 {
        return null_mut();
    }
    let mut pos = 10usize;
    if head[3] & 0x04 != 0 {
        // FEXTRA
        if pos + 2 > len {
            return null_mut();
        }
        pos += 2 + (head[pos] as usize | (head[pos + 1] as usize) << 8);
    }
    if pos >= len {
        return null_mut();
    }
    let n = until_nul(&head[pos..]).len();
    if pos + n < len {
        make_valid(&head[pos..pos + n])
    } else {
        null_mut()
    }
}

/// Original size from the gzip trailer (modulo 4 GiB)
unsafe fn gzip_size(file: *mut c_void) -> i64 {
    let mut tail = [0u8; 4];
    if g_seekable_seek(file, -4, SEEK_END, null_mut(), null_mut()) == 0 {
        return -1;
    }
    let (ok, got) = read_all(file, &mut tail, null_mut(), null_mut());
    if !ok || got != 4 {
        return -1;
    }
    g_seekable_seek(file, 0, SEEK_SET, null_mut(), null_mut());
    u32::from_le_bytes(tail) as i64
}

/// A gzip decompressing stream over file, which it leaves open
unsafe fn gunzip(file: *mut c_void) -> *mut c_void {
    let dec = g_zlib_decompressor_new(ZLIB_GZIP);
    let input = g_converter_input_stream_new(file, dec);
    g_object_unref(dec);
    input
}

unsafe fn list_gzip(file: *mut c_void, head: &[u8], max_entries: c_uint, cancellable: *mut c_void, error: *mut GError) -> *mut ArchiveListing {
    let inner_size = gzip_size(file);
    let mut input = gunzip(file);
    // The file is read again from the start for a tar
    g_filter_input_stream_set_close_base_stream(input, 0);
    let first = glib::g_malloc(INNER_HEAD).cast::<u8>();
    let mut got = 0usize;
    let mut err: GError = null_mut();
    g_input_stream_read_all(input, first.cast(), INNER_HEAD, &mut got, cancellable, &mut err);
    if !err.is_null() && got == 0 {
        g_propagate_error(error, err);
        glib::g_free(first.cast());
        g_object_unref(input);
        return null_mut();
    }
    if !err.is_null() {
        g_error_free(err);
    }

    let l;
    if got >= TAR_BLOCK && is_tar(std::slice::from_raw_parts(first, got)) {
        l = listing_new(N_(c"gzip-compressed tar archive").as_ptr());
        // Restart from the beginning of the decompressed data
        g_object_unref(input);
        g_seekable_seek(file, 0, SEEK_SET, null_mut(), null_mut());
        input = gunzip(file);
        list_tar_stream(l, input, max_entries, true, cancellable);
        glib::g_free(first.cast());
    } else {
        l = listing_new(N_(c"gzip-compressed file").as_ptr());
        (*l).single = 1;
        (*l).inner_name = gzip_name(head);
        (*l).inner_size = inner_size;
        (*l).inner_head = glib::g_bytes_new_take(first.cast(), got);
    }
    g_object_unref(input);
    l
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
unsafe fn read_up_to(input: *mut c_void, n: u64, cancellable: *mut c_void) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = vec![0u8; 64 * 1024];
    while (out.len() as u64) < n {
        let want = (n - out.len() as u64).min(chunk.len() as u64) as usize;
        let (ok, got) = read_all(input, &mut chunk[..want], cancellable, null_mut());
        out.extend_from_slice(&chunk[..got]);
        if !ok || got < want {
            break;
        }
    }
    out
}

unsafe fn list_ar(input: *mut c_void, max_entries: c_uint, cancellable: *mut c_void) -> *mut ArchiveListing {
    let l = listing_new(N_(c"ar archive").as_ptr());
    skip_bytes(input, 8, cancellable);
    let mut names: Option<Vec<u8>> = None; // GNU long name table ("//")
    let mut h = [0u8; 60];
    loop {
        let (ok, got) = read_all(input, &mut h, cancellable, null_mut());
        if !ok || got != h.len() || h[58] != b'`' || h[59] != b'\n' {
            break;
        }
        let size_field = field::<11>(&h[48..]);
        let mut size = g_ascii_strtoull(size_field.as_ptr().cast(), null_mut(), 10);
        let mtime_field = field::<13>(&h[16..]);
        let mtime = g_ascii_strtoll(mtime_field.as_ptr().cast(), null_mut(), 10);
        let name_field = field::<17>(&h[..]);
        let mut name_bytes = until_nul(&name_field);
        name_bytes = &name_bytes[..name_bytes.iter().rposition(|&c| !glib::is_space(c)).map_or(0, |i| i + 1)];
        let mut data_size = size.wrapping_add(size & 1);
        let mut name: *mut c_char = null_mut();
        if name_bytes == b"/" || name_bytes == b"/SYM64/" || name_bytes == b"__.SYMDEF" {
            skip_bytes(input, data_size, cancellable); // symbol table
            continue;
        }
        if name_bytes == b"//" {
            let mut table = vec![0u8; size.min(4 * 1024 * 1024) as usize];
            let (_, got) = read_all(input, &mut table, cancellable, null_mut());
            table.truncate(got);
            skip_bytes(input, data_size.wrapping_sub(got as u64), cancellable);
            names = Some(table);
            continue;
        }
        let digits = cstring(name_bytes);
        if name_bytes.first() == Some(&b'/') && name_bytes.get(1).is_some_and(u8::is_ascii_digit) && names.is_some() {
            let table = names.as_deref().unwrap_or_default();
            let off = g_ascii_strtoull(digits.as_ptr().add(1), null_mut(), 10);
            if off < table.len() as u64 {
                let rest = &table[off as usize..];
                let n = rest.iter().position(|&c| c == b'/' || c == b'\n' || c == 0).unwrap_or(rest.len());
                name = make_valid(&rest[..n]);
            }
        } else if name_bytes.starts_with(b"#1/") {
            // BSD: the name is at the start of the data
            let n = g_ascii_strtoull(digits.as_ptr().add(3), null_mut(), 10);
            let buf = read_up_to(input, n, cancellable);
            name = make_valid(until_nul(&buf));
            size -= size.min(n);
            data_size -= data_size.min(n);
        }
        if name.is_null() {
            let mut n = name_bytes;
            if n.len() > 1 && n.ends_with(b"/") {
                n = &n[..n.len() - 1];
            }
            name = make_valid(until_nul(n));
        }
        add_entry(l, max_entries, name, ENTRY_FILE, size, -1, mtime, null_mut(), 0);
        if !skip_bytes(input, data_size, cancellable) && data_size > 0 {
            break;
        }
    }
    l
}

/// `_()` of a string known at run time: msgid itself when untranslated
unsafe fn gettext_ptr(msgid: *const c_char) -> *const c_char {
    extern "C" {
        fn g_dgettext(domain: *const c_char, msgid: *const c_char) -> *const c_char;
    }
    g_dgettext(c"lookinfiles".as_ptr(), msgid)
}

/// # Safety
/// `format` is NULL or a C string.
pub unsafe extern "C" fn archive_listing_format_label(format: *const c_char) -> *mut c_char {
    let Some(f) = cstr(format) else { return null_mut() };
    let translated = gettext_ptr(format);
    if translated != format {
        return glib::g_strdup(translated);
    }
    // "xz-compressed tar archive" composed from a libarchive filter
    const SEP: &[u8] = b"-compressed ";
    if let Some(dash) = f.windows(SEP.len()).position(|w| w == SEP) {
        let filter = cstring(&f[..dash]);
        // TRANSLATORS: "xz-compressed tar archive": %1$s is the filter, %2$s the archive format
        let label = tr("%1$s-compressed %2$s");
        return glib::g_strdup_printf(label.as_ptr(), filter.as_ptr(), gettext_ptr(format.add(dash + SEP.len())));
    }
    glib::g_strdup(format)
}

#[cfg(have_libarchive)]
#[path = "archive_listing_libarchive.rs"]
mod libarchive;

/// # Safety
/// `path` is a C string; `cancellable` NULL or a GCancellable; `error` NULL
/// or a GError** to fill.
pub unsafe extern "C" fn archive_list(path: *const c_char, max_entries: c_uint, cancellable: *mut c_void, error: *mut GError) -> *mut ArchiveListing {
    let file = g_file_new_for_path(path);
    let stream = g_file_read(file, cancellable, error);
    g_object_unref(file);
    if stream.is_null() {
        return null_mut();
    }
    let mut head = [0u8; TAR_BLOCK];
    let (ok, len) = read_all(stream, &mut head, cancellable, error);
    if !ok {
        g_object_unref(stream);
        return null_mut();
    }
    let head = &head[..len];
    g_seekable_seek(stream, 0, SEEK_SET, null_mut(), null_mut());

    if has(head, 0, b"PK\x03\x04") || has(head, 0, b"PK\x05\x06") {
        g_object_unref(stream);
        return list_zip(path, max_entries, error);
    }
    let l = if has(head, 0, b"\x1F\x8B") {
        list_gzip(stream, head, max_entries, cancellable, error)
    } else if has(head, 0, b"!<arch>\n") {
        list_ar(stream, max_entries, cancellable)
    } else if is_tar(head) {
        let l = listing_new(N_(c"tar archive").as_ptr());
        list_tar_stream(l, stream, max_entries, false, cancellable);
        l
    } else {
        #[cfg(have_libarchive)]
        {
            g_object_unref(stream);
            return libarchive::list(path, max_entries, cancellable, error);
        }
        #[cfg(not(have_libarchive))]
        {
            let message = match format_name(head) {
                Some(f) => glib::cstring(cstr(gettext_ptr(f.as_ptr())).unwrap_or_default()),
                None => tr("unknown archive format"),
            };
            set_error(error, IO_ERROR_NOT_SUPPORTED, message.as_ptr());
            null_mut()
        }
    };
    g_object_unref(stream);
    l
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

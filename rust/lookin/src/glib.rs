//! The few GLib functions the ported modules need (the program and the tests
//! link GLib already): memory handed to C is allocated by GLib, so that C
//! frees it with g_free().

use std::ffi::{c_char, c_void, CStr};

pub type Gboolean = i32;
pub const TRUE: Gboolean = 1;
pub const FALSE: Gboolean = 0;

extern "C" {
    pub fn g_malloc(n: usize) -> *mut c_void;
    pub fn g_malloc0(n: usize) -> *mut c_void;
    pub fn g_free(p: *mut c_void);
}

/// A copy of `s` for C (NUL-terminated, freed with g_free)
pub fn strdup(s: &[u8]) -> *mut c_char {
    // SAFETY: g_malloc never returns NULL (it aborts), and the copy stays
    // within the s.len() + 1 bytes allocated
    unsafe {
        let p = g_malloc(s.len() + 1) as *mut u8;
        std::ptr::copy_nonoverlapping(s.as_ptr(), p, s.len());
        *p.add(s.len()) = 0;
        p as *mut c_char
    }
}

/// The bytes of a C string (without its NUL), or None for NULL
///
/// # Safety
/// `p` is NULL or a NUL-terminated string that outlives the result.
pub unsafe fn cstr<'a>(p: *const c_char) -> Option<&'a [u8]> {
    if p.is_null() {
        None
    } else {
        Some(std::ffi::CStr::from_ptr(p).to_bytes())
    }
}

/// GDateTime (opaque)
#[repr(C)]
pub struct GDateTime {
    _private: [u8; 0],
}

extern "C" {
    pub fn g_date_time_new_from_unix_local(t: i64) -> *mut GDateTime;
    pub fn g_date_time_new_local(y: i32, m: i32, d: i32, h: i32, min: i32, s: f64) -> *mut GDateTime;
    pub fn g_date_time_add_days(dt: *mut GDateTime, days: i32) -> *mut GDateTime;
    pub fn g_date_time_get_ymd(dt: *mut GDateTime, y: *mut i32, m: *mut i32, d: *mut i32);
    pub fn g_date_time_to_unix(dt: *mut GDateTime) -> i64;
    pub fn g_date_time_unref(dt: *mut GDateTime);
}

/// A GDateTime owned by Rust: unreferenced when dropped
pub struct DateTime(*mut GDateTime);

impl DateTime {
    /// The local time of t (Unix seconds), None out of range
    pub fn from_unix_local(t: i64) -> Option<DateTime> {
        // SAFETY: GLib returns a new reference or NULL
        let p = unsafe { g_date_time_new_from_unix_local(t) };
        (!p.is_null()).then_some(DateTime(p))
    }

    /// Local midnight... or any local time; None when it does not exist
    pub fn new_local(y: i32, m: i32, d: i32, h: i32, min: i32, s: f64) -> Option<DateTime> {
        // SAFETY: as above
        let p = unsafe { g_date_time_new_local(y, m, d, h, min, s) };
        (!p.is_null()).then_some(DateTime(p))
    }

    pub fn add_days(&self, days: i32) -> Option<DateTime> {
        // SAFETY: self.0 is a valid GDateTime
        let p = unsafe { g_date_time_add_days(self.0, days) };
        (!p.is_null()).then_some(DateTime(p))
    }

    pub fn ymd(&self) -> (i32, i32, i32) {
        let (mut y, mut m, mut d) = (0, 0, 0);
        // SAFETY: self.0 is valid, the pointers are to locals
        unsafe { g_date_time_get_ymd(self.0, &mut y, &mut m, &mut d) };
        (y, m, d)
    }

    pub fn to_unix(&self) -> i64 {
        // SAFETY: self.0 is valid
        unsafe { g_date_time_to_unix(self.0) }
    }
}

impl Drop for DateTime {
    fn drop(&mut self) {
        // SAFETY: we own one reference
        unsafe { g_date_time_unref(self.0) }
    }
}

/// A path from GLib's file name encoding (bytes on Unix, UTF-8 on Windows)
pub fn path_from_bytes(b: &[u8]) -> std::path::PathBuf {
    #[cfg(unix)]
    {
        std::path::PathBuf::from(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::from_bytes(b))
    }
    #[cfg(not(unix))]
    {
        std::path::PathBuf::from(String::from_utf8_lossy(b).into_owned())
    }
}

/// A function of a loaded library looked up at run time (NULL when the
/// library has none), for API newer than the oldest library the program
/// supports. dll: the library's Windows file name; on Unix any loaded
/// library is searched
pub unsafe fn library_symbol(dll: &CStr, name: &CStr) -> *mut c_void {
    #[cfg(unix)]
    {
        let _ = dll;
        libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr())
    }
    #[cfg(windows)]
    {
        extern "system" {
            fn GetModuleHandleA(name: *const c_char) -> *mut c_void;
            fn GetProcAddress(module: *mut c_void, name: *const c_char) -> *mut c_void;
        }
        let module = GetModuleHandleA(dll.as_ptr());
        if module.is_null() {
            return std::ptr::null_mut();
        }
        GetProcAddress(module, name.as_ptr())
    }
}

/// The bytes of a path in GLib's file name encoding
pub fn path_bytes(p: &std::path::Path) -> std::borrow::Cow<'_, [u8]> {
    #[cfg(unix)]
    {
        std::borrow::Cow::Borrowed(<std::ffi::OsStr as std::os::unix::ffi::OsStrExt>::as_bytes(p.as_os_str()))
    }
    #[cfg(not(unix))]
    {
        std::borrow::Cow::Owned(p.to_string_lossy().into_owned().into_bytes())
    }
}

extern "C" {
    pub fn g_get_user_config_dir() -> *const c_char;
    pub fn g_get_user_cache_dir() -> *const c_char;
    pub fn g_get_user_runtime_dir() -> *const c_char;
    pub fn g_get_tmp_dir() -> *const c_char;
    pub fn g_utf8_casefold(s: *const c_char, len: isize) -> *mut c_char;
}

/// Takes a GLib string (freed here) as bytes
///
/// # Safety
/// `p` is NULL or a string allocated by GLib, not used afterwards.
pub unsafe fn take(p: *mut c_char) -> Option<Vec<u8>> {
    let v = cstr(p).map(<[u8]>::to_vec);
    g_free(p.cast());
    v
}

/// g_utf8_casefold() of s (GLib's case folding, not Rust's lowercase)
pub fn casefold(s: &[u8]) -> Vec<u8> {
    // SAFETY: the pointer and length describe s; GLib returns a new string
    unsafe { take(g_utf8_casefold(s.as_ptr().cast(), s.len() as isize)).unwrap_or_default() }
}

/// g_utf8_collate() of a and b (each cut at a NUL)
pub fn utf8_collate(a: &[u8], b: &[u8]) -> std::ffi::c_int {
    extern "C" {
        fn g_utf8_collate(a: *const c_char, b: *const c_char) -> std::ffi::c_int;
    }
    let (a, b) = (cstring(a), cstring(b));
    // SAFETY: C strings
    unsafe { g_utf8_collate(a.as_ptr(), b.as_ptr()) }
}

/// g_utf8_collate_key() of s (cut at a NUL): keys compare as bytes
pub fn utf8_collate_key(s: &[u8]) -> Vec<u8> {
    extern "C" {
        fn g_utf8_collate_key(s: *const c_char, len: isize) -> *mut c_char;
    }
    let s = cstring(s);
    // SAFETY: a C string; GLib returns a new string
    unsafe { take(g_utf8_collate_key(s.as_ptr(), -1)).unwrap_or_default() }
}

/// A static GLib string (g_get_user_config_dir()...) as bytes
pub fn static_str(p: *const c_char) -> Vec<u8> {
    // SAFETY: GLib returns a string it keeps for the life of the process
    unsafe { cstr(p).unwrap_or_default().to_vec() }
}

extern "C" {
    pub fn g_canonicalize_filename(filename: *const c_char, relative_to: *const c_char) -> *mut c_char;
    pub fn g_ascii_strtod(s: *const c_char, end: *mut *mut c_char) -> f64;
    pub fn g_ascii_formatd(buf: *mut c_char, len: i32, format: *const c_char, d: f64) -> *mut c_char;
}

/// g_canonicalize_filename() of bytes (cut at a NUL byte): filename made
/// absolute from relative_to (None: the current folder), "." and ".."
/// resolved without looking at the disk
pub fn canonicalize_filename(filename: &[u8], relative_to: Option<&[u8]>) -> Vec<u8> {
    let f = cstring(filename);
    let r = relative_to.map(cstring);
    // SAFETY: C strings; GLib returns a new string
    unsafe { take(g_canonicalize_filename(f.as_ptr(), r.as_ref().map_or(std::ptr::null(), |r| r.as_ptr()))) }.unwrap_or_default()
}

/// g_ascii_strtod() of the start of s: the value and the bytes read
pub fn ascii_strtod(s: &[u8]) -> (f64, usize) {
    let c = std::ffi::CString::new(s.split(|&b| b == 0).next().unwrap_or_default()).unwrap_or_default();
    let mut end: *mut c_char = std::ptr::null_mut();
    // SAFETY: c is a C string; end points into it
    let v = unsafe { g_ascii_strtod(c.as_ptr(), &mut end) };
    (v, end as usize - c.as_ptr() as usize)
}

/// g_ascii_formatd() with a printf format of one double ("%.2f")
pub fn ascii_formatd(format: &std::ffi::CStr, d: f64) -> String {
    let mut buf = [0 as c_char; 39]; // G_ASCII_DTOSTR_BUF_SIZE
    // SAFETY: buf has the size given
    unsafe {
        g_ascii_formatd(buf.as_mut_ptr(), buf.len() as i32, format.as_ptr(), d);
        String::from_utf8_lossy(cstr(buf.as_ptr()).unwrap_or_default()).into_owned()
    }
}

/// g_ascii_formatd() with a printf format of one double, in a buffer of
/// 512 bytes ("%.2f" of 1e300 fits)
pub fn ascii_format_number(format: &std::ffi::CStr, d: f64) -> Vec<u8> {
    let mut buf = [0 as c_char; 512];
    // SAFETY: buf has the size given
    unsafe {
        g_ascii_formatd(buf.as_mut_ptr(), buf.len() as i32, format.as_ptr(), d);
        cstr(buf.as_ptr()).unwrap_or_default().to_vec()
    }
}

/// g_ascii_strtoll() base 10 of the start of s: the value and the bytes read
pub fn ascii_strtoll(s: &[u8]) -> (i64, usize) {
    let mut i = 0;
    while i < s.len() && c_isspace(s[i]) {
        i += 1;
    }
    let negative = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let start = i;
    let mut v: i128 = 0;
    while let Some(&c) = s.get(i).filter(|c| c.is_ascii_digit()) {
        v = (v * 10 + (c - b'0') as i128).min(i64::MAX as i128 + 1);
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    let v = if negative { (-v).max(i64::MIN as i128) } else { v.min(i64::MAX as i128) };
    (v as i64, i)
}

/// GArray (the public part of its structure)
#[repr(C)]
pub struct GArray {
    pub data: *mut c_char,
    pub len: u32,
}

extern "C" {
    pub fn g_array_new(zero_terminated: Gboolean, clear: Gboolean, element_size: u32) -> *mut GArray;
    pub fn g_array_append_vals(array: *mut GArray, data: *const c_void, len: u32) -> *mut GArray;
}

/// A new GArray holding a copy of items
pub fn array_from<T: Copy>(items: &[T]) -> *mut GArray {
    // SAFETY: the element size matches T and items holds items.len() of them
    unsafe {
        let a = g_array_new(FALSE, FALSE, std::mem::size_of::<T>() as u32);
        if !items.is_empty() {
            g_array_append_vals(a, items.as_ptr().cast(), items.len() as u32);
        }
        a
    }
}

/// The items of a GArray of T
///
/// # Safety
/// `a` is NULL or a GArray of T that outlives the result.
pub unsafe fn array_items<'a, T>(a: *const GArray) -> &'a [T] {
    match a.as_ref() {
        Some(a) if a.len > 0 => std::slice::from_raw_parts(a.data as *const T, a.len as usize),
        _ => &[],
    }
}

extern "C" {
    pub fn g_get_home_dir() -> *const c_char;
    pub fn g_filename_to_uri(filename: *const c_char, hostname: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    pub fn g_uri_escape_string(s: *const c_char, reserved: *const c_char, allow_utf8: Gboolean) -> *mut c_char;
    pub fn g_uri_peek_scheme(uri: *const c_char) -> *const c_char;
}

/// A C string of bytes (cut at a NUL byte, which C strings cannot hold)
pub fn cstring(b: &[u8]) -> std::ffi::CString {
    let end = b.iter().position(|&c| c == 0).unwrap_or(b.len());
    std::ffi::CString::new(&b[..end]).unwrap_or_default()
}

/// g_path_get_basename() of bytes: "." for "", "/" for separators only
pub fn basename(path: &[u8]) -> &[u8] {
    let sep = |c: &u8| *c == b'/' || (cfg!(windows) && *c == b'\\');
    if path.is_empty() {
        return b".";
    }
    let Some(last) = path.iter().rposition(|c| !sep(c)) else { return &path[..1] };
    let trimmed = &path[..=last];
    trimmed.iter().rposition(sep).map_or(trimmed, |s| &trimmed[s + 1..])
}

extern "C" {
    pub fn g_utf8_validate(s: *const c_char, max_len: isize, end: *mut *const c_char) -> Gboolean;
    pub fn g_utf8_make_valid(s: *const c_char, len: isize) -> *mut c_char;
    pub fn g_convert(s: *const c_char, len: isize, to: *const c_char, from: *const c_char, read: *mut usize, written: *mut usize, error: *mut *mut c_void) -> *mut c_char;
    pub fn g_convert_with_fallback(
        s: *const c_char,
        len: isize,
        to: *const c_char,
        from: *const c_char,
        fallback: *const c_char,
        read: *mut usize,
        written: *mut usize,
        error: *mut *mut c_void,
    ) -> *mut c_char;
    pub fn g_bytes_new_take(data: *mut c_void, size: usize) -> *mut c_void;
    pub fn g_object_unref(object: *mut c_void);
    pub fn g_error_free(error: *mut c_void);
}

/// A new GBytes holding a copy of data
pub fn bytes_new(data: &[u8]) -> *mut c_void {
    // SAFETY: the block holds data.len() bytes, the GBytes takes it
    unsafe {
        let p = g_malloc(data.len().max(1)) as *mut u8;
        std::ptr::copy_nonoverlapping(data.as_ptr(), p, data.len());
        g_bytes_new_take(p.cast(), data.len())
    }
}

extern "C" {
    pub fn g_utf8_strlen(p: *const c_char, max: isize) -> std::ffi::c_long;
}

/// g_utf8_strlen() of bytes (characters, as GLib counts them in invalid text)
pub fn utf8_strlen(b: &[u8]) -> usize {
    // SAFETY: b holds b.len() bytes
    unsafe { g_utf8_strlen(b.as_ptr().cast(), b.len() as isize) as usize }
}

/// GPtrArray (the public part of its structure)
#[repr(C)]
pub struct GPtrArray {
    pub pdata: *mut *mut c_void,
    pub len: u32,
}

pub type GDestroyNotify = unsafe extern "C" fn(*mut c_void);

/// A Rust value boxed for a C container (a GPtrArray item...), freed by
/// box_free::<T>()
pub fn box_into_ptr<T>(v: T) -> *mut c_void {
    Box::into_raw(Box::new(v)).cast()
}

/// The GDestroyNotify of box_into_ptr::<T>()
///
/// # Safety
/// `p` is NULL or from box_into_ptr::<T>(), not used afterwards.
pub unsafe extern "C" fn box_free<T>(p: *mut c_void) {
    if !p.is_null() {
        drop(Box::from_raw(p.cast::<T>()));
    }
}

extern "C" {
    pub fn g_ptr_array_new_with_free_func(free: Option<GDestroyNotify>) -> *mut GPtrArray;
    pub fn g_ptr_array_add(array: *mut GPtrArray, data: *mut c_void);
    pub fn g_shell_quote(s: *const c_char) -> *mut c_char;
    pub fn g_utf16_to_utf8(s: *const u16, len: std::ffi::c_long, read: *mut std::ffi::c_long, written: *mut std::ffi::c_long, error: *mut *mut c_void) -> *mut c_char;
}

/// A new GPtrArray of items, freed with free
pub fn ptr_array_from<T>(items: &[*mut T], free: GDestroyNotify) -> *mut GPtrArray {
    // SAFETY: GLib takes the pointers
    unsafe {
        let a = g_ptr_array_new_with_free_func(Some(free));
        for &i in items {
            g_ptr_array_add(a, i.cast());
        }
        a
    }
}

/// The items of a GPtrArray of T
///
/// # Safety
/// `a` is NULL or a GPtrArray of T pointers that outlives the result.
pub unsafe fn ptr_array_items<'a, T>(a: *const GPtrArray) -> &'a [*mut T] {
    match a.as_ref() {
        Some(a) if a.len > 0 => std::slice::from_raw_parts(a.pdata as *const *mut T, a.len as usize),
        _ => &[],
    }
}

/// g_shell_quote() of bytes
pub fn shell_quote(s: &[u8]) -> Vec<u8> {
    let c = cstring(s);
    // SAFETY: a C string; GLib returns a new string
    unsafe { take(g_shell_quote(c.as_ptr())).unwrap_or_default() }
}

/// A NULL-terminated vector of new strings (g_strfreev())
pub fn strv(items: &[&[u8]]) -> *mut *mut c_char {
    // SAFETY: items.len() + 1 pointers allocated, each set
    unsafe {
        let v = g_malloc(std::mem::size_of::<*mut c_char>() * (items.len() + 1)) as *mut *mut c_char;
        for (i, s) in items.iter().enumerate() {
            *v.add(i) = strdup(s);
        }
        *v.add(items.len()) = std::ptr::null_mut();
        v
    }
}

/// g_strstrip(): without its leading and trailing ASCII white space
pub fn strip(s: &[u8]) -> &[u8] {
    let start = s.iter().position(|&c| !is_space(c)).unwrap_or(s.len());
    let end = s.iter().rposition(|&c| !is_space(c)).map_or(start, |e| e + 1);
    &s[start..end]
}

/// g_strcompress(): \\n, \\", \\\\ and the octal \\001 of g_strescape() as the
/// bytes they stand for
pub fn strcompress(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut rest = s.iter().copied().peekable();
    while let Some(c) = rest.next() {
        if c != b'\\' {
            out.push(c);
            continue;
        }
        let Some(e) = rest.next() else { break };
        out.push(match e {
            b'0'..=b'7' => {
                let mut v = u32::from(e - b'0');
                for _ in 0..2 {
                    match rest.next_if(|d| (b'0'..=b'7').contains(d)) {
                        Some(d) => v = v * 8 + u32::from(d - b'0'),
                        None => break,
                    }
                }
                v as u8
            }
            b'b' => 0x08,
            b'f' => 0x0c,
            b'n' => b'\n',
            b'r' => b'\r',
            b't' => b'\t',
            b'v' => 0x0b,
            other => other,
        });
    }
    out
}

/// g_ascii_isspace(): space, \t, \n, \f, \r (not \v)
pub fn is_space(c: u8) -> bool {
    c.is_ascii_whitespace()
}

/// isspace() of <ctype.h> in the C locale: g_ascii_isspace() and \v
pub fn c_isspace(c: u8) -> bool {
    c.is_ascii_whitespace() || c == 0x0b
}

/// g_ascii_strcasecmp() as an ordering
pub fn ascii_casecmp(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    a.iter().map(u8::to_ascii_lowercase).cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// g_utf8_make_valid() of bytes
pub fn make_valid(b: &[u8]) -> Vec<u8> {
    // SAFETY: b holds b.len() bytes; GLib returns a new string
    unsafe { take(g_utf8_make_valid(b.as_ptr().cast(), b.len() as isize)).unwrap_or_default() }
}

/// GHashTable (opaque)
pub type GHashTable = c_void;

/// GHashTableIter (its storage: six pointers' worth, as in ghash.h)
#[repr(C)]
pub struct GHashTableIter {
    _private: [*mut c_void; 6],
}

impl GHashTableIter {
    /// Storage for g_hash_table_iter_init()
    pub fn new() -> GHashTableIter {
        GHashTableIter { _private: [std::ptr::null_mut(); 6] }
    }
}

extern "C" {
    pub fn g_hash_table_destroy(table: *mut GHashTable);
    pub fn g_hash_table_new_full(
        hash: unsafe extern "C" fn(*const c_void) -> u32,
        equal: unsafe extern "C" fn(*const c_void, *const c_void) -> Gboolean,
        key_destroy: Option<GDestroyNotify>,
        value_destroy: Option<GDestroyNotify>,
    ) -> *mut GHashTable;
    pub fn g_hash_table_insert(table: *mut GHashTable, key: *mut c_void, value: *mut c_void) -> Gboolean;
    pub fn g_hash_table_replace(table: *mut GHashTable, key: *mut c_void, value: *mut c_void) -> Gboolean;
    pub fn g_str_hash(v: *const c_void) -> u32;
    pub fn g_str_equal(a: *const c_void, b: *const c_void) -> Gboolean;
    pub fn g_ptr_array_unref(array: *mut GPtrArray);
    pub fn g_array_unref(array: *mut GArray);
    pub fn g_hash_table_lookup(table: *mut GHashTable, key: *const c_void) -> *mut c_void;
    pub fn g_hash_table_size(table: *mut GHashTable) -> u32;
    pub fn g_hash_table_iter_init(iter: *mut GHashTableIter, table: *mut GHashTable);
    pub fn g_hash_table_iter_next(iter: *mut GHashTableIter, key: *mut *mut c_void, value: *mut *mut c_void) -> Gboolean;
}

/// The (key, value) pairs of a GHashTable (NULL: none)
///
/// # Safety
/// `table` is NULL or a GHashTable not changed while the result is in use.
pub unsafe fn hash_table_pairs(table: *mut GHashTable) -> Vec<(*mut c_void, *mut c_void)> {
    let mut out = Vec::new();
    if table.is_null() {
        return out;
    }
    let mut iter = GHashTableIter { _private: [std::ptr::null_mut(); 6] };
    g_hash_table_iter_init(&mut iter, table);
    let (mut k, mut v) = (std::ptr::null_mut(), std::ptr::null_mut());
    while g_hash_table_iter_next(&mut iter, &mut k, &mut v) != 0 {
        out.push((k, v));
    }
    out
}

extern "C" {
    pub fn g_return_if_fail_warning(domain: *const c_char, function: *const c_char, expression: *const c_char);
}

/// The critical warning of g_return_val_if_fail()
pub fn return_if_fail_warning(function: &std::ffi::CStr, expression: &std::ffi::CStr) {
    // SAFETY: C strings
    unsafe { g_return_if_fail_warning(std::ptr::null(), function.as_ptr(), expression.as_ptr()) }
}

extern "C" {
    /// g_strfreev() as a GDestroyNotify
    #[link_name = "g_strfreev"]
    pub fn g_strfreev_notify(v: *mut c_void);
    pub fn g_strdup(s: *const c_char) -> *mut c_char;
}

/// atoi() as glibc does it: strtol() (saturated to the long range) cast to int
pub fn atoi(s: &[u8]) -> i32 {
    let mut i = 0;
    while i < s.len() && c_isspace(s[i]) {
        i += 1;
    }
    let negative = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let mut v: i128 = 0;
    while let Some(&c) = s.get(i).filter(|c| c.is_ascii_digit()) {
        v = (v * 10 + (c - b'0') as i128).min(i64::MAX as i128 + 1);
        i += 1;
    }
    let v = if negative { (-v).max(i64::MIN as i128) } else { v.min(i64::MAX as i128) };
    v as i64 as i32
}

/// The bytes of s up to its first NUL (what C sees of it)
pub fn until_nul(s: &[u8]) -> &[u8] {
    &s[..s.iter().position(|&c| c == 0).unwrap_or(s.len())]
}

/// Valid UTF-8 (by GLib's rules: no NUL byte)
pub fn utf8_valid(s: &[u8]) -> bool {
    // SAFETY: s holds s.len() bytes
    s.is_empty() || unsafe { g_utf8_validate(s.as_ptr().cast(), s.len() as isize, std::ptr::null_mut()) != 0 }
}

/// g_ascii_strtoull(): the value and the bytes read (0 when no digit)
pub fn ascii_strtoull(s: &[u8], base: u32) -> (u64, usize) {
    let mut i = 0;
    while i < s.len() && c_isspace(s[i]) {
        i += 1;
    }
    let negative = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    if base == 16 && s.get(i) == Some(&b'0') && matches!(s.get(i + 1), Some(b'x' | b'X')) && s.get(i + 2).is_some_and(|c| c.is_ascii_hexdigit()) {
        i += 2;
    }
    let start = i;
    let mut v: u64 = 0;
    let mut overflow = false;
    while let Some(d) = s.get(i).and_then(|&c| (c as char).to_digit(base)) {
        match v.checked_mul(base as u64).and_then(|x| x.checked_add(d as u64)) {
            Some(x) => v = x,
            None => overflow = true,
        }
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    if overflow {
        return (u64::MAX, i);
    }
    (if negative { v.wrapping_neg() } else { v }, i)
}

/// GString (its public structure)
#[repr(C)]
pub struct GString {
    pub str: *mut c_char,
    pub len: usize,
    pub allocated_len: usize,
}

extern "C" {
    pub fn g_string_new(init: *const c_char) -> *mut GString;
    pub fn g_string_free(string: *mut GString, free_segment: Gboolean) -> *mut c_char;
    pub fn g_string_append_len(string: *mut GString, val: *const c_char, len: isize) -> *mut GString;
}

extern "C" {
    pub fn g_path_get_dirname(file_name: *const c_char) -> *mut c_char;
}

/// g_path_get_dirname()
pub fn dirname(path: &[u8]) -> Vec<u8> {
    let p = std::ffi::CString::new(until_nul(path)).unwrap_or_default();
    // SAFETY: p is a C string; the result is copied then freed
    unsafe {
        let d = g_path_get_dirname(p.as_ptr());
        let v = cstr(d).unwrap_or_default().to_vec();
        g_free(d.cast());
        v
    }
}

extern "C" {
    pub fn g_strdup_printf(format: *const c_char, ...) -> *mut c_char;
}

/// g_strdup_printf() of a format taking one to three unsigned ints (a
/// translated format may reorder them: "%2$u ... %1$u")
pub fn printf_u(format: &std::ffi::CStr, args: &[u32]) -> Vec<u8> {
    // SAFETY: the format takes args.len() unsigned ints; the result is
    // copied then freed
    unsafe {
        let p = match *args {
            [a] => g_strdup_printf(format.as_ptr(), a),
            [a, b] => g_strdup_printf(format.as_ptr(), a, b),
            [a, b, c] => g_strdup_printf(format.as_ptr(), a, b, c),
            _ => g_strdup_printf(format.as_ptr()),
        };
        take(p).unwrap_or_default()
    }
}

/// strtol() base 10 of the C library: the value (saturated to the range of
/// long, as the platform has it) and the bytes read (0 when no digit)
pub fn strtol(s: &[u8]) -> (std::ffi::c_long, usize) {
    let mut i = 0;
    while i < s.len() && c_isspace(s[i]) {
        i += 1;
    }
    let negative = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'+' | b'-')) {
        i += 1;
    }
    let start = i;
    let mut v: i128 = 0;
    while let Some(&c) = s.get(i).filter(|c| c.is_ascii_digit()) {
        v = (v * 10 + (c - b'0') as i128).min(i128::from(std::ffi::c_long::MAX) + 1);
        i += 1;
    }
    if i == start {
        return (0, 0);
    }
    let v = if negative { -v } else { v };
    (v.clamp(std::ffi::c_long::MIN.into(), std::ffi::c_long::MAX.into()) as std::ffi::c_long, i)
}

extern "C" {
    fn g_key_file_new() -> *mut c_void;
    fn g_key_file_free(kf: *mut c_void);
    fn g_key_file_load_from_file(kf: *mut c_void, file: *const c_char, flags: std::ffi::c_int, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_has_key(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_string(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> *mut c_char;
    fn g_key_file_get_boolean(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_get_integer(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> std::ffi::c_int;
    fn g_key_file_set_string(kf: *mut c_void, group: *const c_char, key: *const c_char, string: *const c_char);
    fn g_key_file_set_boolean(kf: *mut c_void, group: *const c_char, key: *const c_char, value: Gboolean);
    fn g_key_file_set_integer(kf: *mut c_void, group: *const c_char, key: *const c_char, value: std::ffi::c_int);
    fn g_key_file_get_string_list(kf: *mut c_void, group: *const c_char, key: *const c_char, length: *mut usize, error: *mut *mut c_void) -> *mut *mut c_char;
    fn g_key_file_set_string_list(kf: *mut c_void, group: *const c_char, key: *const c_char, list: *const *const c_char, length: usize);
    fn g_key_file_remove_key(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> Gboolean;
    fn g_key_file_save_to_file(kf: *mut c_void, filename: *const c_char, error: *mut *mut c_void) -> Gboolean;
    pub fn g_mkdir_with_parents(pathname: *const c_char, mode: std::ffi::c_int) -> std::ffi::c_int;
}

/// G_KEY_FILE_KEEP_COMMENTS
pub const KEY_FILE_KEEP_COMMENTS: std::ffi::c_int = gtk4::glib::ffi::G_KEY_FILE_KEEP_COMMENTS as std::ffi::c_int;

/// A GKeyFile, freed when dropped
pub struct KeyFile(*mut c_void);

impl KeyFile {
    pub fn new() -> Self {
        // SAFETY: a new key file, owned
        KeyFile(unsafe { g_key_file_new() })
    }

    /// g_key_file_load_from_file()
    pub fn load(&self, path: &CStr, flags: std::ffi::c_int) -> bool {
        // SAFETY: a C string path
        unsafe { g_key_file_load_from_file(self.0, path.as_ptr(), flags, std::ptr::null_mut()) != 0 }
    }

    /// The GKeyFile, for the C functions that take one
    pub fn as_ptr(&self) -> *mut c_void {
        self.0
    }

    /// g_key_file_get_string_list(): None when missing
    pub fn string_list(&self, group: &CStr, key: &CStr) -> Option<Vec<Vec<u8>>> {
        // SAFETY: C strings; the list is copied, then freed
        unsafe {
            let v = g_key_file_get_string_list(self.0, group.as_ptr(), key.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut());
            if v.is_null() {
                return None;
            }
            let items = strv_items(v);
            g_strfreev_notify(v.cast());
            Some(items)
        }
    }

    /// g_key_file_set_string_list() of n C strings at list
    ///
    /// # Safety
    /// `list` holds n C strings.
    pub unsafe fn set_string_list(&self, group: &CStr, key: &CStr, list: *const *const c_char, n: usize) {
        g_key_file_set_string_list(self.0, group.as_ptr(), key.as_ptr(), list, n)
    }

    /// g_key_file_set_string_list() of items
    pub fn set_strings(&self, group: &CStr, key: &CStr, items: &[std::ffi::CString]) {
        let ptrs: Vec<*const c_char> = items.iter().map(|i| i.as_ptr()).collect();
        // SAFETY: ptrs holds items.len() C strings, alive meanwhile
        unsafe { self.set_string_list(group, key, ptrs.as_ptr(), ptrs.len()) }
    }

    pub fn has_key(&self, group: &CStr, key: &CStr) -> bool {
        // SAFETY: C strings
        unsafe { g_key_file_has_key(self.0, group.as_ptr(), key.as_ptr(), std::ptr::null_mut()) != 0 }
    }

    /// g_key_file_get_string(): None when missing or invalid
    pub fn string(&self, group: &CStr, key: &CStr) -> Option<Vec<u8>> {
        // SAFETY: C strings; the value is copied, then freed
        unsafe { take(g_key_file_get_string(self.0, group.as_ptr(), key.as_ptr(), std::ptr::null_mut())) }
    }

    /// g_key_file_get_boolean(): None when missing or invalid
    pub fn boolean(&self, group: &CStr, key: &CStr) -> Option<bool> {
        let mut err: *mut c_void = std::ptr::null_mut();
        // SAFETY: C strings; the error is freed
        unsafe {
            let v = g_key_file_get_boolean(self.0, group.as_ptr(), key.as_ptr(), &mut err);
            if err.is_null() {
                Some(v != 0)
            } else {
                g_error_free(err);
                None
            }
        }
    }

    /// g_key_file_get_integer(): None when missing or invalid
    pub fn integer(&self, group: &CStr, key: &CStr) -> Option<std::ffi::c_int> {
        let mut err: *mut c_void = std::ptr::null_mut();
        // SAFETY: C strings; the error is freed
        unsafe {
            let v = g_key_file_get_integer(self.0, group.as_ptr(), key.as_ptr(), &mut err);
            if err.is_null() {
                Some(v)
            } else {
                g_error_free(err);
                None
            }
        }
    }

    pub fn set_string(&self, group: &CStr, key: &CStr, value: &CStr) {
        // SAFETY: C strings
        unsafe { g_key_file_set_string(self.0, group.as_ptr(), key.as_ptr(), value.as_ptr()) }
    }

    pub fn set_boolean(&self, group: &CStr, key: &CStr, value: bool) {
        // SAFETY: C strings
        unsafe { g_key_file_set_boolean(self.0, group.as_ptr(), key.as_ptr(), value as Gboolean) }
    }

    pub fn set_integer(&self, group: &CStr, key: &CStr, value: std::ffi::c_int) {
        // SAFETY: C strings
        unsafe { g_key_file_set_integer(self.0, group.as_ptr(), key.as_ptr(), value) }
    }

    pub fn remove_key(&self, group: &CStr, key: &CStr) {
        // SAFETY: C strings
        unsafe { g_key_file_remove_key(self.0, group.as_ptr(), key.as_ptr(), std::ptr::null_mut()) };
    }

    /// g_key_file_remove_group() (none: nothing)
    pub fn remove_group(&self, group: &CStr) {
        extern "C" {
            fn g_key_file_remove_group(kf: *mut c_void, group: *const c_char, error: *mut *mut c_void) -> Gboolean;
        }
        // SAFETY: a C string
        unsafe { g_key_file_remove_group(self.0, group.as_ptr(), std::ptr::null_mut()) };
    }

    /// Creates the file's folder (0700), then g_key_file_save_to_file()
    ///
    /// # Safety
    /// `error` is NULL or a GError location.
    pub unsafe fn save(&self, path: &CStr, error: *mut *mut c_void) -> Gboolean {
        let dir = g_path_get_dirname(path.as_ptr());
        g_mkdir_with_parents(dir, 0o700);
        g_free(dir.cast());
        g_key_file_save_to_file(self.0, path.as_ptr(), error)
    }

    /// save(), the error of GLib when it fails (None: no detail)
    pub fn save_to(&self, path: &CStr) -> Result<(), Option<::glib::Error>> {
        let mut error: *mut ::glib::ffi::GError = std::ptr::null_mut();
        // SAFETY: a GError location; the error is taken when set
        unsafe {
            if self.save(path, (&mut error as *mut *mut ::glib::ffi::GError).cast()) != 0 {
                return Ok(());
            }
            Err((!error.is_null()).then(|| ::glib::translate::from_glib_full(error)))
        }
    }

    /// g_key_file_load_from_data() of data (cut at a NUL)
    pub fn load_data(&self, data: &[u8], flags: std::ffi::c_int) -> bool {
        extern "C" {
            fn g_key_file_load_from_data(kf: *mut c_void, data: *const c_char, length: usize, flags: std::ffi::c_int,
                                         error: *mut *mut c_void) -> Gboolean;
        }
        let data = until_nul(data);
        // SAFETY: data holds data.len() bytes
        unsafe { g_key_file_load_from_data(self.0, data.as_ptr().cast(), data.len(), flags, std::ptr::null_mut()) != 0 }
    }

    /// g_key_file_get_double(): None when missing or invalid
    pub fn double(&self, group: &CStr, key: &CStr) -> Option<f64> {
        extern "C" {
            fn g_key_file_get_double(kf: *mut c_void, group: *const c_char, key: *const c_char, error: *mut *mut c_void) -> f64;
        }
        let mut err: *mut c_void = std::ptr::null_mut();
        // SAFETY: C strings; the error is freed
        unsafe {
            let v = g_key_file_get_double(self.0, group.as_ptr(), key.as_ptr(), &mut err);
            if err.is_null() {
                Some(v)
            } else {
                g_error_free(err);
                None
            }
        }
    }

    /// g_key_file_set_value(): the value as it is, not escaped
    pub fn set_value(&self, group: &CStr, key: &CStr, value: &CStr) {
        extern "C" {
            fn g_key_file_set_value(kf: *mut c_void, group: *const c_char, key: *const c_char, value: *const c_char);
        }
        // SAFETY: C strings
        unsafe { g_key_file_set_value(self.0, group.as_ptr(), key.as_ptr(), value.as_ptr()) }
    }

    /// g_key_file_get_groups(): the names of the groups, in order
    pub fn groups(&self) -> Vec<Vec<u8>> {
        extern "C" {
            fn g_key_file_get_groups(kf: *mut c_void, length: *mut usize) -> *mut *mut c_char;
        }
        // SAFETY: the vector is copied, then freed
        unsafe {
            let v = g_key_file_get_groups(self.0, std::ptr::null_mut());
            let items = strv_items(v);
            g_strfreev_notify(v.cast());
            items
        }
    }

    /// g_key_file_has_group()
    pub fn has_group(&self, group: &CStr) -> bool {
        extern "C" {
            fn g_key_file_has_group(kf: *mut c_void, group: *const c_char) -> Gboolean;
        }
        // SAFETY: a C string
        unsafe { g_key_file_has_group(self.0, group.as_ptr()) != 0 }
    }
}

impl Default for KeyFile {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for KeyFile {
    fn drop(&mut self) {
        // SAFETY: owned
        unsafe { g_key_file_free(self.0) }
    }
}

/// The strings of a NULL-terminated vector (NULL: none)
///
/// # Safety
/// `v` is NULL or a NULL-terminated vector of C strings.
pub unsafe fn strv_items(v: *const *mut c_char) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let mut p = v;
    while !p.is_null() && !(*p).is_null() {
        out.push(cstr(*p).unwrap_or_default().to_vec());
        p = p.add(1);
    }
    out
}

/// GMarkupParser: the callbacks of a GMarkup parse
#[repr(C)]
pub struct GMarkupParser {
    pub start_element: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut *const c_char, *mut *const c_char, *mut c_void, *mut *mut c_void)>,
    pub end_element: Option<unsafe extern "C" fn(*mut c_void, *const c_char, *mut c_void, *mut *mut c_void)>,
    pub text: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize, *mut c_void, *mut *mut c_void)>,
    pub passthrough: Option<unsafe extern "C" fn(*mut c_void, *const c_char, usize, *mut c_void, *mut *mut c_void)>,
    pub error: Option<unsafe extern "C" fn(*mut c_void, *mut c_void, *mut c_void)>,
}

impl GMarkupParser {
    /// No callback
    pub const NONE: GMarkupParser = GMarkupParser { start_element: None, end_element: None, text: None, passthrough: None, error: None };
}

extern "C" {
    pub fn g_markup_parse_context_new(parser: *const GMarkupParser, flags: std::ffi::c_int, data: *mut c_void, destroy: *mut c_void) -> *mut c_void;
    pub fn g_markup_parse_context_parse(ctx: *mut c_void, text: *const c_char, len: isize, error: *mut *mut c_void) -> Gboolean;
    pub fn g_markup_parse_context_end_parse(ctx: *mut c_void, error: *mut *mut c_void) -> Gboolean;
    pub fn g_markup_parse_context_free(ctx: *mut c_void);
}

/// The head of a GError (domain, code, message)
#[repr(C)]
pub struct GErrorHead {
    pub domain: u32,
    pub code: std::ffi::c_int,
    pub message: *mut c_char,
}

/// (gint64)d as x86-64 converts it: INT64_MIN when out of range or NaN
/// (Rust's `as` saturates instead)
pub fn c_i64_of(d: f64) -> i64 {
    if (-9223372036854775808.0..9223372036854775808.0).contains(&d) {
        d as i64
    } else {
        i64::MIN
    }
}

extern "C" {
    fn g_regex_new(pattern: *const c_char, compile: std::ffi::c_int, matching: std::ffi::c_int, error: *mut *mut c_void) -> *mut c_void;
    fn g_regex_unref(regex: *mut c_void);
    fn g_regex_match(regex: *const c_void, string: *const c_char, match_options: std::ffi::c_int, match_info: *mut *mut c_void) -> Gboolean;
    fn g_regex_get_string_number(regex: *const c_void, name: *const c_char) -> std::ffi::c_int;
    fn g_match_info_fetch(match_info: *const c_void, match_num: std::ffi::c_int) -> *mut c_char;
    fn g_match_info_fetch_named(match_info: *const c_void, name: *const c_char) -> *mut c_char;
    fn g_match_info_free(match_info: *mut c_void);
    fn g_regex_escape_string(string: *const c_char, length: std::ffi::c_int) -> *mut c_char;
    fn g_regex_match_full(regex: *const c_void, string: *const c_char, len: isize, start: std::ffi::c_int,
                          options: std::ffi::c_int, info: *mut *mut c_void, error: *mut *mut c_void) -> Gboolean;
    fn g_match_info_matches(info: *const c_void) -> Gboolean;
    fn g_match_info_fetch_pos(info: *const c_void, n: std::ffi::c_int, start: *mut std::ffi::c_int,
                              end: *mut std::ffi::c_int) -> Gboolean;
    fn g_match_info_next(info: *mut c_void, error: *mut *mut c_void) -> Gboolean;
}

/// g_regex_escape_string() of text (up to a NUL)
pub fn regex_escape(text: &[u8]) -> Vec<u8> {
    let t = cstring(text);
    // SAFETY: a C string; GLib returns a new string
    unsafe { take(g_regex_escape_string(t.as_ptr(), -1)) }.unwrap_or_default()
}

/// GRegexCompileFlags G_REGEX_OPTIMIZE
pub const REGEX_OPTIMIZE: std::ffi::c_int = gtk4::glib::ffi::G_REGEX_OPTIMIZE as std::ffi::c_int;

/// A GRegex (PCRE2, as the C code matched)
pub struct Regex(*mut c_void);

impl Regex {
    /// g_regex_new(), None when the pattern does not compile
    pub fn new(pattern: &[u8], flags: std::ffi::c_int) -> Option<Regex> {
        let p = cstring(pattern);
        // SAFETY: a C string; GLib returns a new regex or NULL
        let re = unsafe { g_regex_new(p.as_ptr(), flags, 0, std::ptr::null_mut()) };
        (!re.is_null()).then(|| Regex(re))
    }

    /// g_regex_new(), Err(GLib's message) when the pattern does not compile
    pub fn compile(pattern: &[u8], flags: std::ffi::c_int) -> Result<Regex, Vec<u8>> {
        let p = cstring(pattern);
        let mut err: *mut gtk4::glib::ffi::GError = std::ptr::null_mut();
        // SAFETY: a C string; GLib returns a new regex, or NULL and a new error
        let re = unsafe { g_regex_new(p.as_ptr(), flags, 0, (&raw mut err).cast()) };
        if !re.is_null() {
            return Ok(Regex(re));
        }
        if err.is_null() {
            return Err(Vec::new());
        }
        // SAFETY: the error GLib set, ours
        let err: gtk4::glib::Error = unsafe { gtk4::glib::translate::from_glib_full(err) };
        Err(err.message().as_bytes().to_vec())
    }

    /// The number of the named group, -1 when there is none
    pub fn string_number(&self, name: &CStr) -> std::ffi::c_int {
        // SAFETY: a regex and a C string
        unsafe { g_regex_get_string_number(self.0, name.as_ptr()) }
    }

    /// The match of text, None when it does not match
    pub fn find<'a>(&self, text: &'a CStr) -> Option<RegexMatch<'a>> {
        let mut mi = std::ptr::null_mut();
        // SAFETY: the match info points into text, which outlives it
        unsafe {
            if g_regex_match(self.0, text.as_ptr(), 0, &mut mi) != 0 {
                Some(RegexMatch(mi, std::marker::PhantomData))
            } else {
                g_match_info_free(mi);
                None
            }
        }
    }
}

impl Regex {
    /// Each non-empty match of the whole of text (NUL bytes included), its
    /// start and end handed to f until f returns false; Err when matching
    /// failed part way (the matches after that point are lost)
    pub fn each_match(&self, text: &[u8], mut f: impl FnMut(usize, usize) -> bool) -> Result<(), ()> {
        let mut info: *mut c_void = std::ptr::null_mut();
        let mut err: *mut c_void = std::ptr::null_mut();
        // SAFETY: text holds len bytes, kept while info lives; the error,
        // if set, is ours
        unsafe {
            // An empty slice's pointer is dangling: GLib reads the string
            let ptr = if text.is_empty() { c"".as_ptr() } else { text.as_ptr().cast() };
            g_regex_match_full(self.0, ptr, text.len() as isize, 0, 0, &mut info, &mut err);
            while err.is_null() && g_match_info_matches(info) != 0 {
                let (mut s, mut e) = (0, 0);
                if g_match_info_fetch_pos(info, 0, &mut s, &mut e) != 0 && e > s && !f(s as usize, e as usize) {
                    break;
                }
                if g_match_info_next(info, &mut err) == 0 {
                    break;
                }
            }
            g_match_info_free(info);
            if !err.is_null() {
                g_error_free(err);
                return Err(());
            }
        }
        Ok(())
    }
}

impl Drop for Regex {
    fn drop(&mut self) {
        // SAFETY: the regex is ours
        unsafe { g_regex_unref(self.0) }
    }
}

/// A GMatchInfo, over the text matched
pub struct RegexMatch<'a>(*mut c_void, std::marker::PhantomData<&'a CStr>);

impl RegexMatch<'_> {
    /// g_match_info_fetch(): None when n is no group ("" for a group that
    /// took no part)
    pub fn fetch(&self, n: std::ffi::c_int) -> Option<Vec<u8>> {
        // SAFETY: a match info; GLib returns a new string or NULL
        unsafe { take(g_match_info_fetch(self.0, n)) }
    }

    /// g_match_info_fetch_named()
    pub fn fetch_named(&self, name: &CStr) -> Option<Vec<u8>> {
        // SAFETY: a match info and a C string
        unsafe { take(g_match_info_fetch_named(self.0, name.as_ptr())) }
    }
}

impl Drop for RegexMatch<'_> {
    fn drop(&mut self) {
        // SAFETY: the match info is ours
        unsafe { g_match_info_free(self.0) }
    }
}

/// (gint)d as x86-64 converts it: INT_MIN when out of range or NaN
pub fn c_int_of(d: f64) -> std::ffi::c_int {
    if d > -2147483649.0 && d < 2147483648.0 {
        d as std::ffi::c_int
    } else {
        std::ffi::c_int::MIN
    }
}

/// g_strdup_printf() of a format taking one string then zero to two
/// unsigned ints (a translated format may reorder them: "%2$u ... %1$s")
pub fn printf_su(format: &std::ffi::CStr, s: &[u8], args: &[u32]) -> Vec<u8> {
    let s = cstring(s);
    // SAFETY: the format takes a string and args.len() unsigned ints; the
    // result is copied then freed
    unsafe {
        let p = match *args {
            [a] => g_strdup_printf(format.as_ptr(), s.as_ptr(), a),
            [a, b] => g_strdup_printf(format.as_ptr(), s.as_ptr(), a, b),
            _ => g_strdup_printf(format.as_ptr(), s.as_ptr()),
        };
        take(p).unwrap_or_default()
    }
}

/// g_strdup_printf() of a format taking one to five strings (a
/// translated format may reorder them: "%2$s ... %1$s")
pub fn printf_strs(format: &std::ffi::CStr, args: &[&[u8]]) -> Vec<u8> {
    let c: Vec<_> = args.iter().map(|a| cstring(a)).collect();
    // SAFETY: the format takes c.len() strings; the result is copied then
    // freed
    unsafe {
        let p = match c.as_slice() {
            [a] => g_strdup_printf(format.as_ptr(), a.as_ptr()),
            [a, b] => g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr()),
            [a, b, d] => g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr(), d.as_ptr()),
            [a, b, d, e] => g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr(), d.as_ptr(), e.as_ptr()),
            [a, b, d, e, g] => g_strdup_printf(format.as_ptr(), a.as_ptr(), b.as_ptr(), d.as_ptr(), e.as_ptr(), g.as_ptr()),
            _ => g_strdup_printf(format.as_ptr()),
        };
        take(p).unwrap_or_default()
    }
}

/// g_format_size(): "1.2 MB"
pub fn format_size(size: u64) -> Vec<u8> {
    extern "C" {
        fn g_format_size(size: u64) -> *mut c_char;
    }
    // SAFETY: GLib returns a new string
    unsafe { take(g_format_size(size)) }.unwrap_or_default()
}

/// A Unix time as local time in a g_date_time_format() format; None when
/// out of range
pub fn format_local_time(unix: i64, format: &std::ffi::CStr) -> Option<Vec<u8>> {
    extern "C" {
        fn g_date_time_format(datetime: *mut GDateTime, format: *const c_char) -> *mut c_char;
    }
    // SAFETY: the date is checked, formatted then freed
    unsafe {
        let dt = g_date_time_new_from_unix_local(unix);
        if dt.is_null() {
            return None;
        }
        let text = take(g_date_time_format(dt, format.as_ptr()));
        g_date_time_unref(dt);
        text
    }
}

/// g_strdup_printf() of a format taking one to three doubles (the
/// locale's decimal separator)
pub fn printf_f(format: &std::ffi::CStr, args: &[f64]) -> Vec<u8> {
    // SAFETY: the format takes args.len() doubles; the result is copied
    // then freed
    unsafe {
        let p = match *args {
            [a] => g_strdup_printf(format.as_ptr(), a),
            [a, b] => g_strdup_printf(format.as_ptr(), a, b),
            [a, b, c] => g_strdup_printf(format.as_ptr(), a, b, c),
            _ => g_strdup_printf(format.as_ptr()),
        };
        take(p).unwrap_or_default()
    }
}

/// An argument of printf()
#[derive(Clone, Copy, Debug)]
pub enum Arg<'a> {
    /// %s (up to a NUL byte)
    S(&'a [u8]),
    /// %u, %x, %X (guint)
    U(u32),
    /// %d (gint)
    D(i32),
    /// %ld (glong)
    L(std::ffi::c_long),
    /// %f, %g (double, the locale's decimal separator)
    F(f64),
}

/// An argument as passed to C
enum CArg {
    S(std::ffi::CString),
    U(std::ffi::c_uint),
    D(std::ffi::c_int),
    L(std::ffi::c_long),
    F(f64),
}

/// g_strdup_printf() of `f` and up to four arguments of any of the types
/// of CArg, the call written for each combination of types
macro_rules! printf_call {
    ($f:expr; [$($pre:expr),*]; []) => {
        g_strdup_printf($f $(, $pre)*)
    };
    ($f:expr; [$($pre:expr),*]; [$x:expr $(, $rest:expr)*]) => {
        match $x {
            CArg::S(v) => printf_call!($f; [$($pre,)* v.as_ptr()]; [$($rest),*]),
            CArg::U(v) => printf_call!($f; [$($pre,)* *v]; [$($rest),*]),
            CArg::D(v) => printf_call!($f; [$($pre,)* *v]; [$($rest),*]),
            CArg::L(v) => printf_call!($f; [$($pre,)* *v]; [$($rest),*]),
            CArg::F(v) => printf_call!($f; [$($pre,)* *v]; [$($rest),*]),
        }
    };
}

/// g_strdup_printf() of a format and up to four arguments (a translated
/// format may reorder them: "%2$s ... %1$u"); the arguments must be those
/// the format takes, in type and number
pub fn printf(format: &std::ffi::CStr, args: &[Arg]) -> Vec<u8> {
    let c: Vec<CArg> = args
        .iter()
        .map(|a| match *a {
            Arg::S(s) => CArg::S(cstring(s)),
            Arg::U(v) => CArg::U(v),
            Arg::D(v) => CArg::D(v),
            Arg::L(v) => CArg::L(v),
            Arg::F(v) => CArg::F(v),
        })
        .collect();
    let f = format.as_ptr();
    // SAFETY: the format takes these arguments (the caller's word); the
    // result is copied then freed
    unsafe {
        let p = match c.as_slice() {
            [] => printf_call!(f; []; []),
            [a] => printf_call!(f; []; [a]),
            [a, b] => printf_call!(f; []; [a, b]),
            [a, b, d] => printf_call!(f; []; [a, b, d]),
            [a, b, d, e] => printf_call!(f; []; [a, b, d, e]),
            _ => return Vec::new(),
        };
        take(p).unwrap_or_default()
    }
}

/// g_strdup_printf() of a format taking one string
pub fn printf_s(format: &std::ffi::CStr, s: &[u8]) -> Vec<u8> {
    let s = cstring(s);
    // SAFETY: a format taking one string; the result is copied then freed
    unsafe { take(g_strdup_printf(format.as_ptr(), s.as_ptr())).unwrap_or_default() }
}

// --- Text helpers of the office parsers ---

/// g_markup_escape_text() of text, as C reads the result (up to a NUL)
pub fn markup_escape(text: &[u8]) -> Vec<u8> {
    extern "C" {
        fn g_markup_escape_text(text: *const c_char, len: isize) -> *mut c_char;
    }
    // SAFETY: text holds text.len() bytes; GLib returns a new string
    unsafe { take(g_markup_escape_text(text.as_ptr().cast(), text.len() as isize)) }.unwrap_or_default()
}

/// g_base64_encode() of data
pub fn base64_encode(data: &[u8]) -> Vec<u8> {
    extern "C" {
        fn g_base64_encode(data: *const u8, len: usize) -> *mut c_char;
    }
    // SAFETY: data holds data.len() bytes; GLib returns a new string
    unsafe { take(g_base64_encode(data.as_ptr(), data.len())) }.unwrap_or_default()
}

/// g_unichar_to_utf8() of any value (up to 6 bytes, as GLib writes them)
pub fn unichar_to_utf8(c: u32) -> Vec<u8> {
    extern "C" {
        fn g_unichar_to_utf8(c: u32, out: *mut c_char) -> std::ffi::c_int;
    }
    let mut buf = [0 as c_char; 8];
    // SAFETY: buf holds the 6 bytes at most of a character
    let n = unsafe { g_unichar_to_utf8(c, buf.as_mut_ptr()) } as usize;
    buf[..n].iter().map(|&b| b as u8).collect()
}

/// g_convert() of text from a charset to another, as C reads the result
/// (up to a NUL); None when it fails
pub fn convert(text: &[u8], to: &CStr, from: &CStr) -> Option<Vec<u8>> {
    // SAFETY: text holds text.len() bytes, C strings for the charsets; the
    // result is a new string
    unsafe { take(g_convert(text.as_ptr().cast(), text.len() as isize, to.as_ptr(), from.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())) }
}

/// g_utf16_to_utf8() of UTF-16 units, as C reads the result (up to a
/// NUL); None when they are not valid UTF-16
pub fn utf16_to_utf8(units: &[u16]) -> Option<Vec<u8>> {
    // SAFETY: units.len() units; GLib returns a new string or NULL
    unsafe { take(g_utf16_to_utf8(units.as_ptr(), units.len() as std::ffi::c_long, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut())) }
}

/// A GIOError of a code and a message (lossy UTF-8)
pub fn io_error(code: ::gio::IOErrorEnum, message: &[u8]) -> ::glib::Error {
    ::glib::Error::new(code, &String::from_utf8_lossy(message))
}

/// Stores an error in a GError location (NULL: dropped; set already: kept,
/// as g_set_error() keeps it)
///
/// # Safety
/// `location` is NULL or points to a GError* (NULL or an error).
pub unsafe fn set_gerror(location: *mut *mut c_void, error: ::glib::Error) {
    use ::glib::translate::IntoGlibPtr;
    if !location.is_null() && (*location).is_null() {
        let e: *mut ::glib::ffi::GError = error.into_glib_ptr();
        *location = e.cast();
    }
}

/// A file mapped in memory, read-only (g_mapped_file_new()), as bytes
pub fn map_file(path: &CStr) -> Result<::glib::Bytes, ::glib::Error> {
    use ::glib::translate::from_glib_full;
    extern "C" {
        fn g_mapped_file_new(filename: *const c_char, writable: Gboolean, error: *mut *mut c_void) -> *mut c_void;
        fn g_mapped_file_get_bytes(file: *mut c_void) -> *mut ::glib::ffi::GBytes;
        fn g_mapped_file_unref(file: *mut c_void);
    }
    let mut error: *mut c_void = std::ptr::null_mut();
    // SAFETY: a C string; the map is unreffed once its GBytes holds it
    unsafe {
        let map = g_mapped_file_new(path.as_ptr(), FALSE, &mut error);
        if map.is_null() {
            return Err(from_glib_full(error.cast::<::glib::ffi::GError>()));
        }
        let bytes = g_mapped_file_get_bytes(map);
        g_mapped_file_unref(map);
        Ok(from_glib_full(bytes))
    }
}

/// A new GBytes of data with a NUL after it, not counted (as C strings
/// read it)
pub fn bytes_new_nul(data: &[u8]) -> *mut c_void {
    extern "C" {
        fn g_bytes_new_from_bytes(bytes: *mut c_void, offset: usize, length: usize) -> *mut c_void;
        fn g_bytes_unref(bytes: *mut c_void);
    }
    let whole = bytes_new(&[data, b"\0"].concat());
    // SAFETY: whole holds data.len() + 1 bytes
    unsafe {
        let bytes = g_bytes_new_from_bytes(whole, 0, data.len());
        g_bytes_unref(whole);
        bytes
    }
}

// --- A safe GMarkup parse ---

/// What a markup handler asks after an element
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MarkupFlow {
    /// Go on parsing
    Go,
    /// Stop here: the parse ends without an error
    Stop,
}

/// The callbacks of a GMarkup parse (names as written: "w:p")
pub trait MarkupHandler {
    /// An element starts, with its (name, value) attributes
    fn start(&mut self, _name: &[u8], _attrs: &[(&[u8], &[u8])]) -> MarkupFlow {
        MarkupFlow::Go
    }
    /// An element ends
    fn end(&mut self, _name: &[u8]) -> MarkupFlow {
        MarkupFlow::Go
    }
    /// Text inside `element` (the innermost open one, "" at the top)
    fn text(&mut self, _text: &[u8], _element: &[u8]) -> MarkupFlow {
        MarkupFlow::Go
    }
}

/// The handler of a parse, behind a thin pointer
struct MarkupData<'a> {
    handler: &'a mut dyn MarkupHandler,
}

fn markup_stop_quark() -> u32 {
    extern "C" {
        fn g_quark_from_static_string(s: *const c_char) -> u32;
    }
    // SAFETY: a static string
    unsafe { g_quark_from_static_string(c"lookin-markup-stop".as_ptr()) }
}

/// # Safety
/// `error` is a GError location of GMarkup.
unsafe fn markup_stop(flow: MarkupFlow, error: *mut *mut c_void) {
    extern "C" {
        fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: std::ffi::c_int, message: *const c_char);
    }
    if flow == MarkupFlow::Stop {
        g_set_error_literal(error, markup_stop_quark(), 0, c"stop".as_ptr());
    }
}

unsafe extern "C" fn markup_start(_: *mut c_void, name: *const c_char, names: *mut *const c_char, values: *mut *const c_char, data: *mut c_void, error: *mut *mut c_void) {
    // SAFETY: GMarkup gives a C string, NULL-ended arrays of as many C
    // strings, and the MarkupData of markup_parse()
    let mut attrs = Vec::new();
    let mut i = 0;
    while !(*names.add(i)).is_null() {
        attrs.push((CStr::from_ptr(*names.add(i)).to_bytes(), CStr::from_ptr(*values.add(i)).to_bytes()));
        i += 1;
    }
    let d = &mut *data.cast::<MarkupData>();
    markup_stop(d.handler.start(CStr::from_ptr(name).to_bytes(), &attrs), error);
}

unsafe extern "C" fn markup_end(_: *mut c_void, name: *const c_char, data: *mut c_void, error: *mut *mut c_void) {
    // SAFETY: as markup_start()
    let d = &mut *data.cast::<MarkupData>();
    markup_stop(d.handler.end(CStr::from_ptr(name).to_bytes()), error);
}

unsafe extern "C" fn markup_text(ctx: *mut c_void, text: *const c_char, len: usize, data: *mut c_void, error: *mut *mut c_void) {
    extern "C" {
        fn g_markup_parse_context_get_element(ctx: *mut c_void) -> *const c_char;
    }
    // SAFETY: GMarkup gives len bytes of text and its context; the
    // MarkupData of markup_parse()
    let text = if len == 0 { &[][..] } else { std::slice::from_raw_parts(text.cast::<u8>(), len) };
    let element = cstr(g_markup_parse_context_get_element(ctx)).unwrap_or_default();
    let d = &mut *data.cast::<MarkupData>();
    markup_stop(d.handler.text(text, element), error);
}

static MARKUP_PARSER: GMarkupParser = GMarkupParser { start_element: Some(markup_start), end_element: Some(markup_end), text: Some(markup_text), ..GMarkupParser::NONE };

/// Parses markup (GMarkupParseFlags in flags) through a handler: Ok(true)
/// when it went to the end, Ok(false) when the handler stopped it
pub fn markup_parse(xml: &[u8], flags: std::ffi::c_int, handler: &mut dyn MarkupHandler) -> Result<bool, ::glib::Error> {
    use ::glib::translate::from_glib_full;
    let mut data = MarkupData { handler };
    let mut err: *mut c_void = std::ptr::null_mut();
    // SAFETY: the parser's callbacks take the MarkupData given, alive for
    // the parse; xml holds xml.len() bytes; the error is ours
    unsafe {
        let ctx = g_markup_parse_context_new(&MARKUP_PARSER, flags, (&mut data as *mut MarkupData).cast(), std::ptr::null_mut());
        let ok = g_markup_parse_context_parse(ctx, xml.as_ptr().cast(), xml.len() as isize, &mut err) != 0 && g_markup_parse_context_end_parse(ctx, &mut err) != 0;
        g_markup_parse_context_free(ctx);
        if ok {
            return Ok(true);
        }
        let err: ::glib::Error = from_glib_full(err.cast::<::glib::ffi::GError>());
        if ::glib::translate::IntoGlib::into_glib(err.domain()) == markup_stop_quark() {
            return Ok(false);
        }
        Err(err)
    }
}

// --- GDate (the Org timestamps) ---

extern "C" {
    fn g_date_new() -> *mut c_void;
    fn g_date_free(d: *mut c_void);
    fn g_date_set_dmy(d: *mut c_void, day: u8, month: std::ffi::c_int, year: u16);
    fn g_date_valid_dmy(day: u8, month: std::ffi::c_int, year: u16) -> Gboolean;
    fn g_date_get_year(d: *const c_void) -> u16;
    fn g_date_get_month(d: *const c_void) -> std::ffi::c_int;
    fn g_date_get_day(d: *const c_void) -> u8;
    fn g_date_get_julian(d: *const c_void) -> u32;
    fn g_date_get_weekday(d: *const c_void) -> std::ffi::c_int;
    fn g_date_add_days(d: *mut c_void, n: u32);
    fn g_date_subtract_days(d: *mut c_void, n: u32);
    fn g_date_add_months(d: *mut c_void, n: u32);
    fn g_date_subtract_months(d: *mut c_void, n: u32);
}

/// A GDate of GLib (its calendar rules and checks), freed when dropped
pub struct GDate(*mut c_void);

impl GDate {
    /// g_date_set_dmy() on a new GDate (invalid values leave it invalid)
    pub fn new_dmy(day: u8, month: std::ffi::c_int, year: u16) -> GDate {
        // SAFETY: a new GDate, set from plain values
        unsafe {
            let d = g_date_new();
            g_date_set_dmy(d, day, month, year);
            GDate(d)
        }
    }

    /// g_date_valid_dmy()
    pub fn valid_dmy(day: u8, month: std::ffi::c_int, year: u16) -> bool {
        // SAFETY: plain values
        unsafe { g_date_valid_dmy(day, month, year) != 0 }
    }

    /// (year, month, day)
    pub fn dmy(&self) -> (u16, std::ffi::c_int, u8) {
        // SAFETY: self.0 is a GDate
        unsafe { (g_date_get_year(self.0), g_date_get_month(self.0), g_date_get_day(self.0)) }
    }

    pub fn julian(&self) -> u32 {
        // SAFETY: self.0 is a GDate
        unsafe { g_date_get_julian(self.0) }
    }

    /// 1 (Monday) to 7, 0 for an invalid date
    pub fn weekday(&self) -> std::ffi::c_int {
        // SAFETY: self.0 is a GDate
        unsafe { g_date_get_weekday(self.0) }
    }

    pub fn add_days(&mut self, n: u32) {
        // SAFETY: self.0 is a GDate
        unsafe { g_date_add_days(self.0, n) }
    }

    pub fn subtract_days(&mut self, n: u32) {
        // SAFETY: self.0 is a GDate
        unsafe { g_date_subtract_days(self.0, n) }
    }

    pub fn add_months(&mut self, n: u32) {
        // SAFETY: self.0 is a GDate
        unsafe { g_date_add_months(self.0, n) }
    }

    pub fn subtract_months(&mut self, n: u32) {
        // SAFETY: self.0 is a GDate
        unsafe { g_date_subtract_months(self.0, n) }
    }
}

impl Drop for GDate {
    fn drop(&mut self) {
        // SAFETY: a GDate of g_date_new()
        unsafe { g_date_free(self.0) }
    }
}

// --- File names of the Markdown parser ---

/// g_filename_from_uri() of uri (cut at a NUL); None when it is no file: URI
pub fn filename_from_uri(uri: &[u8]) -> Option<Vec<u8>> {
    extern "C" {
        fn g_filename_from_uri(uri: *const c_char, hostname: *mut *mut c_char, error: *mut *mut c_void) -> *mut c_char;
    }
    let c = cstring(uri);
    // SAFETY: a C string; GLib returns a new string or NULL
    unsafe { take(g_filename_from_uri(c.as_ptr(), std::ptr::null_mut(), std::ptr::null_mut())) }
}

/// g_path_is_absolute() of path (cut at a NUL)
pub fn path_is_absolute(path: &[u8]) -> bool {
    extern "C" {
        fn g_path_is_absolute(path: *const c_char) -> Gboolean;
    }
    let c = cstring(path);
    // SAFETY: a C string
    unsafe { g_path_is_absolute(c.as_ptr()) != 0 }
}

/// g_build_filename() of two parts (each cut at a NUL)
pub fn build_filename(dir: &[u8], name: &[u8]) -> Vec<u8> {
    extern "C" {
        fn g_build_filename(first: *const c_char, ...) -> *mut c_char;
    }
    let (d, n) = (cstring(dir), cstring(name));
    // SAFETY: C strings ended by NULL; GLib returns a new string
    unsafe { take(g_build_filename(d.as_ptr(), n.as_ptr(), std::ptr::null::<c_char>())) }.unwrap_or_default()
}

/// g_file_test() of a path (cut at a NUL)
pub fn file_test(path: &[u8], test: std::ffi::c_int) -> bool {
    let p = cstring(path);
    // SAFETY: a C string
    unsafe { gtk4::glib::ffi::g_file_test(p.as_ptr(), test as gtk4::glib::ffi::GFileTest) != 0 }
}

/// g_strerror() of an errno value
pub fn strerror(code: std::ffi::c_int) -> Vec<u8> {
    extern "C" {
        fn g_strerror(errnum: std::ffi::c_int) -> *const c_char;
    }
    // SAFETY: GLib returns a string it keeps
    unsafe { cstr(g_strerror(code)).unwrap_or_default().to_vec() }
}

/// g_uri_unescape_string() of s (cut at a NUL); None when an escape is
/// invalid or gives a NUL
pub fn uri_unescape(s: &[u8]) -> Option<Vec<u8>> {
    extern "C" {
        fn g_uri_unescape_string(s: *const c_char, illegal: *const c_char) -> *mut c_char;
    }
    let c = cstring(s);
    // SAFETY: a C string; GLib returns a new string or NULL
    unsafe { take(g_uri_unescape_string(c.as_ptr(), std::ptr::null())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printf_types_and_order() {
        assert_eq!(printf(c"%s-%u-%d", &[Arg::S(b"a"), Arg::U(7), Arg::D(-2)]), b"a-7--2");
        assert_eq!(printf(c"%2$s %1$u", &[Arg::U(3), Arg::S(b"x")]), b"x 3");
        assert_eq!(printf(c"%ld %.1f", &[Arg::L(-40), Arg::F(0.25)]).len(), 7);
        assert_eq!(printf(c"%s", &[Arg::S(b"cut\0here")]), b"cut");
        assert_eq!(printf(c"plain", &[]), b"plain");
    }

    #[test]
    fn strcompress_escapes() {
        assert_eq!(strcompress(br#"a\nb\t\"c\" \\ \303\251 \1x \0012 \q"#), b"a\nb\t\"c\" \\ \xc3\xa9 \x01x \x012 q");
        assert_eq!(strcompress(br"\b\f\r\v"), b"\x08\x0c\r\x0b");
        assert_eq!(strcompress(b"cut\\"), b"cut");
        assert_eq!(strcompress(b""), b"");
    }
}

/// g_utf8_substring() of a C string (text up to a NUL): the characters
/// start..end, as GLib counts them
pub fn utf8_substring(text: &[u8], start: usize, end: usize) -> Vec<u8> {
    extern "C" {
        fn g_utf8_substring(s: *const c_char, start: std::ffi::c_long, end: std::ffi::c_long) -> *mut c_char;
    }
    let text = cstring(text);
    // SAFETY: a C string; GLib returns a new string
    unsafe { take(g_utf8_substring(text.as_ptr(), start as std::ffi::c_long, end as std::ffi::c_long)).unwrap_or_default() }
}

/// sscanf() of a format made of "%<width>d" conversions only (as
/// "%4d%2d%2d"): the numbers read, as many as converted. Text past a NUL
/// is not read.
pub fn scan_ints(text: &[u8], widths: &[usize]) -> Vec<i32> {
    let text = until_nul(text);
    let mut pos = 0;
    let mut values = Vec::new();
    for &width in widths {
        while pos < text.len() && c_isspace(text[pos]) {
            pos += 1;
        }
        let end = (pos + width).min(text.len());
        let mut p = pos;
        let negative = p < end && text[p] == b'-';
        if p < end && matches!(text[p], b'-' | b'+') {
            p += 1;
        }
        let digits = p;
        let mut value: i32 = 0;
        while p < end && text[p].is_ascii_digit() {
            value = value.wrapping_mul(10).wrapping_add((text[p] - b'0') as i32);
            p += 1;
        }
        if p == digits {
            break;
        }
        values.push(if negative { value.wrapping_neg() } else { value });
        pos = p;
    }
    values
}

/// g_base64_decode() of text (up to a NUL): the characters outside the
/// alphabet skipped, '=' ending a group
pub fn base64_decode(text: &[u8]) -> Vec<u8> {
    fn rank(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a') as u32 + 26,
            b'0'..=b'9' => (c - b'0') as u32 + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => 0,
            _ => return None,
        })
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3 + 3);
    let (mut v, mut i, mut last) = (0u32, 0, [0u8; 2]);
    for &c in until_nul(text) {
        let Some(r) = rank(c) else { continue };
        last = [c, last[0]];
        v = (v << 6) | r;
        i += 1;
        if i == 4 {
            out.push((v >> 16) as u8);
            if last[1] != b'=' {
                out.push((v >> 8) as u8);
            }
            if last[0] != b'=' {
                out.push(v as u8);
            }
            i = 0;
        }
    }
    out
}

/// g_utf8_strup() of UTF-8 text (as the locale writes capitals)
pub fn utf8_strup(text: &[u8]) -> Vec<u8> {
    // SAFETY: text holds text.len() bytes; the result is a new string
    unsafe { take(g_utf8_strup(text.as_ptr().cast(), text.len() as isize)) }.unwrap_or_default()
}

/// g_unichar_iswide(): a character two columns wide
pub fn unichar_iswide(c: u32) -> bool {
    // SAFETY: a plain call
    unsafe { ::glib::ffi::g_unichar_iswide(c) != 0 }
}

/// g_unichar_iszerowidth(): a character with no width
pub fn unichar_iszerowidth(c: u32) -> bool {
    // SAFETY: a plain call
    unsafe { ::glib::ffi::g_unichar_iszerowidth(c) != 0 }
}

/// g_unichar_isalnum(): a letter or a digit (the general categories L* and N*)
pub fn unichar_isalnum(c: u32) -> bool {
    // SAFETY: a plain call
    unsafe { ::glib::ffi::g_unichar_isalnum(c) != 0 }
}

/// g_unichar_isspace(): a space, tab, line break...
pub fn unichar_isspace(c: u32) -> bool {
    // SAFETY: a plain call
    unsafe { ::glib::ffi::g_unichar_isspace(c) != 0 }
}

/// g_unichar_tolower()
pub fn unichar_tolower(c: u32) -> u32 {
    // SAFETY: a plain call
    unsafe { ::glib::ffi::g_unichar_tolower(c) }
}

/// g_utf8_get_char_validated() of the start of s (its length the maximum):
/// (gunichar)-1 for an invalid sequence, -2 for an incomplete one
pub fn utf8_get_char_validated(s: &[u8]) -> u32 {
    // SAFETY: s holds s.len() bytes, the most read
    unsafe { ::glib::ffi::g_utf8_get_char_validated(s.as_ptr().cast(), s.len() as isize) }
}

extern "C" {
    fn g_utf8_strup(s: *const c_char, len: isize) -> *mut c_char;
}

/// g_utf8_strdown() of UTF-8 text
pub fn utf8_strdown(text: &[u8]) -> Vec<u8> {
    // SAFETY: text holds text.len() bytes; the result is a new string
    unsafe { take(::glib::ffi::g_utf8_strdown(text.as_ptr().cast(), text.len() as isize)) }.unwrap_or_default()
}

/// String keys with numbers, kept in a GHashTable of g_str_hash() so that
/// they come back in its order (code ported from C picks items by it)
pub struct StrHashOrder(*mut GHashTable);

impl StrHashOrder {
    pub fn new() -> Self {
        // SAFETY: a new table owning its g_strdup() keys
        StrHashOrder(unsafe { g_hash_table_new_full(g_str_hash, g_str_equal, Some(g_free), None) })
    }

    /// Sets the number of a key (g_hash_table_replace())
    pub fn insert(&mut self, key: &[u8], value: usize) {
        // SAFETY: a table of ours; the key copied for it; the value stored
        // as a pointer, + 1 so that it is never NULL
        unsafe { g_hash_table_replace(self.0, strdup(key).cast(), (value + 1) as *mut c_void) };
    }

    /// The number of a key
    pub fn get(&self, key: &[u8]) -> Option<usize> {
        let key = cstring(key);
        // SAFETY: a table of ours and a C string
        let v = unsafe { g_hash_table_lookup(self.0, key.as_ptr().cast()) } as usize;
        v.checked_sub(1)
    }

    /// The numbers in the table's order
    pub fn values(&self) -> Vec<usize> {
        // SAFETY: a table of ours
        unsafe { hash_table_pairs(self.0) }.into_iter().map(|(_, v)| v as usize - 1).collect()
    }

    /// The keys and their numbers in the table's order
    pub fn entries(&self) -> Vec<(Vec<u8>, usize)> {
        // SAFETY: a table of ours: its keys are C strings
        unsafe { hash_table_pairs(self.0).into_iter().map(|(k, v)| (cstr(k.cast()).unwrap_or_default().to_vec(), v as usize - 1)).collect() }
    }

    /// The number of keys
    pub fn len(&self) -> usize {
        // SAFETY: a table of ours
        unsafe { g_hash_table_size(self.0) as usize }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Removes the keys keep refuses, as g_hash_table_iter_remove() while
    /// iterating (no resize meanwhile); the numbers removed
    pub fn retain(&mut self, mut keep: impl FnMut(&[u8], usize) -> bool) -> Vec<usize> {
        extern "C" {
            fn g_hash_table_iter_remove(iter: *mut GHashTableIter);
        }
        let mut removed = Vec::new();
        let mut iter = GHashTableIter::new();
        let (mut k, mut v) = (std::ptr::null_mut(), std::ptr::null_mut());
        // SAFETY: a table of ours, iterated here only; its keys are C strings
        unsafe {
            g_hash_table_iter_init(&mut iter, self.0);
            while g_hash_table_iter_next(&mut iter, &mut k, &mut v) != 0 {
                let n = v as usize - 1;
                if !keep(cstr(k.cast()).unwrap_or_default(), n) {
                    g_hash_table_iter_remove(&mut iter);
                    removed.push(n);
                }
            }
        }
        removed
    }

    /// Removes every key (g_hash_table_remove_all())
    pub fn clear(&mut self) {
        extern "C" {
            fn g_hash_table_remove_all(table: *mut GHashTable);
        }
        // SAFETY: a table of ours
        unsafe { g_hash_table_remove_all(self.0) }
    }
}

// SAFETY: the table is owned by the value alone (no reference handed out)
unsafe impl Send for StrHashOrder {}

impl Default for StrHashOrder {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for StrHashOrder {
    fn drop(&mut self) {
        // SAFETY: the table of ours, destroyed once
        unsafe { g_hash_table_destroy(self.0) }
    }
}

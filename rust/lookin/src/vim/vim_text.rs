//! Helpers of the Vim modules (src/vim/): UTF-8 read the way GLib reads it
//! (g_utf8_get_char(), g_utf8_next_char(): no validation), so that the
//! ports behave as the C did on any text

use gtk4::glib::ffi as glib;

/// The byte at i, NUL past the end (the C strings end with one)
pub fn byte(s: &[u8], i: usize) -> u8 {
    s.get(i).copied().unwrap_or(0)
}

/// g_utf8_skip[]: the length of the sequence a byte starts
pub fn skip(b: u8) -> usize {
    match b {
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        0xf8..=0xfb => 5,
        0xfc..=0xfd => 6,
        _ => 1,
    }
}

/// g_utf8_next_char(): the start of the next character (never past the end)
pub fn next(s: &[u8], i: usize) -> usize {
    (i + skip(byte(s, i))).min(s.len().max(i))
}

/// g_utf8_get_char() at byte i: (gunichar)-1 on a bad sequence, as GLib
pub fn get_char(s: &[u8], i: usize) -> u32 {
    let c = byte(s, i);
    let (len, mask) = if c < 0x80 {
        (1, 0x7f)
    } else if c & 0xe0 == 0xc0 {
        (2, 0x1f)
    } else if c & 0xf0 == 0xe0 {
        (3, 0x0f)
    } else if c & 0xf8 == 0xf0 {
        (4, 0x07)
    } else if c & 0xfc == 0xf8 {
        (5, 0x03)
    } else if c & 0xfe == 0xfc {
        (6, 0x01)
    } else {
        return u32::MAX;
    };
    let mut r = (c & mask) as u32;
    for k in 1..len {
        let b = byte(s, i + k);
        if b & 0xc0 != 0x80 {
            return u32::MAX;
        }
        r = (r << 6) | (b & 0x3f) as u32;
    }
    r
}

/// g_unichar_to_utf8() appended (g_string_append_unichar())
pub fn push_char(out: &mut Vec<u8>, c: u32) {
    let mut buf = [0u8; 8];
    // SAFETY: 6 bytes at most are written
    let n = unsafe { glib::g_unichar_to_utf8(c, buf.as_mut_ptr().cast()) } as usize;
    out.extend_from_slice(&buf[..n]);
}

/// The UTF-8 bytes of c (a gchar buf[8] filled by g_unichar_to_utf8())
pub fn char_bytes(c: u32) -> Vec<u8> {
    let mut v = Vec::new();
    push_char(&mut v, c);
    v
}

/// g_utf8_strlen(s, -1): characters up to the first NUL
pub fn strlen(s: &[u8]) -> usize {
    let mut i = 0;
    let mut n = 0;
    while byte(s, i) != 0 {
        i = next(s, i);
        n += 1;
    }
    n
}

/// g_utf8_find_prev_char(s, s + end): the start of the character before end
pub fn find_prev_char(s: &[u8], end: usize) -> Option<usize> {
    let mut p = end;
    while p > 0 {
        p -= 1;
        if byte(s, p) & 0xc0 != 0x80 {
            return Some(p);
        }
    }
    None
}

/// g_utf8_offset_to_pointer(s, n) for n >= 0, as a byte index
pub fn offset_to_index(s: &[u8], n: usize) -> usize {
    let mut i = 0;
    for _ in 0..n {
        i += skip(byte(s, i));
    }
    i
}

/// g_utf8_pointer_to_offset(s + a, s + b), a <= b
pub fn index_to_offset(s: &[u8], a: usize, b: usize) -> usize {
    let mut i = a;
    let mut n = 0;
    while i < b {
        i += skip(byte(s, i));
        n += 1;
    }
    n
}

/// The bytes of a C string (empty for NULL)
///
/// # Safety
/// `p` is NULL or a NUL-terminated string alive for 'a.
pub unsafe fn bytes<'a>(p: *const std::ffi::c_char) -> &'a [u8] {
    crate::glib::cstr(p).unwrap_or_default()
}

use gtk4::ffi as gtk;
use gtk4::glib::translate::{ToGlibPtr, ToGlibPtrMut};
use gtk4::prelude::*;

/// A text iterator (a gtk4-rs TextIter, copied as C copies it)
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct It(pub gtk4::TextIter);

impl It {
    pub fn zero() -> It {
        // SAFETY: plain data, filled by GTK before use (as the C iterators)
        It(unsafe { std::mem::zeroed() })
    }
    pub fn p(&self) -> *const gtk::GtkTextIter {
        self.0.to_glib_none().0
    }
    pub fn m(&mut self) -> *mut gtk::GtkTextIter {
        self.0.to_glib_none_mut().0
    }
    /// The C value of the iterator
    pub fn raw(&self) -> gtk::GtkTextIter {
        // SAFETY: a valid iterator, copied by value
        unsafe { *self.p() }
    }
    /// The iterator C passed in
    ///
    /// # Safety
    /// `p` is a valid GtkTextIter.
    pub unsafe fn of(p: *const gtk::GtkTextIter) -> It {
        It(*gtk4::TextIter::from_glib_ptr_borrow(p))
    }
    pub fn fwd(&mut self) -> bool {
        self.0.forward_char()
    }
    pub fn back(&mut self) -> bool {
        self.0.backward_char()
    }
    pub fn fwd_line(&mut self) -> bool {
        self.0.forward_line()
    }
    pub fn fwd_to_line_end(&mut self) -> bool {
        self.0.forward_to_line_end()
    }
    pub fn fwd_to_end(&mut self) {
        self.0.forward_to_end()
    }
    pub fn ends_line(&self) -> bool {
        self.0.ends_line()
    }
    pub fn starts_line(&self) -> bool {
        self.0.starts_line()
    }
    pub fn is_end(&self) -> bool {
        self.0.is_end()
    }
    pub fn is_start(&self) -> bool {
        self.0.is_start()
    }
    /// The character (0 at the end, as gtk_text_iter_get_char())
    pub fn ch(&self) -> u32 {
        self.0.char() as u32
    }
    pub fn line(&self) -> i32 {
        self.0.line()
    }
    pub fn off(&self) -> i32 {
        self.0.offset()
    }
    pub fn line_off(&self) -> i32 {
        self.0.line_offset()
    }
    pub fn set_line_off(&mut self, n: i32) {
        self.0.set_line_offset(n)
    }
    pub fn same(&self, o: &It) -> bool {
        self.0 == o.0
    }
    pub fn cmp(&self, o: &It) -> i32 {
        Ord::cmp(&self.0, &o.0) as i32
    }
    pub fn buffer(&self) -> *mut gtk::GtkTextBuffer {
        self.0.buffer().as_ptr()
    }
    /// gtk_text_iter_get_slice(self, to)
    pub fn slice(&self, to: &It) -> Vec<u8> {
        self.0.slice(&to.0).as_bytes().to_vec()
    }
    /// A gtk4-rs copy of the iterator
    pub fn to_iter(&self) -> gtk4::TextIter {
        self.0
    }
    /// The iterator of a gtk4-rs TextIter (copied by value, as C copies it)
    pub fn from_iter(it: &gtk4::TextIter) -> It {
        It(*it)
    }
}

/// The iterator at a character offset of buf
pub fn iter_at_offset(buf: &gtk4::TextBuffer, off: i32) -> It {
    It::from_iter(&buf.iter_at_offset(off))
}

/// A GString of text up to its first NUL (the C strings stop there)
pub fn gstring(text: &[u8]) -> gtk4::glib::GString {
    gtk4::glib::GString::from(String::from_utf8_lossy(crate::glib::until_nul(text)).as_ref())
}

/// g_unichar_isupper()
pub fn unichar_isupper(c: u32) -> bool {
    // SAFETY: a plain Unicode test
    unsafe { glib::g_unichar_isupper(c) != 0 }
}

/// g_unichar_isalpha()
pub fn unichar_isalpha(c: u32) -> bool {
    // SAFETY: a plain Unicode test
    unsafe { glib::g_unichar_isalpha(c) != 0 }
}

/// g_unichar_isalnum()
pub fn unichar_isalnum(c: u32) -> bool {
    // SAFETY: a plain Unicode test
    unsafe { glib::g_unichar_isalnum(c) != 0 }
}

/// g_unichar_isspace()
pub fn unichar_isspace(c: u32) -> bool {
    // SAFETY: a plain Unicode test
    unsafe { glib::g_unichar_isspace(c) != 0 }
}

/// g_unichar_islower()
pub fn unichar_islower(c: u32) -> bool {
    // SAFETY: a plain Unicode test
    unsafe { glib::g_unichar_islower(c) != 0 }
}

/// g_unichar_toupper()
pub fn unichar_toupper(c: u32) -> u32 {
    // SAFETY: a plain Unicode conversion
    unsafe { glib::g_unichar_toupper(c) }
}

/// g_unichar_tolower()
pub fn unichar_tolower(c: u32) -> u32 {
    // SAFETY: a plain Unicode conversion
    unsafe { glib::g_unichar_tolower(c) }
}

/// Iterators of a buffer (as their C functions: a line past the end
/// gives the end)
pub fn at_offset(buf: &gtk4::TextBuffer, off: i32) -> It {
    It(buf.iter_at_offset(off))
}
pub fn at_line(buf: &gtk4::TextBuffer, line: i32) -> It {
    It(buf.iter_at_line(line).unwrap_or_else(|| buf.end_iter()))
}
pub fn at_mark(buf: &gtk4::TextBuffer, mark: &gtk4::TextMark) -> It {
    It(buf.iter_at_mark(mark))
}
pub fn start_of(buf: &gtk4::TextBuffer) -> It {
    It(buf.start_iter())
}
pub fn end_of(buf: &gtk4::TextBuffer) -> It {
    It(buf.end_iter())
}
/// gtk_text_buffer_get_slice(buf, s, t, TRUE)
pub fn buf_slice(buf: &gtk4::TextBuffer, s: &It, t: &It) -> Vec<u8> {
    buf.slice(&s.0, &t.0, true).as_bytes().to_vec()
}

/// A text kept by the engine: the bytes up to the first NUL
#[derive(Clone, Default)]
pub struct Z(Vec<u8>);

impl Z {
    /// g_strdup(): the bytes up to a NUL
    pub fn new(b: &[u8]) -> Z {
        let mut v = crate::glib::until_nul(b).to_vec();
        v.push(0);
        Z(v)
    }
    pub fn b(&self) -> &[u8] {
        &self.0[..self.0.len() - 1]
    }
}

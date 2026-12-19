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
use gtk4::prelude::*;

/// A GtkTextIter (the C value, copied as C copies it)
#[derive(Clone, Copy)]
#[repr(transparent)]
pub struct It(pub gtk::GtkTextIter);

// SAFETY (every method): an It is always set by GTK from a live buffer
// before use, as the C iterators were
impl It {
    pub fn zero() -> It {
        // SAFETY: plain data, filled by GTK before use
        It(unsafe { std::mem::zeroed() })
    }
    pub fn p(&self) -> *const gtk::GtkTextIter {
        &self.0
    }
    pub fn m(&mut self) -> *mut gtk::GtkTextIter {
        &mut self.0
    }
    /// The iterator C passed in
    ///
    /// # Safety
    /// `p` is a valid GtkTextIter.
    pub unsafe fn of(p: *const gtk::GtkTextIter) -> It {
        It(*p)
    }
    pub fn fwd(&mut self) -> bool {
        unsafe { gtk::gtk_text_iter_forward_char(self.m()) != 0 }
    }
    pub fn back(&mut self) -> bool {
        unsafe { gtk::gtk_text_iter_backward_char(self.m()) != 0 }
    }
    pub fn fwd_line(&mut self) -> bool {
        unsafe { gtk::gtk_text_iter_forward_line(self.m()) != 0 }
    }
    pub fn fwd_to_line_end(&mut self) -> bool {
        unsafe { gtk::gtk_text_iter_forward_to_line_end(self.m()) != 0 }
    }
    pub fn fwd_to_end(&mut self) {
        unsafe { gtk::gtk_text_iter_forward_to_end(self.m()) }
    }
    pub fn ends_line(&self) -> bool {
        unsafe { gtk::gtk_text_iter_ends_line(self.p()) != 0 }
    }
    pub fn starts_line(&self) -> bool {
        unsafe { gtk::gtk_text_iter_starts_line(self.p()) != 0 }
    }
    pub fn is_end(&self) -> bool {
        unsafe { gtk::gtk_text_iter_is_end(self.p()) != 0 }
    }
    pub fn is_start(&self) -> bool {
        unsafe { gtk::gtk_text_iter_is_start(self.p()) != 0 }
    }
    pub fn ch(&self) -> u32 {
        unsafe { gtk::gtk_text_iter_get_char(self.p()) }
    }
    pub fn line(&self) -> i32 {
        unsafe { gtk::gtk_text_iter_get_line(self.p()) }
    }
    pub fn off(&self) -> i32 {
        unsafe { gtk::gtk_text_iter_get_offset(self.p()) }
    }
    pub fn line_off(&self) -> i32 {
        unsafe { gtk::gtk_text_iter_get_line_offset(self.p()) }
    }
    pub fn set_line_off(&mut self, n: i32) {
        unsafe { gtk::gtk_text_iter_set_line_offset(self.m(), n) }
    }
    pub fn same(&self, o: &It) -> bool {
        unsafe { gtk::gtk_text_iter_equal(self.p(), o.p()) != 0 }
    }
    pub fn cmp(&self, o: &It) -> i32 {
        unsafe { gtk::gtk_text_iter_compare(self.p(), o.p()) }
    }
    pub fn buffer(&self) -> *mut gtk::GtkTextBuffer {
        unsafe { gtk::gtk_text_iter_get_buffer(self.p()) }
    }
    /// gtk_text_iter_get_slice(self, to)
    pub fn slice(&self, to: &It) -> Vec<u8> {
        unsafe { crate::glib::take(gtk::gtk_text_iter_get_slice(self.p(), to.p())).unwrap_or_default() }
    }
    /// A gtk4-rs copy of the iterator
    pub fn to_iter(&self) -> gtk4::TextIter {
        unsafe { gtk4::glib::translate::from_glib_none(self.p()) }
    }
    /// The iterator of a gtk4-rs TextIter (copied by value, as C copies it)
    pub fn from_iter(it: &gtk4::TextIter) -> It {
        It(unsafe { *gtk4::glib::translate::ToGlibPtr::<*const gtk::GtkTextIter>::to_glib_none(it).0 })
    }
}

/// The iterator at a character offset of buf
pub fn iter_at_offset(buf: &gtk4::TextBuffer, off: i32) -> It {
    It::from_iter(&buf.iter_at_offset(off))
}

/// The start and end iterators of buf
pub fn buffer_bounds(buf: &gtk4::TextBuffer) -> (It, It) {
    let (s, e) = buf.bounds();
    (It::from_iter(&s), It::from_iter(&e))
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

/// Iterators of a buffer
///
/// # Safety (every function)
/// `buf` is a live GtkTextBuffer.
pub unsafe fn at_offset(buf: *mut gtk::GtkTextBuffer, off: i32) -> It {
    let mut it = It::zero();
    gtk::gtk_text_buffer_get_iter_at_offset(buf, it.m(), off);
    it
}
pub unsafe fn at_line(buf: *mut gtk::GtkTextBuffer, line: i32) -> It {
    let mut it = It::zero();
    gtk::gtk_text_buffer_get_iter_at_line(buf, it.m(), line);
    it
}
pub unsafe fn at_mark(buf: *mut gtk::GtkTextBuffer, mark: *mut gtk::GtkTextMark) -> It {
    let mut it = It::zero();
    gtk::gtk_text_buffer_get_iter_at_mark(buf, it.m(), mark);
    it
}
pub unsafe fn start_of(buf: *mut gtk::GtkTextBuffer) -> It {
    let mut it = It::zero();
    gtk::gtk_text_buffer_get_start_iter(buf, it.m());
    it
}
pub unsafe fn end_of(buf: *mut gtk::GtkTextBuffer) -> It {
    let mut it = It::zero();
    gtk::gtk_text_buffer_get_end_iter(buf, it.m());
    it
}
/// gtk_text_buffer_get_slice(buf, s, t, TRUE)
pub unsafe fn buf_slice(buf: *mut gtk::GtkTextBuffer, s: &It, t: &It) -> Vec<u8> {
    crate::glib::take(gtk::gtk_text_buffer_get_slice(buf, s.p(), t.p(), 1)).unwrap_or_default()
}

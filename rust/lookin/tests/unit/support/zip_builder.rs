//! Builds small ZIP archives in memory (stored or deflated entries,
//! optionally in ZIP64 form): tests/zip_builder.h.

use gio::ffi::{g_converter_convert, g_zlib_compressor_new, GConverter, G_CONVERTER_ERROR, G_CONVERTER_FINISHED, G_CONVERTER_INPUT_AT_END, G_ZLIB_COMPRESSOR_FORMAT_RAW};
use glib::ffi::{g_bytes_new, GBytes};
use std::ptr::null_mut;

pub struct ZipBuilder {
    data: Vec<u8>,
    central: Vec<u8>,
    n_entries: u32,
    zip64: bool,
}

fn u16_(a: &mut Vec<u8>, v: u32) {
    a.extend_from_slice(&(v as u16).to_le_bytes());
}

fn u32_(a: &mut Vec<u8>, v: u32) {
    a.extend_from_slice(&v.to_le_bytes());
}

fn u64_(a: &mut Vec<u8>, v: u64) {
    u32_(a, v as u32);
    u32_(a, (v >> 32) as u32);
}

/// Raw deflate of in (GZlibCompressor, level 6)
pub fn deflate(input: &[u8]) -> Vec<u8> {
    // SAFETY: a new compressor, unreffed at the end; buffers of ours
    unsafe {
        let conv = g_zlib_compressor_new(G_ZLIB_COMPRESSOR_FORMAT_RAW, 6) as *mut GConverter;
        let mut out = Vec::new();
        let mut buf = [0u8; 4096];
        let mut pos = 0usize;
        loop {
            let (mut r, mut w) = (0usize, 0usize);
            let res = g_converter_convert(
                conv,
                input.as_ptr().add(pos).cast_mut().cast(),
                input.len() - pos,
                buf.as_mut_ptr().cast(),
                buf.len(),
                G_CONVERTER_INPUT_AT_END,
                &mut r,
                &mut w,
                null_mut(),
            );
            assert!(res != G_CONVERTER_ERROR);
            pos += r;
            out.extend_from_slice(&buf[..w]);
            if res == G_CONVERTER_FINISHED {
                break;
            }
        }
        glib::gobject_ffi::g_object_unref(conv.cast());
        out
    }
}

impl ZipBuilder {
    pub fn new(zip64: bool) -> Self {
        ZipBuilder { data: Vec::new(), central: Vec::new(), n_entries: 0, zip64 }
    }

    /// Add an entry; flags lets a test set the encryption bit
    pub fn add_full(&mut self, name: &str, content: &[u8], deflated: bool, flags: u32) {
        let comp = deflated.then(|| deflate(content));
        let payload: &[u8] = comp.as_deref().unwrap_or(content);
        let comp_len = payload.len();
        let len = content.len();
        let offset = self.data.len() as u32;
        let method = if deflated { 8 } else { 0 };
        let name = name.as_bytes();
        let zip64 = self.zip64;

        // Local header (sizes always given directly: readers use the central directory)
        let d = &mut self.data;
        u32_(d, 0x04034b50);
        u16_(d, 20);
        u16_(d, flags);
        u16_(d, method);
        u32_(d, 0); // time, date
        u32_(d, 0); // crc (not checked)
        u32_(d, comp_len as u32);
        u32_(d, len as u32);
        u16_(d, name.len() as u32);
        u16_(d, 0);
        d.extend_from_slice(name);
        d.extend_from_slice(payload);

        // Central directory header
        let c = &mut self.central;
        u32_(c, 0x02014b50);
        u16_(c, 45);
        u16_(c, 20);
        u16_(c, flags);
        u16_(c, method);
        u32_(c, 0);
        u32_(c, 0);
        u32_(c, if zip64 { 0xFFFFFFFF } else { comp_len as u32 });
        u32_(c, if zip64 { 0xFFFFFFFF } else { len as u32 });
        u16_(c, name.len() as u32);
        u16_(c, if zip64 { 28 } else { 0 });
        u16_(c, 0); // comment
        u16_(c, 0); // disk
        u16_(c, 0); // internal attributes
        u32_(c, 0); // external attributes
        u32_(c, if zip64 { 0xFFFFFFFF } else { offset });
        c.extend_from_slice(name);
        if zip64 {
            u16_(c, 0x0001);
            u16_(c, 24);
            u64_(c, len as u64);
            u64_(c, comp_len as u64);
            u64_(c, offset as u64);
        }
        self.n_entries += 1;
    }

    pub fn add(&mut self, name: &str, text: &str, deflated: bool) {
        self.add_full(name, text.as_bytes(), deflated, 0);
    }

    /// Finish the archive: its bytes
    pub fn finish_vec(mut self) -> Vec<u8> {
        let cd_offset = self.data.len() as u32;
        let cd_size = self.central.len() as u32;
        let central = std::mem::take(&mut self.central);
        let d = &mut self.data;
        d.extend_from_slice(&central);
        let n = self.n_entries;
        if self.zip64 {
            let rec_offset = d.len() as u32;
            u32_(d, 0x06064b50);
            u64_(d, 44);
            u16_(d, 45);
            u16_(d, 45);
            u32_(d, 0);
            u32_(d, 0);
            u64_(d, n as u64);
            u64_(d, n as u64);
            u64_(d, cd_size as u64);
            u64_(d, cd_offset as u64);
            u32_(d, 0x07064b50);
            u32_(d, 0);
            u64_(d, rec_offset as u64);
            u32_(d, 1);
        }
        let zip64 = self.zip64;
        u32_(d, 0x06054b50);
        u16_(d, 0);
        u16_(d, 0);
        u16_(d, if zip64 { 0xFFFF } else { n });
        u16_(d, if zip64 { 0xFFFF } else { n });
        u32_(d, if zip64 { 0xFFFFFFFF } else { cd_size });
        u32_(d, if zip64 { 0xFFFFFFFF } else { cd_offset });
        u16_(d, 0);
        self.data
    }

    /// Finish the archive as GBytes (the caller unrefs them)
    pub fn finish(self) -> *mut GBytes {
        let v = self.finish_vec();
        // SAFETY: the bytes are copied
        unsafe { g_bytes_new(v.as_ptr().cast(), v.len()) }
    }
}

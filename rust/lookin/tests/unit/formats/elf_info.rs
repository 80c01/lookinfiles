//! elf_info: ELF header details (architecture, type, linked libraries,
//! exported symbols). Synthetic files are built in memory; the test binary
//! itself and an object file of the build are read too.

use crate::support::garray::{ptr_len, ptr_str};
use crate::support::{borrowed, cstr, owned, skip, Suite};
use glib::ffi::{g_free, GPtrArray};
use lookin::formats::elf_info::{elf_info_format, elf_info_free, elf_info_is_elf, elf_info_machine_name, elf_info_read_data, elf_info_read_file, elf_info_type_name, ElfInfo};
use std::ffi::{c_char, c_uint};
use std::ptr::null_mut;

pub const SUITE: Suite = Suite {
    name: "elf_info",
    display: false,
    cases: &[
        ("not_elf", not_elf),
        ("pie_64_little_endian", pie_64_little_endian),
        ("library_32_big_endian", library_32_big_endian),
        ("object_file_uses_symtab", object_file_uses_symtab),
        ("without_section_headers", without_section_headers),
        ("static_executable", static_executable),
        ("damaged_files", damaged_files),
        ("symbol_list_is_capped", symbol_list_is_capped),
        ("real_executable", real_executable),
        ("real_object_file", real_object_file),
        ("machine_names", machine_names),
    ],
    ..Suite::BASE
};

/// ElfInfo of src/formats/elf_info.h (the Rust keeps its fields private)
#[repr(C)]
struct ElfInfoC {
    is_64: i32,
    big_endian: i32,
    type_: u16,
    machine: u16,
    osabi: u8,
    entry: u64,
    n_sections: c_uint,
    interpreter: *mut c_char,
    has_dynamic: i32,
    soname: *mut c_char,
    rpath: *mut c_char,
    runpath: *mut c_char,
    needed: *mut GPtrArray,
    has_symtab: i32,
    has_debug: i32,
    build_id: *mut c_char,
    n_exported: c_uint,
    exported: *mut GPtrArray,
}

// --- Minimal ELF writer ---------------------------------------------------

struct ElfBuilder {
    buf: Vec<u8>,
    is_64: bool,
    big_endian: bool,
}

impl ElfBuilder {
    fn put_at(&mut self, at: usize, v: u64, n: usize) {
        if self.buf.len() < at + n {
            self.buf.resize(at + n, 0);
        }
        for i in 0..n {
            let k = if self.big_endian { n - 1 - i } else { i };
            self.buf[at + k] = (v >> (8 * i)) as u8;
        }
    }

    fn addr_size(&self) -> usize {
        if self.is_64 { 8 } else { 4 }
    }

    /// Append raw bytes (zeros for None), aligned on 8; returns their offset
    fn append(&mut self, data: Option<&[u8]>, len: usize) -> usize {
        while self.buf.len() % 8 != 0 {
            self.buf.push(0);
        }
        let at = self.buf.len();
        self.buf.resize(at + len, 0);
        if let Some(d) = data {
            self.buf[at..at + len].copy_from_slice(&d[..len]);
        }
        at
    }
}

/// Append a NUL-terminated string to a string table; returns its offset
fn add_str(table: &mut Vec<u8>, s: &str) -> u64 {
    let at = table.len() as u64;
    table.extend_from_slice(s.as_bytes());
    table.push(0);
    at
}

#[derive(Clone, Copy)]
struct TestSym {
    name: &'static str,
    info: u8,  // bind << 4 | type
    other: u8, // visibility
    shndx: u16,
}

#[derive(Clone, Default)]
struct ElfSpec {
    is_64: bool,
    big_endian: bool,
    type_: u16,
    machine: u16,
    interp: Option<&'static str>,
    soname: Option<&'static str>,
    runpath: Option<&'static str>,
    needed: &'static [&'static str],
    syms: &'static [TestSym],
    symtab: bool,      // symbols go to .symtab instead of .dynsym
    no_sections: bool, // no section headers: PT_DYNAMIC + PT_LOAD only
    debug: bool,       // add a .debug_info section
}

const LOAD_BIAS: u64 = 0x400000;

fn build_elf(spec: &ElfSpec) -> Vec<u8> {
    let mut b = ElfBuilder { buf: Vec::new(), is_64: spec.is_64, big_endian: spec.big_endian };
    let ehsize = if b.is_64 { 64 } else { 52 };
    let phentsize = if b.is_64 { 56 } else { 32 };
    let shentsize = if b.is_64 { 64 } else { 40 };
    let dynent = if b.is_64 { 16 } else { 8 };
    let syment = if b.is_64 { 24 } else { 16 };
    b.append(None, ehsize);

    // .dynstr / .strtab: one table for every name
    let mut s: Vec<u8> = vec![0];
    let soname_at = spec.soname.map_or(0, |n| add_str(&mut s, n));
    let runpath_at = spec.runpath.map_or(0, |n| add_str(&mut s, n));
    let needed_at: Vec<u64> = spec.needed.iter().map(|n| add_str(&mut s, n)).collect();
    let n_needed = needed_at.len();
    let sym_name_at: Vec<u64> = spec.syms.iter().map(|sym| add_str(&mut s, sym.name)).collect();
    let str_off = b.append(Some(&s), s.len());
    let str_len = s.len();

    let (mut interp_off, mut interp_len) = (0, 0);
    if let Some(interp) = spec.interp {
        let mut i = interp.as_bytes().to_vec();
        i.push(0);
        interp_len = i.len();
        interp_off = b.append(Some(&i), interp_len);
    }

    // Dynamic table
    let n_dyn = n_needed + 3 + spec.soname.is_some() as usize + spec.runpath.is_some() as usize;
    let dyn_off = b.append(None, n_dyn * dynent);
    let mut d = dyn_off;
    let mut dyn_entry = |b: &mut ElfBuilder, tag: u64, val: u64| {
        let a = b.addr_size();
        b.put_at(d, tag, a);
        b.put_at(d + dynent / 2, val, a);
        d += dynent;
    };
    for &at in &needed_at {
        dyn_entry(&mut b, 1, at);
    }
    if spec.soname.is_some() {
        dyn_entry(&mut b, 14, soname_at);
    }
    if spec.runpath.is_some() {
        dyn_entry(&mut b, 29, runpath_at);
    }
    dyn_entry(&mut b, 5, LOAD_BIAS + str_off as u64); // DT_STRTAB (virtual address)
    dyn_entry(&mut b, 10, str_len as u64); // DT_STRSZ
    dyn_entry(&mut b, 0, 0);

    // GNU build ID note: de ad be ef
    let mut note = [0u8; 20];
    let mut nb = ElfBuilder { buf: Vec::new(), is_64: b.is_64, big_endian: b.big_endian };
    nb.put_at(0, 4, 4);
    nb.put_at(4, 4, 4);
    nb.put_at(8, 3, 4);
    note[..12].copy_from_slice(&nb.buf[..12]);
    note[12..20].copy_from_slice(b"GNU\0\xde\xad\xbe\xef");
    let note_off = b.append(Some(&note), note.len());

    // Symbols (entry 0 is null)
    let n_syms = spec.syms.len();
    let sym_off = b.append(None, (n_syms + 1) * syment);
    for (i, sym) in spec.syms.iter().enumerate() {
        let p = sym_off + (i + 1) * syment;
        b.put_at(p, sym_name_at[i], 4);
        if b.is_64 {
            b.buf[p + 4] = sym.info;
            b.buf[p + 5] = sym.other;
            b.put_at(p + 6, sym.shndx as u64, 2);
        } else {
            b.buf[p + 12] = sym.info;
            b.buf[p + 13] = sym.other;
            b.put_at(p + 14, sym.shndx as u64, 2);
        }
    }

    // sizeof shstr counts the final NUL
    let shstr: &[u8] = b"\0.dynstr\0.dynamic\0.dynsym\0.note\0.shstrtab\0.debug_info\0";
    let shstr_off = b.append(Some(shstr), shstr.len());

    // Program headers: LOAD (whole file), INTERP, DYNAMIC
    let phnum = if spec.interp.is_some() { 3 } else { 2 };
    let ph_off = b.append(None, phnum * phentsize);
    let mut file_end = ph_off + phnum * phentsize;
    let ph: [(u32, usize, usize); 3] = [(1, 0, 0), (2, dyn_off, n_dyn * dynent), (3, interp_off, interp_len)];
    for (i, &(kind, off, plen)) in ph.iter().enumerate().take(phnum) {
        let p = ph_off + i * phentsize;
        let len = if i == 0 { 0x100000 } else { plen }; // LOAD: patched below
        b.put_at(p, kind as u64, 4);
        if b.is_64 {
            b.put_at(p + 8, off as u64, 8);
            b.put_at(p + 16, LOAD_BIAS + off as u64, 8);
            b.put_at(p + 32, len as u64, 8);
        } else {
            b.put_at(p + 4, off as u64, 4);
            b.put_at(p + 8, LOAD_BIAS + off as u64, 4);
            b.put_at(p + 16, len as u64, 4);
        }
    }

    // Section headers
    let (mut shnum, mut sh_off) = (0, 0);
    if !spec.no_sections {
        // (name, type, link, off, size, entsize)
        let sh: [(u32, u32, u32, usize, usize, usize); 7] = [
            (0, 0, 0, 0, 0, 0),
            (1, 3, 0, str_off, str_len, 0),                     // .dynstr
            (9, 6, 1, dyn_off, n_dyn * dynent, dynent),         // .dynamic
            (18, if spec.symtab { 2 } else { 11 }, 1, sym_off, (n_syms + 1) * syment, syment),
            (26, 7, 0, note_off, note.len(), 0),                // .note
            (32, 3, 0, shstr_off, shstr.len(), 0),              // .shstrtab
            (42, 1, 0, 0, 0, 0),                                // .debug_info
        ];
        shnum = if spec.debug { 7 } else { 6 };
        sh_off = b.append(None, shnum * shentsize);
        file_end = sh_off + shnum * shentsize;
        for (i, &(name, kind, link, off, size, entsize)) in sh.iter().enumerate().take(shnum) {
            let p = sh_off + i * shentsize;
            b.put_at(p, name as u64, 4);
            b.put_at(p + 4, kind as u64, 4);
            if b.is_64 {
                b.put_at(p + 24, off as u64, 8);
                b.put_at(p + 32, size as u64, 8);
                b.put_at(p + 40, link as u64, 4);
                b.put_at(p + 56, entsize as u64, 8);
            } else {
                b.put_at(p + 16, off as u64, 4);
                b.put_at(p + 20, size as u64, 4);
                b.put_at(p + 24, link as u64, 4);
                b.put_at(p + 36, entsize as u64, 4);
            }
        }
    }
    // LOAD covers the whole file
    let a = b.addr_size();
    b.put_at(ph_off + if b.is_64 { 32 } else { 16 }, file_end as u64, a);

    // ELF header
    b.buf[..4].copy_from_slice(b"\x7fELF");
    b.buf[4] = if b.is_64 { 2 } else { 1 };
    b.buf[5] = if b.big_endian { 2 } else { 1 };
    b.buf[6] = 1;
    b.put_at(16, spec.type_ as u64, 2);
    b.put_at(18, spec.machine as u64, 2);
    b.put_at(20, 1, 4);
    b.put_at(24, 0x1040, a);
    let shstrndx = if shnum != 0 { 5 } else { 0 };
    if b.is_64 {
        b.put_at(32, ph_off as u64, 8);
        b.put_at(40, sh_off as u64, 8);
        b.put_at(52, ehsize as u64, 2);
        b.put_at(54, phentsize as u64, 2);
        b.put_at(56, phnum as u64, 2);
        b.put_at(58, shentsize as u64, 2);
        b.put_at(60, shnum as u64, 2);
        b.put_at(62, shstrndx, 2);
    } else {
        b.put_at(28, ph_off as u64, 4);
        b.put_at(32, sh_off as u64, 4);
        b.put_at(40, ehsize as u64, 2);
        b.put_at(42, phentsize as u64, 2);
        b.put_at(44, phnum as u64, 2);
        b.put_at(46, shentsize as u64, 2);
        b.put_at(48, shnum as u64, 2);
        b.put_at(50, shstrndx, 2);
    }
    b.buf
}

// --- Tests ----------------------------------------------------------------

const NEEDED: &[&str] = &["libfoo.so.1", "libc.so.6"];
const SYMS: &[TestSym] = &[
    TestSym { name: "zeta", info: 0x12, other: 0, shndx: 5 },        // global function
    TestSym { name: "alpha", info: 0x11, other: 0, shndx: 5 },       // global object
    TestSym { name: "weak_fn", info: 0x22, other: 0, shndx: 5 },     // weak function
    TestSym { name: "undef_fn", info: 0x12, other: 0, shndx: 0 },    // undefined: imported
    TestSym { name: "hidden_fn", info: 0x12, other: 2, shndx: 5 },   // hidden visibility
    TestSym { name: "local_fn", info: 0x02, other: 0, shndx: 5 },    // local binding
    TestSym { name: "LIB_1.0", info: 0x11, other: 0, shndx: 0xfff1 }, // version name: absolute, size 0
];

fn pie_spec() -> ElfSpec {
    ElfSpec {
        is_64: true,
        type_: 3,
        machine: 62,
        interp: Some("/lib64/ld-linux-x86-64.so.2"),
        runpath: Some("$ORIGIN/../lib"),
        needed: NEEDED,
        syms: SYMS,
        ..Default::default()
    }
}

/// An ElfInfo, freed with it
struct Info(*mut ElfInfo);

impl Drop for Info {
    fn drop(&mut self) {
        // SAFETY: NULL or an ElfInfo of ours, freed once
        unsafe { elf_info_free(self.0) };
    }
}

impl Info {
    fn get(&self) -> &ElfInfoC {
        assert!(!self.0.is_null());
        // SAFETY: a live ElfInfo, of the header's layout
        unsafe { &*(self.0 as *const ElfInfoC) }
    }
    fn get_mut(&mut self) -> &mut ElfInfoC {
        assert!(!self.0.is_null());
        // SAFETY: as above, owned by this wrapper
        unsafe { &mut *(self.0 as *mut ElfInfoC) }
    }
    fn format(&self) -> String {
        // SAFETY: a live ElfInfo; the text handed over
        unsafe { owned(elf_info_format(self.0)) }.unwrap()
    }
    fn type_name(&self) -> Option<&str> {
        // SAFETY: a live ElfInfo; a static name
        unsafe { borrowed(elf_info_type_name(self.0)) }
    }
}

fn read_data(data: &[u8], err: Option<&mut *mut c_char>) -> Info {
    let e = err.map_or(null_mut(), |e| e as *mut *mut c_char);
    // SAFETY: len bytes; NULL or an error location of ours
    Info(unsafe { elf_info_read_data(data.as_ptr(), data.len(), e) })
}

fn s<'a>(p: *const c_char) -> Option<&'a str> {
    // SAFETY: NULL or a string of a live ElfInfo
    unsafe { borrowed(p) }
}

fn strv(a: *mut GPtrArray) -> Vec<String> {
    // SAFETY: a live GPtrArray of strings
    unsafe { (0..ptr_len(a.cast())).map(|i| ptr_str(a.cast(), i).to_string()).collect() }
}

fn assert_strv(got: *mut GPtrArray, expected: &[&str]) {
    assert_eq!(strv(got), expected);
}

fn not_elf() {
    let mut err: *mut c_char = null_mut();
    assert!(read_data(b"hello world", Some(&mut err)).0.is_null());
    assert!(!err.is_null());
    // SAFETY: the message handed over
    unsafe { g_free(err.cast()) };
    // SAFETY: len bytes
    unsafe {
        assert!(elf_info_is_elf(b"\x7fEL".as_ptr(), 3) == 0);
        assert!(elf_info_is_elf(b"\x7fELF\x02".as_ptr(), 5) != 0);
    }
    // Valid magic, unknown class
    let mut bad = [0u8; 64];
    bad[..6].copy_from_slice(b"\x7fELF\x07\x01");
    assert!(read_data(&bad, None).0.is_null());
}

fn pie_64_little_endian() {
    let elf = build_elf(&pie_spec());
    let mut err: *mut c_char = null_mut();
    let info = read_data(&elf, Some(&mut err));
    assert!(err.is_null());
    assert!(!info.0.is_null());
    let i = info.get();
    assert!(i.is_64 != 0);
    assert!(i.big_endian == 0);
    assert_eq!(i.machine, 62);
    assert_eq!(s(i.interpreter), Some("/lib64/ld-linux-x86-64.so.2"));
    assert_eq!(s(i.runpath), Some("$ORIGIN/../lib"));
    assert_eq!(s(i.soname), None);
    assert_eq!(s(i.build_id), Some("deadbeef"));
    assert!(i.has_dynamic != 0);
    assert_eq!(i.entry, 0x1040);
    assert_eq!(i.n_sections, 6);
    assert_strv(i.needed, NEEDED);
    assert_strv(i.exported, &["alpha", "weak_fn", "zeta"]);
    assert_eq!(i.n_exported, 3);
    assert_eq!(info.type_name(), Some("Position-independent executable"));

    let text = info.format();
    assert!(text.contains("Architecture   x86-64 (64-bit, little-endian)\n"));
    assert!(text.contains("Type           Position-independent executable\n"));
    assert!(text.contains("Linking        Dynamic\n"));
    assert!(text.contains("Symbols        Stripped\n"));
    assert!(text.contains("\nLinked libraries (2)\n  libfoo.so.1\n  libc.so.6\n"));
    assert!(text.contains("\nExported symbols (3)\n  alpha\n  weak_fn\n  zeta\n"));
    // owned() made a String of it: valid UTF-8
}

fn library_32_big_endian() {
    let spec = ElfSpec { is_64: false, big_endian: true, machine: 20, interp: None, soname: Some("libbar.so.2"), debug: true, ..pie_spec() };
    let elf = build_elf(&spec);
    let info = read_data(&elf, None);
    assert!(!info.0.is_null());
    let i = info.get();
    assert!(i.is_64 == 0);
    assert!(i.big_endian != 0);
    assert_eq!(s(i.soname), Some("libbar.so.2"));
    assert_eq!(s(i.interpreter), None);
    assert!(i.has_debug != 0);
    assert_strv(i.needed, NEEDED);
    assert_eq!(i.n_exported, 3);
    assert_eq!(info.type_name(), Some("Shared library"));
    let text = info.format();
    assert!(text.contains("Architecture   PowerPC (32-bit, big-endian)\n"));
    assert!(text.contains("Soname         libbar.so.2\n"));
    assert!(text.contains("Symbols        Debug info\n"));
}

fn object_file_uses_symtab() {
    let spec = ElfSpec { type_: 1, interp: None, symtab: true, ..pie_spec() };
    let elf = build_elf(&spec);
    let info = read_data(&elf, None);
    assert!(!info.0.is_null());
    assert!(info.get().has_symtab != 0);
    assert_eq!(info.get().n_exported, 3);
    assert_eq!(info.type_name(), Some("Relocatable object"));
    let text = info.format();
    assert!(text.contains("Symbols        Not stripped\n"));
    assert!(!text.contains("Linking")); // not linked yet
    assert!(!text.contains("Linked libraries"));
    assert!(!text.contains("Entry point"));
}

fn without_section_headers() {
    let spec = ElfSpec { no_sections: true, ..pie_spec() };
    let elf = build_elf(&spec);
    let info = read_data(&elf, None);
    assert!(!info.0.is_null());
    let i = info.get();
    assert_eq!(i.n_sections, 0);
    // Dynamic table from PT_DYNAMIC, strings through DT_STRTAB and PT_LOAD
    assert_strv(i.needed, NEEDED);
    assert_eq!(s(i.runpath), Some("$ORIGIN/../lib"));
    assert_eq!(s(i.interpreter), Some("/lib64/ld-linux-x86-64.so.2"));
    assert_eq!(i.n_exported, 0);
}

fn static_executable() {
    let spec = ElfSpec { is_64: true, type_: 2, machine: 183, ..Default::default() };
    let mut elf = build_elf(&spec);
    // Drop the dynamic table: PT_DYNAMIC becomes PT_NULL, .dynamic SHT_NULL
    let probe = read_data(&elf, None);
    assert!(!probe.0.is_null());
    drop(probe);
    let (mut phoff, mut shoff) = (0u64, 0u64);
    for i in (0..8).rev() {
        phoff = (phoff << 8) | elf[32 + i] as u64;
        shoff = (shoff << 8) | elf[40 + i] as u64;
    }
    let (phoff, shoff) = (phoff as usize, shoff as usize);
    elf[phoff + 56..phoff + 60].fill(0); // second program header
    elf[shoff + 2 * 64 + 4..shoff + 2 * 64 + 8].fill(0); // section 2 type
    let info = read_data(&elf, None);
    assert!(!info.0.is_null());
    assert!(info.get().has_dynamic == 0);
    let text = info.format();
    assert!(text.contains("Architecture   AArch64 (64-bit, little-endian)\n"));
    assert!(text.contains("Linking        Static\n"));
    assert!(text.contains("Linked libraries: none\n"));
}

/// Truncated or corrupted files must never crash or read out of bounds
fn damaged_files() {
    let elf = build_elf(&pie_spec());
    for len in 0..=elf.len() {
        drop(read_data(&elf[..len], None));
    }
    let mut copy = elf.clone();
    for i in 4..elf.len() {
        let saved = copy[i];
        for v in [0x00u8, 0x7f, 0xff] {
            copy[i] = v;
            let info = read_data(&copy, None);
            if !info.0.is_null() {
                let _ = info.format();
            }
        }
        copy[i] = saved;
    }
}

fn symbol_list_is_capped() {
    // Format with more exported symbols than kept
    let elf = build_elf(&pie_spec());
    let mut info = read_data(&elf, None);
    info.get_mut().n_exported = 9999;
    let text = info.format();
    assert!(text.contains("\nExported symbols (9999, first 3 shown)\n"));
}

fn read_file(path: &str, err: Option<&mut *mut c_char>) -> Info {
    let p = cstr(path);
    let e = err.map_or(null_mut(), |e| e as *mut *mut c_char);
    // SAFETY: a C string; NULL or an error location of ours
    Info(unsafe { elf_info_read_file(p.as_ptr(), e) })
}

/// The test program: a dynamically linked executable using GLib
fn real_executable() {
    let mut err: *mut c_char = null_mut();
    let info = read_file("/proc/self/exe", Some(&mut err));
    if info.0.is_null() {
        // SAFETY: the message handed over
        skip(&unsafe { owned(err) }.unwrap_or_default());
        return;
    }
    let i = info.get();
    assert!(i.type_ == 2 || i.type_ == 3);
    assert!(i.has_dynamic != 0);
    let has_glib = strv(i.needed).iter().any(|n| n.starts_with("libglib-2.0.so"));
    assert!(has_glib);
    assert!(i.n_sections > 10);
}

/// An object file of the build: its global functions are exported
fn real_object_file() {
    let exe = std::env::current_exe().unwrap();
    let path = exe.parent().unwrap().join("..").join("elf_info.o");
    let info = read_file(path.to_str().unwrap(), None);
    if info.0.is_null() {
        skip("build/elf_info.o not found");
        return;
    }
    assert_eq!(info.get().type_, 1);
    let mut found = false;
    for name in strv(info.get().exported) {
        found |= name == "elf_info_read";
        assert!(name != "read_dynamic"); // static
    }
    assert!(found);
}

fn machine_names() {
    // SAFETY: names handed over
    unsafe {
        assert_eq!(owned(elf_info_machine_name(243)).as_deref(), Some("RISC-V"));
        assert_eq!(owned(elf_info_machine_name(9999)).as_deref(), Some("machine 9999"));
    }
}

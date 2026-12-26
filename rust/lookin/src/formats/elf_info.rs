//! ELF header reader for the preview of executables and libraries
//! (formats/elf_info.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::tr;
use crate::glib;
use std::io::{Read, Seek, SeekFrom};

/// Width of the field labels in ElfInfo::format_text() (values start one column after)
pub const ELF_INFO_LABEL_WIDTH: usize = 14;

/// Width of the field labels in ElfInfo::format_text()
const LABEL_WIDTH: usize = 14;
/// At most this many exported symbol names are kept (the count is exact)
const MAX_SYMBOLS: usize = 500;

// Constants of the ELF format (from <elf.h>)
const ET_REL: u16 = 1;
const ET_EXEC: u16 = 2;
const ET_DYN: u16 = 3;
const ET_CORE: u16 = 4;
const PT_LOAD: u32 = 1;
const PT_DYNAMIC: u32 = 2;
const PT_INTERP: u32 = 3;
const PT_NOTE: u32 = 4;
const SHT_SYMTAB: u32 = 2;
const SHT_STRTAB: u32 = 3;
const SHT_DYNAMIC: u32 = 6;
const SHT_NOTE: u32 = 7;
const SHT_DYNSYM: u32 = 11;
const DT_NULL: u64 = 0;
const DT_NEEDED: u64 = 1;
const DT_STRTAB: u64 = 5;
const DT_STRSZ: u64 = 10;
const DT_SONAME: u64 = 14;
const DT_RPATH: u64 = 15;
const DT_RUNPATH: u64 = 29;
const NT_GNU_BUILD_ID: u32 = 3;
const STB_GLOBAL: u8 = 1;
const STB_WEAK: u8 = 2;
const STB_GNU_UNIQUE: u8 = 10;
const STT_OBJECT: u8 = 1;
const STT_FUNC: u8 = 2;
const STT_TLS: u8 = 6;
const STT_GNU_IFUNC: u8 = 10;
const STV_HIDDEN: u8 = 2;
const STV_INTERNAL: u8 = 1;
const SHN_UNDEF: u16 = 0;
const SHN_ABS: u16 = 0xfff1;
const SHN_XINDEX: u32 = 0xffff;

// Limits against damaged files: tables larger than this are skipped
const MAX_TABLE_BYTES: u64 = 16 * 1024 * 1024;
const MAX_PHNUM: u32 = 4096;
const MAX_SHNUM: u32 = 65536;
const MAX_DYN_ENTRIES: u64 = 65536;

/// What an ELF file says of itself
#[derive(Default)]
pub struct ElfInfo {
    pub is_64: bool,
    pub big_endian: bool,
    pub elf_type: u16,
    pub machine: u16,
    pub osabi: u8,
    pub entry: u64,
    pub n_sections: u32,
    pub interpreter: Option<Vec<u8>>,
    pub has_dynamic: bool,
    pub soname: Option<Vec<u8>>,
    pub rpath: Option<Vec<u8>>,
    pub runpath: Option<Vec<u8>>,
    pub needed: Vec<Vec<u8>>,
    pub has_symtab: bool,
    pub has_debug: bool,
    pub build_id: Option<Vec<u8>>,
    /// The exported symbols counted; at most MAX_SYMBOLS kept in exported
    pub n_exported: u32,
    pub exported: Vec<Vec<u8>>,
}

struct Reader<'a> {
    read: &'a mut dyn FnMut(u64, &mut [u8]) -> bool,
    is_64: bool,
    big_endian: bool,
}

#[derive(Clone, Copy)]
struct Segment {
    kind: u32,
    offset: u64,
    vaddr: u64,
    filesz: u64,
}

#[derive(Clone, Copy)]
struct Section {
    name: u32,
    kind: u32,
    link: u32,
    offset: u64,
    size: u64,
}

impl Reader<'_> {
    fn get(&self, p: &[u8], n: usize) -> u64 {
        let mut v = 0u64;
        for i in 0..n {
            let k = if self.big_endian { i } else { n - 1 - i };
            v = (v << 8) | p[k] as u64;
        }
        v
    }

    fn u16(&self, p: &[u8]) -> u16 {
        self.get(p, 2) as u16
    }

    fn u32(&self, p: &[u8]) -> u32 {
        self.get(p, 4) as u32
    }

    fn u64(&self, p: &[u8]) -> u64 {
        self.get(p, 8)
    }

    /// Address-sized field: 4 bytes in ELF32, 8 in ELF64
    fn uaddr(&self, p: &[u8]) -> u64 {
        self.get(p, if self.is_64 { 8 } else { 4 })
    }

    /// A block of up to MAX_TABLE_BYTES, with a NUL after it (string tables
    /// always end with one); None if out of range
    fn block(&mut self, offset: u64, size: u64) -> Option<Vec<u8>> {
        if size == 0 || size > MAX_TABLE_BYTES {
            return None;
        }
        let mut buf = vec![0u8; size as usize + 1];
        (self.read)(offset, &mut buf[..size as usize]).then_some(buf)
    }

    fn segments(&mut self, phoff: u64, phnum: u32, phentsize: u32) -> Vec<Segment> {
        let min_size = if self.is_64 { 56 } else { 32 };
        if phoff == 0 || phnum == 0 || phnum > MAX_PHNUM || phentsize < min_size {
            return Vec::new();
        }
        let Some(tab) = self.block(phoff, phnum as u64 * phentsize as u64) else { return Vec::new() };
        (0..phnum as usize)
            .map(|i| {
                let p = &tab[i * phentsize as usize..];
                if self.is_64 {
                    Segment {
                        kind: self.u32(p),
                        offset: self.u64(&p[8..]),
                        vaddr: self.u64(&p[16..]),
                        filesz: self.u64(&p[32..]),
                    }
                } else {
                    Segment {
                        kind: self.u32(p),
                        offset: self.u32(&p[4..]) as u64,
                        vaddr: self.u32(&p[8..]) as u64,
                        filesz: self.u32(&p[16..]) as u64,
                    }
                }
            })
            .collect()
    }

    fn section(&self, p: &[u8]) -> Section {
        if self.is_64 {
            Section {
                name: self.u32(p),
                kind: self.u32(&p[4..]),
                offset: self.u64(&p[24..]),
                size: self.u64(&p[32..]),
                link: self.u32(&p[40..]),
            }
        } else {
            Section {
                name: self.u32(p),
                kind: self.u32(&p[4..]),
                offset: self.u32(&p[16..]) as u64,
                size: self.u32(&p[20..]) as u64,
                link: self.u32(&p[24..]),
            }
        }
    }

    /// Section headers; shstrndx may come from section 0 (extended
    /// numbering)
    fn sections(&mut self, shoff: u64, mut shnum: u32, shentsize: u32, shstrndx: &mut u32) -> Vec<Section> {
        let min_size = if self.is_64 { 64 } else { 40 };
        if shoff == 0 || shentsize < min_size {
            return Vec::new();
        }
        if shnum == 0 || *shstrndx == SHN_XINDEX {
            let Some(first) = self.block(shoff, shentsize as u64) else { return Vec::new() };
            let s0 = self.section(&first);
            if shnum == 0 {
                shnum = s0.size.min(u32::MAX as u64) as u32;
            }
            if *shstrndx == SHN_XINDEX {
                *shstrndx = s0.link;
            }
        }
        if shnum == 0 || shnum > MAX_SHNUM {
            return Vec::new();
        }
        let Some(tab) = self.block(shoff, shnum as u64 * shentsize as u64) else { return Vec::new() };
        (0..shnum as usize).map(|i| self.section(&tab[i * shentsize as usize..])).collect()
    }
}

/// Copy of the NUL-terminated string at off in a table, as valid UTF-8
fn table_string(table: Option<&[u8]>, size: u64, off: u64) -> Option<Vec<u8>> {
    let table = table?;
    if off >= size {
        return None;
    }
    let s = &table[off as usize..size as usize];
    Some(glib::make_valid(&s[..s.iter().position(|&b| b == 0).unwrap_or(s.len())]))
}

/// File offset of a virtual address, through the PT_LOAD segments
fn vaddr_to_offset(segs: &[Segment], vaddr: u64) -> Option<u64> {
    segs.iter()
        .find(|s| s.kind == PT_LOAD && vaddr >= s.vaddr && vaddr - s.vaddr < s.filesz)
        .map(|s| s.offset.wrapping_add(vaddr - s.vaddr))
}

impl Reader<'_> {
    /// DT_NEEDED, DT_SONAME, DT_RPATH, DT_RUNPATH. The dynamic table comes from
    /// the SHT_DYNAMIC section (string table: its link) or, without section
    /// headers, from PT_DYNAMIC (string table: DT_STRTAB mapped through PT_LOAD).
    fn read_dynamic(&mut self, segs: &[Segment], secs: &[Section], info: &mut ElfInfo) {
        let (mut dyn_off, mut dyn_size) = (0u64, 0u64);
        let mut str_sec = None;
        if let Some(s) = secs.iter().find(|s| s.kind == SHT_DYNAMIC) {
            dyn_off = s.offset;
            dyn_size = s.size;
            str_sec = secs.get(s.link as usize).copied();
        }
        if dyn_size == 0 {
            if let Some(s) = segs.iter().find(|s| s.kind == PT_DYNAMIC) {
                dyn_off = s.offset;
                dyn_size = s.filesz;
            }
        }
        if dyn_size == 0 {
            return;
        }
        info.has_dynamic = true;

        let entsize = if self.is_64 { 16 } else { 8 };
        let mut n = (dyn_size / entsize as u64).min(MAX_DYN_ENTRIES) as usize;
        let Some(dynamic) = self.block(dyn_off, (n * entsize) as u64) else { return };
        let entry = |r: &Reader, i: usize| {
            let p = &dynamic[i * entsize..];
            (r.uaddr(p), r.uaddr(&p[entsize / 2..]))
        };

        let (mut strtab_vaddr, mut strsz) = (0u64, 0u64);
        let mut has_strtab = false;
        for i in 0..n {
            let (tag, val) = entry(self, i);
            if tag == DT_NULL {
                n = i;
                break;
            }
            if tag == DT_STRTAB {
                strtab_vaddr = val;
                has_strtab = true;
            } else if tag == DT_STRSZ {
                strsz = val;
            }
        }

        let mut strtab = None;
        let mut strtab_size = 0;
        match str_sec {
            Some(s) if s.kind == SHT_STRTAB => {
                strtab_size = s.size;
                strtab = self.block(s.offset, strtab_size);
            }
            _ if has_strtab && strsz > 0 => {
                if let Some(off) = vaddr_to_offset(segs, strtab_vaddr) {
                    strtab_size = strsz;
                    strtab = self.block(off, strtab_size);
                }
            }
            _ => {}
        }
        let Some(strtab) = strtab else { return };
        for i in 0..n {
            let (tag, val) = entry(self, i);
            let field = match tag {
                DT_NEEDED => {
                    if let Some(name) = table_string(Some(&strtab), strtab_size, val) {
                        info.needed.push(name);
                    }
                    continue;
                }
                DT_SONAME => &mut info.soname,
                DT_RPATH => &mut info.rpath,
                DT_RUNPATH => &mut info.runpath,
                _ => continue,
            };
            if field.is_none() {
                *field = table_string(Some(&strtab), strtab_size, val);
            }
        }
    }

    fn read_interpreter(&mut self, segs: &[Segment]) -> Option<Vec<u8>> {
        let s = segs.iter().find(|s| s.kind == PT_INTERP && s.filesz > 0 && s.filesz < 4096)?;
        let buf = self.block(s.offset, s.filesz);
        table_string(buf.as_deref(), s.filesz, 0)
    }

    /// GNU build ID in a block of notes
    fn find_build_id(&self, notes: &[u8], size: u64) -> Option<Vec<u8>> {
        let mut pos = 0u64;
        while pos + 12 <= size {
            let p = pos as usize;
            let namesz = self.u32(&notes[p..]) as u64;
            let descsz = self.u32(&notes[p + 4..]) as u64;
            let kind = self.u32(&notes[p + 8..]);
            let name_at = pos + 12;
            let desc_at = name_at + ((namesz + 3) & !3);
            let next = desc_at + ((descsz + 3) & !3);
            if desc_at > size || descsz > size - desc_at {
                return None;
            }
            if kind == NT_GNU_BUILD_ID
                && namesz == 4
                && &notes[name_at as usize..name_at as usize + 4] == b"GNU\0"
                && descsz > 0
                && descsz <= 64
            {
                let desc = &notes[desc_at as usize..(desc_at + descsz) as usize];
                return Some(crate::glib::hex(desc).into_bytes());
            }
            pos = next;
        }
        None
    }

    fn read_build_id(&mut self, segs: &[Segment], secs: &[Section]) -> Option<Vec<u8>> {
        let blocks = secs
            .iter()
            .filter(|s| s.kind == SHT_NOTE)
            .map(|s| (s.offset, s.size))
            .chain(segs.iter().filter(|s| s.kind == PT_NOTE).map(|s| (s.offset, s.filesz)));
        for (off, size) in blocks.collect::<Vec<_>>() {
            if size > 65536 {
                continue;
            }
            if let Some(id) = self.block(off, size).and_then(|notes| self.find_build_id(&notes, size)) {
                return Some(id);
            }
        }
        None
    }

    /// Defined global symbols with default visibility, from .symtab for object
    /// files and .dynsym otherwise (what other code can link against)
    fn read_exported(&mut self, secs: &[Section], info: &mut ElfInfo) {
        let wanted = if info.elf_type == ET_REL { SHT_SYMTAB } else { SHT_DYNSYM };
        let entsize: u64 = if self.is_64 { 24 } else { 16 };
        let Some(sym) = secs.iter().find(|s| s.kind == wanted).copied() else { return };
        let Some(str_sec) = secs.get(sym.link as usize).copied() else { return };
        let tab = self.block(sym.offset, (sym.size / entsize) * entsize);
        let strtab = self.block(str_sec.offset, str_sec.size);
        let (Some(tab), Some(strtab)) = (tab, strtab) else { return };

        let mut names = Vec::new();
        let n = sym.size / entsize;
        // Entry 0 is the null symbol
        for i in 1..n {
            let p = &tab[(i * entsize) as usize..];
            let name = self.u32(p);
            let (st_info, other, shndx, size) = if self.is_64 {
                (p[4], p[5], self.u16(&p[6..]), self.u64(&p[16..]))
            } else {
                (p[12], p[13], self.u16(&p[14..]), self.u32(&p[8..]) as u64)
            };
            let (bind, kind, vis) = (st_info >> 4, st_info & 0xf, other & 3);
            if name == 0
                || shndx == SHN_UNDEF
                || (bind != STB_GLOBAL && bind != STB_WEAK && bind != STB_GNU_UNIQUE)
                || (kind != STT_FUNC && kind != STT_OBJECT && kind != STT_TLS && kind != STT_GNU_IFUNC)
                || vis == STV_HIDDEN
                || vis == STV_INTERNAL
                || (shndx == SHN_ABS && size == 0)
            {
                // (the last: version names, GLIBC_2.34)
                continue;
            }
            if let Some(s) = table_string(Some(&strtab), str_sec.size, name as u64) {
                names.push(s);
            }
        }
        // g_ptr_array_sort() with strcmp(): byte order, stable
        names.sort();
        info.n_exported = names.len() as u32;
        names.truncate(MAX_SYMBOLS);
        info.exported = names;
    }
}

/// Whether the first bytes of a file are the ELF magic
pub fn elf_info_is_elf(head: &[u8]) -> bool {
    head.starts_with(b"\x7fELF")
}

/// The ELF details read through read (len bytes at an offset; false when
/// they cannot be read), or why there are none
pub fn elf_info_read(read: &mut dyn FnMut(u64, &mut [u8]) -> bool) -> Result<ElfInfo, ParseError> {
    let mut eh = [0u8; 64];
    if !read(0, &mut eh[..52]) || !elf_info_is_elf(&eh) {
        return Err(tr("Not an ELF file").into());
    }
    if (eh[4] != 1 && eh[4] != 2) || (eh[5] != 1 && eh[5] != 2) {
        return Err(tr("Unknown ELF class or byte order").into());
    }
    let (is_64, big_endian) = (eh[4] == 2, eh[5] == 2);
    if is_64 && !read(0, &mut eh) {
        return Err(tr("Truncated ELF header").into());
    }
    let mut r = Reader { read, is_64, big_endian };
    let mut info = ElfInfo {
        is_64,
        big_endian,
        osabi: eh[7],
        elf_type: r.u16(&eh[16..]),
        machine: r.u16(&eh[18..]),
        ..Default::default()
    };
    let (phoff, shoff, phentsize, phnum, shentsize, shnum, mut shstrndx);
    if is_64 {
        info.entry = r.u64(&eh[24..]);
        phoff = r.u64(&eh[32..]);
        shoff = r.u64(&eh[40..]);
        phentsize = r.u16(&eh[54..]) as u32;
        phnum = r.u16(&eh[56..]) as u32;
        shentsize = r.u16(&eh[58..]) as u32;
        shnum = r.u16(&eh[60..]) as u32;
        shstrndx = r.u16(&eh[62..]) as u32;
    } else {
        info.entry = r.u32(&eh[24..]) as u64;
        phoff = r.u32(&eh[28..]) as u64;
        shoff = r.u32(&eh[32..]) as u64;
        phentsize = r.u16(&eh[42..]) as u32;
        phnum = r.u16(&eh[44..]) as u32;
        shentsize = r.u16(&eh[46..]) as u32;
        shnum = r.u16(&eh[48..]) as u32;
        shstrndx = r.u16(&eh[50..]) as u32;
    }

    let segs = r.segments(phoff, phnum, phentsize);
    let secs = r.sections(shoff, shnum, shentsize, &mut shstrndx);
    info.n_sections = secs.len() as u32;

    // Section names: debug info and symbol table
    if let Some(names) = secs.get(shstrndx as usize).copied() {
        if let Some(shstr) = r.block(names.offset, names.size) {
            for s in secs.iter().filter(|s| (s.name as u64) < names.size) {
                let name = &shstr[s.name as usize..];
                let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
                if name == b".debug_info" || name == b".zdebug_info" {
                    info.has_debug = true;
                }
            }
        }
    }
    info.has_symtab = secs.iter().any(|s| s.kind == SHT_SYMTAB);

    info.interpreter = r.read_interpreter(&segs);
    r.read_dynamic(&segs, &secs, &mut info);
    info.build_id = r.read_build_id(&segs, &secs);
    r.read_exported(&secs, &mut info);
    Ok(info)
}

/// The ELF details of a file, or why there are none
pub fn elf_info_read_file(path: &[u8]) -> Result<ElfInfo, ParseError> {
    let Ok(mut file) = std::fs::File::open(glib::path_from_bytes(glib::until_nul(path))) else {
        return Err(tr("Cannot open the file").into());
    };
    elf_info_read(&mut |offset: u64, buf: &mut [u8]| {
        offset <= i64::MAX as u64 && file.seek(SeekFrom::Start(offset)).is_ok() && file.read_exact(buf).is_ok()
    })
}

/// The ELF details of a file in memory, or why there are none
pub fn elf_info_read_data(bytes: &[u8]) -> Result<ElfInfo, ParseError> {
    elf_info_read(&mut |offset: u64, buf: &mut [u8]| {
        if offset > bytes.len() as u64 || buf.len() > bytes.len() - offset as usize {
            return false;
        }
        buf.copy_from_slice(&bytes[offset as usize..offset as usize + buf.len()]);
        true
    })
}

/// The name of a machine ("x86-64", "machine 999")
pub fn elf_info_machine_name(machine: u16) -> Vec<u8> {
    const MACHINES: [(u16, &str); 16] = [
        (2, "SPARC"),
        (3, "x86 (i386)"),
        (4, "Motorola 68000"),
        (8, "MIPS"),
        (20, "PowerPC"),
        (21, "PowerPC 64"),
        (22, "IBM S/390"),
        (40, "ARM"),
        (42, "SuperH"),
        (43, "SPARC V9"),
        (50, "IA-64"),
        (62, "x86-64"),
        (183, "AArch64"),
        (243, "RISC-V"),
        (247, "BPF"),
        (258, "LoongArch"),
    ];
    match MACHINES.iter().find(|m| m.0 == machine) {
        Some(m) => m.1.as_bytes().to_vec(),
        None if machine == 0 => b"none".to_vec(),
        None => format!("machine {machine}").into_bytes(),
    }
}

impl ElfInfo {
    /// The kind of file ("Shared library"), translated
    pub fn type_name(&self) -> String {
        match self.elf_type {
            ET_REL => tr("Relocatable object"),
            ET_EXEC => tr("Executable"),
            // A PIE has an interpreter; a library has none (or a soname, like libc)
            ET_DYN if self.interpreter.is_some() && self.soname.is_none() => tr("Position-independent executable"),
            ET_DYN => tr("Shared library"),
            ET_CORE => tr("Core dump"),
            _ => tr("Unknown type"),
        }
    }
}

fn osabi_name(osabi: u8) -> Option<&'static str> {
    Some(match osabi {
        0 => "System V",
        2 => "NetBSD",
        3 => "GNU/Linux",
        6 => "Solaris",
        9 => "FreeBSD",
        12 => "OpenBSD",
        97 => "ARM",
        255 => "Standalone",
        _ => return None,
    })
}

/// The label padded to LABEL_WIDTH characters (translated labels may hold
/// multibyte characters)
fn add_field(out: &mut Vec<u8>, label: &[u8], value: &[u8]) {
    out.extend_from_slice(label);
    let n = label.iter().filter(|&&b| b & 0xc0 != 0x80).count();
    out.extend(std::iter::repeat_n(b' ', LABEL_WIDTH.saturating_sub(n)));
    out.push(b' ');
    out.extend_from_slice(value);
    out.push(b'\n');
}

impl ElfInfo {
    /// The text of the details: "Label          value" lines, then the
    /// linked libraries and the exported symbols
    pub fn format_text(&self) -> Vec<u8> {
        // The strings were C strings: each ends at a NUL it may hold
        let c = |v: &[u8]| glib::until_nul(v).to_vec();
        let mut out = Vec::new();
        let bits = if self.is_64 { tr("64-bit") } else { tr("32-bit") };
        let order = if self.big_endian { tr("big-endian") } else { tr("little-endian") };
        let arch =
        // TRANSLATORS: "x86-64 (64-bit, little-endian)"
        glib::printf_strs(&tr("%1$s (%2$s, %3$s)"), &[&elf_info_machine_name(self.machine), bits.as_bytes(), order.as_bytes()]);
        // TRANSLATORS: the labels of the ELF fields fit in 13 characters
        add_field(&mut out, tr("Architecture").as_bytes(), &arch);

        let t = self.elf_type;
        let linkable = t == ET_EXEC || t == ET_DYN;
        if linkable || t == ET_REL || t == ET_CORE {
            add_field(&mut out, tr("Type").as_bytes(), self.type_name().as_bytes());
        } else {
            add_field(&mut out, tr("Type").as_bytes(), &glib::printf_u(&tr("Unknown type %u"), &[t as u32]));
        }
        let abi = osabi_name(self.osabi).map_or_else(|| self.osabi.to_string(), str::to_string);
        add_field(&mut out, tr("OS ABI").as_bytes(), abi.as_bytes());
        if linkable {
            add_field(
                &mut out,
                tr("Linking").as_bytes(),
                if self.has_dynamic { tr("Dynamic") } else { tr("Static") }.as_bytes(),
            );
        }
        if let Some(interpreter) = &self.interpreter {
            add_field(&mut out, tr("Interpreter").as_bytes(), &c(interpreter));
        }
        if linkable && self.entry != 0 {
            add_field(&mut out, tr("Entry point").as_bytes(), format!("0x{:x}", self.entry).as_bytes());
        }
        for (label, value) in [(&b"Soname"[..], &self.soname), (b"RPATH", &self.rpath), (b"RUNPATH", &self.runpath)] {
            if let Some(value) = value {
                add_field(&mut out, label, &c(value));
            }
        }
        if let Some(build_id) = &self.build_id {
            add_field(&mut out, tr("Build ID").as_bytes(), &c(build_id));
        }
        if t != ET_CORE {
            let symbols = if self.has_debug {
                tr("Debug info")
            } else if self.has_symtab {
                tr("Not stripped")
            } else {
                tr("Stripped")
            };
            add_field(&mut out, tr("Symbols").as_bytes(), symbols.as_bytes());
        }
        add_field(&mut out, tr("Sections").as_bytes(), self.n_sections.to_string().as_bytes());

        if linkable {
            if !self.needed.is_empty() {
                out.extend(glib::printf_u(&tr("\nLinked libraries (%u)\n"), &[self.needed.len() as u32]));
                for name in &self.needed {
                    out.extend_from_slice(b"  ");
                    out.extend_from_slice(&c(name));
                    out.push(b'\n');
                }
            } else {
                out.extend_from_slice(tr("\nLinked libraries: none\n").as_bytes());
            }
        }

        if self.n_exported > 0 {
            if (self.exported.len() as u32) < self.n_exported {
                out.extend(glib::printf_u(
                    &tr("\nExported symbols (%1$u, first %2$u shown)\n"),
                    &[self.n_exported, self.exported.len() as u32],
                ));
            } else {
                out.extend(glib::printf_u(&tr("\nExported symbols (%u)\n"), &[self.n_exported]));
            }
            for name in &self.exported {
                out.extend_from_slice(b"  ");
                out.extend_from_slice(&c(name));
                out.push(b'\n');
            }
        }
        // The C string ends at a NUL the text may hold
        glib::until_nul(&out).to_vec()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(elf_info_machine_name(62), b"x86-64");
        assert_eq!(elf_info_machine_name(0), b"none");
        assert_eq!(elf_info_machine_name(999), b"machine 999");
        let mut out = Vec::new();
        add_field(&mut out, "Él".as_bytes(), b"v");
        assert_eq!(out, "Él             v\n".as_bytes());
        assert_eq!(table_string(Some(b"ab\0cd\0\0"), 6, 3).unwrap(), b"cd");
        assert_eq!(table_string(Some(b"ab\0"), 2, 2), None);
    }

    #[test]
    fn not_elf() {
        let mut f = |_: u64, _: &mut [u8]| false;
        assert!(elf_info_read(&mut f).is_err());
    }
}

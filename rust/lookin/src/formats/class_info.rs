//! Java bytecode (.class): the class, its fields and methods
//! (formats/class_info.rs)

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::gettext::tr;
use crate::glib;
use crate::preview::preview_doc::DocWriter;
use crate::preview::preview_doc::PreviewStyle;

const JAVA_CLASS_MAGIC: u32 = 0xCAFEBABE;
const MAX_FIELDS_SHOWN: u32 = 200;
const MAX_METHODS_SHOWN: u32 = 300;
/// What a class file declares (names with dots: "java.lang.String")
#[derive(Debug, Default)]
pub struct ClassInfo {
    pub major: u16,
    pub minor: u16,
    pub access_flags: u16,
    pub this_class: Option<Vec<u8>>,
    /// None for java.lang.Object
    pub super_class: Option<Vec<u8>>,
    pub interfaces: Vec<Vec<u8>>,
    pub source_file: Option<Vec<u8>>,
    /// "public static final int MAX", at most MAX_FIELDS_SHOWN
    pub fields: Vec<Vec<u8>>,
    /// "public int count()", at most MAX_METHODS_SHOWN
    pub methods: Vec<Vec<u8>>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn has(&self, n: usize) -> bool {
        self.pos + n <= self.data.len()
    }

    fn u8(&mut self) -> Option<u8> {
        let v = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(v)
    }

    fn u16(&mut self) -> Option<u16> {
        self.has(2).then(|| {
            self.pos += 2;
            u16::from_be_bytes([self.data[self.pos - 2], self.data[self.pos - 1]])
        })
    }

    fn u32(&mut self) -> Option<u32> {
        self.has(4).then(|| {
            self.pos += 4;
            u32::from_be_bytes(self.data[self.pos - 4..self.pos].try_into().unwrap_or_default())
        })
    }

    fn skip(&mut self, n: usize) -> bool {
        if !self.has(n) {
            return false;
        }
        self.pos += n;
        true
    }

    fn more(&self) -> bool {
        self.pos < self.data.len()
    }

    /// Skip the attributes of a field or method (stop at the first that
    /// does not fit)
    fn skip_attributes(&mut self, n: u16) {
        for _ in 0..n {
            let ok = self.u16().is_some() && self.u32().is_some_and(|len| self.skip(len as usize));
            if !ok {
                break;
            }
        }
    }
}

#[derive(Clone, Default)]
struct CpEntry {
    tag: u8,
    str: Option<Vec<u8>>,
    idx1: u16,
    idx2: u16,
}

fn cp_utf8(cp: &[CpEntry], idx: u16) -> Option<&[u8]> {
    let e = cp.get(idx as usize).filter(|e| idx != 0 && e.tag == 1)?;
    e.str.as_deref()
}

fn cp_class_name(cp: &[CpEntry], idx: u16) -> Option<&[u8]> {
    let e = cp.get(idx as usize).filter(|e| idx != 0 && e.tag == 7)?;
    cp_utf8(cp, e.idx1)
}

fn class_name(raw: &[u8]) -> Vec<u8> {
    raw.iter().map(|&c| if c == b'/' { b'.' } else { c }).collect()
}

fn java_version_name(major: u16) -> Option<&'static str> {
    Some(match major {
        45 => "Java 1.1",
        46 => "Java 1.2",
        47 => "Java 1.3",
        48 => "Java 1.4",
        49 => "Java 5",
        50 => "Java 6",
        51 => "Java 7",
        52 => "Java 8",
        53 => "Java 9",
        54 => "Java 10",
        55 => "Java 11 (LTS)",
        56 => "Java 12",
        57 => "Java 13",
        58 => "Java 14",
        59 => "Java 15",
        60 => "Java 16",
        61 => "Java 17 (LTS)",
        62 => "Java 18",
        63 => "Java 19",
        64 => "Java 20",
        65 => "Java 21 (LTS)",
        66 => "Java 22",
        67 => "Java 23",
        68 => "Java 24",
        69 => "Java 25 (LTS)",
        _ => return None,
    })
}

/// The type at d[*p..] of a descriptor, *p moved past it
fn descriptor_type(d: &[u8], p: &mut usize) -> Vec<u8> {
    let at = |i: usize| d.get(i).copied().unwrap_or(0);
    let mut dims = 0;
    while at(*p) == b'[' {
        dims += 1;
        *p += 1;
    }
    let ch = at(*p);
    if ch != 0 {
        *p += 1;
    }
    let mut s: Vec<u8> = match ch {
        b'B' => b"byte".to_vec(),
        b'C' => b"char".to_vec(),
        b'D' => b"double".to_vec(),
        b'F' => b"float".to_vec(),
        b'I' => b"int".to_vec(),
        b'J' => b"long".to_vec(),
        b'S' => b"short".to_vec(),
        b'Z' => b"boolean".to_vec(),
        b'V' => b"void".to_vec(),
        b'L' => match d[*p..].iter().position(|&c| c == b';') {
            Some(semi) => {
                let name = class_name(&d[*p..*p + semi]);
                *p += semi + 1;
                name.strip_prefix(b"java.lang.").map_or(name.clone(), <[u8]>::to_vec)
            }
            None => {
                *p = d.len();
                b"Object".to_vec()
            }
        },
        _ => b"?".to_vec(),
    };
    for _ in 0..dims {
        s.extend_from_slice(b"[]");
    }
    s
}

fn method_signature(name: &[u8], desc: &[u8]) -> Vec<u8> {
    if desc.first() != Some(&b'(') {
        return name.to_vec();
    }
    let mut p = 1;
    let mut args = b"(".to_vec();
    let mut first = true;
    while p < desc.len() && desc[p] != b')' {
        if !first {
            args.extend_from_slice(b", ");
        }
        args.extend(descriptor_type(desc, &mut p));
        first = false;
    }
    args.push(b')');
    if desc.get(p) == Some(&b')') {
        p += 1;
    }
    let ret = descriptor_type(desc, &mut p);
    match name {
        b"<init>" => [&b"new "[..], &args].concat(),
        b"<clinit>" => tr("static block").into_bytes(),
        _ => [&ret[..], b" ", name, &args].concat(),
    }
}

fn member_flags(flags: u16) -> Vec<u8> {
    let names: [(u16, &str); 8] = [
        (0x0001, "public "),
        (0x0002, "private "),
        (0x0004, "protected "),
        (0x0008, "static "),
        (0x0010, "final "),
        (0x0400, "abstract "),
        (0x0040, "volatile "),
        (0x0080, "transient "),
    ];
    names.iter().filter(|(bit, _)| flags & bit != 0).flat_map(|(_, n)| n.bytes()).collect()
}

fn fail(message: String) -> Result<ClassInfo, ParseError> {
    Err(message.into())
}

impl Reader<'_> {
    /// The constant pool, None when it is corrupted
    fn read_pool(&mut self, count: u16) -> Option<Vec<CpEntry>> {
        let mut cp = vec![CpEntry::default(); count as usize];
        // u16: a long entry in the last slot can wrap the index
        let mut i: u16 = 1;
        while i < count {
            let tag = self.u8()?;
            cp[i as usize].tag = tag;
            let ok = match tag {
                1 => {
                    let ulen = self.u16()? as usize;
                    if !self.has(ulen) {
                        return None;
                    }
                    // g_strndup(): up to a NUL
                    cp[i as usize].str = Some(glib::until_nul(&self.data[self.pos..self.pos + ulen]).to_vec());
                    self.pos += ulen;
                    true
                }
                3 | 4 => self.skip(4),
                5 | 6 => {
                    // 8-byte entries take two slots
                    i = i.wrapping_add(1);
                    self.skip(8)
                }
                7 | 8 | 16 | 19 | 20 => self.u16().map(|v| cp[i as usize].idx1 = v).is_some(),
                9..=12 | 17 | 18 => match (self.u16(), self.u16()) {
                    (Some(a), Some(b)) => {
                        cp[i as usize].idx1 = a;
                        cp[i as usize].idx2 = b;
                        true
                    }
                    (Some(a), None) => {
                        cp[i as usize].idx1 = a;
                        false
                    }
                    _ => false,
                },
                15 => self.skip(3),
                _ => false,
            };
            if !ok {
                return None;
            }
            i = i.wrapping_add(1);
        }
        Some(cp)
    }
}

/// The class file data, or why it cannot be read
pub fn class_info_parse(data: &[u8]) -> Result<ClassInfo, ParseError> {
    if data.len() < 10 {
        return fail(tr("file too small for Java class"));
    }
    let mut r = Reader { data, pos: 0 };
    let magic = r.u32().unwrap_or(0);
    if magic != JAVA_CLASS_MAGIC {
        return Err(glib::printf_u(&tr("not a Java class (bad magic 0x%08X)"), &[magic]).into());
    }
    let (Some(minor), Some(major)) = (r.u16(), r.u16()) else { return fail(tr("truncated class header")) };
    let cp_count = r.u16().unwrap_or(0);
    if cp_count == 0 {
        return fail(tr("invalid constant pool count"));
    }
    let Some(cp) = r.read_pool(cp_count) else { return fail(tr("corrupted constant pool")) };
    let (Some(access_flags), Some(this_idx), Some(super_idx), Some(interfaces_count)) =
        (r.u16(), r.u16(), r.u16(), r.u16())
    else {
        return fail(tr("truncated class declaration"));
    };
    let mut info = ClassInfo { major, minor, access_flags, ..ClassInfo::default() };
    info.this_class = cp_class_name(&cp, this_idx).map(class_name);
    info.super_class = cp_class_name(&cp, super_idx).filter(|s| *s != b"java/lang/Object").map(class_name);
    for _ in 0..interfaces_count {
        if let Some(idx) = r.u16() {
            if let Some(n) = cp_class_name(&cp, idx) {
                info.interfaces.push(class_name(n));
            }
        }
    }
    // Fields
    let fields = &mut info.fields;
    if let Some(count) = r.u16() {
        let mut i = 0;
        while i < count && r.more() {
            let (Some(flags), Some(name), Some(desc), Some(attrs)) = (r.u16(), r.u16(), r.u16(), r.u16()) else {
                break;
            };
            if let (Some(name), Some(desc)) = (cp_utf8(&cp, name), cp_utf8(&cp, desc)) {
                if (fields.len() as u32) < MAX_FIELDS_SHOWN {
                    let ty = descriptor_type(desc, &mut 0);
                    fields.push([&member_flags(flags)[..], &ty, b" ", name].concat());
                }
            }
            r.skip_attributes(attrs);
            i += 1;
        }
    }
    // Methods
    let methods = &mut info.methods;
    if let Some(count) = r.u16() {
        let mut i = 0;
        while i < count && r.more() {
            let (Some(flags), Some(name), Some(desc), Some(attrs)) = (r.u16(), r.u16(), r.u16(), r.u16()) else {
                break;
            };
            if let (Some(name), Some(desc)) = (cp_utf8(&cp, name), cp_utf8(&cp, desc)) {
                if (methods.len() as u32) < MAX_METHODS_SHOWN {
                    methods.push([member_flags(flags), method_signature(name, desc)].concat());
                }
            }
            r.skip_attributes(attrs);
            i += 1;
        }
    }
    // Attributes (look for SourceFile)
    if let Some(count) = r.u16() {
        let mut a = 0;
        while a < count && r.more() {
            let (Some(name), Some(alen)) = (r.u16(), r.u32()) else { break };
            if cp_utf8(&cp, name) == Some(b"SourceFile") && alen == 2 {
                if let Some(sidx) = r.u16() {
                    info.source_file = cp_utf8(&cp, sidx).map(<[u8]>::to_vec);
                }
            } else if !r.skip(alen as usize) {
                break;
            }
            a += 1;
        }
    }
    Ok(info)
}

/// The preview of a class file, or why it cannot be read
pub fn class_info_append(doc: &mut DocWriter, data: &[u8]) -> Result<(), ParseError> {
    let i = class_info_parse(data)?;
    doc.set_layout(true, false);
    let (major, minor) = (i.major as u32, i.minor as u32);
    let target = match java_version_name(i.major) {
        Some(v) => glib::printf_su(&tr("%1$s (class %2$u.%3$u)"), v.as_bytes(), &[major, minor]),
        None => glib::printf_u(&tr("class %1$u.%2$u"), &[major, minor]),
    };
    doc.field(tr("Class").as_bytes(), i.this_class.as_deref().unwrap_or(b"(unnamed)"));
    doc.field(tr("Target").as_bytes(), &target);
    if let Some(s) = &i.super_class {
        doc.field(tr("Extends").as_bytes(), s);
    }
    if !i.interfaces.is_empty() {
        doc.field(tr("Implements").as_bytes(), &i.interfaces.join(&b", "[..]));
    }
    if let Some(s) = &i.source_file {
        doc.field(tr("Source file").as_bytes(), s);
    }
    for (list, title) in [(&i.fields, tr("Fields (%u)")), (&i.methods, tr("Methods (%u)"))] {
        if list.is_empty() {
            continue;
        }
        doc.section(&glib::printf_u(&title, &[list.len() as u32]));
        for m in list {
            doc.append_styled(PreviewStyle::Plain, b"  ");
            doc.append_styled(PreviewStyle::Plain, m);
            doc.append(b"\n");
        }
    }
    Ok(())
}

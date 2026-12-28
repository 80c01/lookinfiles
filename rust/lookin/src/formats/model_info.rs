//! Weights of machine learning models (.safetensors, .gguf): their details
//! and the list of their tensors (formats/model_info.rs). Only the header is
//! read: these files are often many gigabytes.

#![forbid(unsafe_code)]

use crate::core::parse_error::ParseError;
use crate::formats::byte_source::{ByteSource, Fields};
use crate::formats::json_view::JsonValue;
use crate::gettext::{ntr, tr};
use crate::glib;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter};

/// Rows of the list of tensors
const MAX_ROWS: usize = 2000;
/// Limits against damaged files
const MAX_JSON_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TENSORS: u64 = 1_000_000;
const MAX_DETAILS: u64 = 65536;
const MAX_STRING: u64 = 16 * 1024 * 1024;
/// Characters of a value shown
const MAX_VALUE: usize = 200;
/// Bytes read at a time from a GGUF header
const CHUNK: usize = 256 * 1024;

/// A tensor of a model
#[derive(Debug, PartialEq, Eq)]
pub struct Tensor {
    pub name: String,
    pub kind: String,
    pub shape: Vec<u64>,
}

impl Tensor {
    pub fn parameters(&self) -> u64 {
        self.shape.iter().fold(1, |n, &d| n.saturating_mul(d))
    }
}

/// What a file of weights says of itself
#[derive(Debug, Default)]
pub struct ModelInfo {
    /// "GGUF 3"
    pub format: String,
    pub details: Vec<(String, String)>,
    pub tensors: Vec<Tensor>,
}

fn damaged() -> ParseError {
    tr("Not a file of model weights, or a damaged one").into()
}

/// The value on one line, cut when long
fn short(text: &str) -> String {
    let line = text.replace(['\r', '\n', '\t'], " ");
    match line.char_indices().nth(MAX_VALUE) {
        Some((end, _)) => format!("{}…", &line[..end]),
        None => line,
    }
}

// --- safetensors ---

/// The details of a safetensors file: the length of a JSON header, then
/// that header
pub fn safetensors_read(source: &mut ByteSource) -> Result<ModelInfo, ParseError> {
    let len = source.read(0, 8).and_then(|b| Fields::le(&b).u64(0)).ok_or_else(damaged)?;
    if len > MAX_JSON_BYTES {
        return Err(damaged());
    }
    let text = source.read(8, len as usize).ok_or_else(damaged)?;
    let root = JsonValue::parse(&text)?;
    let mut info = ModelInfo { format: "safetensors".into(), ..Default::default() };
    let text_of = |v: Option<Vec<u8>>| glib::lossy(&v.unwrap_or_default());
    for item in (0..root.len()).filter_map(|i| root.item(i)) {
        let name = text_of(item.key_text());
        if name == "__metadata__" {
            for detail in (0..item.len()).filter_map(|i| item.item(i)) {
                info.details.push((text_of(detail.key_text()), short(&text_of(detail.text()))));
            }
            continue;
        }
        let (Some(kind), Some(shape)) = (item.get(b"dtype"), item.get(b"shape")) else { continue };
        let shape = (0..shape.len()).filter_map(|i| shape.item(i)).map(|n| n.number() as u64).collect();
        info.tensors.push(Tensor { name, kind: text_of(kind.string()), shape });
    }
    Ok(info)
}

// --- GGUF ---

/// The header of a GGUF file read in order, a part of the file at a time
struct Stream<'a, 'b> {
    source: &'a mut ByteSource<'b>,
    /// Bytes read, those from pos on not used yet
    buffer: Vec<u8>,
    pos: usize,
    /// The offset in the file after the buffer
    next: u64,
}

impl Stream<'_, '_> {
    fn take(&mut self, len: usize) -> Option<&[u8]> {
        if self.buffer.len() - self.pos < len {
            self.buffer.drain(..self.pos);
            self.pos = 0;
            let more = self.source.read_up_to(self.next, CHUNK.max(len));
            self.next += more.len() as u64;
            self.buffer.extend(more);
        }
        let bytes = self.buffer.get(self.pos..self.pos.checked_add(len)?)?;
        self.pos += len;
        Some(bytes)
    }

    fn u32(&mut self) -> Option<u32> {
        Fields::le(self.take(4)?).u32(0)
    }

    fn u64(&mut self) -> Option<u64> {
        Fields::le(self.take(8)?).u64(0)
    }

    fn string(&mut self) -> Option<String> {
        let len = self.u64().filter(|&n| n <= MAX_STRING)?;
        Some(glib::lossy(self.take(len as usize)?))
    }

    /// A value of a type; the lists, long ones (vocabularies), as their size
    fn value(&mut self, kind: u32, depth: u32) -> Option<String> {
        Some(match kind {
            0 => self.take(1)?[0].to_string(),
            1 => (self.take(1)?[0] as i8).to_string(),
            2 => Fields::le(self.take(2)?).u16(0)?.to_string(),
            3 => (Fields::le(self.take(2)?).u16(0)? as i16).to_string(),
            4 => self.u32()?.to_string(),
            5 => (self.u32()? as i32).to_string(),
            6 => f32::from_bits(self.u32()?).to_string(),
            7 => if self.take(1)?[0] != 0 { "true" } else { "false" }.into(),
            8 => self.string()?,
            9 if depth < 4 => {
                let (item, count) = (self.u32()?, self.u64()?);
                let mut first = Vec::new();
                for i in 0..count {
                    let value = self.value(item, depth + 1)?;
                    if i < 8 {
                        first.push(value);
                    }
                }
                if count > first.len() as u64 {
                    glib::lossy(&glib::printf_s(&ntr("%s value", "%s values", count), &count_text(count)))
                } else {
                    format!("[{}]", first.join(", "))
                }
            }
            10 => self.u64()?.to_string(),
            11 => (self.u64()? as i64).to_string(),
            12 => f64::from_bits(self.u64()?).to_string(),
            _ => return None,
        })
    }
}

/// The names of the types of ggml, by number
fn ggml_type(kind: u32) -> String {
    const NAMES: [&str; 40] = [
        "F32", "F16", "Q4_0", "Q4_1", "", "", "Q5_0", "Q5_1", "Q8_0", "Q8_1", "Q2_K", "Q3_K", "Q4_K", "Q5_K", "Q6_K",
        "Q8_K", "IQ2_XXS", "IQ2_XS", "IQ3_XXS", "IQ1_S", "IQ4_NL", "IQ3_S", "IQ2_S", "IQ2_M", "I8", "I16", "I32",
        "I64", "F64", "IQ1_M", "BF16", "", "", "", "TQ1_0", "TQ2_0", "", "", "", "MXFP4",
    ];
    match NAMES.get(kind as usize) {
        Some(name) if !name.is_empty() => (*name).into(),
        _ => format!("type {kind}"),
    }
}

/// The details of a GGUF file
pub fn gguf_read(source: &mut ByteSource) -> Result<ModelInfo, ParseError> {
    let mut s = Stream { source, buffer: Vec::new(), pos: 0, next: 0 };
    if s.take(4) != Some(b"GGUF") {
        return Err(damaged());
    }
    let version = s.u32().ok_or_else(damaged)?;
    if !(2..=3).contains(&version) {
        return Err(glib::printf_u(&tr("GGUF version %u cannot be read"), &[version]).into());
    }
    let mut info = ModelInfo { format: format!("GGUF {version}"), ..Default::default() };
    read_gguf(&mut s, &mut info).ok_or_else(damaged)?;
    Ok(info)
}

fn read_gguf(s: &mut Stream, info: &mut ModelInfo) -> Option<()> {
    let (n_tensors, n_details) = (s.u64()?, s.u64()?);
    if n_tensors > MAX_TENSORS || n_details > MAX_DETAILS {
        return None;
    }
    for _ in 0..n_details {
        let key = s.string()?;
        let kind = s.u32()?;
        let value = s.value(kind, 0)?;
        info.details.push((key, short(&value)));
    }
    for _ in 0..n_tensors {
        let name = s.string()?;
        let n = s.u32().filter(|&n| n <= 8)?;
        let mut shape = (0..n).map(|_| s.u64()).collect::<Option<Vec<_>>>()?;
        shape.reverse(); // as the other libraries write it: rows first
        let kind = ggml_type(s.u32()?);
        s.u64()?; // where its values are
        info.tensors.push(Tensor { name, kind, shape });
    }
    Some(())
}

// --- Shown ---

/// "7.25 B", "331 M": a number of parameters
fn parameters_text(n: u64) -> String {
    match n {
        1_000_000_000.. => format!("{:.2} B", n as f64 / 1e9),
        1_000_000.. => format!("{:.1} M", n as f64 / 1e6),
        _ => glib::lossy(&count_text(n)),
    }
}

impl ModelInfo {
    /// The types of the tensors with their share of the parameters, the
    /// largest first
    fn types_text(&self, total: u64) -> String {
        let mut types: Vec<(&str, u64)> = Vec::new();
        for t in &self.tensors {
            match types.iter_mut().find(|(k, _)| *k == t.kind) {
                Some((_, n)) => *n = n.saturating_add(t.parameters()),
                None => types.push((&t.kind, t.parameters())),
            }
        }
        types.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
        let share = |n: u64| n as f64 * 100.0 / total.max(1) as f64;
        types.iter().map(|&(k, n)| format!("{k} ({:.1} %)", share(n))).collect::<Vec<_>>().join(" · ")
    }

    /// Write the details, without the title
    pub fn append(&self, doc: &mut DocWriter) {
        doc.set_layout(true, false);
        let total = self.tensors.iter().fold(0u64, |n, t| n.saturating_add(t.parameters()));
        doc.field(tr("Format").as_bytes(), self.format.as_bytes());
        doc.field(tr("Parameters").as_bytes(), parameters_text(total).as_bytes());
        doc.field(tr("Tensors").as_bytes(), &count_text(self.tensors.len() as u64));
        if !self.tensors.is_empty() {
            doc.field(tr("Types").as_bytes(), self.types_text(total).as_bytes());
        }
        if !self.details.is_empty() {
            doc.section(tr("Metadata").as_bytes());
            let mut table = DocTable::new(2);
            table.set_max_cell_width(MAX_VALUE as u32);
            table.set_header(&[tr("Key"), tr("Value")]);
            for (key, value) in &self.details {
                table.add_row(&[key, value]);
            }
            doc.add_table(&table);
        }
        if self.tensors.is_empty() {
            return;
        }
        doc.section(tr("Tensors").as_bytes());
        let mut table = DocTable::new(4);
        table.set_max_cell_width(80);
        table.set_right_aligned(3);
        table.set_header(&[tr("Name"), tr("Type"), tr("Shape"), tr("Parameters")]);
        for t in self.tensors.iter().take(MAX_ROWS) {
            let shape = t.shape.iter().map(u64::to_string).collect::<Vec<_>>().join(" × ");
            let count = glib::lossy(&count_text(t.parameters()));
            table.add_row(&[t.name.as_str(), t.kind.as_str(), shape.as_str(), count.as_str()]);
        }
        doc.add_table(&table);
        if self.tensors.len() > MAX_ROWS {
            doc.note(&glib::printf_s(&tr("\nShowing the first %s rows."), &count_text(MAX_ROWS as u64)));
        }
    }
}

//! Apache Parquet preview (formats/parquet_view.rs)

#![forbid(unsafe_code)]

use super::parquet_codec::io_error;
use super::parquet_meta::{
    parquet_codec_name, parquet_encoding_name, parquet_leaf_type, parquet_meta_parse, ParquetMeta,
};
use super::parquet_pages::{parquet_column_read, ParquetRead};
use crate::gettext::{ctr, ntr, tr};
use crate::glib::{self, printf_strs};
use crate::preview::preview_doc::PreviewStyle;
use crate::preview::preview_doc::{count_text, DocTable, DocWriter};
use gtk4::gio::prelude::*;
use gtk4::gio::{Cancellable, IOErrorEnum};
use gtk4::glib::Error;
use std::ffi::{c_int, CStr};

/// Rows shown
const ROWS: u32 = 100;
/// Columns shown
const COLUMNS: u32 = 64;
/// Largest footer read
const FOOTER_MAX: u32 = 64 * 1024 * 1024;
/// Row groups listed
const ROW_GROUPS_SHOWN: u32 = 100;
const ENCODING_COUNT: c_int = 10;

/// A file to read: its bytes through read, its size
struct Source<'a, 'r> {
    read: &'a mut ParquetRead<'r>,
    size: u64,
    cancellable: Option<&'a Cancellable>,
}

impl Source<'_, '_> {
    fn read(&mut self, offset: u64, buf: &mut [u8]) -> bool {
        (self.read)(offset, buf)
    }

    fn cancelled(&self) -> bool {
        self.cancellable.is_some_and(|c| c.is_cancelled())
    }
}

// --- Parts of the preview ---

/// The codecs used, by name ("SNAPPY", "GZIP, ZSTD")
fn codecs_text(meta: &ParquetMeta) -> Vec<u8> {
    let mut seen = 0u32;
    for g in &meta.row_groups {
        for c in &g.chunks {
            if (0..32).contains(&c.codec) {
                seen |= 1 << c.codec;
            }
        }
    }
    let mut s = Vec::new();
    for codec in (0..32).filter(|c| seen & (1u32 << c) != 0) {
        if !s.is_empty() {
            s.extend_from_slice(b", ");
        }
        s.extend_from_slice(parquet_codec_name(codec).to_bytes());
    }
    s
}

fn append_summary(doc: &mut DocWriter, meta: &ParquetMeta) {
    let num_rows = meta.num_rows.max(0) as u64;
    let (n_leaves, n_groups) = (meta.leaves.len() as u64, meta.row_groups.len() as u64);
    let rows = printf_strs(&ntr("%s row", "%s rows", num_rows), &[&count_text(num_rows)]);
    let cols = printf_strs(&ntr("%s column", "%s columns", n_leaves), &[&count_text(n_leaves)]);
    let groups = printf_strs(&ntr("%s row group", "%s row groups", n_groups), &[&count_text(n_groups)]);
    let codecs = codecs_text(meta);
    // TRANSLATORS: "1,000 rows × 9 columns · 2 row groups · SNAPPY"
    let line = if codecs.is_empty() {
        printf_strs(&tr("%1$s × %2$s · %3$s\n\n"), &[&rows, &cols, &groups])
    } else {
        printf_strs(&tr("%1$s × %2$s · %3$s · %4$s\n\n"), &[&rows, &cols, &groups, &codecs])
    };
    doc.append_styled(PreviewStyle::Dim, &line);
}

/// The first rows, one column after the other; notes for the columns that
/// could not be read
fn append_rows(doc: &mut DocWriter, m: &ParquetMeta, src: &mut Source) {
    let n_leaves = m.leaves.len() as u32;
    let n_cols = n_leaves.min(COLUMNS);
    let n_rows = m.num_rows.clamp(0, ROWS as i64) as u32;
    let mut columns: Vec<Vec<Option<Vec<u8>>>> = Vec::new();
    let mut problems = Vec::new();
    let size = src.size;
    for c in 0..n_cols {
        let mut cells = Vec::new();
        if !src.cancelled() {
            if let Err(error) = parquet_column_read(m, c, &mut *src.read, size, n_rows, &mut cells) {
                let label = &m.leaves[c as usize].label;
                // TRANSLATORS: "Column city: SNAPPY compression is not supported."
                problems.push(printf_strs(&tr("Column %1$s: %2$s."), &[label, error.message().as_bytes()]));
            }
        }
        columns.push(cells);
    }
    let mut table = DocTable::new(n_cols.max(1));
    let header: Vec<&[u8]> = m.leaves[..n_cols as usize].iter().map(|l| &l.label[..]).collect();
    table.set_header(&header);
    table.set_row_numbers(true);
    for r in 0..n_rows as usize {
        let row: Vec<&[u8]> =
            columns.iter().map(|column| column.get(r).and_then(|c| c.as_deref()).unwrap_or(b"null")).collect();
        table.add_row(&row);
    }
    doc.add_table(&table);
    if (n_rows as i64) < m.num_rows {
        doc.note(&printf_strs(
            &tr("First %1$s of %2$s rows."),
            &[&count_text(n_rows as u64), &count_text(m.num_rows as u64)],
        ));
    }
    if n_cols < n_leaves {
        doc.note(&printf_strs(
            &tr("First %1$s of %2$s columns."),
            &[&count_text(n_cols as u64), &count_text(n_leaves as u64)],
        ));
    }
    for p in &problems {
        doc.note(p);
    }
}

fn repetition_name(repetition: c_int) -> Vec<u8> {
    match repetition {
        0 => ctr("parquet column", "required").into_bytes(),
        1 => ctr("parquet column", "optional").into_bytes(),
        2 => ctr("parquet column", "repeated").into_bytes(),
        _ => Vec::new(),
    }
}

fn append_schema(doc: &mut DocWriter, m: &ParquetMeta) {
    doc.section(tr("Schema").as_bytes());
    let mut table = DocTable::new(6);
    table.set_header(
        &[tr("Column"), tr("Type"), tr("Repetition"), tr("Encodings"), tr("Compression"), tr("Size")]
            .map(|h| h.into_bytes()),
    );
    table.set_right_aligned(5);
    table.set_max_cell_width(60);
    for (l, leaf) in m.leaves.iter().enumerate() {
        let mut encodings = 0u32;
        let mut codec = -1;
        let mut size = 0i64;
        for g in &m.row_groups {
            let Some(chunk) = g.chunks.get(l) else { continue };
            encodings |= chunk.encodings;
            size = size.wrapping_add(chunk.compressed_size);
            if codec < 0 {
                codec = chunk.codec;
            }
        }
        let mut enc = Vec::new();
        for e in (0..ENCODING_COUNT).filter(|e| encodings & (1u32 << e) != 0) {
            if !enc.is_empty() {
                enc.extend_from_slice(b", ");
            }
            enc.extend_from_slice(parquet_encoding_name(e).to_bytes());
        }
        let kind = parquet_leaf_type(m, leaf);
        let size_text = glib::format_size(size.max(0) as u64);
        let repetition = m.nodes[leaf.node as usize].repetition;
        let codec_name: &CStr = if codec >= 0 { parquet_codec_name(codec) } else { c"" };
        table.add_row(&[&leaf.label[..], &kind, &repetition_name(repetition), &enc, codec_name.to_bytes(), &size_text]);
    }
    doc.add_table(&table);
}

fn append_row_groups(doc: &mut DocWriter, m: &ParquetMeta) {
    let n_groups = m.row_groups.len() as u32;
    if n_groups == 0 {
        return;
    }
    doc.section(tr("Row groups").as_bytes());
    let mut table = DocTable::new(4);
    table.set_header(&[b"#".to_vec(), tr("Rows").into_bytes(), tr("Size").into_bytes(), tr("Compressed").into_bytes()]);
    for i in 1..4 {
        table.set_right_aligned(i);
    }
    let shown = n_groups.min(ROW_GROUPS_SHOWN);
    for (g, rg) in m.row_groups[..shown as usize].iter().enumerate() {
        let index = (g + 1).to_string();
        let rows = count_text(rg.num_rows.max(0) as u64);
        let size = glib::format_size(rg.total_byte_size.max(0) as u64);
        let compressed = glib::format_size(rg.compressed_size.max(0) as u64);
        table.add_row(&[index.as_bytes(), &rows, &size, &compressed]);
    }
    doc.add_table(&table);
    if shown < n_groups {
        let total = count_text(n_groups as u64);
        doc.note(&glib::printf(&tr("First %1$u of %2$s row groups."), &[glib::Arg::U(shown), glib::Arg::S(&total)]));
    }
}

fn append_file_details(doc: &mut DocWriter, m: &ParquetMeta, footer_len: u32) {
    doc.section(tr("File").as_bytes());
    doc.field(tr("Format version").as_bytes(), m.version.to_string().as_bytes());
    doc.field(tr("Created by").as_bytes(), m.created_by.as_deref().unwrap_or_default());
    doc.field(tr("Footer").as_bytes(), &glib::format_size(footer_len as u64));
    if m.keys.is_empty() {
        return;
    }
    doc.section(tr("Metadata").as_bytes());
    let mut table = DocTable::new(2);
    table.set_header(&[tr("Key"), tr("Value")].map(|h| h.into_bytes()));
    table.set_max_cell_width(100);
    for (key, value) in m.keys.iter().zip(&m.values) {
        let value = value.as_deref().unwrap_or_default();
        let text = if key == b"ARROW:schema" {
            // A base64 FlatBuffer: its size says enough
            printf_strs(&tr("Arrow schema (%s)"), &[&glib::format_size(value.len() as u64)])
        } else {
            value[..value.len().min(1024)].iter().map(|&b| if b < 0x20 { b' ' } else { b }).collect()
        };
        table.add_row(&[&key[..], &text]);
    }
    doc.add_table(&table);
}

fn invalid(message: std::ffi::CString) -> Error {
    io_error(IOErrorEnum::InvalidData, message.as_bytes())
}

fn append(doc: &mut DocWriter, src: &mut Source) -> Result<(), Error> {
    let mut head = [0u8; 4];
    let mut tail = [0u8; 8];
    let size = src.size;
    if size < 12 || !src.read(0, &mut head) || !src.read(size - 8, &mut tail) || (&head != b"PAR1" && &head != b"PARE")
    {
        return Err(invalid(tr("not a Parquet file")));
    }
    if &tail[4..] == b"PARE" {
        doc.field(
            tr("Encryption").as_bytes(),
            tr("Encrypted footer: the schema and the data cannot be read.").as_bytes(),
        );
        return Ok(());
    }
    let footer_len = u32::from_le_bytes([tail[0], tail[1], tail[2], tail[3]]);
    if &tail[4..] != b"PAR1" || footer_len == 0 || footer_len as u64 > size - 12 || footer_len > FOOTER_MAX {
        return Err(invalid(tr("invalid Parquet footer")));
    }
    let mut footer = vec![0u8; footer_len as usize];
    if !src.read(size - 8 - footer_len as u64, &mut footer) {
        return Err(invalid(tr("invalid Parquet footer")));
    }
    let meta = parquet_meta_parse(&footer).map_err(|m| io_error(IOErrorEnum::InvalidData, &m))?;
    drop(footer);
    append_summary(doc, &meta);
    append_rows(doc, &meta, src);
    append_schema(doc, &meta);
    append_row_groups(doc, &meta);
    append_file_details(doc, &meta, footer_len);
    Ok(())
}

/// The preview of a Parquet file in memory, or why it cannot be read
pub fn parquet_view_append_bytes(doc: &mut DocWriter, data: &[u8]) -> Result<(), Error> {
    let mut read = |offset: u64, buf: &mut [u8]| {
        let len = buf.len();
        if offset > data.len() as u64 || len > data.len() - offset as usize {
            return false;
        }
        buf.copy_from_slice(&data[offset as usize..offset as usize + len]);
        true
    };
    let mut src = Source { read: &mut read, size: data.len() as u64, cancellable: None };
    append(doc, &mut src)
}

/// The preview of a Parquet file (only its footer and first pages are
/// read), or why it cannot be read
pub fn parquet_view_append_file(
    doc: &mut DocWriter,
    file: &gtk4::gio::File,
    cancellable: Option<&Cancellable>,
) -> Result<(), Error> {
    let stream = file.read(cancellable)?;
    let info = stream.query_info("standard::size", cancellable)?;
    let mut read = |offset: u64, buf: &mut [u8]| {
        let len = buf.len();
        if offset > i64::MAX as u64 || stream.seek(offset as i64, gtk4::glib::SeekType::Set, cancellable).is_err() {
            return false;
        }
        matches!(stream.read_all(buf, cancellable), Ok((got, None)) if got == len)
    };
    let mut src = Source { read: &mut read, size: info.size().max(0) as u64, cancellable };
    append(doc, &mut src)
}

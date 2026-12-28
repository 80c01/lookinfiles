//! The streams of an ORC file (formats/orc_streams.rs): the bytes unpacked
//! as they are asked for, the runs of bytes, of booleans and of integers
//! (both versions), and the messages of Protocol Buffers

#![forbid(unsafe_code)]

use super::byte_source::ByteSource;
use super::parquet_codec::{unpack_block, BlockCodec};
use std::cell::RefCell;

/// Bytes read at once of a stream that is not packed
const WINDOW: u64 = 16 * 1024;

/// The file, read from several places
pub type SharedSource<'s> = RefCell<ByteSource<'s>>;

// --- Protocol Buffers ---

/// The value of a field: a number, or bytes
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ProtoValue<'a> {
    Number(u64),
    Bytes(&'a [u8]),
}

/// The fields of a message, in their order; it ends at what is damaged
pub struct Proto<'a>(pub &'a [u8]);

fn varint(data: &mut &[u8]) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..64).step_by(7) {
        let (&b, rest) = data.split_first()?;
        *data = rest;
        v |= u64::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

impl<'a> Iterator for Proto<'a> {
    type Item = (u64, ProtoValue<'a>);

    fn next(&mut self) -> Option<Self::Item> {
        let tag = varint(&mut self.0)?;
        let mut take = |n: usize| {
            let part = self.0.get(..n)?;
            self.0 = &self.0[n..];
            Some(part)
        };
        let value = match tag & 7 {
            0 => ProtoValue::Number(varint(&mut self.0)?),
            1 => ProtoValue::Bytes(take(8)?),
            2 => {
                let n = usize::try_from(varint(&mut self.0)?).ok()?;
                let part = self.0.get(..n)?;
                self.0 = &self.0[n..];
                ProtoValue::Bytes(part)
            }
            5 => ProtoValue::Bytes(take(4)?),
            _ => return None,
        };
        Some((tag >> 3, value))
    }
}

impl<'a> Proto<'a> {
    pub fn number(data: &'a [u8], field: u64) -> u64 {
        let mut all = Proto(data).filter_map(|(f, v)| match v {
            ProtoValue::Number(n) if f == field => Some(n),
            _ => None,
        });
        all.next().unwrap_or(0)
    }

    pub fn parts(data: &'a [u8], field: u64) -> impl Iterator<Item = &'a [u8]> {
        Proto(data).filter_map(move |(f, v)| match v {
            ProtoValue::Bytes(b) if f == field => Some(b),
            _ => None,
        })
    }

    /// A repeated number, packed or not
    pub fn numbers(data: &'a [u8], field: u64) -> Vec<u64> {
        let mut all = Vec::new();
        for (f, v) in Proto(data).filter(|(f, _)| *f == field) {
            debug_assert_eq!(f, field);
            match v {
                ProtoValue::Number(n) => all.push(n),
                ProtoValue::Bytes(mut b) => {
                    while let Some(n) = varint(&mut b) {
                        all.push(n);
                    }
                }
            }
        }
        all
    }
}

// --- Bytes ---

/// How the file is packed: by blocks, each after a header of 3 bytes
#[derive(Clone, Copy, Debug)]
pub struct Packing {
    /// None: as it is
    pub codec: Option<BlockCodec>,
    pub block: usize,
}

pub struct Stream<'a, 's> {
    src: &'a SharedSource<'s>,
    packing: Packing,
    /// What is left to read in the file
    at: u64,
    end: u64,
    data: Vec<u8>,
    pos: usize,
}

impl<'a, 's> Stream<'a, 's> {
    pub fn new(src: &'a SharedSource<'s>, packing: Packing, at: u64, len: u64) -> Option<Stream<'a, 's>> {
        let end = at.checked_add(len).filter(|end| *end <= src.borrow().len())?;
        Some(Stream { src, packing, at, end, data: Vec::new(), pos: 0 })
    }

    /// Reads more of the stream; None at its end
    fn load(&mut self) -> Option<()> {
        let mut src = self.src.borrow_mut();
        self.data.drain(..self.pos);
        self.pos = 0;
        if self.at >= self.end {
            return None;
        }
        let Some(codec) = self.packing.codec else {
            let n = (self.end - self.at).min(WINDOW);
            self.data.extend(src.read(self.at, n as usize)?);
            self.at += n;
            return Some(());
        };
        let head = src.read(self.at, 3)?;
        let head = usize::from(head[0]) | (usize::from(head[1]) << 8) | (usize::from(head[2]) << 16);
        let len = head >> 1;
        let next = self.at + 3 + len as u64;
        if next > self.end {
            return None;
        }
        let part = src.read(self.at + 3, len)?;
        self.at = next;
        if head & 1 == 1 {
            self.data.extend(part);
        } else {
            self.data.extend(unpack_block(codec, &part, self.packing.block).ok()?);
        }
        Some(())
    }

    pub fn byte(&mut self) -> Option<u8> {
        while self.pos >= self.data.len() {
            self.load()?;
        }
        self.pos += 1;
        Some(self.data[self.pos - 1])
    }

    pub fn take(&mut self, n: usize) -> Option<Vec<u8>> {
        while self.data.len() - self.pos < n {
            self.load()?;
        }
        self.pos += n;
        Some(self.data[self.pos - n..self.pos].to_vec())
    }

    /// All that is left, None over max bytes
    pub fn all(mut self, max: usize) -> Option<Vec<u8>> {
        while self.at < self.end {
            self.load()?;
            if self.data.len() > max {
                return None;
            }
        }
        Some(self.data.split_off(self.pos))
    }

    /// A number of 7 bits a byte, of up to 128 bits
    pub fn varint(&mut self) -> Option<u128> {
        let mut v = 0u128;
        for shift in (0..128).step_by(7) {
            let b = self.byte()?;
            v |= u128::from(b & 0x7f) << shift;
            if b & 0x80 == 0 {
                return Some(v);
            }
        }
        None
    }

    /// n numbers of width bits, the first bits first, up to the next byte
    fn packed(&mut self, n: usize, width: u32) -> Option<Vec<u64>> {
        let (mut held, mut bits) = (0u128, 0u32);
        let mut all = Vec::with_capacity(n);
        for _ in 0..n {
            while bits < width {
                held = (held << 8) | u128::from(self.byte()?);
                bits += 8;
            }
            bits -= width;
            all.push((held >> bits) as u64 & (u64::MAX >> (64 - width)));
            held &= (1 << bits) - 1;
        }
        Some(all)
    }

    // --- Runs ---

    /// The first n bytes of runs of bytes
    pub fn byte_runs(&mut self, n: usize) -> Option<Vec<u8>> {
        let mut all = Vec::new();
        while all.len() < n {
            let head = self.byte()?;
            if head < 128 {
                let b = self.byte()?;
                all.resize(all.len() + head as usize + 3, b);
            } else {
                all.extend(self.take(256 - head as usize)?);
            }
        }
        all.truncate(n);
        Some(all)
    }

    pub fn booleans(&mut self, n: usize) -> Option<Vec<bool>> {
        let bytes = self.byte_runs(n.div_ceil(8))?;
        Some((0..n).map(|i| (bytes[i / 8] >> (7 - i % 8)) & 1 == 1).collect())
    }

    /// The first n integers of runs, of the second version or not
    pub fn integers(&mut self, n: usize, signed: bool, second: bool) -> Option<Vec<i64>> {
        let mut all = Vec::new();
        while all.len() < n {
            if second {
                self.run_v2(signed, &mut all)?;
            } else {
                self.run_v1(signed, &mut all)?;
            }
        }
        all.truncate(n);
        Some(all)
    }

    fn integer(&mut self, signed: bool) -> Option<i64> {
        let v = self.varint()? as u64;
        Some(if signed { unzigzag(v) } else { v as i64 })
    }

    fn run_v1(&mut self, signed: bool, all: &mut Vec<i64>) -> Option<()> {
        let head = self.byte()?;
        if head < 128 {
            let step = i64::from(self.byte()? as i8);
            let base = self.integer(signed)?;
            all.extend((0..i64::from(head) + 3).map(|i| base.wrapping_add(step * i)));
        } else {
            for _ in 0..256 - u32::from(head) {
                all.push(self.integer(signed)?);
            }
        }
        Some(())
    }

    fn run_v2(&mut self, signed: bool, all: &mut Vec<i64>) -> Option<()> {
        let head = self.byte()?;
        let sign = |v: u64| if signed { unzigzag(v) } else { v as i64 };
        if head >> 6 == 0 {
            // The same value 3 to 10 times
            let bytes = self.take(((head >> 3) & 7) as usize + 1)?;
            let v = sign(big_endian(&bytes));
            all.resize(all.len() + (head & 7) as usize + 3, v);
            return Some(());
        }
        let code = u32::from((head >> 1) & 31);
        let len = (((usize::from(head) & 1) << 8) | usize::from(self.byte()?)) + 1;
        match head >> 6 {
            1 => all.extend(self.packed(len, width_of(code))?.into_iter().map(sign)),
            2 => {
                // Small numbers over a base, the few large ones patched
                let (width, b2, b3) = (width_of(code), self.byte()?, self.byte()?);
                let (base_bytes, patch_width) = ((b2 >> 5) as usize + 1, width_of(u32::from(b2 & 31)));
                let (gap_width, n_patches) = (u32::from(b3 >> 5) + 1, usize::from(b3 & 31));
                let base = big_endian(&self.take(base_bytes)?);
                let top = 1u64 << (base_bytes * 8 - 1); // its sign
                let base = if base & top != 0 { ((base & !top) as i64).wrapping_neg() } else { base as i64 };
                let mut values = self.packed(len, width)?;
                let patch_bits = fixed_bits(gap_width + patch_width);
                let mut at = 0usize;
                for patch in self.packed(n_patches, patch_bits)? {
                    at += (patch.checked_shr(patch_width).unwrap_or(0) & ((1 << gap_width) - 1)) as usize;
                    let bits = patch & (u64::MAX >> (64 - patch_width));
                    if let Some(v) = values.get_mut(at) {
                        *v |= bits.checked_shl(width).unwrap_or(0);
                    }
                }
                all.extend(values.into_iter().map(|v| base.wrapping_add(v as i64)));
            }
            _ => {
                // Each number by its distance from the one before
                let base = self.integer(signed)?;
                let step = self.integer(true)?;
                all.push(base);
                if code == 0 {
                    all.extend((1..len as i64).map(|i| base.wrapping_add(step.wrapping_mul(i))));
                    return Some(());
                }
                if len < 2 {
                    return Some(());
                }
                let mut v = base.wrapping_add(step);
                all.push(v);
                for d in self.packed(len - 2, width_of(code))? {
                    v = if step < 0 { v.wrapping_sub(d as i64) } else { v.wrapping_add(d as i64) };
                    all.push(v);
                }
            }
        }
        Some(())
    }
}

pub fn unzigzag(v: u64) -> i64 {
    (v >> 1) as i64 ^ -((v & 1) as i64)
}

fn big_endian(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0, |v, b| (v << 8) | u64::from(*b))
}

/// The width in bits that a code of 5 bits means
fn width_of(code: u32) -> u32 {
    match code {
        0..=23 => code + 1,
        24..=27 => 26 + (code - 24) * 2,
        _ => 40 + (code - 28) * 8,
    }
}

/// The first width that a code can mean and that holds n bits
fn fixed_bits(n: u32) -> u32 {
    (0..32).map(width_of).find(|w| *w >= n).unwrap_or(64)
}

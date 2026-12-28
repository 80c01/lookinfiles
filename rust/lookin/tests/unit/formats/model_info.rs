//! model_info: safetensors and GGUF headers.

use crate::support::Suite;
use lookin::formats::byte_source::ByteSource;
use lookin::formats::model_info::{gguf_read, safetensors_read, Tensor};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "model_info",
    display: false,
    cases: &[("safetensors", safetensors), ("gguf", gguf), ("long_list", long_list), ("damaged", damaged)],
    ..Suite::BASE
};

fn tensor(name: &str, kind: &str, shape: &[u64]) -> Tensor {
    Tensor { name: name.into(), kind: kind.into(), shape: shape.to_vec() }
}

fn build_safetensors() -> Vec<u8> {
    let json = br#"{"__metadata__":{"format":"pt"},"embed.weight":{"dtype":"F16","shape":[1000,64],"data_offsets":[0,128000]},"bias":{"dtype":"F32","shape":[],"data_offsets":[128000,128004]}}"#;
    [&(json.len() as u64).to_le_bytes()[..], json].concat()
}

fn string(s: &str) -> Vec<u8> {
    [&(s.len() as u64).to_le_bytes()[..], s.as_bytes()].concat()
}

/// A header with a list of n strings
fn build_gguf(n: u64) -> Vec<u8> {
    let u32s = |v: u32| v.to_le_bytes().to_vec();
    let u64s = |v: u64| v.to_le_bytes().to_vec();
    let mut b = [b"GGUF".to_vec(), u32s(3), u64s(1), u64s(4)].concat();
    b.extend([string("general.name"), u32s(8), string("Héron\n7B")].concat());
    b.extend([string("llama.block_count"), u32s(4), u32s(32)].concat());
    b.extend(
        [string("ratios"), u32s(9), u32s(6), u64s(2), 0.5f32.to_le_bytes().to_vec(), 2f32.to_le_bytes().to_vec()]
            .concat(),
    );
    b.extend([string("tokens"), u32s(9), u32s(8), u64s(n)].concat());
    (0..n).for_each(|i| b.extend(string(&format!("token{i}"))));
    b.extend([string("blk.0.attn"), u32s(2), u64s(4096), u64s(32000), u32s(12), u64s(0)].concat());
    b
}

fn safetensors() {
    let b = build_safetensors();
    let i = safetensors_read(&mut ByteSource::from_bytes(&b)).unwrap();
    assert_eq!(i.details, [("format".to_string(), "pt".to_string())]);
    assert_eq!(i.tensors, [tensor("embed.weight", "F16", &[1000, 64]), tensor("bias", "F32", &[])]);
    assert_eq!(i.tensors[1].parameters(), 1);
    let mut doc = OwnedDoc::new();
    i.append(&mut doc.writer());
    let text = std::str::from_utf8(doc.text()).unwrap();
    for part in ["safetensors", "F16 (100.0 %) · F32", "embed.weight", "1000 × 64"] {
        assert!(text.contains(part), "{part} in {text}");
    }
}

fn gguf() {
    let b = build_gguf(3);
    let i = gguf_read(&mut ByteSource::from_bytes(&b)).unwrap();
    assert_eq!(i.format, "GGUF 3");
    let details: Vec<_> = i.details.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    assert_eq!(
        details,
        [
            ("general.name", "Héron 7B"),
            ("llama.block_count", "32"),
            ("ratios", "[0.5, 2]"),
            ("tokens", "[token0, token1, token2]")
        ]
    );
    assert_eq!(i.tensors, [tensor("blk.0.attn", "Q4_K", &[32000, 4096])]);
}

/// More than what is read at a time
fn long_list() {
    let b = build_gguf(60_000);
    let i = gguf_read(&mut ByteSource::from_bytes(&b)).unwrap();
    assert!(i.details[3].1.ends_with("values"), "{}", i.details[3].1);
    assert_eq!(i.tensors.len(), 1);
    let mut doc = OwnedDoc::new();
    i.append(&mut doc.writer());
    assert!(std::str::from_utf8(doc.text()).unwrap().contains("131.1 M"));
}

fn damaged() {
    for b in [build_safetensors(), build_gguf(3)] {
        for len in 0..b.len() {
            assert!(gguf_read(&mut ByteSource::from_bytes(&b[..len])).is_err());
            let _ = safetensors_read(&mut ByteSource::from_bytes(&b[..len]));
        }
        for at in 0..b.len() {
            for v in [0, 9, 0xff] {
                let mut bad = b.clone();
                bad[at] = v;
                let _ = gguf_read(&mut ByteSource::from_bytes(&bad));
                let _ = safetensors_read(&mut ByteSource::from_bytes(&bad));
            }
        }
    }
    let mut old = build_gguf(1);
    old[4] = 1;
    assert!(gguf_read(&mut ByteSource::from_bytes(&old)).unwrap_err().message().contains('1'));
}

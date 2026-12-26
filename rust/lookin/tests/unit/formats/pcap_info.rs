//! pcap_info: PCAP / PCAPNG packet capture preview.

use crate::support::utf8::utf8;
use crate::support::Suite;
use lookin::formats::pcap_info::{pcap_info_append, pcap_info_parse};
use lookin::preview::preview_doc::OwnedDoc;

pub const SUITE: Suite = Suite {
    name: "pcap_info",
    display: false,
    cases: &[
        ("parsing", pcap_parsing),
        ("doc_append", pcap_doc_append),
        ("pcapng", pcapng_parsing),
        ("invalid", pcap_invalid),
    ],
    ..Suite::BASE
};

fn append_be16(b: &mut Vec<u8>, val: u16) {
    b.extend_from_slice(&val.to_be_bytes());
}

fn append_be32(b: &mut Vec<u8>, val: u32) {
    b.extend_from_slice(&val.to_be_bytes());
}

fn build_synthetic_pcap() -> Vec<u8> {
    let mut b = Vec::new();

    // Global Header (24 bytes)
    append_be32(&mut b, 0xA1B2C3D4); // magic (BE)
    append_be16(&mut b, 2); // version major
    append_be16(&mut b, 4); // version minor
    append_be32(&mut b, 0); // thiszone
    append_be32(&mut b, 0); // sigfigs
    append_be32(&mut b, 65535); // snaplen
    append_be32(&mut b, 1); // network = Ethernet

    // Packet 1: TCP SYN from 192.168.1.10:12345 to 1.1.1.1:443 (54 bytes)
    append_be32(&mut b, 1700000000); // ts_sec
    append_be32(&mut b, 1000); // ts_usec
    append_be32(&mut b, 54); // cap_len
    append_be32(&mut b, 54); // orig_len

    let pkt1: [u8; 54] = [
        // Ethernet: dst, src, EtherType 0x0800
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0x08, 0x00,
        // IPv4: ver/ihl, tos, len, id, frag, ttl, proto(6), chk, src, dst
        0x45, 0x00, 0x00, 0x28, 0x12, 0x34, 0x40, 0x00, 64, 6, 0x00, 0x00, 192, 168, 1, 10, 1, 1, 1, 1,
        // TCP: sport 12345, dport 443, seq 1, ack 0, offset/flags (SYN 0x02), win
        0x30, 0x39, 0x01, 0xBB, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x50, 0x02, 0xFA, 0xF0, 0x00, 0x00,
        0x00, 0x00,
    ];
    b.extend_from_slice(&pkt1);

    // Packet 2: UDP DNS from 192.168.1.10:54321 to 8.8.8.8:53 (42 bytes)
    append_be32(&mut b, 1700000000); // ts_sec
    append_be32(&mut b, 25000); // ts_usec
    append_be32(&mut b, 42); // cap_len
    append_be32(&mut b, 42); // orig_len

    let pkt2: [u8; 42] = [
        // Ethernet
        0x00, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66, 0x77, 0x88, 0x99, 0xAA, 0xBB, 0x08, 0x00,
        // IPv4: proto 17 (UDP)
        0x45, 0x00, 0x00, 0x1C, 0x56, 0x78, 0x40, 0x00, 64, 17, 0x00, 0x00, 192, 168, 1, 10, 8, 8, 8, 8,
        // UDP: sport 54321, dport 53, len 8
        0xD4, 0x31, 0x00, 0x35, 0x00, 0x08, 0x00, 0x00,
    ];
    b.extend_from_slice(&pkt2);

    b
}

fn pcap_parsing() {
    let b = build_synthetic_pcap();
    let i = pcap_info_parse(&b).unwrap();
    assert_eq!(utf8(&i.format), Some("libpcap (microsecond)"));
    assert_eq!(utf8(&i.link_name), Some("Ethernet"));
    assert_eq!(i.linktype, 1);
    assert_eq!(i.snaplen, 65535);
    assert_eq!(i.total_packets, 2);
    assert_eq!(i.total_cap_bytes, 96);
    assert_eq!(i.total_orig_bytes, 96);

    let packets = &i.packets;
    assert_eq!(packets.len(), 2);

    let p1 = &packets[0];
    assert_eq!(p1.num, 1);
    assert_eq!(utf8(&p1.protocol), Some("TCP"));
    assert_eq!(utf8(&p1.src), Some("192.168.1.10:12345"));
    assert_eq!(utf8(&p1.dst), Some("1.1.1.1:443"));
    assert!(utf8(&p1.summary).unwrap().contains("SYN"));

    let p2 = &packets[1];
    assert_eq!(p2.num, 2);
    assert_eq!(utf8(&p2.protocol), Some("DNS"));
    assert_eq!(utf8(&p2.src), Some("192.168.1.10:54321"));
    assert_eq!(utf8(&p2.dst), Some("8.8.8.8:53"));
}

fn pcap_doc_append() {
    let b = build_synthetic_pcap();
    let mut doc = OwnedDoc::new();
    assert!(pcap_info_append(&mut doc.writer(), &b).is_ok());

    let text = std::str::from_utf8(doc.text()).unwrap();
    assert!(text.contains("libpcap"));
    assert!(text.contains("Ethernet"));
    assert!(text.contains("2 packets"));
    assert!(text.contains("192.168.1.10:12345"));
    assert!(text.contains("1.1.1.1:443"));
    assert!(text.contains("DNS"));
}

fn pcapng_parsing() {
    let mut b = Vec::new();

    // Section Header Block (28 bytes)
    append_be32(&mut b, 0x0A0D0D0A); // block type
    append_be32(&mut b, 28); // block len
    append_be32(&mut b, 0x1A2B3C4D); // byte order magic
    append_be16(&mut b, 1); // major 1
    append_be16(&mut b, 0); // minor 0
    append_be32(&mut b, 0xFFFFFFFF); // section len high
    append_be32(&mut b, 0xFFFFFFFF); // section len low
    append_be32(&mut b, 28); // block len

    // Interface Description Block (20 bytes)
    append_be32(&mut b, 1); // block type = IDB
    append_be32(&mut b, 20); // block len
    append_be16(&mut b, 1); // linktype = Ethernet
    append_be16(&mut b, 0); // reserved
    append_be32(&mut b, 65535); // snaplen
    append_be32(&mut b, 20); // block len

    let i = pcap_info_parse(&b).unwrap();
    assert_eq!(utf8(&i.format), Some("pcapng"));
    assert_eq!(utf8(&i.link_name), Some("Ethernet"));
    assert_eq!(i.linktype, 1);
}

fn pcap_invalid() {
    assert!(pcap_info_parse(&[]).is_err());

    let bad = [0x11, 0x22, 0x33, 0x44, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    assert!(pcap_info_parse(&bad).is_err());
}

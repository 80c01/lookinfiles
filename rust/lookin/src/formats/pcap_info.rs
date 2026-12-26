//! PCAP / PCAPNG packet captures: their summary and first packets
//! (formats/pcap_info.rs)

#![forbid(unsafe_code)]

use crate::gettext::{ntr, tr};
use crate::glib::{self, Arg};
use crate::preview::preview_doc::{DocTable, DocWriter};
use std::ffi::{CStr, CString};

const MAX_PACKETS_SAVED: u32 = 100;
const PCAP_MAGIC_USEC_BE: u32 = 0xA1B2C3D4;
const PCAP_MAGIC_NSEC_BE: u32 = 0xA1B23C4D;
const PCAPNG_BLOCK_SHB: u32 = 0x0A0D0D0A;
const PCAPNG_BYTE_ORDER: u32 = 0x1A2B3C4D;
/// A packet kept (the first MAX_PACKETS_SAVED)
#[derive(Debug)]
pub struct PcapPacket {
    pub num: u32,
    /// seconds since the first packet
    pub time_offset: f64,
    pub ts_sec: i64,
    pub ts_usec: u32,
    pub cap_len: u32,
    pub orig_len: u32,
    pub src: Option<Vec<u8>>,
    pub dst: Option<Vec<u8>>,
    pub protocol: &'static CStr,
    pub summary: Option<Vec<u8>>,
}

/// What a capture holds
#[derive(Debug)]
pub struct PcapInfo {
    /// "pcapng" or "libpcap (...)", translated
    pub format: Vec<u8>,
    pub link_name: &'static CStr,
    pub linktype: u32,
    pub snaplen: u32,
    pub major_version: u32,
    pub minor_version: u32,
    pub total_packets: u32,
    pub total_cap_bytes: u64,
    pub total_orig_bytes: u64,
    pub start_time: i64,
    pub end_time: i64,
    pub packets: Vec<PcapPacket>,
}

fn r16(p: &[u8], le: bool) -> u16 {
    if le {
        u16::from_le_bytes([p[0], p[1]])
    } else {
        u16::from_be_bytes([p[0], p[1]])
    }
}

fn r32(p: &[u8], le: bool) -> u32 {
    let b = [p[0], p[1], p[2], p[3]];
    if le {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    }
}

fn linktype_name(lt: u32) -> &'static CStr {
    match lt {
        0 => c"Null/Loopback",
        1 => c"Ethernet",
        9 => c"PPP",
        12 | 101 => c"Raw IP",
        105 => c"IEEE 802.11 (WiFi)",
        113 => c"Linux Cooked (SLL)",
        _ => c"Unknown Link Layer",
    }
}

fn ipv4(p: &[u8]) -> String {
    format!("{}.{}.{}.{}", p[0], p[1], p[2], p[3])
}

fn ipv6_short(p: &[u8], a: usize, b: usize) -> String {
    format!("{:02x}{:02x}:{:02x}{:02x}::{:02x}{:02x}", p[a], p[a + 1], p[a + 2], p[a + 3], p[b], p[b + 1])
}

/// Source, destination, protocol and summary of a packet
struct Decoded {
    src: Option<Vec<u8>>,
    dst: Option<Vec<u8>>,
    proto: &'static CStr,
    info: Option<Vec<u8>>,
}

fn decode_packet(pkt: &[u8], linktype: u32) -> Decoded {
    let mut d = Decoded { src: None, dst: None, proto: c"Raw", info: None };
    let cap_len = pkt.len();
    let mut payload = pkt;
    let mut ethertype: u16 = 0;
    if linktype == 1 && cap_len >= 14 {
        // Ethernet
        ethertype = u16::from_be_bytes([pkt[12], pkt[13]]);
        payload = &pkt[14..];
        if ethertype == 0x8100 && payload.len() >= 4 {
            // 802.1Q VLAN
            ethertype = u16::from_be_bytes([payload[2], payload[3]]);
            payload = &payload[4..];
        }
    } else if linktype == 113 && cap_len >= 16 {
        // Linux SLL
        ethertype = u16::from_be_bytes([pkt[14], pkt[15]]);
        payload = &pkt[16..];
    } else if linktype == 12 || linktype == 101 {
        // Raw IP
        if cap_len >= 20 && pkt[0] >> 4 == 4 {
            ethertype = 0x0800;
        } else if cap_len >= 40 && pkt[0] >> 4 == 6 {
            ethertype = 0x86DD;
        }
    }
    let plen = payload.len();
    if ethertype == 0x0800 && plen >= 20 {
        // IPv4
        let ihl = (payload[0] & 0x0F) as usize * 4;
        let ip_proto = payload[9];
        let (src_ip, dst_ip) = (ipv4(&payload[12..]), ipv4(&payload[16..]));
        if plen >= ihl && ihl >= 20 {
            let l4 = &payload[ihl..];
            if ip_proto == 6 && l4.len() >= 14 {
                // TCP
                let (sport, dport) = (u16::from_be_bytes([l4[0], l4[1]]), u16::from_be_bytes([l4[2], l4[3]]));
                let flags = l4[13];
                d.src = Some(format!("{src_ip}:{sport}").into_bytes());
                d.dst = Some(format!("{dst_ip}:{dport}").into_bytes());
                d.proto = c"TCP";
                let names: Vec<&str> = [(0x02, "SYN"), (0x10, "ACK"), (0x01, "FIN"), (0x04, "RST"), (0x08, "PSH")]
                    .iter()
                    .filter(|(bit, _)| flags & bit != 0)
                    .map(|&(_, n)| n)
                    .collect();
                d.info = Some(format!("[{}]", names.join(", ")).into_bytes());
            } else if ip_proto == 17 && l4.len() >= 8 {
                // UDP
                let (sport, dport) = (u16::from_be_bytes([l4[0], l4[1]]), u16::from_be_bytes([l4[2], l4[3]]));
                let ulen = u16::from_be_bytes([l4[4], l4[5]]);
                d.src = Some(format!("{src_ip}:{sport}").into_bytes());
                d.dst = Some(format!("{dst_ip}:{dport}").into_bytes());
                let either = |ports: &[u16]| ports.contains(&sport) || ports.contains(&dport);
                d.proto = if either(&[53, 5353]) {
                    c"DNS"
                } else if either(&[67, 68]) {
                    c"DHCP"
                } else if either(&[123]) {
                    c"NTP"
                } else {
                    c"UDP"
                };
                d.info = Some(format!("Length={ulen}").into_bytes());
            } else if ip_proto == 1 && l4.len() >= 2 {
                // ICMP
                d.src = Some(src_ip.clone().into_bytes());
                d.dst = Some(dst_ip.clone().into_bytes());
                d.proto = c"ICMP";
                d.info = Some(match l4[0] {
                    8 => tr("Echo (ping) request").into_bytes(),
                    0 => tr("Echo (ping) reply").into_bytes(),
                    3 => tr("Destination unreachable").into_bytes(),
                    t => glib::printf_u(&tr("Type %u"), &[t as u32]),
                });
            }
        }
        if d.src.is_none() {
            d.src = Some(src_ip.into_bytes());
            d.dst = Some(dst_ip.into_bytes());
            d.proto = c"IPv4";
        }
    } else if ethertype == 0x86DD && plen >= 40 {
        // IPv6
        d.src = Some(ipv6_short(payload, 8, 22).into_bytes());
        d.dst = Some(ipv6_short(payload, 24, 38).into_bytes());
        d.proto = match payload[6] {
            6 => c"TCP6",
            17 => c"UDP6",
            58 => c"ICMPv6",
            _ => c"IPv6",
        };
    } else if ethertype == 0x0806 && plen >= 28 {
        // ARP
        d.proto = c"ARP";
        let op = u16::from_be_bytes([payload[6], payload[7]]);
        let (src, dst) = (ipv4(&payload[14..]).into_bytes(), ipv4(&payload[24..]).into_bytes());
        if op == 1 {
            d.info = Some(glib::printf_strs(&tr("Who has %1$s? Tell %2$s"), &[&dst, &src]));
        } else if op == 2 {
            d.info = Some(glib::printf_strs(&tr("%s is at sender MAC"), &[&src]));
        }
        d.src = Some(src);
        d.dst = Some(dst);
    }
    if d.src.is_none() && cap_len >= 12 && linktype == 1 {
        let mac = |p: &[u8]| {
            format!("{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", p[0], p[1], p[2], p[3], p[4], p[5]).into_bytes()
        };
        d.src = Some(mac(&pkt[6..]));
        d.dst = Some(mac(pkt));
        d.proto = c"Ethernet";
    }
    d
}

fn fail(message: CString) -> Result<PcapInfo, Vec<u8>> {
    Err(message.into_bytes())
}

fn new_info(format: Vec<u8>, linktype: u32) -> PcapInfo {
    PcapInfo {
        format,
        link_name: linktype_name(linktype),
        linktype,
        snaplen: 0,
        major_version: 0,
        minor_version: 0,
        total_packets: 0,
        total_cap_bytes: 0,
        total_orig_bytes: 0,
        start_time: 0,
        end_time: 0,
        packets: Vec::new(),
    }
}

/// Count a packet, and keep it while fewer than MAX_PACKETS_SAVED are
struct Counter {
    first_ts: f64,
}

impl Counter {
    #[allow(clippy::too_many_arguments)]
    fn add(
        &mut self,
        info: &mut PcapInfo,
        ts_sec: i64,
        ts_usec: u32,
        cur_ts: f64,
        cap_len: u32,
        orig_len: u32,
        data: Option<&[u8]>,
    ) {
        info.total_packets += 1;
        info.total_cap_bytes += cap_len as u64;
        info.total_orig_bytes += orig_len as u64;
        if self.first_ts < 0.0 {
            self.first_ts = cur_ts;
            info.start_time = ts_sec;
        }
        info.end_time = ts_sec;
        let Some(data) = data.filter(|_| info.packets.len() < MAX_PACKETS_SAVED as usize) else { return };
        let d = decode_packet(data, info.linktype);
        let pkt = PcapPacket {
            num: info.total_packets,
            time_offset: cur_ts - self.first_ts,
            ts_sec,
            ts_usec,
            cap_len,
            orig_len,
            src: d.src,
            dst: d.dst,
            protocol: d.proto,
            summary: d.info,
        };
        info.packets.push(pkt);
    }
}

fn parse_classic_pcap(data: &[u8]) -> Result<PcapInfo, Vec<u8>> {
    let len = data.len();
    if len < 24 {
        return fail(tr("file too small for PCAP header"));
    }
    let raw_magic = r32(data, false);
    let (is_le, is_nsec) = if raw_magic == PCAP_MAGIC_USEC_BE {
        (false, false)
    } else if raw_magic == 0xD4C3B2A1 || (data[0] == 0xD4 && data[1] == 0xC3) {
        (true, false)
    } else if raw_magic == PCAP_MAGIC_NSEC_BE {
        (false, true)
    } else if raw_magic == 0x4D3CB2A1 || (data[0] == 0x4D && data[1] == 0x3C) {
        (true, true)
    } else {
        return fail(tr("unrecognized PCAP magic number"));
    };
    let format = if is_nsec { tr("libpcap (nanosecond)") } else { tr("libpcap (microsecond)") };
    let mut info = new_info(format.into_bytes(), r32(&data[20..], is_le));
    info.major_version = r16(&data[4..], is_le) as u32;
    info.minor_version = r16(&data[6..], is_le) as u32;
    info.snaplen = r32(&data[16..], is_le);
    let mut counter = Counter { first_ts: -1.0 };
    let mut pos = 24;
    while pos + 16 <= len {
        let ts_sec = r32(&data[pos..], is_le);
        let ts_usec = r32(&data[pos + 4..], is_le);
        let cap_len = r32(&data[pos + 8..], is_le);
        let orig_len = r32(&data[pos + 12..], is_le);
        pos += 16;
        if pos + cap_len as usize > len {
            break;
        }
        let cur_ts = ts_sec as f64 + if is_nsec { ts_usec as f64 / 1e9 } else { ts_usec as f64 / 1e6 };
        counter.add(
            &mut info,
            ts_sec as i64,
            ts_usec,
            cur_ts,
            cap_len,
            orig_len,
            Some(&data[pos..pos + cap_len as usize]),
        );
        pos += cap_len as usize;
    }
    Ok(info)
}

fn parse_pcapng(data: &[u8]) -> Result<PcapInfo, Vec<u8>> {
    let len = data.len();
    if len < 32 || r32(data, false) != PCAPNG_BLOCK_SHB {
        return fail(tr("not a valid pcapng file"));
    }
    let is_le = r32(&data[8..], false) != PCAPNG_BYTE_ORDER;
    // Ethernet by default
    let mut info = new_info(b"pcapng".to_vec(), 1);
    info.snaplen = 65535;
    let mut counter = Counter { first_ts: -1.0 };
    let mut pos = 0;
    while pos + 12 <= len {
        let block_type = r32(&data[pos..], is_le);
        let block_len = r32(&data[pos + 4..], is_le) as usize;
        if block_len < 12 || pos + block_len > len {
            break;
        }
        if block_type == 1 && block_len >= 20 {
            // Interface Description Block
            info.linktype = r16(&data[pos + 8..], is_le) as u32;
            info.link_name = linktype_name(info.linktype);
            info.snaplen = r32(&data[pos + 12..], is_le);
        } else if block_type == 6 && block_len >= 32 {
            // Enhanced Packet Block
            let ts_high = r32(&data[pos + 12..], is_le);
            let ts_low = r32(&data[pos + 16..], is_le);
            let cap_len = r32(&data[pos + 20..], is_le);
            let orig_len = r32(&data[pos + 24..], is_le);
            let ts64 = ((ts_high as u64) << 32) | ts_low as u64;
            // Standard microsecond resolution
            let cur_ts = ts64 as f64 / 1e6;
            let body = (28 + cap_len as usize <= block_len).then(|| &data[pos + 28..pos + 28 + cap_len as usize]);
            counter.add(
                &mut info,
                (ts64 / 1_000_000) as i64,
                (ts64 % 1_000_000) as u32,
                cur_ts,
                cap_len,
                orig_len,
                body,
            );
        }
        pos += block_len;
    }
    Ok(info)
}

/// The capture's summary and first packets, or why it cannot be read
pub fn pcap_info_parse(data: &[u8]) -> Result<PcapInfo, Vec<u8>> {
    if data.len() < 24 {
        return fail(tr("file too small for packet capture"));
    }
    if data[..4] == [0x0A, 0x0D, 0x0D, 0x0A] {
        parse_pcapng(data)
    } else {
        parse_classic_pcap(data)
    }
}

/// The preview of a capture, or why it cannot be read
pub fn pcap_info_append(doc: &mut DocWriter, data: &[u8]) -> Result<(), Vec<u8>> {
    let i = pcap_info_parse(data)?;
    doc.set_layout(true, false);
    doc.field(tr("Format").as_bytes(), &i.format);
    let link = glib::printf(&tr("%1$s (linktype %2$u)"), &[Arg::S(i.link_name.to_bytes()), Arg::U(i.linktype)]);
    doc.field(tr("Link layer").as_bytes(), &link);
    if i.snaplen > 0 {
        doc.field(tr("Snap length").as_bytes(), &glib::format_size(i.snaplen as u64));
    }
    let (cap, orig) = (glib::format_size(i.total_cap_bytes), glib::format_size(i.total_orig_bytes));
    let fmt = ntr(
        "%1$u packet (captured %2$s, wire %3$s)",
        "%1$u packets (captured %2$s, wire %3$s)",
        i.total_packets as u64,
    );
    doc.field(tr("Captured").as_bytes(), &glib::printf(&fmt, &[Arg::U(i.total_packets), Arg::S(&cap), Arg::S(&orig)]));
    if i.start_time > 0 && i.end_time >= i.start_time {
        let s1 = glib::format_local_time(i.start_time, c"%Y-%m-%d %H:%M:%S");
        let s2 = glib::format_local_time(i.end_time, c"%H:%M:%S");
        if let (Some(s1), Some(s2)) = (s1, s2) {
            let dur = (i.end_time - i.start_time) as std::ffi::c_long;
            let range = glib::printf(&tr("%1$s .. %2$s (%3$ld sec)"), &[Arg::S(&s1), Arg::S(&s2), Arg::L(dur)]);
            doc.field(tr("Time range").as_bytes(), &range);
        }
    }
    if !i.packets.is_empty() {
        doc.append(b"\n");
        let mut table = DocTable::new(7);
        table.set_header(
            &[tr("No."), tr("Time (s)"), tr("Source"), tr("Destination"), tr("Proto"), tr("Len"), tr("Info")]
                .map(CString::into_bytes),
        );
        for col in [0, 1, 5] {
            table.set_right_aligned(col);
        }
        table.set_max_cell_width(50);
        for p in &i.packets {
            let num = p.num.to_string();
            let time = glib::printf_f(c"%.6f", &[p.time_offset]);
            let len = p.cap_len.to_string();
            let or_empty = |v: &Option<Vec<u8>>| v.clone().unwrap_or_default();
            table.add_row(&[
                num.as_bytes(),
                &time,
                &or_empty(&p.src),
                &or_empty(&p.dst),
                p.protocol.to_bytes(),
                len.as_bytes(),
                &or_empty(&p.summary),
            ]);
        }
        doc.add_table(&table);
        if i.total_packets > i.packets.len() as u32 {
            let note = glib::printf_u(
                &tr("\nShowing first %1$u of %2$u captured packets."),
                &[i.packets.len() as u32, i.total_packets],
            );
            doc.note(&note);
        }
    }
    Ok(())
}

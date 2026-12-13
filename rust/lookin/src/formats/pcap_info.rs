//! PCAP / PCAPNG packet captures: their summary and first packets
//! (src/formats/pcap_info.h)

use crate::preview::preview_doc::{self as pd, PreviewDoc};
use crate::gettext::{ntr, tr, tr_static};
use crate::glib::{self, cstring, strdup, Gboolean, GArray};
use std::ffi::{c_char, c_int, c_long, c_uint, c_void, CString};
use std::ptr::null_mut;

const MAX_PACKETS_SAVED: u32 = 100;
const PCAP_MAGIC_USEC_BE: u32 = 0xA1B2C3D4;
const PCAP_MAGIC_NSEC_BE: u32 = 0xA1B23C4D;
const PCAPNG_BLOCK_SHB: u32 = 0x0A0D0D0A;
const PCAPNG_BYTE_ORDER: u32 = 0x1A2B3C4D;
// GIOErrorEnum
const IO_ERROR_INVALID_DATA: c_int = 35;

/// PcapPacket
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PcapPacket {
    num: c_uint,
    time_offset: f64,
    ts_sec: i64,
    ts_usec: u32,
    cap_len: u32,
    orig_len: u32,
    src: *mut c_char,
    dst: *mut c_char,
    protocol: *const c_char,
    summary: *mut c_char,
}

/// PcapInfo
#[repr(C)]
pub struct PcapInfo {
    format: *const c_char,
    link_name: *const c_char,
    linktype: u32,
    snaplen: u32,
    major_version: u32,
    minor_version: u32,
    total_packets: c_uint,
    total_cap_bytes: u64,
    total_orig_bytes: u64,
    start_time: i64,
    end_time: i64,
    packets: *mut GArray,
}

extern "C" {
    fn g_io_error_quark() -> u32;
    fn g_set_error_literal(error: *mut *mut c_void, domain: u32, code: c_int, message: *const c_char);
    fn g_format_size(size: u64) -> *mut c_char;
    fn g_date_time_format(datetime: *mut glib::GDateTime, format: *const c_char) -> *mut c_char;
    fn g_array_free(array: *mut GArray, free_segment: Gboolean) -> *mut c_char;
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

fn linktype_name(lt: u32) -> *const c_char {
    match lt {
        0 => c"Null/Loopback",
        1 => c"Ethernet",
        9 => c"PPP",
        12 | 101 => c"Raw IP",
        105 => c"IEEE 802.11 (WiFi)",
        113 => c"Linux Cooked (SLL)",
        _ => c"Unknown Link Layer",
    }
    .as_ptr()
}

/// A printf of C with string arguments
fn format_s(fmt: &CString, args: &[&CString]) -> Vec<u8> {
    // SAFETY: a format of C strings with as many %s as arguments
    unsafe {
        let p = match args {
            [a] => glib::g_strdup_printf(fmt.as_ptr(), a.as_ptr()),
            [a, b] => glib::g_strdup_printf(fmt.as_ptr(), a.as_ptr(), b.as_ptr()),
            _ => glib::g_strdup_printf(fmt.as_ptr()),
        };
        glib::take(p).unwrap_or_default()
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
    proto: *const c_char,
    info: Option<Vec<u8>>,
}

fn decode_packet(pkt: &[u8], linktype: u32) -> Decoded {
    let mut d = Decoded { src: None, dst: None, proto: c"Raw".as_ptr(), info: None };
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
                d.proto = c"TCP".as_ptr();
                let names: Vec<&str> = [(0x02, "SYN"), (0x10, "ACK"), (0x01, "FIN"), (0x04, "RST"), (0x08, "PSH")].iter().filter(|(bit, _)| flags & bit != 0).map(|&(_, n)| n).collect();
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
                }
                .as_ptr();
                d.info = Some(format!("Length={ulen}").into_bytes());
            } else if ip_proto == 1 && l4.len() >= 2 {
                // ICMP
                d.src = Some(src_ip.clone().into_bytes());
                d.dst = Some(dst_ip.clone().into_bytes());
                d.proto = c"ICMP".as_ptr();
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
            d.proto = c"IPv4".as_ptr();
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
        }
        .as_ptr();
    } else if ethertype == 0x0806 && plen >= 28 {
        // ARP
        d.proto = c"ARP".as_ptr();
        let op = u16::from_be_bytes([payload[6], payload[7]]);
        let (src, dst) = (cstring(ipv4(&payload[14..]).as_bytes()), cstring(ipv4(&payload[24..]).as_bytes()));
        if op == 1 {
            d.info = Some(format_s(&tr("Who has %1$s? Tell %2$s"), &[&dst, &src]));
        } else if op == 2 {
            d.info = Some(format_s(&tr("%s is at sender MAC"), &[&src]));
        }
        d.src = Some(src.into_bytes());
        d.dst = Some(dst.into_bytes());
    }
    if d.src.is_none() && cap_len >= 12 && linktype == 1 {
        let mac = |p: &[u8]| format!("{:02X}:{:02X}:{:02X}:{:02X}:{:02X}:{:02X}", p[0], p[1], p[2], p[3], p[4], p[5]).into_bytes();
        d.src = Some(mac(&pkt[6..]));
        d.dst = Some(mac(&pkt[..]));
        d.proto = c"Ethernet".as_ptr();
    }
    d
}

/// # Safety
/// `info` is NULL or a PcapInfo of pcap_info_parse().
#[no_mangle]
pub unsafe extern "C" fn pcap_info_free(info: *mut PcapInfo) {
    let Some(i) = info.as_ref() else { return };
    if !i.packets.is_null() {
        for p in glib::array_items::<PcapPacket>(i.packets) {
            glib::g_free(p.src.cast());
            glib::g_free(p.dst.cast());
            glib::g_free(p.summary.cast());
        }
        g_array_free(i.packets, 1);
    }
    glib::g_free(info.cast());
}

unsafe fn fail(error: *mut *mut c_void, message: &CString) -> *mut PcapInfo {
    g_set_error_literal(error, g_io_error_quark(), IO_ERROR_INVALID_DATA, message.as_ptr());
    null_mut()
}

unsafe fn new_info(format: *const c_char, linktype: u32) -> &'static mut PcapInfo {
    let info = &mut *(glib::g_malloc0(std::mem::size_of::<PcapInfo>()) as *mut PcapInfo);
    info.format = format;
    info.linktype = linktype;
    info.link_name = linktype_name(linktype);
    info.packets = glib::g_array_new(0, 1, std::mem::size_of::<PcapPacket>() as u32);
    info
}

/// Count a packet, and keep it while fewer than MAX_PACKETS_SAVED are
struct Counter {
    first_ts: f64,
}

impl Counter {
    #[allow(clippy::too_many_arguments)]
    unsafe fn add(&mut self, info: &mut PcapInfo, ts_sec: i64, ts_usec: u32, cur_ts: f64, cap_len: u32, orig_len: u32, data: Option<&[u8]>) {
        info.total_packets += 1;
        info.total_cap_bytes += cap_len as u64;
        info.total_orig_bytes += orig_len as u64;
        if self.first_ts < 0.0 {
            self.first_ts = cur_ts;
            info.start_time = ts_sec;
        }
        info.end_time = ts_sec;
        let Some(data) = data.filter(|_| (*info.packets).len < MAX_PACKETS_SAVED) else { return };
        let d = decode_packet(data, info.linktype);
        let pkt = PcapPacket {
            num: info.total_packets,
            time_offset: cur_ts - self.first_ts,
            ts_sec,
            ts_usec,
            cap_len,
            orig_len,
            src: d.src.map_or(null_mut(), |s| strdup(&s)),
            dst: d.dst.map_or(null_mut(), |s| strdup(&s)),
            protocol: d.proto,
            summary: d.info.map_or(null_mut(), |s| strdup(&s)),
        };
        glib::g_array_append_vals(info.packets, (&pkt as *const PcapPacket).cast(), 1);
    }
}

unsafe fn parse_classic_pcap(data: &[u8], error: *mut *mut c_void) -> *mut PcapInfo {
    let len = data.len();
    if len < 24 {
        return fail(error, &tr("file too small for PCAP header"));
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
        return fail(error, &tr("unrecognized PCAP magic number"));
    };
    let format = if is_nsec { tr_static("libpcap (nanosecond)") } else { tr_static("libpcap (microsecond)") };
    let info = new_info(format, r32(&data[20..], is_le));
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
        counter.add(info, ts_sec as i64, ts_usec, cur_ts, cap_len, orig_len, Some(&data[pos..pos + cap_len as usize]));
        pos += cap_len as usize;
    }
    info
}

unsafe fn parse_pcapng(data: &[u8], error: *mut *mut c_void) -> *mut PcapInfo {
    let len = data.len();
    if len < 32 || r32(data, false) != PCAPNG_BLOCK_SHB {
        return fail(error, &tr("not a valid pcapng file"));
    }
    let is_le = r32(&data[8..], false) != PCAPNG_BYTE_ORDER;
    // Ethernet by default
    let info = new_info(c"pcapng".as_ptr(), 1);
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
            counter.add(info, (ts64 / 1_000_000) as i64, (ts64 % 1_000_000) as u32, cur_ts, cap_len, orig_len, body);
        }
        pos += block_len;
    }
    info
}

/// # Safety
/// `data` is NULL or len bytes; `error` NULL or a GError location.
#[no_mangle]
pub unsafe extern "C" fn pcap_info_parse(data: *const u8, len: usize, error: *mut *mut c_void) -> *mut PcapInfo {
    if data.is_null() || len < 24 {
        return fail(error, &tr("file too small for packet capture"));
    }
    let d = std::slice::from_raw_parts(data, len);
    if d[..4] == [0x0A, 0x0D, 0x0D, 0x0A] {
        parse_pcapng(d, error)
    } else {
        parse_classic_pcap(d, error)
    }
}

fn format_size(n: u64) -> CString {
    // SAFETY: GLib returns a new string
    cstring(&unsafe { glib::take(g_format_size(n)) }.unwrap_or_default())
}

/// # Safety
/// `doc` is a PreviewDoc; `data` NULL or len bytes; `error` NULL or a
/// GError location.
#[no_mangle]
pub unsafe extern "C" fn pcap_info_append(doc: *mut PreviewDoc, data: *const u8, len: usize, error: *mut *mut c_void) -> Gboolean {
    let info = pcap_info_parse(data, len, error);
    let Some(i) = info.as_ref() else { return 0 };
    pd::set_layout(doc, true, false);
    pd::preview_doc_field(doc, tr("Format").as_ptr(), i.format);
    let link = glib::take(glib::g_strdup_printf(tr("%1$s (linktype %2$u)").as_ptr(), i.link_name, i.linktype as c_uint)).unwrap_or_default();
    pd::preview_doc_field(doc, tr("Link layer").as_ptr(), cstring(&link).as_ptr());
    if i.snaplen > 0 {
        pd::preview_doc_field(doc, tr("Snap length").as_ptr(), format_size(i.snaplen as u64).as_ptr());
    }
    let (cap, orig) = (format_size(i.total_cap_bytes), format_size(i.total_orig_bytes));
    let fmt = ntr("%1$u packet (captured %2$s, wire %3$s)", "%1$u packets (captured %2$s, wire %3$s)", i.total_packets as u64);
    let pkts = glib::take(glib::g_strdup_printf(fmt.as_ptr(), i.total_packets, cap.as_ptr(), orig.as_ptr())).unwrap_or_default();
    pd::preview_doc_field(doc, tr("Captured").as_ptr(), cstring(&pkts).as_ptr());
    if i.start_time > 0 && i.end_time >= i.start_time {
        let dt1 = glib::g_date_time_new_from_unix_local(i.start_time);
        let dt2 = glib::g_date_time_new_from_unix_local(i.end_time);
        if !dt1.is_null() && !dt2.is_null() {
            let s1 = g_date_time_format(dt1, c"%Y-%m-%d %H:%M:%S".as_ptr());
            let s2 = g_date_time_format(dt2, c"%H:%M:%S".as_ptr());
            let dur = (i.end_time - i.start_time) as c_long;
            let range = glib::take(glib::g_strdup_printf(tr("%1$s .. %2$s (%3$ld sec)").as_ptr(), s1, s2, dur)).unwrap_or_default();
            pd::preview_doc_field(doc, tr("Time range").as_ptr(), cstring(&range).as_ptr());
            glib::g_free(s2.cast());
            glib::g_free(s1.cast());
        }
        for dt in [dt1, dt2] {
            if !dt.is_null() {
                glib::g_date_time_unref(dt);
            }
        }
    }
    let packets = glib::array_items::<PcapPacket>(i.packets);
    if !packets.is_empty() {
        pd::append(doc, b"\n");
        let table = pd::preview_table_new(7);
        let header = [tr("No."), tr("Time (s)"), tr("Source"), tr("Destination"), tr("Proto"), tr("Len"), tr("Info")];
        let hp: Vec<*const c_char> = header.iter().map(|h| h.as_ptr()).collect();
        pd::preview_table_set_header(table, hp.as_ptr());
        for col in [0, 1, 5] {
            pd::preview_table_set_right_aligned(table, col);
        }
        pd::preview_table_set_max_cell_width(table, 50);
        let or_empty = |p: *const c_char| if p.is_null() { c"".as_ptr() } else { p };
        for p in packets {
            let num = cstring(p.num.to_string().as_bytes());
            let time = cstring(&glib::take(glib::g_strdup_printf(c"%.6f".as_ptr(), p.time_offset)).unwrap_or_default());
            let len = cstring(p.cap_len.to_string().as_bytes());
            let row = [num.as_ptr(), time.as_ptr(), or_empty(p.src), or_empty(p.dst), or_empty(p.protocol), len.as_ptr(), or_empty(p.summary)];
            pd::preview_table_add_row(table, row.as_ptr(), 7);
        }
        pd::preview_doc_add_table(doc, table);
        pd::preview_table_free(table);
        if i.total_packets > packets.len() as c_uint {
            let note = glib::take(glib::g_strdup_printf(tr("\nShowing first %1$u of %2$u captured packets.").as_ptr(), packets.len() as c_uint, i.total_packets)).unwrap_or_default();
            pd::preview_doc_note(doc, cstring(&note).as_ptr());
        }
    }
    pcap_info_free(info);
    1
}

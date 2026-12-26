//! sysstat_host.rs on Windows: the Win32 API (GetSystemTimes and
//! NtQuerySystemInformation for the CPUs, GlobalMemoryStatusEx,
//! GetIfTable2, IOCTL_DISK_PERFORMANCE, the drives, Toolhelp for the
//! processes). CPU times are in 100 ns units; no load average, no process
//! state. The structures are those of the Windows headers (x64 and x86
//! layouts by repr(C); the sizes are checked below for x64).

use super::super::sysstat::{sysstat_page_size, SysDiskDev, SysMount, SysNetDev, SysParts, SysProc};
use super::*;
use crate::glib;
use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr};
use std::ptr::null_mut;
use std::sync::Mutex;

type Handle = *mut c_void;
type Bool = i32;

const MAX_PHYSICAL_DRIVES: u32 = 32;
const SECTOR_BYTES: u64 = 512;
const TICKS_PER_MS: u64 = 10_000; // 100 ns units
const PROCESSOR_PERFORMANCE_CLASS: u32 = 8;
const IF_TYPE_SOFTWARE_LOOPBACK: u32 = 24;
const IF_OPER_STATUS_UP: u32 = 1;
const IF_FLAG_HARDWARE: u8 = 1 << 0;
const IF_FLAG_FILTER: u8 = 1 << 1;
const FILE_SHARE_READ: u32 = 1;
const FILE_SHARE_WRITE: u32 = 2;
const OPEN_EXISTING: u32 = 3;
const IOCTL_DISK_PERFORMANCE: u32 = 0x0007_0020; // CTL_CODE(IOCTL_DISK_BASE, 8, METHOD_BUFFERED, FILE_ANY_ACCESS)
const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const SEM_FAILCRITICALERRORS: u32 = 0x0001;
const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;
const TH32CS_SNAPPROCESS: u32 = 0x2;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_USER_CLASS: u32 = 1;
const MAX_PATH: usize = 260;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FileTime {
    low: u32,
    high: u32,
}

/// SYSTEM_PROCESSOR_PERFORMANCE_INFORMATION of NtQuerySystemInformation()
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct CorePerf {
    idle: i64,
    kernel: i64, // idle time included
    user: i64,
    reserved: [i64; 2],
    reserved2: u32,
}

/// SYSTEM_INFO
#[repr(C)]
struct SystemInfo {
    processor_architecture: u16,
    reserved: u16,
    page_size: u32,
    minimum_address: *mut c_void,
    maximum_address: *mut c_void,
    active_processor_mask: usize,
    number_of_processors: u32,
    processor_type: u32,
    allocation_granularity: u32,
    processor_level: u16,
    processor_revision: u16,
}

/// MEMORYSTATUSEX
#[repr(C)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page_file: u64,
    avail_page_file: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended_virtual: u64,
}

/// PERFORMANCE_INFORMATION
#[repr(C)]
struct PerformanceInformation {
    cb: u32,
    commit_total: usize,
    commit_limit: usize,
    commit_peak: usize,
    physical_total: usize,
    physical_available: usize,
    system_cache: usize,
    kernel_total: usize,
    kernel_paged: usize,
    kernel_nonpaged: usize,
    page_size: usize,
    handle_count: u32,
    process_count: u32,
    thread_count: u32,
}

/// MIB_IF_ROW2
#[repr(C)]
struct MibIfRow2 {
    interface_luid: u64,
    interface_index: u32,
    interface_guid: [u8; 16],
    alias: [u16; 257],
    description: [u16; 257],
    physical_address_length: u32,
    physical_address: [u8; 32],
    permanent_physical_address: [u8; 32],
    mtu: u32,
    if_type: u32,
    tunnel_type: u32,
    media_type: u32,
    physical_medium_type: u32,
    access_type: u32,
    direction_type: u32,
    flags: u8, // InterfaceAndOperStatusFlags: HardwareInterface, FilterInterface...
    oper_status: u32,
    admin_status: u32,
    media_connect_state: u32,
    network_guid: [u8; 16],
    connection_type: u32,
    transmit_link_speed: u64,
    receive_link_speed: u64,
    in_octets: u64,
    in_other: [u64; 8],
    out_octets: u64,
    out_other: [u64; 8],
}

/// MIB_IF_TABLE2
#[repr(C)]
struct MibIfTable2 {
    num_entries: u32,
    table: [MibIfRow2; 1],
}

/// DISK_PERFORMANCE
#[repr(C)]
struct DiskPerformance {
    bytes_read: i64,
    bytes_written: i64,
    read_time: i64,
    write_time: i64,
    idle_time: i64,
    read_count: u32,
    write_count: u32,
    queue_depth: u32,
    split_count: u32,
    query_time: i64,
    storage_device_number: u32,
    storage_manager_name: [u16; 8],
}

/// PROCESSENTRY32W
#[repr(C)]
struct ProcessEntry32W {
    size: u32,
    usage: u32,
    process_id: u32,
    default_heap_id: usize,
    module_id: u32,
    threads: u32,
    parent_process_id: u32,
    pri_class_base: i32,
    flags: u32,
    exe_file: [u16; MAX_PATH],
}

/// PROCESS_MEMORY_COUNTERS
#[repr(C)]
struct ProcessMemoryCounters {
    cb: u32,
    page_fault_count: u32,
    peak_working_set_size: usize,
    working_set_size: usize,
    quota_peak_paged_pool_usage: usize,
    quota_paged_pool_usage: usize,
    quota_peak_non_paged_pool_usage: usize,
    quota_non_paged_pool_usage: usize,
    pagefile_usage: usize,
    peak_pagefile_usage: usize,
}

/// OSVERSIONINFOW
#[repr(C)]
struct OsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform_id: u32,
    csd_version: [u16; 128],
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(std::mem::size_of::<MibIfRow2>() == 1352);
    assert!(std::mem::size_of::<DiskPerformance>() == 88);
    assert!(std::mem::size_of::<ProcessEntry32W>() == 568);
    assert!(std::mem::size_of::<ProcessMemoryCounters>() == 72);
    assert!(std::mem::size_of::<PerformanceInformation>() == 104);
    assert!(std::mem::size_of::<MemoryStatusEx>() == 64);
    assert!(std::mem::size_of::<SystemInfo>() == 48);
    assert!(std::mem::size_of::<CorePerf>() == 48);
    assert!(std::mem::size_of::<OsVersionInfoW>() == 276);
    assert!(std::mem::offset_of!(MibIfTable2, table) == 8);
    assert!(std::mem::offset_of!(MibIfRow2, in_octets) == 1208);
    assert!(std::mem::offset_of!(MibIfRow2, out_octets) == 1280);
    assert!(std::mem::offset_of!(MibIfRow2, flags) == 1152);
};

extern "system" {
    fn GetSystemInfo(info: *mut SystemInfo);
    fn GetSystemTimes(idle: *mut FileTime, kernel: *mut FileTime, user: *mut FileTime) -> Bool;
    fn GetModuleHandleW(name: *const u16) -> Handle;
    fn GetProcAddress(module: Handle, name: *const c_char) -> *mut c_void;
    fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> Bool;
    fn K32GetPerformanceInfo(info: *mut PerformanceInformation, size: u32) -> Bool;
    fn GetIfTable2(table: *mut *mut MibIfTable2) -> u32;
    fn FreeMibTable(memory: *mut c_void);
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *mut c_void,
        disposition: u32,
        flags: u32,
        template: Handle,
    ) -> Handle;
    fn DeviceIoControl(
        device: Handle,
        code: u32,
        input: *mut c_void,
        input_size: u32,
        output: *mut c_void,
        output_size: u32,
        returned: *mut u32,
        overlapped: *mut c_void,
    ) -> Bool;
    fn CloseHandle(handle: Handle) -> i32;
    fn GetLogicalDriveStringsW(len: u32, buffer: *mut u16) -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetDiskFreeSpaceExW(root: *const u16, avail: *mut u64, total: *mut u64, free: *mut u64) -> Bool;
    fn GetVolumeInformationW(
        root: *const u16,
        name: *mut u16,
        name_size: u32,
        serial: *mut u32,
        max_component: *mut u32,
        flags: *mut u32,
        fs_name: *mut u16,
        fs_name_size: u32,
    ) -> Bool;
    fn SetThreadErrorMode(mode: u32, old: *mut u32) -> Bool;
    fn ConvertSidToStringSidW(sid: *mut c_void, text: *mut *mut u16) -> Bool;
    fn LocalFree(memory: *mut c_void) -> *mut c_void;
    fn LookupAccountSidW(
        system: *const u16,
        sid: *mut c_void,
        name: *mut u16,
        name_len: *mut u32,
        domain: *mut u16,
        domain_len: *mut u32,
        use_: *mut u32,
    ) -> Bool;
    fn OpenProcessToken(process: Handle, access: u32, token: *mut Handle) -> Bool;
    fn GetTokenInformation(token: Handle, class: u32, info: *mut c_void, len: u32, returned: *mut u32) -> Bool;
    fn CreateToolhelp32Snapshot(flags: u32, pid: u32) -> Handle;
    fn Process32FirstW(snapshot: Handle, entry: *mut ProcessEntry32W) -> Bool;
    fn Process32NextW(snapshot: Handle, entry: *mut ProcessEntry32W) -> Bool;
    fn OpenProcess(access: u32, inherit: Bool, pid: u32) -> Handle;
    fn GetProcessTimes(
        process: Handle,
        created: *mut FileTime,
        exited: *mut FileTime,
        kernel: *mut FileTime,
        user: *mut FileTime,
    ) -> Bool;
    fn K32GetProcessMemoryInfo(process: Handle, counters: *mut ProcessMemoryCounters, size: u32) -> Bool;
    fn GetTickCount64() -> u64;
}

extern "C" {}

const INVALID_HANDLE_VALUE: Handle = -1isize as Handle;

fn filetime_u64(ft: FileTime) -> u64 {
    ((ft.high as u64) << 32) | ft.low as u64
}

/// A NUL-ended UTF-16 string as UTF-8 ("" when it is not valid)
unsafe fn wide_to_utf8(s: *const u16) -> *mut c_char {
    if s.is_null() {
        return glib::strdup(b"");
    }
    let mut n = 0;
    while *s.add(n) != 0 {
        n += 1;
    }
    let text = String::from_utf16(std::slice::from_raw_parts(s, n)).unwrap_or_default();
    glib::strdup(text.as_bytes())
}

/// A string of GLib (g_free()) as text
unsafe fn take_text(p: *mut c_char) -> String {
    glib::lossy(&glib::take(p).unwrap_or_default())
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A function of ntdll.dll (not in the import libraries of every toolchain)
unsafe fn ntdll_function(name: &CStr) -> *mut c_void {
    let ntdll = GetModuleHandleW(wide("ntdll.dll").as_ptr());
    if ntdll.is_null() {
        null_mut()
    } else {
        GetProcAddress(ntdll, name.as_ptr())
    }
}

type NtQuerySystemInformation = unsafe extern "system" fn(u32, *mut c_void, u32, *mut u32) -> i32;
type RtlGetVersion = unsafe extern "system" fn(*mut OsVersionInfoW) -> i32;

fn cpu_count() -> u32 {
    // SAFETY: GetSystemInfo() fills the structure
    unsafe {
        let mut si: SystemInfo = std::mem::zeroed();
        GetSystemInfo(&mut si);
        if si.number_of_processors > 0 {
            si.number_of_processors
        } else {
            1
        }
    }
}

fn times_set(idle: u64, kernel: u64, user: u64) -> SysCpuTimes {
    SysCpuTimes { user, system: if kernel > idle { kernel - idle } else { 0 }, idle, ..Default::default() }
}

fn cpu_all() -> Option<SysCpuTimes> {
    let (mut idle, mut kernel, mut user) = (FileTime::default(), FileTime::default(), FileTime::default());
    // SAFETY: three FILETIMEs
    if unsafe { GetSystemTimes(&mut idle, &mut kernel, &mut user) } == 0 {
        return None;
    }
    Some(times_set(filetime_u64(idle), filetime_u64(kernel), filetime_u64(user)))
}

/// All CPUs, then each one (the share of all when they cannot be read)
unsafe fn read_cpus(out: &mut Vec<SysCpuTimes>) {
    let Some(all) = cpu_all() else { return };
    let mut push = |t: &SysCpuTimes| out.push(*t);
    push(&all);
    let n = cpu_count();
    let query = ntdll_function(c"NtQuerySystemInformation");
    let mut perf = vec![CorePerf::default(); n as usize];
    let mut got: u32 = 0;
    let mut count = 0u32;
    if !query.is_null() {
        let query: NtQuerySystemInformation = std::mem::transmute(query);
        let size = (n as usize * std::mem::size_of::<CorePerf>()) as u32;
        if query(PROCESSOR_PERFORMANCE_CLASS, perf.as_mut_ptr().cast(), size, &mut got) == 0 {
            count = n.min(got / std::mem::size_of::<CorePerf>() as u32);
        }
    }
    for p in &perf[..count as usize] {
        push(&times_set(p.idle as u64, p.kernel as u64, p.user as u64));
    }
    if count == 0 {
        for _ in 0..n {
            push(&SysCpuTimes {
                user: all.user / n as u64,
                system: all.system / n as u64,
                idle: all.idle / n as u64,
                ..Default::default()
            });
        }
    }
}

unsafe fn read_mem(mem: *mut SysMemInfo) -> bool {
    *mem = SysMemInfo::default();
    let m = &mut *mem;
    let mut ms: MemoryStatusEx = std::mem::zeroed();
    ms.length = std::mem::size_of::<MemoryStatusEx>() as u32;
    if GlobalMemoryStatusEx(&mut ms) == 0 {
        return false;
    }
    m.total = ms.total_phys;
    m.available = ms.avail_phys;
    m.free = ms.avail_phys;
    let mut pi: PerformanceInformation = std::mem::zeroed();
    pi.cb = std::mem::size_of::<PerformanceInformation>() as u32;
    if K32GetPerformanceInfo(&mut pi, pi.cb) != 0 {
        m.cached = (pi.system_cache as u64).wrapping_mul(pi.page_size as u64);
    }
    // The page files: what the commit limit adds to the physical memory
    if ms.total_page_file > ms.total_phys {
        m.swap_total = ms.total_page_file - ms.total_phys;
        let avail = if ms.avail_page_file > ms.avail_phys { ms.avail_page_file - ms.avail_phys } else { 0 };
        m.swap_free = avail.min(m.swap_total);
    }
    true
}

/// The network adapters that are up, without the loopback and the filters
/// stacked on an adapter (they count the same bytes)
unsafe fn read_net() -> Vec<SysNetDev> {
    let mut out = Vec::new();
    let mut table: *mut MibIfTable2 = null_mut();
    if GetIfTable2(&mut table) != 0 {
        return out;
    }
    let rows = std::ptr::addr_of!((*table).table).cast::<MibIfRow2>();
    for i in 0..(*table).num_entries as usize {
        let row = &*rows.add(i);
        if row.if_type == IF_TYPE_SOFTWARE_LOOPBACK
            || row.oper_status != IF_OPER_STATUS_UP
            || row.flags & IF_FLAG_HARDWARE == 0
            || row.flags & IF_FLAG_FILTER != 0
        {
            continue;
        }
        out.push(SysNetDev {
            name: row.interface_index.to_string(),
            rx_bytes: row.in_octets,
            tx_bytes: row.out_octets,
        });
    }
    FreeMibTable(table.cast());
    out
}

/// The physical drives (no rights needed for IOCTL_DISK_PERFORMANCE). The
/// busy time is the time of the query less the idle time: only its changes
/// between two readings mean something, as for io_ms.
unsafe fn read_disks() -> Vec<SysDiskDev> {
    let mut out = Vec::new();
    for n in 0..MAX_PHYSICAL_DRIVES {
        let path = wide(&format!("\\\\.\\PhysicalDrive{n}"));
        let h =
            CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, null_mut(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            continue;
        }
        let mut perf: DiskPerformance = std::mem::zeroed();
        let mut got: u32 = 0;
        let size = std::mem::size_of::<DiskPerformance>() as u32;
        if DeviceIoControl(
            h,
            IOCTL_DISK_PERFORMANCE,
            null_mut(),
            0,
            (&mut perf as *mut DiskPerformance).cast(),
            size,
            &mut got,
            null_mut(),
        ) != 0
        {
            let (query, idle) = (perf.query_time as u64, perf.idle_time as u64);
            out.push(SysDiskDev {
                name: format!("PhysicalDrive{n}"),
                read_sectors: perf.bytes_read as u64 / SECTOR_BYTES,
                write_sectors: perf.bytes_written as u64 / SECTOR_BYTES,
                io_ms: if query > idle { (query - idle) / TICKS_PER_MS } else { 0 },
            });
        }
        CloseHandle(h);
    }
    out
}

/// The fixed and removable drives with a medium: "C:\", its label, its
/// filesystem
unsafe fn read_mounts() -> Vec<SysMount> {
    let mut out = Vec::new();
    let mut drives = [0u16; 512];
    let len = GetLogicalDriveStringsW(drives.len() as u32 - 1, drives.as_mut_ptr());
    if len == 0 || len as usize >= drives.len() {
        return out;
    }
    let mut old_mode: u32 = 0;
    SetThreadErrorMode(SEM_FAILCRITICALERRORS | SEM_NOOPENFILEERRORBOX, &mut old_mode); // no "insert a disk" box
    let mut at = 0usize;
    while drives[at] != 0 {
        let d = drives.as_ptr().add(at);
        let mut n = 0;
        while drives[at + n] != 0 {
            n += 1;
        }
        at += n + 1;
        let kind = GetDriveTypeW(d);
        if kind != DRIVE_FIXED && kind != DRIVE_REMOVABLE {
            continue;
        }
        let (mut avail, mut total, mut free_bytes) = (0u64, 0u64, 0u64);
        if GetDiskFreeSpaceExW(d, &mut avail, &mut total, &mut free_bytes) == 0 || total == 0 {
            continue;
        }
        let mut label = [0u16; MAX_PATH + 1];
        let mut fs = [0u16; MAX_PATH + 1];
        GetVolumeInformationW(
            d,
            label.as_mut_ptr(),
            label.len() as u32,
            null_mut(),
            null_mut(),
            null_mut(),
            fs.as_mut_ptr(),
            fs.len() as u32,
        );
        let mount_point = glib::cstring(take_text(wide_to_utf8(d)).as_bytes());
        out.push(SysMount {
            device: if label[0] != 0 {
                take_text(wide_to_utf8(label.as_ptr()))
            } else {
                glib::lossy(mount_point.to_bytes())
            },
            mount_point,
            fs_type: take_text(wide_to_utf8(fs.as_ptr())),
            total,
            avail,
            used: if total > free_bytes { total - free_bytes } else { 0 },
        });
    }
    SetThreadErrorMode(old_mode, null_mut());
    out
}

/// Account names by SID, shared by the worker threads
static ACCOUNT_NAMES: Mutex<Option<HashMap<Vec<u8>, Vec<u8>>>> = Mutex::new(None);

unsafe fn account_name(sid: *mut c_void) -> *mut c_char {
    let mut sid_text: *mut u16 = null_mut();
    if ConvertSidToStringSidW(sid, &mut sid_text) == 0 {
        return glib::strdup(b"");
    }
    let key_ptr = wide_to_utf8(sid_text);
    LocalFree(sid_text.cast());
    let key = CStr::from_ptr(key_ptr).to_bytes().to_vec();
    glib::g_free(key_ptr.cast());
    let known =
        ACCOUNT_NAMES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).get(&key).cloned();
    if let Some(name) = known {
        return glib::strdup(&name);
    }
    let mut user = [0u16; 256];
    let mut domain = [0u16; 256];
    let (mut user_len, mut domain_len) = (user.len() as u32, domain.len() as u32);
    let mut use_: u32 = 0;
    let name = if LookupAccountSidW(
        std::ptr::null(),
        sid,
        user.as_mut_ptr(),
        &mut user_len,
        domain.as_mut_ptr(),
        &mut domain_len,
        &mut use_,
    ) != 0
    {
        let p = wide_to_utf8(user.as_ptr());
        let n = CStr::from_ptr(p).to_bytes().to_vec();
        glib::g_free(p.cast());
        n
    } else {
        key.clone()
    };
    ACCOUNT_NAMES.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashMap::new).insert(key, name.clone());
    glib::strdup(&name)
}

unsafe fn process_user(process: Handle) -> *mut c_char {
    let mut token: Handle = null_mut();
    if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
        return glib::strdup(b"");
    }
    // TOKEN_USER, with room for the SID that follows, aligned
    let mut buf = [0u64; 64];
    let mut got: u32 = 0;
    let name = if GetTokenInformation(
        token,
        TOKEN_USER_CLASS,
        buf.as_mut_ptr().cast(),
        std::mem::size_of_val(&buf) as u32,
        &mut got,
    ) != 0
    {
        account_name(*buf.as_ptr().cast::<*mut c_void>()) // TOKEN_USER.User.Sid
    } else {
        glib::strdup(b"")
    };
    CloseHandle(token);
    name
}

/// Every process but the idle one; those of other users (services) may not
/// open: no times, memory or user then
unsafe fn read_procs() -> Vec<SysProc> {
    let mut out = Vec::new();
    let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
    if snap == INVALID_HANDLE_VALUE {
        return out;
    }
    let page = sysstat_page_size();
    let mut pe: ProcessEntry32W = std::mem::zeroed();
    pe.size = std::mem::size_of::<ProcessEntry32W>() as u32;
    let mut more = Process32FirstW(snap, &mut pe) != 0;
    while more {
        if pe.process_id != 0 {
            let mut p = SysProc::default();
            p.pid = pe.process_id as i32;
            p.name = take_text(wide_to_utf8(pe.exe_file.as_ptr()));
            p.state = b'?' as c_char;
            p.threads = pe.threads;
            let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pe.process_id);
            if !h.is_null() {
                let mut t = [FileTime::default(); 4];
                let [created, exited, kernel, user] = &mut t;
                if GetProcessTimes(h, created, exited, kernel, user) != 0 {
                    p.cpu_ticks = filetime_u64(*kernel).wrapping_add(filetime_u64(*user));
                }
                let mut pmc: ProcessMemoryCounters = std::mem::zeroed();
                pmc.cb = std::mem::size_of::<ProcessMemoryCounters>() as u32;
                if K32GetProcessMemoryInfo(h, &mut pmc, pmc.cb) != 0 {
                    p.rss_pages = pmc.working_set_size as u64 / page;
                }
                p.user = take_text(process_user(h));
                CloseHandle(h);
            } else {
                p.user = String::default();
            }
            out.push(p);
        }
        more = Process32NextW(snap, &mut pe) != 0;
    }
    CloseHandle(snap);
    out
}

pub fn available() -> bool {
    true
}

pub fn sample(flags: SysParts) -> SysSample {
    let mut s = SysSample { time_us: gtk4::glib::monotonic_time(), ..Default::default() };
    // SAFETY: the Win32 readers, into our sample
    unsafe {
        read_cpus(&mut s.cpu);
        read_mem(&mut s.mem);
        s.uptime = GetTickCount64() as f64 / 1000.0;
        s.net = read_net();
        s.disks = read_disks();
        if flags.contains(SysParts::MOUNTS) {
            s.mounts = Some(read_mounts());
        }
        if flags.contains(SysParts::PROCS) {
            let procs = read_procs();
            s.tasks_total = procs.len() as u32;
            s.procs = Some(procs);
        }
    }
    s
}

pub fn cpu() -> Option<(SysCpuTimes, u32)> {
    cpu_all().map(|t| (t, cpu_count()))
}

pub fn mem(mem: &mut SysMemInfo) -> bool {
    // SAFETY: our figures
    unsafe { read_mem(mem) }
}

pub fn load(load: &mut [c_double; 3]) -> bool {
    *load = [0.0; 3];
    false
}

pub fn os() -> String {
    // SAFETY: the version of Windows into our structure
    unsafe { take_text(os_c()) }
}

unsafe fn os_c() -> *mut c_char {
    // GetVersionEx() reports the version the program was made for
    let f = ntdll_function(c"RtlGetVersion");
    let mut v: OsVersionInfoW = std::mem::zeroed();
    v.size = std::mem::size_of::<OsVersionInfoW>() as u32;
    if f.is_null() {
        return glib::strdup(b"Windows");
    }
    let get_version: RtlGetVersion = std::mem::transmute(f);
    if get_version(&mut v) != 0 {
        return glib::strdup(b"Windows");
    }
    let text = if v.major == 10 {
        // Windows 11 still says 10.0: its builds start at 22000
        format!("Windows {} ({})", if v.build >= 22000 { "11" } else { "10" }, v.build)
    } else {
        format!("Windows {}.{} ({})", v.major, v.minor, v.build)
    };
    glib::strdup(text.as_bytes())
}

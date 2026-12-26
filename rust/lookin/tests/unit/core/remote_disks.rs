//! remote_disks: the disks of a remote machine from findmnt or df.

use crate::support::Suite;
use lookin::core::disk_volumes::VolumeKind;
use lookin::core::remote_disks::{self, Disk};

pub const SUITE: Suite = Suite {
    name: "remote_disks",
    display: false,
    cases: &[("findmnt", findmnt), ("df", df), ("edge", edge)],
    ..Suite::BASE
};

fn parse(out: Option<&str>) -> Disks {
    Disks(out.map(|o| remote_disks::parse(o.as_bytes())).unwrap_or_default())
}

/// The disks parsed
struct Disks(Vec<Disk>);

impl Disks {
    fn len(&self) -> u32 {
        self.0.len() as u32
    }
    fn at(&self, i: usize) -> &Disk {
        &self.0[i]
    }
}

fn s(v: &[u8]) -> Option<&str> {
    std::str::from_utf8(v).ok()
}

fn findmnt() {
    let out = "TARGET=\"/\" SOURCE=\"/dev/nvme0n1p2\" FSTYPE=\"ext4\" SIZE=\"500000000000\" AVAIL=\"120000000000\"\n\
TARGET=\"/proc\" SOURCE=\"proc\" FSTYPE=\"proc\" SIZE=\"\" AVAIL=\"\"\n\
TARGET=\"/run/user/1000\" SOURCE=\"tmpfs\" FSTYPE=\"tmpfs\" SIZE=\"1\" AVAIL=\"1\"\n\
TARGET=\"/boot/efi\" SOURCE=\"/dev/nvme0n1p1\" FSTYPE=\"vfat\" SIZE=\"1\" AVAIL=\"1\"\n\
TARGET=\"/snap/core/1\" SOURCE=\"/dev/loop3\" FSTYPE=\"squashfs\" SIZE=\"1\" AVAIL=\"0\"\n\
TARGET=\"/mnt/my\\x20data\" SOURCE=\"/dev/sdb1\" FSTYPE=\"xfs\" SIZE=\"2000\" AVAIL=\"1000\"\n\
TARGET=\"/srv/share\" SOURCE=\"nas:/export\" FSTYPE=\"nfs4\" SIZE=\"10\" AVAIL=\"5\"\n\
TARGET=\"/run/media/ann/KEY\" SOURCE=\"/dev/sdc1\" FSTYPE=\"vfat\" SIZE=\"8\" AVAIL=\"4\"\n\
TARGET=\"/var/lib/docker/overlay2/x/merged\" SOURCE=\"overlay\" FSTYPE=\"overlay\" SIZE=\"1\" AVAIL=\"1\"\n\
TARGET=\"/tank\" SOURCE=\"tank\" FSTYPE=\"zfs\" SIZE=\"9\" AVAIL=\"3\"\n";
    let d = parse(Some(out));
    assert_eq!(d.len(), 5);
    assert_eq!(s(&d.at(0).target), Some("/"));
    assert_eq!(d.at(0).kind, VolumeKind::System);
    assert_eq!(s(&d.at(0).name), Some("File System"));
    assert_eq!(d.at(0).avail, 120000000000);
    assert_eq!(s(&d.at(1).target), Some("/mnt/my data")); // fixed: "my data" before "tank"
    assert_eq!(s(&d.at(1).name), Some("my data"));
    assert_eq!(s(&d.at(1).fstype), Some("xfs"));
    assert_eq!(s(&d.at(2).target), Some("/tank"));
    assert_eq!(s(&d.at(3).target), Some("/run/media/ann/KEY"));
    assert_eq!(d.at(3).kind, VolumeKind::Removable);
    assert_eq!(s(&d.at(4).target), Some("/srv/share"));
    assert_eq!(d.at(4).kind, VolumeKind::Network);
}

fn df() {
    let out = "Filesystem     1024-blocks      Used Available Capacity  Mounted on\n\
/dev/disk3s1s1   482797652  10245184 289318780     4%    /\n\
devfs                  205       205         0   100%    /dev\n\
/dev/disk3s5     482797652 180000000 289318780    39%    /System/Volumes/Data\n\
map auto_home            0         0         0   100%    /System/Volumes/Data/home\n\
/dev/disk5s1      15000000   1000000  14000000     7%    /Volumes/USB KEY\n\
//ann@nas/films  100000000  50000000  50000000    50%    /Volumes/films\n";
    let d = parse(Some(out));
    assert_eq!(d.len(), 3);
    assert_eq!(s(&d.at(0).target), Some("/"));
    assert_eq!(d.at(0).size, 482797652u64 * 1024);
    assert_eq!(s(&d.at(1).target), Some("/Volumes/USB KEY"));
    assert_eq!(d.at(1).kind, VolumeKind::Removable);
    assert_eq!(s(&d.at(2).target), Some("/Volumes/films"));
    assert_eq!(d.at(2).kind, VolumeKind::Network);
}

fn keep(target: &str, source: &str, fstype: &str) -> bool {
    remote_disks::keep(Some(target.as_bytes()), Some(source.as_bytes()), Some(fstype.as_bytes()))
}

fn edge() {
    assert_eq!(parse(None).len(), 0);
    assert_eq!(parse(Some("")).len(), 0);
    // The same folder twice (mounted over): once
    let d = parse(Some(
        "TARGET=\"/data\" SOURCE=\"/dev/sdb1\" FSTYPE=\"ext4\" SIZE=\"1\" AVAIL=\"1\"\n\
TARGET=\"/data\" SOURCE=\"/dev/sdc1\" FSTYPE=\"ext4\" SIZE=\"2\" AVAIL=\"2\"\n",
    ));
    assert_eq!(d.len(), 1);
    assert_eq!(s(&d.at(0).source), Some("/dev/sdb1"));
    assert!(!keep("relative", "/dev/sda", "ext4"));
    assert!(keep("/run/media/a/b", "/dev/sdb1", "vfat"));
    assert!(!keep("/run/lock", "tmpfs", "tmpfs"));
    assert_eq!(remote_disks::kind(Some(b"/cd"), Some(b"/dev/sr0"), Some(b"iso9660")), VolumeKind::Optical);
}

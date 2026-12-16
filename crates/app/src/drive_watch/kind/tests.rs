//! The kinds of drives from what the system reports. The macOS samples
//! keep the keys `diskutil info -plist` gave for a partition of the
//! computer's own disk and for a disk image (measured), and the keys it
//! documents for the others; the Linux ones are fake sysfs trees.

use super::*;

const T: &str = "<true/>";
const F: &str = "<false/>";

/// A `diskutil info -plist` answer with `entries` (value as written in the
/// plist), around keys every answer has.
fn plist(entries: &[(&str, &str)]) -> String {
    let body = entries
        .iter()
        .flat_map(|(key, value)| ["\t<key>", key, "</key>\n\t", value, "\n"])
        .collect::<String>();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\">\n<dict>\n\
         \t<key>APFSPhysicalStores</key>\n\t<array>\n\t\t<dict>\n\
         \t\t\t<key>APFSPhysicalStore</key>\n\t\t\t<string>disk0s2</string>\n\
         \t\t</dict>\n\t</array>\n{body}</dict>\n</plist>\n"
    )
}

fn string(s: &str) -> String {
    format!("<string>{s}</string>")
}

/// A second APFS volume of the computer's own disk (measured).
fn internal_partition() -> String {
    plist(&[
        ("BusProtocol", &string("Apple Fabric")),
        ("Ejectable", F),
        ("Internal", T),
        ("MountPoint", &string("/Volumes/Work")),
        ("Removable", F),
        ("RemovableMedia", F),
        ("RemovableMediaOrExternalDevice", F),
        ("SolidState", T),
    ])
}

/// A mounted `.dmg` (measured): it says removable and external too.
fn disk_image() -> String {
    plist(&[
        ("BusProtocol", &string("Disk Image")),
        ("Ejectable", T),
        ("Internal", F),
        ("Removable", T),
        ("RemovableMedia", T),
        ("RemovableMediaOrExternalDevice", T),
    ])
}

#[test]
fn macos_partitions_of_the_computers_disk_are_internal() {
    assert_eq!(from_diskutil(&internal_partition()), DriveKind::Internal);
    let apfs_on_pcie = plist(&[
        ("BusProtocol", &string("PCI-Express")),
        ("Ejectable", F),
        ("Internal", T),
        ("RemovableMedia", F),
        ("RemovableMediaOrExternalDevice", F),
    ]);
    assert_eq!(from_diskutil(&apfs_on_pcie), DriveKind::Internal);
}

#[test]
fn macos_disk_images_and_network_shares_are_no_drives() {
    assert_eq!(from_diskutil(&disk_image()), DriveKind::DiskImage);
    let share = "<plist version=\"1.0\">\n<dict>\n\t<key>Error</key>\n\t<true/>\n\
                 \t<key>ErrorMessage</key>\n\t<string>Could not find disk: /Volumes/Share</string>\n\
                 </dict>\n</plist>\n";
    assert_eq!(from_diskutil(share), DriveKind::NotADisk);
}

#[test]
fn macos_usb_keys_external_drives_and_sd_cards_are_external() {
    let usb_key = plist(&[
        ("BusProtocol", &string("USB")),
        ("Ejectable", T),
        ("Internal", F),
        ("RemovableMedia", T),
        ("RemovableMediaOrExternalDevice", T),
    ]);
    let thunderbolt_ssd = plist(&[
        ("BusProtocol", &string("PCI-Express")),
        ("Ejectable", T),
        ("Internal", F),
        ("RemovableMedia", F),
        ("RemovableMediaOrExternalDevice", T),
    ]);
    let enclosure_saying_internal = plist(&[
        ("BusProtocol", &string("PCI-Express")),
        ("Ejectable", T),
        ("Internal", T),
        ("RemovableMedia", F),
    ]);
    let sd_card_in_own_reader = plist(&[
        ("BusProtocol", &string("Secure Digital")),
        ("Ejectable", T),
        ("Internal", T),
        ("RemovableMedia", T),
    ]);
    for sample in [
        usb_key,
        thunderbolt_ssd,
        enclosure_saying_internal,
        sd_card_in_own_reader,
    ] {
        assert_eq!(from_diskutil(&sample), DriveKind::External, "{sample}");
    }
}

#[test]
fn what_cannot_be_told_may_be_a_guest_and_only_that() {
    assert_eq!(from_diskutil(""), DriveKind::Unknown);
    assert_eq!(from_diskutil(&plist(&[])), DriveKind::Unknown);
    let guests: Vec<DriveKind> = [
        DriveKind::External,
        DriveKind::Internal,
        DriveKind::DiskImage,
        DriveKind::NotADisk,
        DriveKind::Unknown,
    ]
    .into_iter()
    .filter(|k| k.may_be_guest())
    .collect();
    assert_eq!(guests, [DriveKind::External, DriveKind::Unknown]);
}

#[test]
fn proc_mounts_lines_are_read_back_with_their_spaces() {
    let mounts = "/dev/nvme0n1p2 / ext4 rw 0 0\n\
                  /dev/sdb1 /media/me/DJ\\040KEY vfat rw 0 0\n\
                  //nas/music /media/me/NAS cifs rw 0 0\n";
    assert_eq!(
        mount_source(mounts, Path::new("/media/me/DJ KEY")),
        Some("/dev/sdb1".into())
    );
    assert_eq!(unescape_octal("a\\134b\\011"), "a\\b\t");
    assert_eq!(mount_source(mounts, Path::new("/media/me/Gone")), None);
    let sys = Path::new("/nonexistent-sys");
    assert_eq!(
        from_linux(sys, mounts, Path::new("/media/me/NAS")),
        DriveKind::NotADisk
    );
    assert_eq!(
        from_linux(sys, mounts, Path::new("/media/me/Gone")),
        DriveKind::Unknown
    );
}

/// A fake sysfs tree in a folder of the test's own.
#[cfg(unix)]
struct FakeSys {
    root: PathBuf,
}

#[cfg(unix)]
impl FakeSys {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("fades-sysfs-{name}-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        std::fs::create_dir_all(root.join("class/block")).unwrap();
        Self { root }
    }

    /// A whole disk at `devices/<path>/block/<disk>` with partition
    /// `<disk>1`, and `files` (path under the disk's own folder, content).
    fn disk(&self, path: &str, disk: &str, files: &[(&str, &str)]) {
        let folder = self
            .root
            .join("devices")
            .join(path)
            .join("block")
            .join(disk);
        let part = folder.join(format!("{disk}1"));
        std::fs::create_dir_all(&part).unwrap();
        std::fs::write(part.join("partition"), "1\n").unwrap();
        for (file, content) in files {
            let at = folder.join(file);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, content).unwrap();
        }
        let link = |name: &str, to: &Path| {
            std::os::unix::fs::symlink(to, self.root.join("class/block").join(name)).unwrap();
        };
        link(disk, &folder);
        link(&format!("{disk}1"), &part);
    }

    fn kind(&self, device: &str) -> DriveKind {
        from_sysfs(&self.root, device)
    }
}

#[cfg(unix)]
impl Drop for FakeSys {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.root));
    }
}

#[cfg(unix)]
#[test]
fn linux_drives_on_usb_removable_or_sd_are_external() {
    let sys = FakeSys::new("external");
    sys.disk(
        "pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0/host6/target6:0:0/6:0:0:0",
        "sdb",
        &[("removable", "0\n")],
    );
    sys.disk(
        "pci0000:00/0000:00:1d.0/ata3/host2/target2:0:0/2:0:0:0",
        "sdc",
        &[("removable", "1\n")],
    );
    sys.disk(
        "platform/mmc_host/mmc0/mmc0:aaaa",
        "mmcblk0",
        &[("removable", "0\n"), ("device/type", "SD\n")],
    );
    sys.disk(
        "pci0000:00/0000:00:1c.4/0000:05:00.0/nvme/nvme1",
        "nvme1n1",
        &[("removable", "0\n")],
    );
    std::fs::write(
        sys.root
            .join("devices/pci0000:00/0000:00:1c.4/0000:05:00.0/removable"),
        "removable\n",
    )
    .unwrap();
    for device in ["sdb1", "sdb", "sdc1", "mmcblk01", "nvme1n11"] {
        assert_eq!(sys.kind(device), DriveKind::External, "{device}");
    }
}

#[cfg(unix)]
#[test]
fn linux_internal_disks_and_images_are_no_guests() {
    let sys = FakeSys::new("internal");
    sys.disk(
        "pci0000:00/0000:00:1d.0/0000:3d:00.0/nvme/nvme0",
        "nvme0n1",
        &[("removable", "0\n")],
    );
    sys.disk(
        "platform/mmc_host/mmc1/mmc1:0001",
        "mmcblk1",
        &[("removable", "0\n"), ("device/type", "MMC\n")],
    );
    sys.disk("virtual", "dm-0", &[("removable", "0\n")]);
    assert_eq!(sys.kind("nvme0n11"), DriveKind::Internal);
    assert_eq!(
        sys.kind("mmcblk11"),
        DriveKind::Internal,
        "eMMC soldered on"
    );
    assert_eq!(sys.kind("loop3"), DriveKind::DiskImage);
    assert_eq!(
        sys.kind("dm-01"),
        DriveKind::Unknown,
        "maybe an encrypted key"
    );
    assert_eq!(sys.kind("sdz1"), DriveKind::Unknown, "not in the tree");
}

#[test]
fn the_system_is_asked_once_per_mount_and_again_after_a_remount() {
    let base = std::env::temp_dir().join(format!("fades-kinds-{}", std::process::id()));
    drop(std::fs::remove_dir_all(&base));
    let (a, b) = (base.join("A"), base.join("B"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let asked = std::cell::RefCell::new(Vec::new());
    let ask = |mount: &Path| {
        asked.borrow_mut().push(mount.to_path_buf());
        if mount == a {
            DriveKind::Internal
        } else {
            DriveKind::External
        }
    };
    let mut cache = KindCache::default();
    let both = [a.clone(), b.clone()];
    assert_eq!(
        cache.kinds(&both, ask),
        [DriveKind::Internal, DriveKind::External]
    );
    assert_eq!(
        cache.kinds(&both, ask),
        [DriveKind::Internal, DriveKind::External]
    );
    assert_eq!(asked.borrow().len(), 2, "once each");
    cache.kinds(std::slice::from_ref(&b), ask);
    cache.kinds(&both, ask);
    assert_eq!(
        *asked.borrow(),
        [a.clone(), b.clone(), a.clone()],
        "A came back"
    );
    // Asked one by one, each stays known.
    for mount in [&a, &b, &a, &b] {
        cache.kind(mount, ask);
    }
    assert_eq!(asked.borrow().len(), 3, "none asked again");
    std::fs::remove_dir_all(&base).unwrap();
}

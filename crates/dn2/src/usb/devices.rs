// SPDX-License-Identifier: GPL-3.0-or-later
//! The Overbridge boxes, keyed by USB product id (vendor 0x1935): name,
//! protocol version, and the audio tracks each way with their sample sizes
//! on the wire.
//!
//! Transcribed from Overwitch's `res/devices.json`
//! (<https://github.com/dagargo/overwitch>, commit
//! 2412fe69497d0ded49c1536dc434df18d21be65d). Overwitch, by David García
//! Goñi and its contributors, is licensed under the GNU General Public
//! License, version 3 or (at your option) any later version
//! (GPL-3.0-or-later); this file is under the same licence. Credit also in
//! `NOTICE`.
//!
//! What was taken: the product ids, names, versions, the track lists and
//! each track's size in bytes. Overwitch's "`output_tracks`" (box to host)
//! are `ins` here, its "`input_tracks`" (host to box) are `outs`. Track names
//! are Overwitch's with doubled spaces made single, except the Digitone
//! II's, which keep short names (`T1 L`, `Main L in`, ...).
//!
//! How a version's blocks look is in `blocks.rs`: 2 and 2.1 share the
//! block layout and differ only in how a 4-byte sample is packed. Both
//! stream on interface 1 (IN, EP 0x83) and interface 2 (OUT, EP 0x03), alt
//! setting 3, 7 frames a block. Versions 1 (control requests) and 3
//! (isochronous) are listed but not supported.

/// The Overbridge protocol a box speaks (Overwitch's `OW_DEVICE_VERSION_*`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Version {
    /// MKI boxes: 2-byte samples, variable track maps, vendor control requests. Not supported here.
    V1,
    /// 4-byte samples are 32-bit big-endian.
    V2,
    /// As 2, but a 4-byte sample carries 24 bits in its last three bytes (`be32toh(le_word >> 8)` in Overwitch).
    V2_1,
    /// Tonverk: isochronous packets of a different layout. Not supported here.
    V3,
}

impl Version {
    pub const fn label(self) -> &'static str {
        match self {
            Version::V1 => "1",
            Version::V2 => "2",
            Version::V2_1 => "2.1",
            Version::V3 => "3",
        }
    }
}

/// One audio track: its name and its sample size on the wire (2, 3 or 4 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Track {
    pub name: &'static str,
    pub bytes: u8,
}

/// One box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Device {
    pub pid: u16,
    pub name: &'static str,
    pub version: Version,
    /// Box to host, in wire order.
    pub ins: &'static [Track],
    /// Host to box, in wire order.
    pub outs: &'static [Track],
}

const fn t(name: &'static str, bytes: u8) -> Track {
    Track { name, bytes }
}

const fn bytes_of(tracks: &[Track]) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < tracks.len() {
        n += tracks[i].bytes as usize;
        i += 1;
    }
    n
}

const fn count_bytes(tracks: &[Track], bytes: u8) -> usize {
    let mut n = 0;
    let mut i = 0;
    while i < tracks.len() {
        if tracks[i].bytes == bytes {
            n += 1;
        }
        i += 1;
    }
    n
}

/// The names of `tracks` as an array (for the constants of one box).
pub const fn names<const N: usize>(tracks: &[Track]) -> [&'static str; N] {
    assert!(tracks.len() == N);
    let mut out = [""; N];
    let mut i = 0;
    while i < N {
        out[i] = tracks[i].name;
        i += 1;
    }
    out
}

/// Frames per block, versions 2 and 2.1 (Overwitch's `OB2_FRAMES_PER_BLOCK`).
pub const V2_FRAMES_PER_BLOCK: usize = 7;
/// `u16 header | u16 frame counter | 28 private bytes` (Overwitch's `struct ow_engine_usb_blk_v2`).
pub const V2_BLOCK_HEADER_LEN: usize = 4 + 28;

impl Device {
    /// Fades streams this box.
    pub const fn supported(&self) -> bool {
        matches!(self.version, Version::V2 | Version::V2_1)
    }

    /// Bytes of one frame, box to host.
    pub const fn in_frame_len(&self) -> usize {
        bytes_of(self.ins)
    }

    /// Bytes of one frame, host to box.
    pub const fn out_frame_len(&self) -> usize {
        bytes_of(self.outs)
    }

    /// One IN block (versions 2 / 2.1): header + 7 frames. Overwitch checks it against the endpoint's
    /// wMaxPacketSize at alt 3.
    pub const fn in_block_len(&self) -> usize {
        V2_BLOCK_HEADER_LEN + V2_FRAMES_PER_BLOCK * self.in_frame_len()
    }

    /// One OUT block (versions 2 / 2.1).
    pub const fn out_block_len(&self) -> usize {
        V2_BLOCK_HEADER_LEN + V2_FRAMES_PER_BLOCK * self.out_frame_len()
    }

    /// Box-to-host tracks of 4 bytes.
    pub const fn wide_ins(&self) -> usize {
        count_bytes(self.ins, 4)
    }

    pub fn in_names(&self) -> impl Iterator<Item = &'static str> {
        self.ins.iter().map(|t| t.name)
    }

    pub fn out_names(&self) -> impl Iterator<Item = &'static str> {
        self.outs.iter().map(|t| t.name)
    }
}

const MAIN_IN_2: [Track; 2] = [t("Main L Input", 4), t("Main R Input", 4)];
const HEAT_OUTS: [Track; 4] = [
    t("Main L Input", 4),
    t("Main R Input", 4),
    t("FX Send L", 4),
    t("FX Send R", 4),
];
const HEAT_INS: [Track; 4] = [
    t("Main L", 4),
    t("Main R", 4),
    t("FX Return L", 4),
    t("FX Return R", 4),
];
const FOUR_VOICE_INS: [Track; 12] = [
    t("Main L", 4),
    t("Main R", 4),
    t("Track 1 L", 4),
    t("Track 1 R", 4),
    t("Track 2 L", 4),
    t("Track 2 R", 4),
    t("Track 3 L", 4),
    t("Track 3 R", 4),
    t("Track 4 L", 4),
    t("Track 4 R", 4),
    t("Input L", 4),
    t("Input R", 4),
];
const MKI_INS: [Track; 2] = [t("Main L", 2), t("Main R", 2)];
const MKI_OUTS: [Track; 2] = [t("Main L Input", 2), t("Main R Input", 2)];

/// Digitone II in its Overbridge USB mode (idProduct 2868).
pub const DIGITONE_II: Device = Device {
    pid: 0x0b34,
    name: "Digitone II",
    version: Version::V2_1,
    ins: &[
        t("Main L", 4),
        t("Main R", 4),
        t("T1 L", 4),
        t("T1 R", 4),
        t("T2 L", 4),
        t("T2 R", 4),
        t("T3 L", 4),
        t("T3 R", 4),
        t("T4 L", 4),
        t("T4 R", 4),
        t("T5 L", 4),
        t("T5 R", 4),
        t("T6 L", 4),
        t("T6 R", 4),
        t("T7 L", 3),
        t("T7 R", 3),
        t("T8 L", 3),
        t("T8 R", 3),
        t("T9 L", 3),
        t("T9 R", 3),
        t("T10 L", 3),
        t("T10 R", 3),
        t("T11 L", 3),
        t("T11 R", 3),
        t("T12 L", 3),
        t("T12 R", 3),
        t("T13 L", 3),
        t("T13 R", 3),
        t("T14 L", 3),
        t("T14 R", 3),
        t("T15 L", 3),
        t("T15 R", 3),
        t("T16 L", 3),
        t("T16 R", 3),
        t("Delay L", 3),
        t("Delay R", 3),
        t("Reverb L", 3),
        t("Reverb R", 3),
        t("Chorus L", 3),
        t("Chorus R", 3),
        t("Input L", 3),
        t("Input R", 3),
    ],
    outs: &[
        t("Main L in", 4),
        t("Main R in", 4),
        t("Delay L in", 4),
        t("Delay R in", 4),
        t("Reverb L in", 4),
        t("Reverb R in", 4),
        t("Chorus L in", 4),
        t("Chorus R in", 4),
    ],
};

pub const DIGITAKT_II: Device = Device {
    pid: 0x0b2b,
    name: "Digitakt II",
    version: Version::V2_1,
    ins: &[
        t("Main L", 4),
        t("Main R", 4),
        t("Track 1 L", 4),
        t("Track 1 R", 4),
        t("Track 2 L", 4),
        t("Track 2 R", 4),
        t("Track 3 L", 4),
        t("Track 3 R", 4),
        t("Track 4 L", 4),
        t("Track 4 R", 4),
        t("Track 5 L", 4),
        t("Track 5 R", 4),
        t("Track 6 L", 4),
        t("Track 6 R", 4),
        t("Track 7 L", 3),
        t("Track 7 R", 3),
        t("Track 8 L", 3),
        t("Track 8 R", 3),
        t("Track 9 L", 3),
        t("Track 9 R", 3),
        t("Track 10 L", 3),
        t("Track 10 R", 3),
        t("Track 11 L", 3),
        t("Track 11 R", 3),
        t("Track 12 L", 3),
        t("Track 12 R", 3),
        t("Track 13 L", 3),
        t("Track 13 R", 3),
        t("Track 14 L", 3),
        t("Track 14 R", 3),
        t("Track 15 L", 3),
        t("Track 15 R", 3),
        t("Track 16 L", 3),
        t("Track 16 R", 3),
        t("Delay L", 3),
        t("Delay R", 3),
        t("Reverb L", 3),
        t("Reverb R", 3),
        t("Chorus L", 3),
        t("Chorus R", 3),
        t("Input L", 3),
        t("Input R", 3),
    ],
    outs: &[
        t("Main L Input", 4),
        t("Main R Input", 4),
        t("Delay L Input", 4),
        t("Delay R Input", 4),
        t("Reverb L Input", 4),
        t("Reverb R Input", 4),
        t("Chorus L Input", 4),
        t("Chorus R Input", 4),
    ],
};

pub const DIGITAKT: Device = Device {
    pid: 0x0b2c,
    name: "Digitakt",
    version: Version::V2,
    ins: &[
        t("Main L", 4),
        t("Main R", 4),
        t("Track 1", 4),
        t("Track 2", 4),
        t("Track 3", 4),
        t("Track 4", 4),
        t("Track 5", 4),
        t("Track 6", 4),
        t("Track 7", 4),
        t("Track 8", 4),
        t("Input L", 4),
        t("Input R", 4),
    ],
    outs: &MAIN_IN_2,
};

pub const DIGITONE: Device = Device {
    pid: 0x0b36,
    name: "Digitone",
    version: Version::V2,
    ins: &FOUR_VOICE_INS,
    outs: &MAIN_IN_2,
};

pub const DIGITONE_KEYS: Device = Device {
    pid: 0x0b35,
    name: "Digitone Keys",
    version: Version::V2,
    ins: &FOUR_VOICE_INS,
    outs: &MAIN_IN_2,
};

pub const ANALOG_FOUR_MKII: Device = Device {
    pid: 0x0b47,
    name: "Analog Four MKII",
    version: Version::V2,
    ins: &[
        t("Main L", 4),
        t("Main R", 4),
        t("Synth Track 1", 4),
        t("Synth Track 2", 4),
        t("Synth Track 3", 4),
        t("Synth Track 4", 4),
        t("Input L", 4),
        t("Input R", 4),
    ],
    outs: &[
        t("Main L Input", 4),
        t("Main R Input", 4),
        t("Synth Track 1 Input", 4),
        t("Synth Track 2 Input", 4),
        t("Synth Track 3 Input", 4),
        t("Synth Track 4 Input", 4),
    ],
};

pub const ANALOG_RYTM_MKII: Device = Device {
    pid: 0x0b48,
    name: "Analog Rytm MKII",
    version: Version::V2,
    ins: &[
        t("Main L", 4),
        t("Main R", 4),
        t("BD", 4),
        t("SD", 4),
        t("RS/CP", 4),
        t("BT", 4),
        t("LT", 4),
        t("MT/HT", 4),
        t("CH/OH", 4),
        t("CY/CB", 4),
        t("Input L", 4),
        t("Input R", 4),
    ],
    outs: &[
        t("Main L Input", 4),
        t("Main R Input", 4),
        t("Main FX L Input", 4),
        t("Main FX R Input", 4),
        t("BD Input", 4),
        t("SD Input", 4),
        t("RS/CP Input", 4),
        t("BT Input", 4),
        t("LT Input", 4),
        t("MT/HT Input", 4),
        t("CH/OH Input", 4),
        t("CY/CB Input", 4),
    ],
};

pub const ANALOG_HEAT: Device = Device {
    pid: 0x0b50,
    name: "Analog Heat",
    version: Version::V2,
    ins: &HEAT_INS,
    outs: &HEAT_OUTS,
};
pub const ANALOG_HEAT_MKII: Device = Device {
    pid: 0x0b52,
    name: "Analog Heat MKII",
    version: Version::V2,
    ins: &HEAT_INS,
    outs: &HEAT_OUTS,
};
pub const ANALOG_HEAT_FX: Device = Device {
    pid: 0x0b53,
    name: "Analog Heat +FX",
    version: Version::V2,
    ins: &HEAT_INS,
    outs: &HEAT_OUTS,
};

pub const SYNTAKT: Device = Device {
    pid: 0x0b4a,
    name: "Syntakt",
    version: Version::V2,
    ins: &[
        t("Main L", 4),
        t("Main R", 4),
        t("Track 1", 4),
        t("Track 2", 4),
        t("Track 3", 4),
        t("Track 4", 4),
        t("Track 5", 4),
        t("Track 6", 4),
        t("Track 7", 4),
        t("Track 8", 4),
        t("Track 9", 4),
        t("Track 10", 4),
        t("Track 11", 4),
        t("Track 12", 4),
        t("Analog FX L", 4),
        t("Analog FX R", 4),
        t("Delay/Reverb L", 4),
        t("Delay/Reverb R", 4),
        t("Input L", 4),
        t("Input R", 4),
    ],
    outs: &[
        t("Main L Input", 4),
        t("Main R Input", 4),
        t("Analog FX L Input", 4),
        t("Analog FX R Input", 4),
        t("Track 9 Input", 4),
        t("Track 10 Input", 4),
        t("Track 11 Input", 4),
        t("Track 12 Input", 4),
    ],
};

/// Version 1: Overwitch's default layout (it reads and may change the real one through vendor requests).
pub const ANALOG_FOUR_MKI: Device = Device {
    pid: 0x0b4b,
    name: "Analog Four MKI",
    version: Version::V1,
    ins: &MKI_INS,
    outs: &MKI_OUTS,
};
pub const ANALOG_KEYS: Device = Device {
    pid: 0x0b4c,
    name: "Analog Keys",
    version: Version::V1,
    ins: &MKI_INS,
    outs: &MKI_OUTS,
};
pub const ANALOG_RYTM_MKI: Device = Device {
    pid: 0x0b4d,
    name: "Analog Rytm MKI",
    version: Version::V1,
    ins: &MKI_INS,
    outs: &MKI_OUTS,
};

pub const TONVERK: Device = Device {
    pid: 0x0b2a,
    name: "Tonverk",
    version: Version::V3,
    ins: &[
        t("Main L", 4),
        t("Main R", 4),
        t("Track 1 L", 4),
        t("Track 1 R", 4),
        t("Track 2 L", 4),
        t("Track 2 R", 4),
        t("Track 3 L", 4),
        t("Track 3 R", 4),
        t("Track 4 L", 4),
        t("Track 4 R", 4),
        t("Track 5 L", 4),
        t("Track 5 R", 4),
        t("Track 6 L", 4),
        t("Track 6 R", 4),
        t("Track 7 L", 4),
        t("Track 7 R", 4),
        t("Track 8 L", 4),
        t("Track 8 R", 4),
        t("Bus 1 L", 4),
        t("Bus 1 R", 4),
        t("Bus 2 L", 4),
        t("Bus 2 R", 4),
        t("Bus 3 L", 4),
        t("Bus 3 R", 4),
        t("Bus 4 L", 4),
        t("Bus 4 R", 4),
        t("Send 1 L", 4),
        t("Send 1 R", 4),
        t("Send 2 L", 4),
        t("Send 2 R", 4),
        t("Send 3 L", 4),
        t("Send 3 R", 4),
        t("In A", 4),
        t("In B", 4),
        t("Click & Preview L", 4),
        t("Click & Preview R", 4),
    ],
    outs: &[t("Assignable L", 4), t("Assignable R", 4)],
};

/// Every box Overwitch's list knows, in its order.
pub const DEVICES: [Device; 15] = [
    DIGITAKT,
    DIGITONE,
    ANALOG_FOUR_MKII,
    ANALOG_RYTM_MKII,
    DIGITONE_KEYS,
    ANALOG_HEAT,
    ANALOG_HEAT_MKII,
    ANALOG_HEAT_FX,
    SYNTAKT,
    DIGITAKT_II,
    DIGITONE_II,
    ANALOG_FOUR_MKI,
    ANALOG_KEYS,
    ANALOG_RYTM_MKI,
    TONVERK,
];

/// The box with this USB product id (vendor 0x1935), supported or not.
pub fn by_pid(pid: u16) -> Option<&'static Device> {
    DEVICES.iter().find(|d| d.pid == pid)
}

/// The box with this product id if Fades can stream it.
pub fn supported(pid: u16) -> Option<&'static Device> {
    by_pid(pid).filter(|d| d.supported())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The Digitone II's values as constants, kept as literals.
    #[test]
    fn the_digitone_ii_entry_equals_the_old_constants() {
        const OLD_IN_CHANNELS: usize = 42;
        const OLD_OUT_CHANNELS: usize = 8;
        const OLD_IN_WIDE_CHANNELS: usize = 14;
        const OLD_IN_FRAME_LEN: usize = 14 * 4 + 28 * 3;
        const OLD_OUT_FRAME_LEN: usize = 8 * 4;
        const OLD_IN_BLOCK_LEN: usize = 32 + 7 * 140;
        const OLD_OUT_BLOCK_LEN: usize = 32 + 7 * 32;
        const OLD_IN_NAMES: [&str; 42] = [
            "Main L", "Main R", "T1 L", "T1 R", "T2 L", "T2 R", "T3 L", "T3 R", "T4 L", "T4 R",
            "T5 L", "T5 R", "T6 L", "T6 R", "T7 L", "T7 R", "T8 L", "T8 R", "T9 L", "T9 R",
            "T10 L", "T10 R", "T11 L", "T11 R", "T12 L", "T12 R", "T13 L", "T13 R", "T14 L",
            "T14 R", "T15 L", "T15 R", "T16 L", "T16 R", "Delay L", "Delay R", "Reverb L",
            "Reverb R", "Chorus L", "Chorus R", "Input L", "Input R",
        ];
        const OLD_OUT_NAMES: [&str; 8] = [
            "Main L in",
            "Main R in",
            "Delay L in",
            "Delay R in",
            "Reverb L in",
            "Reverb R in",
            "Chorus L in",
            "Chorus R in",
        ];
        let d = by_pid(0x0b34).unwrap();
        assert_eq!(*d, DIGITONE_II);
        assert_eq!((d.version, d.supported()), (Version::V2_1, true));
        assert_eq!(
            (d.ins.len(), d.outs.len(), d.wide_ins()),
            (OLD_IN_CHANNELS, OLD_OUT_CHANNELS, OLD_IN_WIDE_CHANNELS)
        );
        assert_eq!(
            (d.in_frame_len(), d.out_frame_len()),
            (OLD_IN_FRAME_LEN, OLD_OUT_FRAME_LEN)
        );
        assert_eq!(
            (d.in_block_len(), d.out_block_len()),
            (OLD_IN_BLOCK_LEN, OLD_OUT_BLOCK_LEN)
        );
        assert_eq!((d.in_block_len(), d.out_block_len()), (1012, 256));
        assert_eq!(d.in_names().collect::<Vec<_>>(), OLD_IN_NAMES);
        assert_eq!(d.out_names().collect::<Vec<_>>(), OLD_OUT_NAMES);
        // the wide channels are the first 14, as the old decoder assumed
        assert!(
            d.ins[..14].iter().all(|t| t.bytes == 4) && d.ins[14..].iter().all(|t| t.bytes == 3)
        );
        assert!(d.outs.iter().all(|t| t.bytes == 4));
    }

    #[test]
    fn the_table_is_overwitchs_list() {
        assert_eq!(DEVICES.len(), 15);
        let mut pids: Vec<u16> = DEVICES.iter().map(|d| d.pid).collect();
        pids.sort_unstable();
        pids.dedup();
        assert_eq!(pids.len(), 15, "one entry per product id");
        let count = |v: Version| DEVICES.iter().filter(|d| d.version == v).count();
        assert_eq!(
            (
                count(Version::V1),
                count(Version::V2),
                count(Version::V2_1),
                count(Version::V3)
            ),
            (3, 9, 2, 1)
        );
        // (pid, ins, outs) per box, as devices.json lists them
        let want: [(u16, usize, usize); 15] = [
            (0x0b2c, 12, 2),
            (0x0b36, 12, 2),
            (0x0b47, 8, 6),
            (0x0b48, 12, 12),
            (0x0b35, 12, 2),
            (0x0b50, 4, 4),
            (0x0b52, 4, 4),
            (0x0b53, 4, 4),
            (0x0b4a, 20, 8),
            (0x0b2b, 42, 8),
            (0x0b34, 42, 8),
            (0x0b4b, 2, 2),
            (0x0b4c, 2, 2),
            (0x0b4d, 2, 2),
            (0x0b2a, 36, 2),
        ];
        let got: Vec<(u16, usize, usize)> = DEVICES
            .iter()
            .map(|d| (d.pid, d.ins.len(), d.outs.len()))
            .collect();
        assert_eq!(got, want);
        for d in &DEVICES {
            let sizes: &[u8] = match d.version {
                Version::V1 => &[2],
                Version::V2 | Version::V3 => &[4],
                Version::V2_1 => &[3, 4],
            };
            assert!(
                d.ins
                    .iter()
                    .chain(d.outs)
                    .all(|t| sizes.contains(&t.bytes) && !t.name.contains("  ")),
                "{}",
                d.name
            );
            assert_eq!(
                d.supported(),
                matches!(d.version, Version::V2 | Version::V2_1),
                "{}",
                d.name
            );
        }
        // the Digitakt II has the Digitone II's sizes
        let sizes = |d: &Device| {
            d.ins
                .iter()
                .chain(d.outs)
                .map(|t| t.bytes)
                .collect::<Vec<_>>()
        };
        assert_eq!(sizes(&DIGITAKT_II), sizes(&DIGITONE_II));
    }

    #[test]
    fn block_lengths_of_version_2_boxes() {
        // 32 + 7 x (tracks x 4)
        assert_eq!(
            (DIGITAKT.in_block_len(), DIGITAKT.out_block_len()),
            (32 + 7 * 48, 32 + 7 * 8)
        );
        assert_eq!(
            (SYNTAKT.in_block_len(), SYNTAKT.out_block_len()),
            (32 + 7 * 80, 32 + 7 * 32)
        );
        assert_eq!(
            (ANALOG_HEAT.in_block_len(), ANALOG_HEAT.out_block_len()),
            (144, 144)
        );
        assert_eq!(by_pid(0x0b2a).map(super::Device::supported), Some(false));
        assert!(
            supported(0x0b2a).is_none()
                && supported(0x0b4b).is_none()
                && supported(0x1234).is_none()
        );
        assert_eq!(supported(0x0b4a), Some(&SYNTAKT));
        assert_eq!(names::<8>(DIGITONE_II.outs)[7], "Chorus R in");
    }
}

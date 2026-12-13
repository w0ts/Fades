//! Small files of every format the tag reader accepts, made by hand, and a
//! library holding one: for the tests of identities and audio hashes.

use std::path::{Path, PathBuf};

use crate::{FileFacts, Library};

/// Minimal files of each format the tag reader accepts, made by hand.
pub mod fixtures {
    pub fn mp3() -> Vec<u8> {
        let mut out = Vec::new();
        for _ in 0..6 {
            let mut frame = vec![0u8; 417];
            frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
            out.extend(frame);
        }
        out
    }

    pub fn wav() -> Vec<u8> {
        let data_len = 8_000u32;
        let mut wav = Vec::new();
        wav.extend_from_slice(b"RIFF");
        wav.extend_from_slice(&(36 + data_len).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt ");
        wav.extend_from_slice(&16u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8_000u32.to_le_bytes());
        wav.extend_from_slice(&8_000u32.to_le_bytes());
        wav.extend_from_slice(&1u16.to_le_bytes());
        wav.extend_from_slice(&8u16.to_le_bytes());
        wav.extend_from_slice(b"data");
        wav.extend_from_slice(&data_len.to_le_bytes());
        wav.resize(wav.len() + data_len as usize, 0);
        wav
    }

    pub fn flac() -> Vec<u8> {
        let mut out = b"fLaC".to_vec();
        out.extend_from_slice(&[0x80, 0, 0, 34]);
        out.extend_from_slice(&4096u16.to_be_bytes());
        out.extend_from_slice(&4096u16.to_be_bytes());
        out.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        let packed: u64 = (0xAC44u64 << 44) | (1u64 << 41) | (15u64 << 36) | 0xAC44;
        out.extend_from_slice(&packed.to_be_bytes());
        out.extend_from_slice(&[0u8; 16]);
        out.extend_from_slice(&[0xff, 0xf8, 0, 0, 0, 0, 0, 0]);
        out
    }

    fn crc(data: &[u8]) -> u32 {
        let mut crc = 0u32;
        for byte in data {
            crc ^= u32::from(*byte) << 24;
            for _ in 0..8 {
                crc = if crc & 0x8000_0000 != 0 {
                    (crc << 1) ^ 0x04c1_1db7
                } else {
                    crc << 1
                };
            }
        }
        crc
    }

    fn page(kind: u8, granule: i64, seq: u32, packet: &[u8]) -> Vec<u8> {
        let mut out = b"OggS".to_vec();
        out.push(0);
        out.push(kind);
        out.extend_from_slice(&granule.to_le_bytes());
        out.extend_from_slice(&7u32.to_le_bytes());
        out.extend_from_slice(&seq.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        let mut table = Vec::new();
        let mut left = packet.len();
        while left >= 255 {
            table.push(255u8);
            left -= 255;
        }
        table.push(left as u8);
        out.push(table.len() as u8);
        out.extend(table);
        out.extend_from_slice(packet);
        let sum = crc(&out);
        out[22..26].copy_from_slice(&sum.to_le_bytes());
        out
    }

    pub fn opus() -> Vec<u8> {
        let mut head = b"OpusHead".to_vec();
        head.extend_from_slice(&[1, 2]);
        head.extend_from_slice(&312u16.to_le_bytes());
        head.extend_from_slice(&48_000u32.to_le_bytes());
        head.extend_from_slice(&0i16.to_le_bytes());
        head.push(0);
        let mut tags = b"OpusTags".to_vec();
        tags.extend_from_slice(&6u32.to_le_bytes());
        tags.extend_from_slice(b"fades!");
        tags.extend_from_slice(&0u32.to_le_bytes());
        let mut out = page(2, 0, 0, &head);
        out.extend(page(0, 0, 1, &tags));
        out.extend(page(4, 48_000, 2, &[0xfc, 0xff, 0xfe]));
        out
    }

    fn atom(name: [u8; 4], payload: &[u8]) -> Vec<u8> {
        let mut out = ((payload.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(&name);
        out.extend_from_slice(payload);
        out
    }

    pub fn m4a() -> Vec<u8> {
        let mut ftyp = b"M4A ".to_vec();
        ftyp.extend_from_slice(&0u32.to_be_bytes());
        ftyp.extend_from_slice(b"M4A mp42isom");
        let mut mvhd = vec![0u8; 100];
        mvhd[12..16].copy_from_slice(&44_100u32.to_be_bytes());
        mvhd[16..20].copy_from_slice(&44_100u32.to_be_bytes());
        mvhd[20..24].copy_from_slice(&0x0001_0000u32.to_be_bytes());
        let mut mdhd = vec![0u8; 24];
        mdhd[12..16].copy_from_slice(&44_100u32.to_be_bytes());
        mdhd[16..20].copy_from_slice(&44_100u32.to_be_bytes());
        let mut hdlr = vec![0u8; 8];
        hdlr.extend_from_slice(b"soun");
        hdlr.extend_from_slice(&[0u8; 13]);
        let esds_body = [
            0x03, 25, 0, 0, 0, 0x04, 17, 0x40, 0x15, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0x05, 2,
            0x12, 0x10, 0x06, 1, 0x02,
        ];
        let mut esds = vec![0u8; 4];
        esds.extend_from_slice(&esds_body);
        let mut mp4a = vec![0u8; 6];
        mp4a.extend_from_slice(&1u16.to_be_bytes());
        mp4a.extend_from_slice(&[0u8; 8]);
        mp4a.extend_from_slice(&2u16.to_be_bytes());
        mp4a.extend_from_slice(&16u16.to_be_bytes());
        mp4a.extend_from_slice(&[0u8; 4]);
        mp4a.extend_from_slice(&(44_100u32 << 16).to_be_bytes());
        mp4a.extend(atom(*b"esds", &esds));
        let mut stsd = vec![0u8; 4];
        stsd.extend_from_slice(&1u32.to_be_bytes());
        stsd.extend(atom(*b"mp4a", &mp4a));
        let stbl = atom(*b"stbl", &atom(*b"stsd", &stsd));
        let minf = atom(*b"minf", &stbl);
        let mut mdia = atom(*b"mdhd", &mdhd);
        mdia.extend(atom(*b"hdlr", &hdlr));
        mdia.extend(minf);
        let trak = atom(*b"trak", &atom(*b"mdia", &mdia));
        let mut moov = atom(*b"mvhd", &mvhd);
        moov.extend(trak);
        let mut out = atom(*b"ftyp", &ftyp);
        out.extend(atom(*b"moov", &moov));
        out.extend(atom(*b"mdat", &[0u8; 64]));
        out
    }
}

pub fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fades-files-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

pub type Make = fn() -> Vec<u8>;

pub const FORMATS: [(&str, Make); 5] = [
    ("Song.mp3", fixtures::mp3),
    ("Song.wav", fixtures::wav),
    ("Song.flac", fixtures::flac),
    ("Song.opus", fixtures::opus),
    ("Song.m4a", fixtures::m4a),
];

/// A library with one track whose file holds `bytes`.
pub fn one(dir: &Path, name: &str, bytes: &[u8]) -> (Library, i64, PathBuf) {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let id = lib
        .add_read_files(vec![(path.clone(), FileFacts::default())])
        .unwrap()[0]
        .unwrap();
    (lib, id, path)
}

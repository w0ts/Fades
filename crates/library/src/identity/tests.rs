use std::path::PathBuf;

use fades_formats::nml::KeyNotation;
use lofty::config::WriteOptions;
use lofty::file::TaggedFileExt as _;
use lofty::picture::{MimeType, Picture, PictureType};
use lofty::tag::{Accessor as _, Tag, TagExt as _, TagType};

use super::*;
use crate::{FileFacts, TextField};

/// Minimal files of each format the tag reader accepts, made by hand.
mod fixtures {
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

fn scratch(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fades-uid-burn-{name}-{}", std::process::id()));
    std::fs::remove_dir_all(&dir).ok();
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

type Make = fn() -> Vec<u8>;

const FORMATS: [(&str, Make); 5] = [
    ("Song.mp3", fixtures::mp3),
    ("Song.wav", fixtures::wav),
    ("Song.flac", fixtures::flac),
    ("Song.opus", fixtures::opus),
    ("Song.m4a", fixtures::m4a),
];

/// A library with one track whose file holds `bytes`.
fn one(dir: &std::path::Path, name: &str, bytes: &[u8]) -> (Library, i64, PathBuf) {
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    let mut lib = Library::open_in_memory().unwrap();
    let id = lib
        .add_read_files(vec![(path.clone(), FileFacts::default())])
        .unwrap()[0]
        .unwrap();
    (lib, id, path)
}

fn burn(lib: &mut Library, id: i64) -> String {
    match lib.burn_uid(id).unwrap() {
        BurnOutcome::Burned(uid) => uid,
        other => panic!("expected a burn, got {other:?}"),
    }
}

#[test]
fn new_identities_are_version_4_uuids_in_32_hex_digits() {
    let (a, b) = (new_uid(), new_uid());
    assert_ne!(a, b);
    for uid in [&a, &b] {
        assert!(is_burned_shape(uid), "{uid}");
        assert_eq!(&uid[12..13], "4", "version");
        assert!(matches!(&uid[16..17], "8" | "9" | "a" | "b"), "variant");
    }
    assert!(!is_burned_shape("ABCDEF0123456789ABCDEF0123456789"));
    assert!(!is_burned_shape("abc"));
}

#[test]
fn the_identity_is_burned_into_every_format_and_read_back() {
    let dir = scratch("formats");
    for (name, make) in FORMATS {
        let (mut lib, id, path) = one(&dir, name, &make());
        let uid = burn(&mut lib, id);
        assert!(is_burned_shape(&uid), "{name}");
        assert_eq!(tag_uid_of(&path).as_deref(), Some(uid.as_str()), "{name}");
        assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(uid.as_str()));
        assert_eq!(lib.track_by_uid(&uid).unwrap(), Some(id));
        assert!(
            lofty::read_from_path(&path).is_ok(),
            "{name} still reads as audio"
        );
        assert!(
            std::fs::read_dir(&dir).unwrap().all(|e| !e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains("burn")),
            "no copy left behind"
        );
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn burning_twice_changes_nothing() {
    let dir = scratch("twice");
    for (name, make) in FORMATS {
        let (mut lib, id, path) = one(&dir, name, &make());
        let uid = burn(&mut lib, id);
        let bytes = std::fs::read(&path).unwrap();
        assert_eq!(lib.burn_uid(id).unwrap(), BurnOutcome::AlreadyHad, "{name}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
        assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(uid.as_str()));
        assert_eq!(lib.tracks_to_burn(0, 10).unwrap(), Vec::<i64>::new());
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_file_that_already_carries_an_identity_gives_it_to_its_track() {
    let dir = scratch("carried");
    let (mut first, id, path) = one(&dir, "Song.flac", &fixtures::flac());
    let uid = burn(&mut first, id);
    // Another library knows the same file.
    let mut other = Library::open_in_memory().unwrap();
    let id = other
        .add_read_files(vec![(path.clone(), FileFacts::default())])
        .unwrap()[0]
        .unwrap();
    assert_eq!(other.track_uid(id).unwrap().as_deref(), Some(uid.as_str()));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn the_modification_time_permissions_and_other_tags_survive() {
    let dir = scratch("kept");
    for (name, make) in FORMATS {
        let path = dir.join(name);
        std::fs::write(&path, make()).unwrap();
        let tag_type = match name.rsplit('.').next().unwrap() {
            "mp3" | "wav" => TagType::Id3v2,
            "flac" | "opus" => TagType::VorbisComments,
            _ => TagType::Mp4Ilst,
        };
        let mut tag = Tag::new(tag_type);
        tag.set_title("Flow With Me".into());
        tag.set_artist("Ann".into());
        tag.push_picture(
            Picture::unchecked(vec![0xff, 0xd8, 0xff, 0xd9])
                .pic_type(PictureType::CoverFront)
                .mime_type(MimeType::Jpeg)
                .build(),
        );
        tag.save_to_path(&path, WriteOptions::default()).unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_hours(960);
        let handle = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        handle.set_modified(old).unwrap();
        drop(handle);
        let before = std::fs::metadata(&path).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib
            .add_read_files(vec![(path.clone(), FileFacts::read(&path))])
            .unwrap()[0]
            .unwrap();
        let uid = burn(&mut lib, id);
        let after = std::fs::metadata(&path).unwrap();
        assert_eq!(
            after.modified().unwrap(),
            before.modified().unwrap(),
            "{name} mtime"
        );
        assert_eq!(after.permissions(), before.permissions(), "{name}");
        let tagged = lofty::read_from_path(&path).unwrap();
        let tag = tagged.primary_tag().unwrap();
        assert_eq!(tag.title().as_deref(), Some("Flow With Me"), "{name}");
        assert_eq!(tag.artist().as_deref(), Some("Ann"), "{name}");
        assert_eq!(tag.picture_count(), 1, "{name} cover");
        assert_eq!(tag_uid_of(&path), Some(uid), "{name}");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn editing_tags_keeps_the_burned_identity() {
    let dir = scratch("edit");
    for (name, make) in FORMATS {
        let (mut lib, id, path) = one(&dir, name, &make());
        let uid = burn(&mut lib, id);
        lib.set_text(id, TextField::Title, "Renamed").unwrap();
        lib.set_text(id, TextField::Artist, "Bob").unwrap();
        lib.set_rating(id, 204).unwrap();
        lib.write_tags(id, KeyNotation::OpenKey).unwrap();
        assert_eq!(
            crate::tags::read(&path).unwrap().title,
            "Renamed",
            "{name}: the edit was written"
        );
        assert_eq!(tag_uid_of(&path).as_deref(), Some(uid.as_str()), "{name}");
        assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(uid.as_str()));
        assert!(lib.uid_still_holds(&uid, &path).unwrap(), "{name}");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn the_old_hash_identity_is_still_found_and_answered() {
    let dir = scratch("alias");
    let (mut lib, id, path) = one(&dir, "Song.flac", &fixtures::flac());
    let old = lib.track_uid(id).unwrap().unwrap();
    assert_eq!(lib.audio_file_of(&old).unwrap(), Some(path.clone()));
    let uid = burn(&mut lib, id);
    assert_ne!(uid, old);
    assert_eq!(lib.track_by_uid(&uid).unwrap(), Some(id));
    assert_eq!(lib.track_by_uid(&old).unwrap(), Some(id), "by the alias");
    assert_eq!(lib.audio_file_of(&old).unwrap(), Some(path.clone()));
    assert_eq!(lib.audio_file_of(&uid).unwrap(), Some(path.clone()));
    // A device that still lists the old identity is told the file changed;
    // the library keeps the burned one.
    assert!(!lib.uid_still_holds(&old, &path).unwrap());
    assert!(lib.uid_still_holds(&uid, &path).unwrap());
    assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(uid.as_str()));
    lib.delete_tracks(&[id]).unwrap();
    assert_eq!(
        lib.track_by_uid(&old).unwrap(),
        None,
        "aliases go with the track"
    );
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_stale_identity_in_the_library_is_replaced_by_the_one_in_the_file() {
    let dir = scratch("stale");
    let (mut lib, id, path) = one(&dir, "Song.mp3", &fixtures::mp3());
    let uid = burn(&mut lib, id);
    lib.conn
        .execute("UPDATE tracks SET uid = 'stale' WHERE id = ?1", [id])
        .unwrap();
    assert!(!lib.uid_still_holds("stale", &path).unwrap());
    assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(uid.as_str()));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_file_that_cannot_be_written_keeps_the_content_hash() {
    let dir = scratch("unsupported");
    let (mut lib, id, path) = one(&dir, "Song.mp3", b"not really audio");
    assert_eq!(lib.burn_uid(id).unwrap(), BurnOutcome::Unsupported);
    assert_eq!(std::fs::read(&path).unwrap(), b"not really audio");
    assert!(
        lib.tracks_to_burn(0, 10).unwrap().is_empty(),
        "not tried again"
    );
    let uid = lib.track_uid(id).unwrap().unwrap();
    assert_eq!(
        uid,
        crate::storage::hash_text(crate::storage::file_hash(&path).unwrap())
    );
    // A track whose file is gone is not an error either.
    let mut away = Library::open_in_memory().unwrap();
    let id = away
        .add_file(std::path::Path::new("/nonexistent/Ann - X.mp3"))
        .unwrap();
    assert_eq!(away.burn_uid(id).unwrap(), BurnOutcome::Unsupported);
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[test]
fn a_read_only_file_is_left_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch("readonly");
    let (mut lib, id, path) = one(&dir, "Song.flac", &fixtures::flac());
    let bytes = std::fs::read(&path).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o444)).unwrap();
    assert_eq!(lib.burn_uid(id).unwrap(), BurnOutcome::Unsupported);
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    std::fs::remove_dir_all(dir).ok();
}

#[cfg(unix)]
#[test]
fn a_failed_write_leaves_the_original_byte_identical_and_no_copy() {
    use std::os::unix::fs::PermissionsExt as _;
    let dir = scratch("atomic");
    let (mut lib, id, path) = one(&dir, "Song.flac", &fixtures::flac());
    let bytes = std::fs::read(&path).unwrap();
    let before = std::fs::metadata(&path).unwrap().modified().unwrap();
    // No room beside the file for the copy.
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
    let outcome = lib.burn_uid(id);
    std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(matches!(outcome.unwrap(), BurnOutcome::Failed(_)));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(
        std::fs::metadata(&path).unwrap().modified().unwrap(),
        before
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no copy left");
    assert_eq!(tag_uid_of(&path), None);
    assert_eq!(
        lib.tracks_to_burn(0, 10).unwrap(),
        [id],
        "a failure is tried again later"
    );
    // And the next try, with room, works.
    assert!(matches!(lib.burn_uid(id).unwrap(), BurnOutcome::Burned(_)));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn the_pass_lists_only_tracks_without_a_burned_identity_in_order() {
    let dir = scratch("pass");
    let mut lib = Library::open_in_memory().unwrap();
    let mut paths = Vec::new();
    for i in 0..4 {
        let file = dir.join(format!("Song {i}.flac"));
        let mut bytes = fixtures::flac();
        bytes.push(i);
        std::fs::write(&file, bytes).unwrap();
        paths.push((file, FileFacts::default()));
    }
    let ids: Vec<i64> = lib
        .add_read_files(paths)
        .unwrap()
        .into_iter()
        .map(Option::unwrap)
        .collect();
    assert_eq!(lib.tracks_to_burn(0, 2).unwrap(), ids[..2]);
    burn(&mut lib, ids[0]);
    assert_eq!(lib.tracks_to_burn(0, 10).unwrap(), ids[1..]);
    assert_eq!(lib.tracks_to_burn(ids[1], 10).unwrap(), ids[2..]);
    std::fs::remove_dir_all(dir).ok();
}

use std::path::Path;

use fades_formats::nml::KeyNotation;
use lofty::TextEncoding;
use lofty::flac::FlacFile;
use lofty::id3::v2::{ExtendedTextFrame, Frame};
use lofty::mp4::{Atom, Mp4File};
use lofty::mpeg::MpegFile;
use lofty::ogg::OpusFile;

use super::*;
use crate::storage::{file_hash, hash_text};
use crate::tags::edit;
use crate::test_files::{FORMATS, fixtures, one, scratch};
use crate::{FileFacts, TextField};

const OLD_UID: &str = "0123456789abcdef0123456789abcdef";

/// Writes `uid` into the file's tags the way earlier versions did.
fn put_uid(path: &Path, uid: &str) {
    let text = |tag: Option<Id3v2Tag>| {
        let mut tag = tag.unwrap_or_default();
        tag.insert(Frame::UserText(ExtendedTextFrame::new(
            TextEncoding::Latin1,
            UID_FIELD,
            uid.to_owned(),
        )));
        tag
    };
    let written = match path.extension().and_then(|e| e.to_str()) {
        Some("mp3") => edit::<MpegFile>(path, |f| {
            let tag = text(f.remove_id3v2());
            f.set_id3v2(tag);
        }),
        Some("wav") => edit::<WavFile>(path, |f| {
            let tag = text(f.remove_id3v2());
            f.set_id3v2(tag);
        }),
        Some("flac") => edit::<FlacFile>(path, |f| {
            let mut tag = f.remove_vorbis_comments().unwrap_or_default();
            tag.insert(UID_FIELD.to_owned(), uid.to_owned());
            f.set_vorbis_comments(tag);
        }),
        Some("opus") => edit::<OpusFile>(path, |f| {
            f.vorbis_comments_mut()
                .insert(UID_FIELD.to_owned(), uid.to_owned());
        }),
        _ => edit::<Mp4File>(path, |f| {
            let mut tag = f.remove_ilst().unwrap_or_default();
            tag.insert(Atom::new(mp4_ident(), AtomData::UTF8(uid.to_owned())));
            f.set_ilst(tag);
        }),
    };
    written.unwrap();
}

#[test]
fn the_shape_of_an_identity_from_a_file() {
    assert!(is_burned_shape(OLD_UID));
    assert!(!is_burned_shape("ABCDEF0123456789ABCDEF0123456789"));
    assert!(!is_burned_shape("abc"));
}

#[test]
fn an_identity_an_earlier_version_wrote_is_read_from_every_format() {
    let dir = scratch("uid-read");
    for (name, make) in FORMATS {
        let path = dir.join(name);
        std::fs::write(&path, make()).unwrap();
        assert_eq!(tag_uid_of(&path), None, "{name}");
        put_uid(&path, OLD_UID);
        let bytes = std::fs::read(&path).unwrap();
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib
            .add_read_files(vec![(path.clone(), FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        assert_eq!(tag_uid_of(&path).as_deref(), Some(OLD_UID), "{name}");
        assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(OLD_UID));
        assert_eq!(lib.track_by_uid(OLD_UID).unwrap(), Some(id));
        assert!(lib.uid_still_holds(OLD_UID, &path).unwrap(), "{name}");
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}: untouched");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_track_s_identity_is_its_audio_hash_and_its_file_is_never_written() {
    let dir = scratch("uid-audio");
    for (name, make) in FORMATS {
        let (mut lib, id, path) = one(&dir, name, &make());
        let bytes = std::fs::read(&path).unwrap();
        let modified = std::fs::metadata(&path).unwrap().modified().unwrap();
        let uid = lib.track_uid(id).unwrap().unwrap();
        assert_eq!(
            uid,
            hash_text(crate::audio_hash::audio_hash(&path).unwrap()),
            "{name}"
        );
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{name}");
        assert_eq!(
            std::fs::metadata(&path).unwrap().modified().unwrap(),
            modified
        );
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn editing_tags_keeps_the_identity() {
    let dir = scratch("uid-edit");
    for (name, make) in FORMATS {
        let (mut lib, id, path) = one(&dir, name, &make());
        let uid = lib.track_uid(id).unwrap().unwrap();
        lib.set_text(id, TextField::Title, "Renamed").unwrap();
        lib.set_text(id, TextField::Artist, "Bob").unwrap();
        lib.set_rating(id, 204).unwrap();
        lib.write_tags(id, KeyNotation::OpenKey).unwrap();
        assert_eq!(
            crate::tags::read(&path).unwrap().title,
            "Renamed",
            "{name}: the edit was written"
        );
        assert!(lib.uid_still_holds(&uid, &path).unwrap(), "{name}");
        assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(uid.as_str()));
        // Another library that finds the edited file gives it the same identity.
        let mut other = Library::open_in_memory().unwrap();
        let theirs = other
            .add_read_files(vec![(path.clone(), FileFacts::default())])
            .unwrap()[0]
            .unwrap();
        assert_eq!(other.track_uid(theirs).unwrap(), Some(uid), "{name}");
    }
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_whole_file_identity_holds_until_the_file_is_written_then_answers_as_an_alias() {
    let dir = scratch("uid-legacy");
    let (mut lib, id, path) = one(&dir, "Song.flac", &fixtures::flac());
    // What an earlier version stored: the hash of every byte.
    let old = hash_text(file_hash(&path).unwrap());
    lib.conn
        .execute(
            "UPDATE tracks SET uid = ?2 WHERE id = ?1",
            rusqlite::params![id, old],
        )
        .unwrap();
    assert!(lib.uid_still_holds(&old, &path).unwrap(), "unchanged file");
    assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(old.as_str()));
    lib.set_text(id, TextField::Title, "Edited").unwrap();
    lib.write_tags(id, KeyNotation::OpenKey).unwrap();
    assert!(!lib.uid_still_holds(&old, &path).unwrap(), "written since");
    let uid = lib.track_uid(id).unwrap().unwrap();
    assert_eq!(
        uid,
        hash_text(crate::audio_hash::audio_hash(&path).unwrap())
    );
    assert_eq!(lib.track_by_uid(&old).unwrap(), Some(id), "by the alias");
    assert_eq!(lib.audio_file_of(&old).unwrap(), Some(path.clone()));
    assert!(!lib.uid_still_holds(&old, &path).unwrap(), "out of date");
    assert!(lib.uid_still_holds(&uid, &path).unwrap());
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
    let dir = scratch("uid-stale");
    let (mut lib, id, path) = one(&dir, "Song.mp3", &fixtures::mp3());
    put_uid(&path, OLD_UID);
    lib.conn
        .execute("UPDATE tracks SET uid = 'stale' WHERE id = ?1", [id])
        .unwrap();
    assert!(!lib.uid_still_holds("stale", &path).unwrap());
    assert_eq!(lib.track_uid(id).unwrap().as_deref(), Some(OLD_UID));
    std::fs::remove_dir_all(dir).ok();
}

#[test]
fn a_file_of_an_unknown_kind_goes_by_the_hash_of_its_bytes() {
    let dir = scratch("uid-unknown");
    let (mut lib, id, path) = one(&dir, "Song.mp3", b"not really audio");
    let uid = lib.track_uid(id).unwrap().unwrap();
    assert_eq!(uid, hash_text(file_hash(&path).unwrap()));
    assert_eq!(std::fs::read(&path).unwrap(), b"not really audio");
    let mut away = Library::open_in_memory().unwrap();
    let id = away
        .add_file(Path::new("/nonexistent/Ann - X.mp3"))
        .unwrap();
    assert_eq!(away.track_uid(id).unwrap(), None);
    std::fs::remove_dir_all(dir).ok();
}

use std::io::{Cursor, Read, Seek};
use std::path::Path;

use fades_formats::nml::{KeyNotation, MusicalKey};
use lofty::config::{ParseOptions, WriteOptions};
use lofty::file::{AudioFile, FileType, TaggedFile, TaggedFileExt};
use lofty::flac::FlacFile;
use lofty::id3::v2::{Frame, FrameId, Id3v2Tag, PopularimeterFrame};
use lofty::iff::aiff::AiffFile;
use lofty::iff::wav::WavFile;
use lofty::mp4::Mp4File;
use lofty::mpeg::MpegFile;
use lofty::ogg::{OpusFile, VorbisFile};
use lofty::probe::Probe;
use lofty::tag::items::Timestamp;
use lofty::tag::{Accessor, ItemKey, MergeTag, SplitTag, Tag, TagType};

use crate::TrackRow;

/// The e-mail field of the rating frame (ID3 `POPM`) the app writes.
pub const RATING_EMAIL: &str = "fades";

/// The same field as written under the app's earlier name: a rating frame
/// with it is the app's own too, replaced by the current one on writing.
pub const EARLIER_RATING_EMAIL: &str = "backspn";

/// What a WAV the app's own recorder wrote says made it. The comment of such
/// a file is its track list, put there for other players.
pub const RECORDER_SOFTWARE: &str = "Fades";

#[derive(Debug, Clone, Default, PartialEq)]
pub struct FileTags {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub genre: String,
    pub label: String,
    pub remixer: String,
    pub producer: String,
    pub comment: String,
    pub catalog_no: String,
    pub release_date: String,
    pub track_number: Option<u32>,
    pub bpm: Option<f64>,
    pub key_text: String,
    pub musical_key: Option<u8>,
    pub rating: u8,
    pub playcount: u32,
    pub bitrate: Option<u32>,
    pub duration_s: Option<f64>,
}

pub fn read(path: &Path) -> Option<FileTags> {
    let Ok(file) = lofty::read_from_path(path) else {
        return read_repaired(path);
    };
    let rating = std::fs::File::open(path)
        .ok()
        .and_then(|mut source| first_popm(&mut source, file.file_type()));
    Some(file_tags(&file, rating))
}

/// A file whose tag lofty refuses, read from a repaired copy of its bytes.
fn read_repaired(path: &Path) -> Option<FileTags> {
    let mut source = Cursor::new(crate::id3_repair::repaired_file(path)?);
    let file = Probe::new(&mut source)
        .guess_file_type()
        .ok()?
        .read()
        .ok()?;
    source.rewind().ok()?;
    let rating = first_popm(&mut source, file.file_type());
    Some(file_tags(&file, rating))
}

fn file_tags(file: &TaggedFile, rating: Option<u8>) -> FileTags {
    let mut tags = file
        .primary_tag()
        .or_else(|| file.first_tag())
        .map_or_default(from_tag);
    if let Some(raw) = rating {
        tags.rating = raw;
    }
    let properties = file.properties();
    tags.bitrate = properties.audio_bitrate().map(|kbps| kbps * 1000);
    tags.duration_s = Some(properties.duration().as_secs_f64()).filter(|d| *d > 0.0);
    tags
}

fn first_popm<R: Read + Seek>(source: &mut R, kind: FileType) -> Option<u8> {
    let options = ParseOptions::new().read_properties(false);
    let tag = match kind {
        FileType::Mpeg => MpegFile::read_from(source, options).ok()?.remove_id3v2(),
        FileType::Wav => WavFile::read_from(source, options).ok()?.remove_id3v2(),
        FileType::Aiff => AiffFile::read_from(source, options).ok()?.remove_id3v2(),
        _ => None,
    }?;
    tag.into_iter().find_map(|frame| match frame {
        Frame::Popularimeter(p) => Some(p.rating),
        _ => None,
    })
}

fn from_tag(tag: &Tag) -> FileTags {
    let text = |key: ItemKey| tag.get_string(key).unwrap_or_default().trim().to_owned();
    let trimmed = |value: Option<std::borrow::Cow<'_, str>>| {
        value.as_deref().unwrap_or_default().trim().to_owned()
    };
    let mut label = text(ItemKey::Label);
    if label.is_empty() {
        label = text(ItemKey::Publisher);
    }
    let key = text(ItemKey::InitialKey);
    let parsed = MusicalKey::parse(&key);
    let popularity = tag.ratings().next();
    let own_recording =
        tag.tag_type() == TagType::RiffInfo && text(ItemKey::EncoderSoftware) == RECORDER_SOFTWARE;
    FileTags {
        title: trimmed(tag.title()),
        artist: trimmed(tag.artist()),
        album: trimmed(tag.album()),
        genre: trimmed(tag.genre()),
        comment: trimmed(tag.comment().filter(|_| !own_recording)),
        label,
        remixer: text(ItemKey::Remixer),
        producer: text(ItemKey::Producer),
        catalog_no: text(ItemKey::CatalogNumber),
        release_date: tag
            .date()
            .map_or_default(|d| release_date(d.year, d.month, d.day)),
        track_number: tag.track(),
        bpm: [ItemKey::Bpm, ItemKey::IntegerBpm]
            .into_iter()
            .find_map(|k| {
                tag.get_string(k)?
                    .trim()
                    .replace(',', ".")
                    .parse::<f64>()
                    .ok()
            })
            .filter(|b| *b > 0.0),
        musical_key: parsed.map(MusicalKey::value),
        key_text: parsed.map_or(key, MusicalKey::open_key),
        rating: popularity
            .as_ref()
            .map_or(0, |p| (p.rating as u8).saturating_mul(51)),
        playcount: popularity.map_or(0, |p| u32::try_from(p.play_counter).unwrap_or(u32::MAX)),
        bitrate: None,
        duration_s: None,
    }
}

#[derive(Debug, thiserror::Error)]
#[error(
    "Could not write the tags of {path}: the file is not taggable, missing or write protected ({reason})"
)]
pub struct WriteError {
    pub path: String,
    pub reason: String,
}

pub fn write(path: &Path, track: &TrackRow, notation: KeyNotation) -> Result<(), WriteError> {
    let fail = |reason: String| WriteError {
        path: path.display().to_string(),
        reason,
    };
    let kind = lofty::probe::Probe::open(path)
        .map_err(|e| fail(e.to_string()))?
        .guess_file_type()
        .map_err(|e| fail(e.to_string()))?
        .file_type()
        .ok_or_else(|| fail("unknown file type".into()))?;
    let id3 = |tag: Option<Id3v2Tag>| id3v2_with(tag.unwrap_or_default(), track, notation);
    let result = match kind {
        FileType::Mpeg => edit::<MpegFile>(path, |f| {
            let tag = id3(f.remove_id3v2());
            f.set_id3v2(tag);
        }),
        FileType::Wav => edit::<WavFile>(path, |f| {
            let tag = id3(f.remove_id3v2());
            f.set_id3v2(tag);
        }),
        FileType::Aiff => edit::<AiffFile>(path, |f| {
            let tag = id3(f.remove_id3v2());
            f.set_id3v2(tag);
        }),
        FileType::Flac => edit::<FlacFile>(path, |f| {
            let tag = merged(
                f.remove_vorbis_comments().unwrap_or_default(),
                track,
                notation,
            );
            f.set_vorbis_comments(tag);
        }),
        FileType::Vorbis => edit::<VorbisFile>(path, |f| {
            let tag = std::mem::take(f.vorbis_comments_mut());
            *f.vorbis_comments_mut() = merged(tag, track, notation);
        }),
        FileType::Opus => edit::<OpusFile>(path, |f| {
            let tag = std::mem::take(f.vorbis_comments_mut());
            *f.vorbis_comments_mut() = merged(tag, track, notation);
        }),
        FileType::Mp4 => edit::<Mp4File>(path, |f| {
            let tag = merged(f.remove_ilst().unwrap_or_default(), track, notation);
            f.set_ilst(tag);
        }),
        other => return Err(fail(format!("tags are not supported for {other:?} files"))),
    };
    result.map_err(fail)
}

/// Padding after a tag is common; a file with more than the default 1 KiB of
/// it cannot be rewritten unless the junk window is wider.
pub(crate) fn parse_options() -> ParseOptions {
    ParseOptions::new().max_junk_bytes(JUNK_WINDOW)
}

const JUNK_WINDOW: usize = 4 * 1024 * 1024;

pub(crate) fn edit<F: AudioFile>(path: &Path, change: impl FnOnce(&mut F)) -> Result<(), String> {
    let mut file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut audio = match F::read_from(&mut file, parse_options()) {
        Ok(audio) => audio,
        Err(error) => repaired::<F>(path).ok_or_else(|| error.to_string())?,
    };
    drop(file);
    change(&mut audio);
    through_copy(path, |copy| {
        audio
            .save_to_path(copy, WriteOptions::new().parse_options(parse_options()))
            .map_err(|e| e.to_string())
    })
}

/// What a file being tagged is called beside it until it takes the file's place.
const TAGGING: &str = ".fades-tagging";

/// Changes the file at `path` through a copy beside it, put in its place once
/// written and on the disk: a crash or a full disk midway leaves the file as
/// it was, never half written. A player reading the file meanwhile goes on
/// with the old one.
fn through_copy(
    path: &Path,
    write: impl FnOnce(&Path) -> Result<(), String>,
) -> Result<(), String> {
    // A link stays one: the file it leads to is replaced.
    let path = &std::fs::canonicalize(path).unwrap_or_else(|_| path.to_owned());
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(TAGGING);
    let copy = path.with_file_name(name);
    match std::fs::copy(path, &copy) {
        Ok(_) => {}
        // A file that may be changed in a folder that may not: in place, as
        // the only way there is.
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            drop(std::fs::remove_file(&copy));
            return write(path);
        }
        Err(e) => {
            drop(std::fs::remove_file(&copy));
            return Err(e.to_string());
        }
    }
    let done = write(&copy).and_then(|()| {
        std::fs::OpenOptions::new()
            .write(true)
            .open(&copy)
            .and_then(|f| f.sync_all())
            .and_then(|()| std::fs::rename(&copy, path))
            .map_err(|e| e.to_string())
    });
    // The new name on the disk too (where a folder can be synced).
    #[cfg(unix)]
    if done.is_ok()
        && let Some(folder) = path.parent()
        && let Err(e) = std::fs::File::open(folder).and_then(|f| f.sync_all())
    {
        log::debug!("tags: the folder of {} not synced: {e}", path.display());
    }
    if done.is_err() {
        drop(std::fs::remove_file(&copy));
    }
    done
}

/// The file as lofty reads it from a repaired copy of its bytes, when its
/// own tag is one lofty refuses and the copy reads.
fn repaired<F: AudioFile>(path: &Path) -> Option<F> {
    let mut copy = Cursor::new(crate::id3_repair::repaired_file(path)?);
    F::read_from(&mut copy, parse_options()).ok()
}

fn merged<T, R>(tag: T, track: &TrackRow, notation: KeyNotation) -> T
where
    T: SplitTag<Remainder = R>,
    R: MergeTag<Merged = T>,
{
    let (rest, mut generic) = tag.split_tag();
    fill(&mut generic, track, notation);
    rest.merge_tag(generic)
}

fn id3v2_with(mut tag: Id3v2Tag, track: &TrackRow, notation: KeyNotation) -> Id3v2Tag {
    let popm = FrameId::Valid(std::borrow::Cow::Borrowed("POPM"));
    let mut counter = 0;
    let others: Vec<Frame<'static>> = tag
        .remove(&popm)
        .filter(|frame| match frame {
            Frame::Popularimeter(p)
                if p.email == RATING_EMAIL || p.email == EARLIER_RATING_EMAIL =>
            {
                counter = p.counter;
                false
            }
            _ => true,
        })
        .collect();
    let mut tag = merged(tag, track, notation);
    tag.insert(Frame::Popularimeter(PopularimeterFrame::new(
        RATING_EMAIL,
        track.rating,
        counter,
    )));
    for frame in others {
        tag.insert(frame);
    }
    tag
}

fn fill(tag: &mut Tag, t: &TrackRow, notation: KeyNotation) {
    let mut text = |key: ItemKey, value: &str| {
        tag.remove_key(key);
        if !value.trim().is_empty() {
            tag.insert_text(key, value.trim().to_owned());
        }
    };
    text(ItemKey::TrackTitle, &t.title);
    text(ItemKey::TrackArtist, &t.artist);
    text(ItemKey::AlbumTitle, &t.album);
    text(ItemKey::Genre, &t.genre);
    text(ItemKey::Label, &t.label);
    text(ItemKey::Remixer, &t.remixer);
    text(ItemKey::Producer, &t.producer);
    text(ItemKey::Comment, &t.comment);
    text(ItemKey::CatalogNumber, &t.catalog_no);
    let key = t
        .musical_key
        .and_then(MusicalKey::from_value)
        .map_or_default(|k| k.name(notation));
    text(ItemKey::InitialKey, &key);
    let bpm = t
        .bpm
        .filter(|b| *b > 0.0)
        .map_or_default(|b| format!("{}", b.round()));
    text(ItemKey::Bpm, "");
    text(ItemKey::IntegerBpm, &bpm);
    tag.remove_key(ItemKey::Year);
    tag.remove_key(ItemKey::RecordingDate);
    if let Some(date) = parse_release_date(&t.release_date) {
        tag.set_date(date);
    }
    match t.track_number.filter(|n| *n > 0) {
        Some(n) => tag.set_track(n),
        None => tag.remove_track(),
    }
}

fn parse_release_date(text: &str) -> Option<Timestamp> {
    let mut parts = text.trim().split(['/', '-']).map(str::parse::<u16>);
    let year = parts.next()?.ok().filter(|y| *y > 0)?;
    let mut part = |max: u16| {
        parts
            .next()
            .and_then(Result::ok)
            .filter(|v| (1..=max).contains(v))
            .and_then(|v| u8::try_from(v).ok())
    };
    let month = part(12);
    let day = month.and_then(|_| part(31));
    Some(Timestamp {
        year,
        month,
        day,
        ..Timestamp::default()
    })
}

fn release_date(year: u16, month: Option<u8>, day: Option<u8>) -> String {
    match (month, day) {
        (Some(m), Some(d)) => format!("{year}/{m}/{d}"),
        (Some(m), None) => format!("{year}/{m}"),
        _ => year.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_take_the_library_form() {
        assert_eq!(release_date(2024, Some(10), Some(4)), "2024/10/4");
        assert_eq!(release_date(2024, Some(3), None), "2024/3");
        assert_eq!(release_date(1999, None, None), "1999");
    }

    #[test]
    fn tags_go_in_through_a_copy_and_a_failed_write_leaves_the_file_as_it_was() {
        let dir = crate::test_files::scratch("tags-through-copy");
        let path = dir.join("Song.wav");
        std::fs::write(&path, crate::test_files::fixtures::wav()).unwrap();
        let before = std::fs::read(&path).unwrap();
        let failed = through_copy(&path, |copy| {
            std::fs::write(copy, b"half").unwrap();
            Err("the disk is full".to_owned())
        });
        assert_eq!(failed.unwrap_err(), "the disk is full");
        assert_eq!(std::fs::read(&path).unwrap(), before, "untouched");
        let track = TrackRow {
            title: "Flow".into(),
            ..TrackRow::default()
        };
        write(&path, &track, KeyNotation::OpenKey).unwrap();
        assert_eq!(read(&path).unwrap().title, "Flow");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().flatten().collect();
        assert_eq!(left.len(), 1, "nothing left beside it");
        drop(std::fs::remove_dir_all(&dir));
    }

    #[test]
    fn unreadable_files_have_no_tags() {
        assert_eq!(read(Path::new("/nonexistent/file.mp3")), None);
    }

    #[test]
    fn reads_the_fields_of_a_tag() {
        let mut tag = Tag::new(lofty::tag::TagType::Id3v2);
        tag.set_title("Flow".into());
        tag.set_artist("Ann".into());
        tag.set_genre("Techno".into());
        tag.insert_text(ItemKey::Publisher, "Label X".into());
        tag.insert_text(ItemKey::Remixer, "Bob".into());
        tag.insert_text(ItemKey::IntegerBpm, "128.5".into());
        tag.insert_text(ItemKey::InitialKey, "8A".into());
        tag.set_track(3);
        let out = from_tag(&tag);
        assert_eq!((out.title.as_str(), out.artist.as_str()), ("Flow", "Ann"));
        assert_eq!(out.label, "Label X", "publisher when there is no label");
        assert_eq!(out.remixer, "Bob");
        assert_eq!(out.bpm, Some(128.5));
        assert_eq!(out.key_text, "1m", "Camelot 8A kept as Open Key");
        assert_eq!(out.musical_key, Some(21), "A minor");
        assert_eq!(out.track_number, Some(3));
    }

    #[test]
    fn the_track_list_in_an_own_recording_is_no_comment() {
        let with_comment = |software: &str| {
            let mut tag = Tag::new(TagType::RiffInfo);
            tag.insert_text(ItemKey::EncoderSoftware, software.into());
            tag.set_comment("0:00 Ann - Flow".into());
            from_tag(&tag).comment
        };
        assert_eq!(with_comment(RECORDER_SOFTWARE), "");
        assert_eq!(with_comment("Another one"), "0:00 Ann - Flow");
    }

    fn synchsafe4(value: usize) -> [u8; 4] {
        [21, 14, 7, 0].map(|shift| u8::try_from((value >> shift) & 0x7f).unwrap())
    }

    fn id3v24_frame(id: [u8; 4], format_flags: u8, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend(synchsafe4(data.len()));
        out.extend([0, format_flags]);
        out.extend(data);
        out
    }

    /// An MP3 whose ID3v2.4 tag has what an old tagger wrote: UTF-16 text
    /// frames flagged as unsynchronised, ended with a single null byte.
    fn old_tagger_mp3() -> Vec<u8> {
        let mut frames = id3v24_frame(*b"TCOP", 0, b"\x002007 XL");
        frames.extend(id3v24_frame(
            *b"TPE1",
            0x02,
            b"\x01\xff\x00\xfeM\x00.\x00I\x00.\x00A\x00.\x00\x00",
        ));
        frames.extend(id3v24_frame(
            *b"TIT2",
            0x02,
            b"\x01\xff\xfeB\x00i\x00r\x00d\x00\x00",
        ));
        let mut bytes = b"ID3\x04\x00\x00".to_vec();
        bytes.extend(synchsafe4(frames.len() + 100));
        bytes.extend(frames);
        bytes.resize(bytes.len() + 100, 0);
        for _ in 0..4 {
            let mut frame = vec![0xff, 0xfb, 0xb0, 0x04];
            frame.resize(626, 0);
            bytes.extend(frame);
        }
        bytes
    }

    fn old_tagger_file(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("fades-{name}-{}.mp3", std::process::id()));
        std::fs::write(&path, old_tagger_mp3()).unwrap();
        path
    }

    #[test]
    fn a_tag_from_an_old_tagger_is_read() {
        let path = old_tagger_file("old-tagger-read");
        let unreadable = lofty::read_from_path(&path).is_err();
        let tags = read(&path);
        std::fs::remove_file(&path).unwrap();
        assert!(unreadable, "lofty alone refuses this tag");
        let tags = tags.unwrap();
        assert_eq!(
            (tags.title.as_str(), tags.artist.as_str()),
            ("Bird", "M.I.A.")
        );
    }

    #[test]
    fn a_tag_from_an_old_tagger_is_written_and_keeps_its_data() {
        let path = old_tagger_file("old-tagger-write");
        let track = TrackRow {
            title: "Bird Flu".into(),
            artist: "M.I.A.".into(),
            ..TrackRow::default()
        };
        let written = write(&path, &track, KeyNotation::OpenKey);
        let direct = lofty::read_from_path(&path).is_ok();
        let tags = read(&path);
        let copyright = lofty::read_from_path(&path).ok().and_then(|f| {
            f.primary_tag()
                .and_then(|t| t.get_string(ItemKey::CopyrightMessage).map(str::to_owned))
        });
        std::fs::remove_file(&path).unwrap();
        written.unwrap();
        assert!(direct, "the written tag reads without any repair");
        let tags = tags.unwrap();
        assert_eq!(tags.title, "Bird Flu");
        assert_eq!(
            copyright.as_deref(),
            Some("2007 XL"),
            "a frame the write did not set is kept"
        );
    }

    /// The audio frames of `old_tagger_mp3`: its last bytes.
    const AUDIO_LEN: usize = 4 * 626;

    #[test]
    fn writing_a_malformed_tag_never_loses_audio() {
        let whole = old_tagger_mp3();
        let audio = &whole[whole.len() - AUDIO_LEN..];
        let mut overrunning_frame = whole.clone();
        overrunning_frame[17] = 0x7f;
        let mut plain_size = whole.clone();
        plain_size[17] = 0x90;
        let mut tag_past_the_audio = whole.clone();
        tag_past_the_audio[8] = 0x7f;
        let mut size_not_synchsafe = whole.clone();
        size_not_synchsafe[9] = 0xff;
        let cases = [
            ("repairable", whole.clone()),
            ("overrunning-frame", overrunning_frame),
            ("plain-size", plain_size),
            ("tag-past-the-audio", tag_past_the_audio),
            ("size-not-synchsafe", size_not_synchsafe),
        ];
        let track = TrackRow {
            title: "Sam".into(),
            ..TrackRow::default()
        };
        for (name, bytes) in cases {
            let path = std::env::temp_dir()
                .join(format!("fades-malformed-{name}-{}.mp3", std::process::id()));
            std::fs::write(&path, &bytes).unwrap();
            let _ = read(&path);
            let written = write(&path, &track, KeyNotation::OpenKey);
            let after = std::fs::read(&path).unwrap();
            std::fs::remove_file(&path).unwrap();
            if written.is_ok() {
                assert!(after.ends_with(audio), "{name}: the audio changed");
            } else {
                assert!(after == bytes, "{name}: refused, yet the file changed");
            }
        }
    }
}

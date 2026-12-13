use std::path::{Path, PathBuf};

use fades_formats::mpeg::LEAD_FIELD;
use lofty::TextEncoding;
use lofty::id3::v2::{ExtendedTextFrame, Frame, Id3v2Tag};
use lofty::mpeg::MpegFile;

use super::*;
use crate::paths;

/// The lead of the MP3s made here: an Info frame, no encoder delay.
const OWN_LEAD_S: f64 = 1152.0 / 44_100.0;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fades-lead-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// Silent MPEG-1 Layer III audio after an Info frame, with an `ID3v2` tag
/// holding `recorded` as the lead field when given.
fn mp3(dir: &Path, name: &str, recorded: Option<&str>) -> PathBuf {
    let mut frame = vec![0u8; 417];
    frame[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
    let mut info = frame.clone();
    info[36..40].copy_from_slice(b"Info");
    let mut bytes = info;
    for _ in 0..40 {
        bytes.extend(&frame);
    }
    let path = dir.join(name);
    std::fs::write(&path, &bytes).unwrap();
    if let Some(text) = recorded {
        crate::tags::edit::<MpegFile>(&path, |f| {
            let mut tag = Id3v2Tag::default();
            tag.insert(Frame::UserText(ExtendedTextFrame::new(
                TextEncoding::Latin1,
                LEAD_FIELD,
                text.to_owned(),
            )));
            f.set_id3v2(tag);
        })
        .unwrap();
    }
    path
}

#[test]
fn an_mp3s_own_lead_counts_unless_it_records_another() {
    let dir = temp_dir("own");
    let plain = mp3(&dir, "a.MP3", None);
    assert!((collection_lead_s(&plain) - OWN_LEAD_S).abs() < 1e-12);
    let replaced = mp3(&dir, "b.mp3", Some("0@44100"));
    assert_eq!(recorded_lead_text(&replaced).as_deref(), Some("0@44100"));
    assert_eq!(collection_lead_s(&replaced), 0.0);
    let longer = mp3(&dir, "c.mp3", Some("2257@44100"));
    assert!((collection_lead_s(&longer) - 2257.0 / 44_100.0).abs() < 1e-12);
    let unreadable = mp3(&dir, "d.mp3", Some("soon"));
    assert!((collection_lead_s(&unreadable) - OWN_LEAD_S).abs() < 1e-12);
    std::fs::copy(&plain, dir.join("a.wav")).unwrap();
    assert_eq!(collection_lead_s(&dir.join("a.wav")), 0.0);
    assert_eq!(collection_lead_s(&dir.join("missing.mp3")), 0.0);
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A collection file with one entry for `file`: its grid at 1 s and a cue
/// at 2 s.
fn collection(dir: &Path, file: &Path) -> PathBuf {
    let at = paths::location_of(file, &paths::startup_volume());
    let text = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="no" ?>"#,
            r#"<NML VERSION="19"><HEAD COMPANY="" PROGRAM=""></HEAD><COLLECTION ENTRIES="1">"#,
            r#"<ENTRY TITLE="T"><LOCATION DIR="{}" FILE="{}" VOLUME="{}"></LOCATION>"#,
            r#"<TEMPO BPM="120.000000" BPM_QUALITY="100.000000"></TEMPO>"#,
            r#"<CUE_V2 NAME="Beat" DISPL_ORDER="0" TYPE="4" START="1000.0" LEN="0" REPEATS="-1" HOTCUE="-1"><GRID BPM="120.000000"></GRID></CUE_V2>"#,
            r#"<CUE_V2 NAME="Drop" DISPL_ORDER="0" TYPE="0" START="2000.0" LEN="0" REPEATS="-1" HOTCUE="0"></CUE_V2>"#,
            r#"</ENTRY></COLLECTION></NML>"#
        ),
        at.dir, at.file, at.volume
    );
    let path = dir.join("collection.nml");
    std::fs::write(&path, text).unwrap();
    path
}

/// The positions of the collection file's one entry.
fn starts(nml: &Path) -> EntryStarts {
    EntryStarts::of(&fades_formats::nml::Nml::from_path(nml).unwrap().entries[0])
}

fn positions(lib: &Library) -> (f64, Vec<f64>) {
    let track = lib.track(1).unwrap().unwrap();
    let cues = lib.cues(1).unwrap().iter().map(|c| c.start_s).collect();
    (track.grid_anchor_s.unwrap(), cues)
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-9
}

#[test]
fn the_import_takes_off_the_lead_the_file_records() {
    let dir = temp_dir("import");
    let file = mp3(&dir, "a.mp3", Some("0@44100"));
    let mut lib = Library::open_in_memory().unwrap();
    lib.import_nml(collection(&dir, &file)).unwrap();
    let (anchor, cues) = positions(&lib);
    assert!(close(anchor, 1.0), "{anchor}");
    assert!(close(cues[0], 1.0) && close(cues[1], 2.0), "{cues:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn imported_positions_move_to_the_earlier_files_lead_once() {
    let dir = temp_dir("shift");
    let file = mp3(&dir, "a.mp3", None);
    let mut lib = Library::open_in_memory().unwrap();
    let nml = collection(&dir, &file);
    lib.import_nml(&nml).unwrap();
    let entry = starts(&nml);
    let (anchor, _) = positions(&lib);
    assert!(close(anchor, 1.0 - OWN_LEAD_S));
    let dry = lib
        .shift_imported_positions(1, &entry, OWN_LEAD_S, 0.0, false)
        .unwrap();
    assert_eq!(
        dry,
        LeadShift {
            moved: 3,
            right: 0,
            kept: 0
        }
    );
    assert!(
        close(positions(&lib).0, 1.0 - OWN_LEAD_S),
        "a dry run writes nothing"
    );
    let done = lib
        .shift_imported_positions(1, &entry, OWN_LEAD_S, 0.0, true)
        .unwrap();
    assert_eq!(done, dry);
    let (anchor, cues) = positions(&lib);
    assert!(close(anchor, 1.0) && close(cues[0], 1.0) && close(cues[1], 2.0));
    let dirty: bool = lib
        .conn
        .query_row("SELECT dirty FROM tracks WHERE id = 1", [], |r| r.get(0))
        .unwrap();
    assert!(dirty);
    let again = lib
        .shift_imported_positions(1, &entry, OWN_LEAD_S, 0.0, true)
        .unwrap();
    assert_eq!(
        again,
        LeadShift {
            moved: 0,
            right: 3,
            kept: 0
        }
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn positions_set_here_stay_where_they_are() {
    let dir = temp_dir("kept");
    let file = mp3(&dir, "a.mp3", None);
    let mut lib = Library::open_in_memory().unwrap();
    let nml = collection(&dir, &file);
    lib.import_nml(&nml).unwrap();
    let entry = starts(&nml);
    lib.conn
        .execute("UPDATE cues SET start_s = 5.0 WHERE kind = 0", [])
        .unwrap();
    let done = lib
        .shift_imported_positions(1, &entry, OWN_LEAD_S, 0.0, true)
        .unwrap();
    assert_eq!(
        done,
        LeadShift {
            moved: 2,
            right: 0,
            kept: 1
        }
    );
    let (_, cues) = positions(&lib);
    assert!(cues.iter().any(|c| close(*c, 5.0)), "{cues:?}");
    assert_eq!(
        lib.shift_imported_positions(99, &entry, OWN_LEAD_S, 0.0, true)
            .unwrap(),
        LeadShift::default()
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

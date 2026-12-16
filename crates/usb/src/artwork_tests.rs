use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use rusqlite::Connection;

use super::*;
use crate::covers::tests::png;
use crate::engine;
use crate::export::{DeviceReport, Options, pdb_path};
use crate::job::{Job, Status, run};
use crate::key_fixture::mp3_with_cover;
use crate::manifest::DB_DIR;
use crate::onelibrary::{DB_NAME, PASSPHRASE};
use crate::pdb::edit::{Editor, TrackFields};
use crate::pdb::read::Database;
use crate::pdb::seed;
use crate::sqlcipher;
use crate::track::DeviceTrack;

const RED: [u8; 3] = [255, 0, 0];
const GREEN: [u8; 3] = [0, 255, 0];
const BLUE: [u8; 3] = [0, 0, 255];

/// A key and a music folder, both temporary.
struct Bench {
    music: tempfile::TempDir,
    key: tempfile::TempDir,
}

impl Bench {
    fn new() -> Self {
        Self {
            music: tempfile::tempdir().expect("music"),
            key: tempfile::tempdir().expect("key"),
        }
    }

    fn dest(&self) -> &Path {
        self.key.path()
    }

    /// A library track `name` whose file holds a cover of one colour, or none.
    fn track(&self, name: &str, cover: Option<[u8; 3]>) -> DeviceTrack {
        let source = self.music.path().join(format!("{name}.mp3"));
        if !source.exists() {
            mp3_with_cover(&source, cover.map(|rgb| png(500, 250, rgb)));
        }
        DeviceTrack {
            source,
            title: name.into(),
            artist: "A".into(),
            sample_rate: 44_100,
            ..DeviceTrack::default()
        }
    }

    /// Exports `tracks` as the page does, without the Engine library.
    fn export(&self, tracks: Vec<DeviceTrack>, merge: bool) -> DeviceReport {
        let job = Job {
            tracks,
            dest: self.dest().to_path_buf(),
            seed: seed::build(),
            playlists: Vec::new(),
            options: Options {
                merge,
                refresh_existing: true,
                reanalyse: false,
                today: "2026-12-15".into(),
            },
            sweep_orphans: !merge,
            cache: None,
            offset_ms: 0.0,
            pace: None,
            drive_analysis: crate::drive_file::Analyses::new(),
            engine: false,
        };
        run(job, &Mutex::new(Status::default()), &AtomicBool::new(false))
            .report
            .expect("report")
    }

    fn exported(&self, tracks: Vec<DeviceTrack>, merge: bool) -> DeviceReport {
        let report = self.export(tracks, merge);
        assert!(report.ok(), "{:?}", report.errors);
        report
    }

    fn pdb(&self) -> Database {
        Database::from_file(&pdb_path(self.dest())).expect("pdb")
    }

    /// The artwork rows of `export.pdb`.
    fn rows(&self) -> Vec<Row> {
        self.pdb()
            .artwork
            .into_iter()
            .map(|a| (a.id, a.name))
            .collect()
    }

    /// The artwork id of the track `title` in `export.pdb`.
    fn id_of(&self, title: &str) -> u32 {
        let db = self.pdb();
        let found = db.tracks.iter().find(|t| t.title() == title);
        found.expect("track").artwork_id
    }

    /// `exportLibrary.db`, read back: its image rows, and each track's image by title.
    fn one_library(&self) -> (Vec<Row>, Vec<(String, Option<u32>)>) {
        let cipher = std::fs::read(self.dest().join(DB_DIR).join(DB_NAME)).expect("db");
        let plain = self.music.path().join("plain.db");
        let bytes = sqlcipher::decrypt_with(&cipher, PASSPHRASE, sqlcipher::KDF_ITERATIONS);
        std::fs::write(&plain, bytes).expect("plain");
        let conn = Connection::open(&plain).expect("open");
        let images = conn
            .prepare("SELECT image_id, path FROM image ORDER BY image_id")
            .expect("prep")
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("query")
            .collect::<rusqlite::Result<_>>()
            .expect("rows");
        let tracks = conn
            .prepare("SELECT title, image_id FROM content ORDER BY title")
            .expect("prep")
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .expect("query")
            .collect::<rusqlite::Result<_>>()
            .expect("rows");
        (images, tracks)
    }

    /// Puts an artwork row of other software's into the key's `export.pdb`.
    fn plant_row(&self, id: u32, path: &str) {
        let pdb = pdb_path(self.dest());
        let mut ed = Editor::new(std::fs::read(&pdb).expect("read")).expect("pdb");
        ed.add_artwork(id, path).expect("row");
        std::fs::write(&pdb, ed.into_bytes()).expect("write");
    }

    /// Puts a file of other software's at `name` in the artwork folder.
    fn plant_file(&self, name: &str) -> PathBuf {
        let path = folder(self.dest()).join(name);
        std::fs::create_dir_all(path.parent().expect("parent")).expect("dir");
        std::fs::write(&path, name).expect("write");
        path
    }
}

fn size(path: &Path) -> (u32, u32) {
    let bytes = std::fs::read(path).expect("picture");
    let picture =
        image::load_from_memory_with_format(&bytes, image::ImageFormat::Jpeg).expect("a JPEG");
    (picture.width(), picture.height())
}

#[test]
fn twenty_numbers_share_a_folder() {
    assert_eq!(device_path(1, PDB), "/PIONEER/Artwork/00001/a1.jpg");
    assert_eq!(
        device_path(19, ONE_LIBRARY_MEDIUM),
        "/PIONEER/Artwork/00001/b19_m.jpg"
    );
    assert_eq!(device_path(20, PDB), "/PIONEER/Artwork/00002/a20.jpg");
    assert_eq!(device_path(2210, PDB), "/PIONEER/Artwork/00111/a2210.jpg");
}

#[test]
fn only_a_path_laid_out_as_ours_gives_a_number_to_act_on() {
    assert_eq!(number_of("/PIONEER/Artwork/00002/a20.jpg"), Some(20));
    for other in [
        "/PIONEER/Artwork/00001/a20.jpg",
        "/PIONEER/Artwork/00001/a01.jpg",
        "/PIONEER/Artwork/00001/b1.jpg",
        "/PIONEER/Artwork/00001/../../../a1.jpg",
        "/Contents/a1.jpg",
        "",
    ] {
        assert_eq!(number_of(other), None, "{other}");
    }
    // A name alone is enough to keep a number from being used or deleted.
    assert_eq!(number_in_name("/elsewhere/B7_m.JPG"), Some(7));
    assert_eq!(number_in_name("/elsewhere/cover.jpg"), None);
}

#[test]
fn covers_reach_both_databases_with_the_engine_tick_off() {
    let b = Bench::new();
    b.exported(
        vec![
            b.track("one", Some(RED)),
            b.track("two", Some(RED)),
            b.track("three", Some(BLUE)),
            b.track("plain", None),
        ],
        false,
    );
    assert!(!b.dest().join(engine::LIBRARY_DIR).exists());
    assert_eq!(
        b.rows(),
        [
            (1, "/PIONEER/Artwork/00001/a1.jpg".to_owned()),
            (2, "/PIONEER/Artwork/00001/a2.jpg".to_owned())
        ]
    );
    let ids = ["one", "two", "three", "plain"].map(|t| b.id_of(t));
    assert_eq!(ids, [1, 1, 2, 0]);
    let (images, tracks) = b.one_library();
    assert_eq!(
        images,
        [
            (1, "/PIONEER/Artwork/00001/b1.jpg".to_owned()),
            (2, "/PIONEER/Artwork/00001/b2.jpg".to_owned())
        ]
    );
    let expected = [
        ("one", Some(1)),
        ("plain", None),
        ("three", Some(2)),
        ("two", Some(1)),
    ];
    assert_eq!(tracks, expected.map(|(t, id)| (t.to_owned(), id)));
    for n in [1, 2] {
        assert_eq!(size(&file(b.dest(), n, PDB)), (80, 80));
        assert_eq!(size(&file(b.dest(), n, ONE_LIBRARY)), (80, 80));
        assert_eq!(size(&file(b.dest(), n, PDB_MEDIUM)), (240, 240));
        assert_eq!(size(&file(b.dest(), n, ONE_LIBRARY_MEDIUM)), (240, 240));
    }
    assert!(!file(b.dest(), 3, PDB).exists());
}

#[test]
fn a_merge_keeps_what_other_software_wrote_and_duplicates_nothing() {
    let b = Bench::new();
    let mut ed = Editor::new(seed::build()).expect("seed");
    ed.add_artwork(7, "/PIONEER/Artwork/00001/a7.jpg")
        .expect("row");
    ed.add_artwork(9, "/PIONEER/Artwork/odd/cover.jpg")
        .expect("row");
    for (name, artwork_id) in [("theirs", 7), ("dangling", 500)] {
        ed.add_track(&TrackFields {
            title: name.into(),
            file_path: format!("/Contents/T/{name}.mp3"),
            artwork_id,
            ..TrackFields::default()
        })
        .expect("track");
    }
    std::fs::create_dir_all(b.dest().join(DB_DIR)).expect("dir");
    std::fs::write(pdb_path(b.dest()), ed.into_bytes()).expect("pdb");
    let a7 = b.plant_file("00001/a7.jpg");
    let stray = b.plant_file("00001/a10.jpg");

    let covered = || vec![b.track("one", Some(RED)), b.track("two", Some(RED))];
    b.exported(covered(), true);
    let rows = b.rows();
    assert_eq!(
        rows,
        [
            (7, "/PIONEER/Artwork/00001/a7.jpg".to_owned()),
            (9, "/PIONEER/Artwork/odd/cover.jpg".to_owned()),
            // 10 is free as a row, but a file has it.
            (11, "/PIONEER/Artwork/00001/a11.jpg".to_owned()),
        ]
    );
    let ids = ["theirs", "dangling", "one", "two"].map(|t| b.id_of(t));
    assert_eq!(ids, [7, 0, 11, 11]);
    assert_eq!(std::fs::read(&a7).expect("a7"), b"00001/a7.jpg");
    assert_eq!(std::fs::read(&stray).expect("a10"), b"00001/a10.jpg");
    let (images, _) = b.one_library();
    let paths: Vec<&str> = images.iter().map(|(_, p)| p.as_str()).collect();
    assert_eq!(
        paths,
        [
            "/PIONEER/Artwork/00001/a7.jpg",
            "/PIONEER/Artwork/odd/cover.jpg",
            "/PIONEER/Artwork/00001/b11.jpg"
        ],
        "a cover without a b file is named by the file it has"
    );

    // Again, with a new track of the same album and one of another.
    let mut more = covered();
    more.push(b.track("three", Some(RED)));
    more.push(b.track("four", Some(GREEN)));
    b.exported(more, true);
    assert_eq!(b.rows()[..3], rows);
    assert_eq!(b.rows().len(), 4);
    let ids = ["one", "three", "four"].map(|t| b.id_of(t));
    assert_eq!(ids, [11, 11, 12]);
}

#[test]
fn adding_to_a_key_from_before_covers_fills_them_in() {
    let b = Bench::new();
    let tracks = || vec![b.track("one", Some(RED)), b.track("two", None)];
    b.exported(tracks(), false);
    // The key as an earlier version left it: the same tracks, no artwork.
    let mut ed = Editor::new(seed::build()).expect("seed");
    for (_, t) in crate::existing::read_existing(&pdb_path(b.dest())).tracks {
        ed.add_track(&TrackFields {
            artwork_id: 0,
            ..t.fields
        })
        .expect("track");
    }
    std::fs::write(pdb_path(b.dest()), ed.into_bytes()).expect("pdb");
    std::fs::remove_dir_all(folder(b.dest())).expect("no artwork");
    assert_eq!((b.id_of("one"), b.rows().len()), (0, 0));

    let report = b.exported(tracks(), true);
    assert_eq!(report.unchanged, 2, "nothing else is written again");
    assert_eq!((b.id_of("one"), b.id_of("two"), b.rows().len()), (1, 0, 1));
    assert!(file(b.dest(), 1, PDB).is_file());
}

#[test]
fn a_replace_removes_only_the_covers_its_dropped_tracks_alone_showed() {
    let b = Bench::new();
    b.exported(
        vec![
            b.track("one", Some(RED)),
            b.track("two", Some(RED)),
            b.track("three", Some(BLUE)),
        ],
        false,
    );
    b.plant_row(50, "/PIONEER/Artwork/00003/a50.jpg");
    let unreferenced = b.plant_file("00003/a50.jpg");
    let stray = b.plant_file("00004/a60.jpg");

    // Two goes but one still shows red; three goes and takes blue with it.
    b.exported(
        vec![b.track("one", Some(RED)), b.track("four", Some(GREEN))],
        false,
    );
    assert_eq!(
        b.rows(),
        [
            (1, "/PIONEER/Artwork/00001/a1.jpg".to_owned()),
            (50, "/PIONEER/Artwork/00003/a50.jpg".to_owned()),
            (51, "/PIONEER/Artwork/00003/a51.jpg".to_owned()),
        ]
    );
    assert_eq!((b.id_of("one"), b.id_of("four")), (1, 51));
    for v in VARIANTS {
        assert!(file(b.dest(), 1, v).is_file());
        assert!(!file(b.dest(), 2, v).exists());
    }
    assert!(unreferenced.is_file() && stray.is_file());
    let ids: Vec<u32> = b.one_library().0.into_iter().map(|(id, _)| id).collect();
    assert_eq!(ids, [1, 50, 51]);
}

#[test]
fn a_cover_file_that_cannot_go_is_said_and_costs_nothing() {
    let b = Bench::new();
    b.exported(
        vec![b.track("one", Some(RED)), b.track("two", Some(BLUE))],
        false,
    );
    let stuck = file(b.dest(), 2, ONE_LIBRARY);
    std::fs::remove_file(&stuck).expect("remove");
    std::fs::create_dir(&stuck).expect("a folder in its place");
    let report = b.export(vec![b.track("one", Some(RED))], false);
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert!(report.errors[0].contains("b2.jpg"), "{:?}", report.errors);
    assert!(report.db_path.is_some() && report.onelibrary_path.is_some());
    assert!(!file(b.dest(), 2, PDB).exists(), "the others went");
}

#[test]
fn a_path_from_a_database_never_leads_a_deletion() {
    let key = tempfile::tempdir().expect("key");
    let secret = key.path().join("PIONEER/a1.jpg");
    std::fs::create_dir_all(folder(key.path()).join("00001")).expect("dir");
    std::fs::write(&secret, b"x").expect("write");
    let shared = file(key.path(), 3, PDB);
    std::fs::write(&shared, b"x").expect("write");
    let artwork = Artwork {
        // Another row names picture 3 its own way.
        rows: vec![(8, "/PIONEER/Artwork/00001/b3_m.jpg".into())],
        dropped: vec![
            (1, "/PIONEER/Artwork/00001/../../a1.jpg".into()),
            (3, device_path(3, PDB)),
        ],
        ..Artwork::default()
    };
    assert_eq!(artwork.remove_files(key.path()), Vec::<String>::new());
    assert!(secret.is_file() && shared.is_file());
}

/// A key whose artwork folder cannot be made.
#[test]
fn covers_that_cannot_be_written_never_cost_the_export() {
    let b = Bench::new();
    std::fs::create_dir_all(b.dest().join(PIONEER_DIR)).expect("dir");
    std::fs::write(folder(b.dest()), b"a file").expect("in the way");
    let report = b.export(
        vec![b.track("one", Some(RED)), b.track("two", Some(BLUE))],
        false,
    );
    assert_eq!(report.errors.len(), 1, "{:?}", report.errors);
    assert_eq!((report.on_key, b.id_of("one"), b.rows().len()), (2, 0, 0));
}

//! The website's main picture (`docs/screenshot.png`), drawn without a window
//! from the invented music of `scripts/shots/synthetic_library.py`:
//!
//! ```sh
//! python3 scripts/shots/synthetic_library.py /tmp/shots --jobs 4
//! FADES_FRONT_PAGE_MUSIC=/tmp/shots/music FADES_SECTION_SHOTS=/tmp/shots \
//!   cargo test --release -p fades-app --lib front_page -- --ignored
//! ```

use std::path::{Path, PathBuf};

use eframe::egui;
use fades_engine::{Command, DeckCommand, SyncCommand};

use super::Harness;
use super::layout::themed;
use super::section_lanes::picture;
use crate::background_jobs::JobKind;
use crate::browser::TreeNode;
use crate::columns::ColumnLayout;
use crate::deck_view::{BigView, StemPlace, WaveAbove};

/// The tracks on decks A and B, and where each one plays, in seconds.
const DECKS: [(&str, f64); 2] = [("Night Signals", 209.8), ("Violet Static", 60.0)];
/// The lists in the sidebar, each with every n-th track.
const LISTS: [(&str, usize); 4] = [("Warm up", 2), ("Peak", 3), ("After hours", 4), ("New", 5)];
/// A star, in the rating the library keeps.
const STAR: u8 = 51;
const COLUMNS: &str = r#"{
    "order": ["Number", "Cover", "Artist", "Title", "Album", "Key", "Bpm", "Rating", "Genre",
              "Label", "Preview"],
    "hidden": ["Producer", "CatalogNo", "ReleaseDate", "Plays", "LastPlayed", "Modified", "Mix",
               "Comment2", "Locked", "Time", "TrackNo", "Analyzed", "Loudness", "Stems", "Bitrate",
               "FileSize", "FileName", "Comment", "Remixer", "Color", "KeyMatch", "BpmMatch",
               "ImportDate", "Location", "PlaylistComment"],
    "widths": {"Artist": 130, "Title": 150, "Album": 150, "Genre": 92, "Label": 110, "Preview": 250}
}"#;

fn folder(name: &str) -> PathBuf {
    fades_formats::env::var_os(name)
        .unwrap_or_else(|| panic!("{name}=<folder>"))
        .into()
}

/// The app's fonts, with the symbols it takes from the system's fonts.
fn fonts(ctx: &egui::Context) {
    let mut fonts = crate::theme::fonts();
    for file in ["NotoSansSymbols2-Regular.ttf", "NotoEmoji.ttf"] {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("fonts")
            .join(file);
        let data = egui::FontData::from_owned(std::fs::read(path).unwrap());
        fonts.font_data.insert(file.into(), data.into());
        for family in fonts.families.values_mut() {
            family.push(file.into());
        }
    }
    ctx.set_fonts(fonts);
}

/// Gives track `id` stems that add up to it, a quarter each: the picture shows
/// their controls, not their sound.
fn stems(h: &mut Harness, id: i64, file: &Path) {
    let track = fades_decode::decode_file(file).unwrap();
    let quarter: Vec<f32> = track.samples().iter().map(|v| v / 4.0).collect();
    let made = fades_encode::encode(
        track.sample_rate(),
        [quarter.as_slice(); 4],
        &fades_separate::separation(),
        &mut |_| {},
    );
    let hash = fades_library::storage::track_hash(None, file).unwrap();
    let place = fades_library::storage::own_stem_file(&h.dir.join("Stems"), hash);
    std::fs::create_dir_all(place.parent().unwrap()).unwrap();
    std::fs::write(&place, made.unwrap().to_bytes().unwrap()).unwrap();
    let lib = h.app.browser.library().unwrap();
    lib.set_stem_hash(id, Some(hash)).unwrap();
    // All of it: the list remembers which tracks had no stems.
    h.app.browser.files_moved();
}

fn look(h: &mut Harness) {
    fonts(&h.ctx);
    h.screen = egui::vec2(1500.0, 900.0);
    h.ctx.set_pixels_per_point(2.0);
    h.textures = Some(crate::test_pictures::Textures::default());
    let s = &mut h.app.settings;
    s.deck_count = 2;
    s.show_fx = false;
    s.show_crossfader = false;
    s.deck_tint = true;
    s.deck_tint_cover = true;
    s.fill_hotcues = true;
    s.stems_default_load = crate::stems::DefaultLoad::Stems;
    s.match_cards = Some(false);
    s.strip_zoom_s = 7.0;
    s.hidden_tree_nodes = vec![TreeNode::Music, TreeNode::Folders];
    h.app.browser.set_left_width(160.0);
    h.app.browser.decline_stem_model();
    h.app
        .browser
        .set_columns(&serde_json::from_str::<ColumnLayout>(COLUMNS).unwrap());
    for deck in &mut h.app.decks[..2] {
        let parts = deck.parts().with_big_view(BigView::Waveform);
        let parts = parts
            .with_position(WaveAbove::Big)
            .with_paired_lanes(true)
            .with_stem_place(StemPlace::InDeck);
        deck.set_parts(parts);
    }
}

/// Whether nothing the picture shows is still being worked out.
fn idle(app: &crate::App) -> bool {
    let waits = [JobKind::Analysis, JobKind::Rescan, JobKind::Sections];
    let jobs = app.browser.background_jobs();
    jobs.iter().all(|j| !waits.contains(&j.kind))
}

/// The music in the library, analysed, rated and in a few lists.
fn library(h: &mut Harness) -> Vec<(i64, PathBuf)> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder("FADES_FRONT_PAGE_MUSIC"))
        .unwrap()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "mp3"))
        .collect();
    files.sort();
    // Work in the background starts once the browser has been drawn.
    h.frame();
    let ids = h.app.browser.add_files(&files);
    h.app.browser.rescan_tracks(&ids);
    h.app.browser.reanalyse_replaced(&ids);
    h.frame();
    h.until("the music is analysed", idle);
    h.app.browser.look_for_sections(&ids);
    h.frame();
    h.until("the sections are found", idle);
    h.app
        .browser
        .with_lib_value(|lib| {
            for (n, &id) in ids.iter().enumerate() {
                lib.set_rating(id, STAR * [4, 3, 5, 3, 4][n % 5])?;
            }
            for (name, every) in LISTS {
                let list = lib.create_playlist_named(None, name)?;
                let tracks: Vec<i64> = ids.iter().copied().step_by(every).collect();
                lib.add_to_playlist(list, &tracks)?;
            }
            Ok(())
        })
        .unwrap();
    h.app.browser.refresh();
    ids.into_iter().zip(files).collect()
}

#[test]
#[ignore = "writes the website's picture; set FADES_FRONT_PAGE_MUSIC and FADES_SECTION_SHOTS"]
fn the_front_page_picture() {
    let out = folder("FADES_SECTION_SHOTS");
    let mut h = themed("front-page");
    look(&mut h);
    let ids = library(&mut h);
    for (deck, (title, _)) in DECKS.into_iter().enumerate() {
        let (id, file) = ids
            .iter()
            .find(|(_, file)| file.to_string_lossy().contains(title))
            .unwrap_or_else(|| panic!("no track {title}"));
        stems(&mut h, *id, file);
        h.app.load_from_library(deck, *id);
    }
    h.until_engine("both decks have their track and its grid", |s| {
        s.decks[..2].iter().all(|d| d.loaded && d.grid.is_some())
    });
    h.until("the decks have their stems", |app| {
        app.decks[..2]
            .iter()
            .all(crate::deck_view::DeckView::lanes_ready)
    });
    for (deck, (_, seconds)) in DECKS.into_iter().enumerate() {
        let seek = DeckCommand::Seek { seconds };
        h.app.outbox.push(Command::Deck(deck, seek));
        h.app
            .outbox
            .push(Command::Deck(deck, DeckCommand::TogglePlay));
    }
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetMaster(Some(0))));
    h.app
        .outbox
        .push(Command::Sync(SyncCommand::SetSync(1, true)));
    h.app.flush();
    h.app.browser.open_matching();
    h.app.browser.suggestions.matching.pick(0);
    for _ in 0..400 {
        h.frame();
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    // The decks ask for sections and measures again: no job in the picture.
    for job in h.app.browser.background_jobs() {
        h.app.browser.stop_job(job.kind);
    }
    h.until("nothing is being worked out", |app| {
        app.browser.background_jobs().is_empty()
    });
    h.frame();
    picture(&mut h).save(out.join("front-page.png")).unwrap();
}

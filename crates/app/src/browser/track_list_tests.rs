//! The track list page with the browser: the ways to it from the Sets page
//! and from the recordings, what it shows, and where a click on it leads.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, Event, OutputCommand, PointerButton, Pos2, Rect, vec2};

use super::list_ui_tests::{browser, button, click_text, context, frame};
use super::table::Pending;
use super::{Browser, SetListing, Source};
use crate::track_list::{ListedTrack, TrackList, file};

struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let name = format!("fades-track-page-{name}-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn file(&self, name: &str) -> PathBuf {
        let path = self.0.join(name);
        std::fs::write(&path, b"").unwrap();
        path
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn texts(b: &mut Browser, ctx: &egui::Context) -> Vec<String> {
    let drawn = frame(b, ctx, Vec::new()).into_iter();
    drawn.map(|(t, _)| t).collect()
}

/// The texts once the list is read (a thread reads it).
fn read(b: &mut Browser, ctx: &egui::Context) -> Vec<String> {
    let start = Instant::now();
    loop {
        let drawn = texts(b, ctx);
        if !drawn.iter().any(|t| t == "Reading the track list…") {
            // A table's first frame only measures it.
            return texts(b, ctx);
        }
        assert!(start.elapsed() < Duration::from_secs(60), "never read");
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn assert_shown(drawn: &[String], wanted: &[&str]) {
    for text in wanted {
        assert!(drawn.iter().any(|t| t == text), "no {text} in {drawn:?}");
    }
}

/// Two recordings, the first with a list of two tracks: Ann's, which the
/// library holds, and one it does not.
fn with_recordings(dir: &Dir) -> Browser {
    let mut b = browser();
    let ann = b.lib.as_ref().unwrap().tracks().unwrap()[0].id;
    assert!(b.library().unwrap().set_track_uid(ann, "ann-a").unwrap());
    let files = [dir.file("Mix one.wav"), dir.file("Mix two.wav")];
    let track = |uid: &str, title: &str, deck, in_s, out_s| ListedTrack {
        uid: Some(uid.into()),
        artist: "Ann".into(),
        title: title.into(),
        deck,
        in_s,
        out_s,
        ..ListedTrack::default()
    };
    let list = TrackList {
        length_s: 3_800.0,
        tracks: vec![
            track("ann-a", "Opener", 0, 0.0, 245.0),
            track("away", "Closer", 1, 200.0, 3_800.0),
        ],
    };
    file::write(&files[0], &list, false).unwrap();
    b.add_recordings(&files);
    b.show(Source::Recordings);
    b.recompute();
    b
}

#[test]
fn the_bar_over_the_recordings_opens_a_track_list() {
    let (dir, ctx) = (Dir::new("bar"), context());
    let mut b = with_recordings(&dir);
    texts(&mut b, &ctx);
    click_text(&mut b, &ctx, "Track list");
    let drawn = read(&mut b, &ctx);
    assert_shown(
        &drawn,
        &[
            "Track List",
            "Opener",
            "Closer",
            "0:00",
            "4:05",
            "3:20",
            "1:03:20",
            "1:00:00",
            "Back",
        ],
    );
    assert_shown(&drawn, &["Mix one · 1:03:20 · 2 tracks"]);
    click_text(&mut b, &ctx, "Back");
    let drawn = texts(&mut b, &ctx);
    assert_shown(&drawn, &["Mix one", "Mix two"]);
    assert!(b.track_list.is_none());
}

#[test]
fn a_recording_without_a_list_says_so() {
    let (dir, ctx) = (Dir::new("none"), context());
    let mut b = with_recordings(&dir);
    let second = b.view[1];
    b.apply(Pending::TrackList(second));
    let drawn = read(&mut b, &ctx);
    assert_shown(&drawn, &["No track list was saved with this recording"]);
    std::fs::write(dir.0.join("Mix two.ftracks"), "{").unwrap();
    b.apply(Pending::TrackList(second));
    let drawn = read(&mut b, &ctx);
    let failed = |t: &String| t.starts_with("Cannot read the track list:");
    assert!(drawn.iter().any(failed), "{drawn:?}");
    b.show(Source::Collection);
    assert!(b.track_list.is_none(), "another list closes it");
}

#[test]
fn a_click_shows_the_track_in_the_library_when_it_is_there() {
    let (dir, ctx) = (Dir::new("click"), context());
    let mut b = with_recordings(&dir);
    let first = b.view[0];
    b.apply(Pending::TrackList(first));
    read(&mut b, &ctx);
    click_text(&mut b, &ctx, "Closer");
    assert!(b.track_list.is_some(), "not in the library: the list stays");
    click_text(&mut b, &ctx, "Opener");
    assert!(b.track_list.is_none());
    assert_eq!(b.source, Source::Collection);
    let ann = b.library().unwrap().track_by_uid("ann-a").unwrap();
    assert!(ann.is_some());
    assert_eq!(b.selected(), ann);
}

#[test]
fn a_deleted_recording_takes_its_list_along() {
    let (dir, ctx) = (Dir::new("delete"), context());
    let mut b = with_recordings(&dir);
    texts(&mut b, &ctx);
    b.selection.select_all(2);
    let own = crate::trash::Own::new(dir.0.join(".trash"));
    b.set_trash(crate::trash::Trash::Own(own));
    b.delete_recordings();
    b.wait_for_deletion();
    let left = std::fs::read_dir(&dir.0).unwrap().count();
    assert_eq!(
        left, 1,
        "only the trash: the recordings and the list are in it"
    );
}

#[test]
fn copy_puts_the_list_on_the_clipboard() {
    let (dir, ctx) = (Dir::new("copy"), context());
    let mut b = with_recordings(&dir);
    let first = b.view[0];
    b.apply(Pending::TrackList(first));
    read(&mut b, &ctx);
    let at = frame(&mut b, &ctx, Vec::new())
        .into_iter()
        .find(|(t, _)| t == "Copy")
        .expect("a Copy button")
        .1
        .center();
    frame(&mut b, &ctx, vec![Event::PointerMoved(at)]);
    frame(&mut b, &ctx, vec![button(at, PointerButton::Primary, true)]);
    let input = egui::RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1800.0, 700.0))),
        events: vec![button(at, PointerButton::Primary, false)],
        ..Default::default()
    };
    let mut output = ctx.run_ui(input, |ui| {
        b.ui(ui, (2, [false; 4]), None);
    });
    output.textures_delta.clear();
    let copied = output.platform_output.commands.iter();
    let copied: Vec<&str> = copied
        .filter_map(|c| match c {
            OutputCommand::CopyText(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(copied, ["0:00 Ann - Opener\n3:20 Ann - Closer"]);
}

#[test]
fn a_sets_button_shows_its_tracks_without_playing_it() {
    let ctx = context();
    let mut b = browser();
    let path = Path::new("/s/Friday.fset");
    b.set_performance_sets(vec![SetListing {
        path: path.to_path_buf(),
        title: "Friday".into(),
        length_s: 125.0,
        tracks: 4,
        missing: 0,
    }]);
    b.open_sets_page();
    texts(&mut b, &ctx);
    click_text(&mut b, &ctx, "Track list");
    assert!(b.track_list.is_some());
    // No such file here: the page says why it has nothing to show.
    let drawn = read(&mut b, &ctx);
    assert_shown(&drawn, &["Track List", "Friday"]);
    let failed = |t: &String| t.starts_with("Cannot read the track list:");
    assert!(drawn.iter().any(failed), "{drawn:?}");
    click_text(&mut b, &ctx, "Back");
    assert_shown(&texts(&mut b, &ctx), &["Open", "Delete"]);
    b.open_set_tracks(path.to_path_buf(), "Friday".into());
    b.open_sets_page();
    assert!(b.track_list.is_none(), "Sets shows the sets");
}

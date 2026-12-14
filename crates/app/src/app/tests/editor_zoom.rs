//! The Track Editor's zoom through the whole app: zoomed all the way out
//! it shows the whole track and no more, and its overview carries the
//! sections' strip.

use eframe::egui::{self, Pos2};
use fades_analysis::section_map::PartKind;
use fades_library::automatic_cues::{AutomaticCue, AutomaticCues};

use super::cues::{frame_with, texts};
use super::section_lanes::{cut, picture};
use super::track_editor::open_in_editor;
use super::{Harness, RATE, write_wav};

/// The test track: three minutes at 120 BPM, a section every 32 s.
const SECONDS: usize = 180;
const SECTIONS: [(f64, PartKind); 5] = [
    (0.0, PartKind::Intro),
    (32.0, PartKind::Build),
    (64.0, PartKind::Drop),
    (128.0, PartKind::Break),
    (160.0, PartKind::Outro),
];

/// A three-minute track with a click on every beat of a 120 BPM grid from
/// 0 s, louder on each bar, and a map of sections. Not loaded.
fn long_track(h: &mut Harness) -> i64 {
    let frames = RATE as usize * SECONDS;
    let beat = RATE as usize / 2;
    let mut samples = vec![0i16; 2 * frames];
    for (n, frame) in samples.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let since = n % beat;
        let loud = if (n / beat).is_multiple_of(4) {
            12_000.0
        } else {
            6_000.0
        };
        let decay = (-(since as f32) / 2_000.0).exp();
        let tone = (since as f32 * 0.05).sin();
        let v = (loud * decay * tone) as i16;
        *frame = [v, v];
    }
    let path = write_wav(&h.dir, "long", &samples);
    let id = h.app.browser.add_files(&[path])[0];
    let lib = h.app.browser.library().unwrap();
    let grid = fades_library::AnalysisUpdate {
        bpm: Some(120.0),
        grid_anchor_s: Some(0.0),
        ..fades_library::AnalysisUpdate::default()
    };
    lib.save_analysis(id, &grid).unwrap();
    let cues = SECTIONS
        .iter()
        .map(|&(start_s, kind)| AutomaticCue {
            start_s,
            kind: crate::track_sections::SECTION.into(),
            name: Some(kind.key().into()),
            strength: 0.0,
        })
        .collect();
    let found = AutomaticCues {
        grid: Some((120.0, 0.0)),
        map: None,
        cues,
    };
    lib.save_automatic_cues(id, &found).unwrap();
    h.app.browser.refresh_track(id);
    id
}

/// A pinch over the editor's big waveform: `zoom` below 1 zooms out.
fn pinch(h: &mut Harness, zoom: f32) {
    let wave = h
        .app
        .editor
        .look_drawn
        .0
        .expect("the big waveform is drawn");
    let at: Pos2 = wave.center();
    frame_with(
        h,
        vec![egui::Event::PointerMoved(at), egui::Event::Zoom(zoom)],
    );
    frame_with(h, Vec::new());
}

/// The editor's page as drawn by the next frame.
fn editor_picture(h: &mut Harness) -> image::RgbaImage {
    let place = h.app.browser.editor_place().expect("the page is drawn");
    let whole = picture(h);
    cut(&whole, place, h.ctx.pixels_per_point())
}

/// The long track open in the editor, its sound and its map there.
fn open_long_track(h: &mut Harness) {
    let id = long_track(h);
    open_in_editor(h, id);
    h.until("the editor has the track's sound and map", |app| {
        app.editor.view.has_audio() && app.editor.view.section_starts().len() == SECTIONS.len()
    });
    for _ in 0..10 {
        h.frame();
    }
}

#[test]
fn zoomed_all_the_way_out_the_editor_shows_the_whole_track_and_its_sections_twice() {
    let mut h = Harness::new("editor-zoom-out");
    open_long_track(&mut h);
    for _ in 0..4 {
        pinch(&mut h, 0.01);
    }
    let (from, to) = h.app.editor.window();
    let whole = (0.0, SECONDS as f64);
    assert!(
        (from - whole.0).abs() < 1e-6 && (to - whole.1).abs() < 1e-3,
        "the whole track and no more: {from} {to}"
    );
    // On the section lane and on the strip under the overview.
    let drops: Vec<f32> = texts(&frame_with(&mut h, Vec::new()))
        .into_iter()
        .filter(|(text, _)| text == "Drop")
        .map(|(_, rect)| rect.top())
        .collect();
    assert!(
        drops.len() >= 2 && drops.iter().any(|&y| (y - drops[0]).abs() > 1.0),
        "Drop on two strips: {drops:?}"
    );
}

#[test]
#[ignore = "writes pictures; set FADES_SECTION_SHOTS=<dir>"]
fn pictures_of_the_editor_zoomed() {
    let dir = std::path::PathBuf::from(
        fades_formats::env::var_os("FADES_SECTION_SHOTS").expect("FADES_SECTION_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    let mut h = Harness::new("editor-zoom-pictures");
    h.textures = Some(crate::test_pictures::Textures::default());
    h.ctx.set_pixels_per_point(2.0);
    open_long_track(&mut h);
    // The waveform's outline is worked out on other threads: time for it.
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(3) {
        h.frame();
    }
    // From the 16 s a track opens with, out four times: about a minute.
    pinch(&mut h, 0.25);
    editor_picture(&mut h)
        .save(dir.join("editor-middle-zoom.png"))
        .unwrap();
    for _ in 0..4 {
        pinch(&mut h, 0.01);
    }
    editor_picture(&mut h)
        .save(dir.join("editor-zoomed-out.png"))
        .unwrap();
}

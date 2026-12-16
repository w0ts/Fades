//! The running tasks on an iPad and an iPhone: one line under the GPU load
//! in the column of buttons, which opens a popup that closes again.

use std::path::PathBuf;

use super::super::section_lanes::picture;
use super::column_buttons::ipad;
use super::{Harness, frame_with_texts, phone, settle, tap};
use crate::background_jobs::JobKind;

/// The analysis and the measures of two tracks, held.
fn with_tasks(h: &mut Harness) {
    let ids = h.tracks(&["One", "Two"]);
    let browser = &mut h.app.browser;
    browser.hold_background(true);
    browser.reanalyse_replaced(&ids);
    settle(h);
}

fn place(h: &mut Harness, start: &str) -> Option<eframe::egui::Rect> {
    frame_with_texts(h)
        .into_iter()
        .find(|(t, _)| t.starts_with(start))
        .map(|(_, r)| r)
}

#[test]
fn the_tasks_stand_under_the_gpu_load_and_open_a_popup_that_closes() {
    for mut h in [ipad("jobs-ipad"), phone("jobs-phone")] {
        settle(&mut h);
        assert!(place(&mut h, "Tasks").is_none(), "nothing runs");
        with_tasks(&mut h);
        let gpu = place(&mut h, "GPU").expect("the GPU load");
        let tasks = place(&mut h, "Tasks").expect("the tasks' line");
        assert!(tasks.top() > gpu.bottom(), "{tasks:?} under {gpu:?}");
        assert!((tasks.left() - gpu.left()).abs() < 1.0, "in the column");
        assert!(tasks.bottom() < h.screen.y, "on the screen");
        assert!(
            place(&mut h, "Analysing").is_none(),
            "no box over the decks any more"
        );
        tap(&mut h, "Tasks");
        settle(&mut h);
        assert!(place(&mut h, "Analysing 0/2").is_some(), "each task");
        assert!(place(&mut h, "Measuring for matching 0/2").is_some());
        tap(&mut h, "Close");
        settle(&mut h);
        assert!(place(&mut h, "Analysing").is_none(), "closed");
        assert!(place(&mut h, "Tasks").is_some(), "they still run");
    }
}

#[test]
fn a_task_stops_from_the_popup_which_stays_until_it_is_closed() {
    let mut h = ipad("jobs-stop-popup");
    with_tasks(&mut h);
    tap(&mut h, "Tasks");
    settle(&mut h);
    for _ in 0..8 {
        if place(&mut h, "Stop").is_none() {
            break;
        }
        tap(&mut h, "Stop");
        settle(&mut h);
    }
    let left = h.app.browser.background_jobs();
    for kind in [JobKind::Analysis, JobKind::Measures] {
        assert!(left.iter().all(|j| j.kind != kind), "{kind:?} stopped");
    }
    assert!(place(&mut h, "Close").is_some(), "the popup stays");
    tap(&mut h, "Close");
    settle(&mut h);
    assert!(place(&mut h, "Close").is_none());
}

#[test]
#[ignore = "writes pictures; set FADES_HUB_SHOTS=<dir>"]
fn pictures_of_the_tasks() {
    let dir = PathBuf::from(
        fades_formats::env::var_os("FADES_HUB_SHOTS").expect("FADES_HUB_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).unwrap();
    for (name, make) in [
        ("tasks-ipad", ipad as fn(&str) -> Harness),
        ("tasks-iphone", phone),
    ] {
        let mut h = make(name);
        h.textures = Some(crate::test_pictures::Textures::default());
        h.app.settings.hub_main = true;
        with_tasks(&mut h);
        picture(&mut h)
            .save(dir.join(format!("{name}.png")))
            .unwrap();
        tap(&mut h, "Tasks");
        settle(&mut h);
        picture(&mut h)
            .save(dir.join(format!("{name}-popup.png")))
            .unwrap();
    }
}

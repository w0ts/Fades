//! A recording's track list on the phones: reached by a button over the
//! recordings, all of it on the screen.

use super::{PHONES, button, phone_of, tap};
use crate::app::tests::silent_wav;
use crate::browser::SetListing;
use crate::hub::Slide;
use crate::track_list::{ListedTrack, TrackList, file};

#[test]
fn a_phone_reaches_a_recordings_track_list_and_shows_it_whole() {
    for (w, high) in PHONES {
        let mut h = phone_of("phone-track-list", eframe::egui::vec2(w, high));
        let recording = silent_wav(&h.dir, "Mix");
        let track = |title: &str, deck, in_s, out_s| ListedTrack {
            title: title.into(),
            artist: "Ann".into(),
            deck,
            in_s,
            out_s,
            ..ListedTrack::default()
        };
        let list = TrackList {
            length_s: 300.0,
            tracks: vec![
                track("Opener", 0, 0.0, 200.0),
                track("Closer", 1, 180.0, 300.0),
            ],
        };
        file::write(&recording, &list, false).unwrap();
        h.app.browser.add_recordings(&[recording]);
        h.app.hub_slide = Some(Slide::Library);
        h.app.browser.show_recordings();
        super::settle(&mut h);
        tap(&mut h, "Track list");
        h.until("the list is read", |app| app.browser.track_list_read());
        super::settle(&mut h);
        for text in ["Track List", "Back", "Copy", "0:00", "3:20", "3:00", "5:00"] {
            let at = button(&mut h, text);
            assert!(
                at.x > 0.0 && at.x < h.screen.x && at.y > 0.0 && at.y < h.screen.y,
                "{w}x{high}: {text} at {at:?} of {:?}",
                h.screen
            );
        }
        tap(&mut h, "Back");
        button(&mut h, "Track list");
    }
}

#[test]
fn a_sets_three_buttons_fit_beside_it_on_a_phone() {
    for (w, high) in PHONES {
        let mut h = phone_of("phone-sets", eframe::egui::vec2(w, high));
        h.app.hub_slide = Some(Slide::Library);
        super::settle(&mut h);
        let column = button(&mut h, "Mixer");
        h.app.browser.set_performance_sets(vec![SetListing {
            path: "/s/a.fset".into(),
            title: "Set 2026-12-15 21-04".into(),
            length_s: 3600.0,
            tracks: 14,
            missing: 1,
        }]);
        h.app.browser.open_sets_page();
        super::settle(&mut h);
        assert!(button(&mut h, "Track list").x < column.x);
        let after = button(&mut h, "Mixer");
        assert_eq!(after, column, "{w}x{high}: the page pushes nothing aside");
    }
}

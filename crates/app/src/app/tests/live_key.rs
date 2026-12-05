//! The live key readout: in the app's bar right of the master meter, clear
//! of the bar's other controls, left out when the bar has no room for it,
//! and gone with its feature switch.

use eframe::egui;
use fades_analysis::live_key::{Reading, Scale, Tonality};

use super::Harness;
use super::layout::themed;
use crate::app::live_key::READOUT_ID;
use crate::features::Feature;

/// The widgets drawn in the bar at the last frame.
fn bar_widgets(h: &Harness) -> Vec<egui::WidgetRect> {
    h.ctx.viewport(|v| {
        let rects = &v.prev_pass.widgets;
        rects
            .layer_ids()
            .flat_map(|layer| rects.get_layer(layer).copied().collect::<Vec<_>>())
            .filter(|w| w.rect.top() < 40.0)
            .collect()
    })
}

fn readout(widgets: &[egui::WidgetRect]) -> Option<egui::Rect> {
    widgets
        .iter()
        .find(|w| w.id == egui::Id::unique(READOUT_ID))
        .map(|w| w.rect)
}

#[test]
fn the_readout_sits_right_of_the_master_meter_clear_of_the_other_controls_when_shown() {
    // From the smallest window up: shown, it is clear; and it is shown on
    // the usual wide screens.
    for width in [
        1000.0, 1280.0, 1440.0, 1520.0, 1600.0, 1680.0, 1920.0, 2560.0,
    ] {
        let mut h = themed("live-key-bar");
        h.screen = egui::vec2(width, 700.0);
        h.app.live_key.show(Reading {
            tonality: Some(Tonality {
                root: 1,
                scale: Scale::Mixolydian,
            }),
            steady: true,
        });
        for _ in 0..3 {
            h.frame();
        }
        let widgets = bar_widgets(&h);
        let Some(key) = readout(&widgets) else {
            assert!(width < 1900.0, "{width}: the readout is in the bar");
            continue;
        };
        assert!(key.right() <= width, "{width}: past the window: {key:?}");
        let meter = widgets
            .iter()
            .find(|w| (w.rect.width() - 240.0).abs() < 0.5 && w.rect.height() < 12.0)
            .expect("the master meter is in the bar")
            .rect;
        assert!(
            key.left() >= meter.right(),
            "{width}: not right of the meter"
        );
        let inner = key.shrink(0.5);
        for w in &widgets {
            let container = w.rect.contains_rect(key);
            if w.id == egui::Id::unique(READOUT_ID) || container {
                continue;
            }
            assert!(
                !w.rect.intersects(inner),
                "{width}: the readout {key:?} covers {:?}",
                w.rect
            );
        }
    }
}

#[test]
fn switching_the_feature_off_stops_the_reader_and_hides_the_readout() {
    let mut h = themed("live-key-switch");
    h.frame();
    assert!(h.app.live_key.is_running(), "on by default");
    assert!(
        readout(&bar_widgets(&h)).is_some() || {
            h.frame();
            readout(&bar_widgets(&h)).is_some()
        }
    );
    h.app.settings.features = h.app.settings.features.with(Feature::LiveKey, false);
    h.frame();
    h.frame();
    assert!(!h.app.live_key.is_running());
    assert!(readout(&bar_widgets(&h)).is_none());
}

#[test]
fn a_bar_without_room_leaves_the_readout_out() {
    let mut h = themed("live-key-narrow");
    h.screen = egui::vec2(1000.0, 700.0);
    for _ in 0..3 {
        h.frame();
    }
    assert!(h.app.live_key.is_running(), "the key is still followed");
    assert!(readout(&bar_widgets(&h)).is_none());
}

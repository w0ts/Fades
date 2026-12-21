//! An Overbridge deck's box picker (its small V button) sits right after
//! the deck's title, which names the box, on the title's line, in the full
//! header and in the small one; never on the deck's button row. No test
//! touches a real box (`dn2::Runtime::detached_with_ids`).

use eframe::egui;
use egui::accesskit::Rect;
use fades_dn2::usb::BoxId;

use super::Harness;
use crate::deck_view::DeckSize;
use crate::dn2::Runtime;
use crate::status::DeckType;

/// A frame whose accessibility tree is read: each label and text drawn,
/// and where.
fn drawn(h: &mut Harness) -> Vec<(String, Rect)> {
    h.ctx.enable_accesskit();
    let mut out = vec![0.0; 2 * 512];
    h.renderer.render(&mut out, 2, None);
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    let app = &mut h.app;
    let mut output = h.ctx.run_ui(input, |ui| app.frame(ui));
    output.textures_delta.clear();
    let update = output
        .platform_output
        .accesskit_update
        .expect("the accessibility tree");
    update
        .nodes
        .iter()
        .filter_map(|(_, n)| Some((n.label().or(n.value())?.to_owned(), n.bounds()?)))
        .collect()
}

#[test]
fn the_box_picker_sits_right_after_the_title_in_either_header() {
    for size in [DeckSize::Full, DeckSize::Micro] {
        let mut h = Harness::new("box-picker");
        h.app.dn2 = Runtime::detached_with_ids(vec![BoxId::digitone_ii()]);
        let state = h.app.engine_state();
        h.app.set_deck_type(0, DeckType::Overbridge, &state);
        let parts = h.app.decks[0].parts();
        h.app.decks[0].set_layout(size, parts);
        h.frame();
        h.app
            .dn2
            .set_device_name(&BoxId::digitone_ii(), "Digitone II mots".into());
        h.frame();
        let labels = drawn(&mut h);
        let pickers: Vec<&Rect> = labels
            .iter()
            .filter(|(l, _)| l == "Change the box")
            .map(|(_, r)| r)
            .collect();
        assert_eq!(
            pickers.len(),
            1,
            "{size:?}: one V, not on the button row too"
        );
        let picker = pickers[0];
        let (_, title) = labels
            .iter()
            .find(|(l, _)| l == "Digitone II mots")
            .unwrap_or_else(|| panic!("{size:?}: the title names the box: {labels:?}"));
        assert!(
            picker.x0 >= title.x1 - 1.0 && picker.x0 - title.x1 < 20.0,
            "{size:?}: right after the title: {picker:?} {title:?}"
        );
        let middle = f64::midpoint(picker.y0, picker.y1);
        assert!(
            title.y0 - 4.0 <= middle && middle <= title.y1 + 4.0,
            "{size:?}: on the title's line: {picker:?} {title:?}"
        );
    }
}

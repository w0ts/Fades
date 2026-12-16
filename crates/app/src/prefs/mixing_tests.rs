//! The Audio page's Internal / External switch and what it hides.

use eframe::egui::{self, Event, PointerButton, Pos2, RawInput, Rect};

use super::groups::Page;
use super::pages::{mixer_section, output_routing};
use super::{Section, Settings, search};

const HIDDEN: [&str; 4] = ["Crossfader curve", "EQ", "Channel filter", "Limiter"];

/// The titles the Audio page draws below its switch, for `settings`.
fn titles(settings: &Settings) -> Vec<String> {
    let ctx = egui::Context::default();
    let mut s = settings.clone();
    let found = std::cell::RefCell::new(Vec::new());
    let mut out = ctx.run_ui(RawInput::default(), |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            *found.borrow_mut() = search::Search::collect(ui, |ui| {
                output_routing(ui, &mut s, None);
                mixer_section(ui, &mut s);
            });
        });
    });
    out.textures_delta.clear();
    found.into_inner()
}

#[test]
fn the_audio_page_has_no_eq_filter_or_limiter_rows_with_an_external_mixer() {
    let mut s = Settings::default();
    let internal = titles(&s);
    for title in HIDDEN {
        assert!(internal.iter().any(|t| t == title), "internal: {title}");
    }
    s.external_mixer.on = true;
    s.eq_model = fades_engine::EqModel::FourBand;
    let external = titles(&s);
    for title in HIDDEN {
        assert!(!external.iter().any(|t| t == title), "external: {title}");
    }
    assert!(external.iter().any(|t| t == "Output Deck A"));
    assert_eq!(
        s.eq_model,
        fades_engine::EqModel::FourBand,
        "kept, not reset"
    );
}

#[test]
fn the_mixer_section_is_on_the_mixer_and_fx_page() {
    assert_eq!(Page::ALL.len(), 15, "with the DVS page");
    assert!(Page::ALL.iter().all(|p| p.title() != "Mixer"));
    assert_eq!(
        Page::Audio.sections(),
        [
            Section::AudioSetup,
            Section::OutputRouting,
            Section::InputRouting
        ]
    );
    assert_eq!(Page::Effects.title(), "Mixer and FX");
    assert_eq!(
        Page::Effects.sections(),
        [Section::Mixer, Section::Effects, Section::LoopRecorder]
    );
}

#[test]
fn the_switch_flips_the_mixing_mode() {
    let ctx = egui::Context::default();
    let mut external = false;
    let run = |events: Vec<Event>, external: &mut bool| -> Rect {
        let mut strip = Rect::NOTHING;
        let input = RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(800.0, 400.0))),
            events,
            ..RawInput::default()
        };
        let mut out = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                strip = search::mixing_mode(ui, external).rect;
            });
        });
        out.textures_delta.clear();
        strip
    };
    let strip = run(Vec::new(), &mut external);
    let click = |at: Pos2, pressed: bool| Event::PointerButton {
        pos: at,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    // The second tab: past the first, which is a label and its sides wide.
    let at = Pos2::new(strip.left() + 140.0, strip.top() + 10.0);
    run(vec![Event::PointerMoved(at)], &mut external);
    run(vec![click(at, true)], &mut external);
    run(vec![click(at, false)], &mut external);
    assert!(external, "External picked");
    let at = Pos2::new(strip.left() + 20.0, strip.top() + 10.0);
    run(vec![Event::PointerMoved(at)], &mut external);
    run(vec![click(at, true)], &mut external);
    run(vec![click(at, false)], &mut external);
    assert!(!external, "Internal picked");
}

/// The texts the output routing section paints in a window of `size`.
fn routing_texts(settings: &Settings, channels: u16, size: egui::Vec2) -> Vec<String> {
    use eframe::egui::epaint::Shape;
    fn collect(shape: &Shape, texts: &mut Vec<String>) {
        match shape {
            Shape::Text(t) => texts.push(t.galley.text().to_owned()),
            Shape::Vec(inner) => inner.iter().for_each(|s| collect(s, texts)),
            _ => {}
        }
    }
    let ctx = egui::Context::default();
    crate::theme::apply(&ctx);
    let mut s = settings.clone();
    let info = fades_engine::StreamInfo {
        device: "Interface".to_owned(),
        sample_rate: 48_000,
        channels,
        buffer_frames: None,
        monitor: None,
        main: (0, 1),
        sample_rates: vec![48_000],
        buffer_range: None,
        inputs: 0,
        low_rate: None,
    };
    let input = RawInput {
        screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
        ..RawInput::default()
    };
    let mut out = ctx.run_ui(input, |ui| {
        egui::CentralPanel::default().show(ui, |ui| {
            output_routing(ui, &mut s, Some(&info));
        });
    });
    out.textures_delta.clear();
    let mut texts = Vec::new();
    for clipped in &out.shapes {
        collect(&clipped.shape, &mut texts);
    }
    texts
}

#[test]
fn the_effects_send_and_return_are_in_stereo_or_in_mono() {
    use super::pages::effect_options;
    let options = effect_options(4);
    let names: Vec<_> = options.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "None",
            "Stereo 1/2",
            "Stereo 3/4",
            "Mono 1",
            "Mono 2",
            "Mono 3",
            "Mono 4"
        ]
    );
    assert_eq!(options[0].0, None);
    assert_eq!(options[2].0, Some((2, 3)));
    assert_eq!(options[5].0, Some((2, 2)));
    // A device with one input has it in mono, one with none has nothing.
    assert_eq!(effect_options(1).len(), 2);
    assert_eq!(effect_options(0).len(), 1);
}

#[test]
fn the_output_routing_is_two_dropdowns_main_and_monitor_with_auto_first() {
    use super::pages::{main_options, monitor_options};
    use super::{MainOutput, Monitor};
    let main = main_options(6);
    let names: Vec<_> = main.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(names, ["Auto 1/2", "1/2", "3/4", "5/6"]);
    assert_eq!(main[0].0, MainOutput::Auto);
    assert_eq!(main[2].0, MainOutput::Channels(2, 3));
    let monitor = monitor_options(4, MainOutput::Auto);
    let names: Vec<_> = monitor.iter().map(|(_, n)| n.as_str()).collect();
    assert_eq!(names, ["Auto 3/4", "None", "1/2", "3/4"]);
    // The main on 3/4: Auto monitor moves to the first other pair.
    let moved = monitor_options(4, MainOutput::Channels(2, 3));
    assert_eq!(moved[0].1, "Auto 1/2");
    // A stereo device has no pair left for the monitor.
    assert_eq!(monitor_options(2, MainOutput::Auto)[0].1, "Auto");
    assert_eq!(monitor[0].0, Monitor::Auto);
    // A stereo device has the one pair.
    assert_eq!(main_options(2).len(), 2);
    for size in [egui::vec2(390.0, 800.0), egui::vec2(1100.0, 600.0)] {
        let texts = routing_texts(&Settings::default(), 4, size);
        for want in ["Main", "Monitor", "Auto 1/2", "Auto 3/4"] {
            assert!(texts.iter().any(|t| t == want), "{want} in {texts:?}");
        }
        assert!(
            !texts
                .iter()
                .any(|t| t.contains("channels on") || t.starts_with("Now:")),
            "no noise: {texts:?}"
        );
        assert!(texts.iter().all(|t| t.chars().count() <= 20), "{texts:?}");
    }
    let s = Settings {
        main_output: MainOutput::Channels(2, 3),
        monitor: Monitor::Channels(0, 1),
        ..Settings::default()
    };
    let texts = routing_texts(&s, 4, egui::vec2(390.0, 800.0));
    assert!(
        texts.iter().any(|t| t == "3/4") && texts.iter().any(|t| t == "1/2"),
        "{texts:?}"
    );
}

#[test]
fn the_main_output_is_one_setting_read_tolerantly() {
    use super::{MainOutput, Monitor};
    assert_eq!(Settings::default().main_output, MainOutput::Auto);
    let (old, rejected) = Settings::from_json(r#"{"monitor": {"Channels": [4, 5]}}"#);
    assert_eq!(old.main_output, MainOutput::Auto, "a file from before");
    assert_eq!(
        old.monitor,
        Monitor::Channels(4, 5),
        "an explicit pair stays"
    );
    assert!(rejected.is_empty(), "{rejected:?}");
    let (s, _) = Settings::from_json(r#"{"main_output": {"Channels": [2, 3]}}"#);
    assert_eq!(s.audio_config().main, Some((2, 3)));
    assert_eq!(
        Settings::default().audio_config().main,
        None,
        "Auto: the first pair"
    );
    let (bad, _) = Settings::from_json(r#"{"main_output": 7}"#);
    assert_eq!(bad.main_output, MainOutput::Auto);
}

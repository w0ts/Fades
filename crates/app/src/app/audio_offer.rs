use crate::toolkit::Space;
use fades_control::profile::Audio;

use crate::mixer_cards::MixerCard;
use eframe::egui::Context;
use std::time::{Duration, Instant};

use crate::i18n::tr;
use crate::prefs::Monitor;
use crate::toolkit::popup::{self, Answer, Popup};
use crate::{App, Settings};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Decision {
    Nothing,
    Ask,
    Activate,
}

fn decide(device: &str, settings: &Settings, devices: &[String]) -> Decision {
    if !devices.iter().any(|d| d == device) || settings.device.as_deref() == Some(device) {
        return Decision::Nothing;
    }
    match settings.audio_switch.get(device) {
        Some(true) => Decision::Activate,
        Some(false) => Decision::Nothing,
        None => Decision::Ask,
    }
}

fn activate(settings: &mut Settings, offer: &Offer) {
    match offer {
        Offer::Controller(audio) => {
            crate::mixer_cards::switch_device(settings, &audio.device, |s| {
                s.buffer_frames = audio.buffer_frames.or(s.buffer_frames);
                s.monitor = Monitor::Channels(audio.monitor.0, audio.monitor.1);
                s.external_mixer.on = false;
                if !audio.inputs.is_empty() {
                    s.input_routing = routing(&audio.inputs);
                }
            });
            // Also over what the device was left with: without its decks'
            // outputs it cannot mix them.
            if let Some(decks) = audio.decks {
                settings.sample_rate = None;
                settings.monitor = Monitor::None;
                settings.external_mixer.on = true;
                settings.external_mixer.decks = decks;
                settings.external_mixer.preview = None;
                settings.external_mixer.fx_return = None;
            }
        }
        Offer::Mixer(card, device) => {
            crate::mixer_cards::switch_device(settings, device, |s| {
                crate::mixer_cards::apply_card(s, card);
            });
        }
    }
}

fn routing(inputs: &fades_control::profile::Inputs) -> crate::prefs::InputRouting {
    crate::prefs::InputRouting {
        decks: std::array::from_fn(|d| inputs.decks.get(d).copied().flatten()),
        send: inputs.send,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Offer {
    Controller(Audio),
    Mixer(&'static MixerCard, String),
}

impl Offer {
    fn device(&self) -> &str {
        match self {
            Offer::Controller(audio) => &audio.device,
            Offer::Mixer(_, device) => device,
        }
    }

    fn name(&self) -> &str {
        match self {
            Offer::Controller(audio) => &audio.device,
            Offer::Mixer(card, _) => card.name,
        }
    }
}

#[derive(Debug, Default)]
pub(crate) struct AudioOffer {
    asking: Option<Offer>,
    dont_ask: bool,
    /// The same box in the question about setting a device up.
    dont_ask_setup: bool,
    /// Since when that question waits for the device's sound card.
    setup_since: Option<Instant>,
    /// Lists the outputs off the UI thread, every `CARD_CHECK`.
    scan: Option<crate::device_scan::OutputScan>,
    pub(super) devices: Vec<String>,
    /// A controller's audio offer, waiting for the next listing of the
    /// outputs.
    waiting: Vec<Offer>,
    pub(super) closed_failure: Option<String>,
}

/// Asks for another output device while the engine is down, unless the user
/// closed the question for this same error.
fn ask_device(error: Option<&str>, closed: Option<&str>) -> bool {
    error.is_some_and(|e| e != super::settings::RESTARTING) && error != closed
}

fn new_mixer_cards(devices: &[String], before: &[String]) -> Vec<Offer> {
    devices
        .iter()
        .filter(|d| !before.contains(d))
        .filter_map(|d| crate::mixer_cards::card_named(d).map(|c| Offer::Mixer(c, d.clone())))
        .collect()
}

const CARD_CHECK: Duration = Duration::from_secs(2);
/// How long a new device's sound card may take to show up.
const CARD_WAIT: Duration = Duration::from_secs(10);

impl App {
    pub(crate) fn offer_audio(&mut self, ctx: &Context) {
        let listed = self
            .audio_offer
            .scan
            .get_or_insert_with(|| crate::device_scan::OutputScan::start(CARD_CHECK, ctx.clone()))
            .poll();
        if let Some(controls) = &mut self.controls
            && controls.native_card_pending()
            && let Some(devices) = &listed
        {
            controls.offer_native_card(devices);
        }
        if let Some(devices) = &listed {
            self.prefs.set_devices(devices);
        }
        if let Some(audio) = self
            .controls
            .as_mut()
            .and_then(crate::controls::Controls::take_audio_offer)
        {
            self.audio_offer.waiting.push(Offer::Controller(audio));
        }
        if let Some(devices) = &listed {
            for offer in std::mem::take(&mut self.audio_offer.waiting) {
                self.consider(offer, devices);
            }
        }
        if self.audio_offer.asking.is_none()
            && let Some(devices) = listed
        {
            let offers = new_mixer_cards(&devices, &self.audio_offer.devices);
            self.audio_offer.devices.clone_from(&devices);
            for offer in offers {
                self.consider(offer, &devices);
            }
        }
        self.offer_setup(ctx);
        if self.audio_failure(ctx) {
            return;
        }
        let Some(audio) = self.audio_offer.asking.clone() else {
            return;
        };
        let mut dont_ask = self.audio_offer.dont_ask;
        let answer = Popup::new("audio-offer", "Audio Device")
            .cancel("Cancel")
            .primary("Activate Device")
            .show(ctx, |ui| {
                popup::lead(ui, &format!("{} {}.", tr("Switch audio to"), audio.name()));
                ui.add_space(Space::M);
                crate::widgets::check(ui, &mut dont_ask, "Do not ask again.");
            })
            .answer;
        self.audio_offer.dont_ask = dont_ask;
        if let Some(answer) = answer {
            let yes = answer == Answer::Primary;
            if dont_ask {
                self.settings
                    .audio_switch
                    .insert(audio.device().to_owned(), yes);
            }
            if yes {
                self.switch_audio_to(&audio);
            }
            self.audio_offer.asking = None;
            self.audio_offer.dont_ask = false;
        }
    }

    /// A device that is more than a controller (a sampler) was plugged in:
    /// asks whether Fades sets it up, controls and sound together. One
    /// question at a time: it waits for the ones about the audio.
    pub(super) fn offer_setup(&mut self, ctx: &Context) {
        let busy = self.audio_offer.asking.is_some() || self.asking_device();
        let Some(controls) = &mut self.controls else {
            return;
        };
        let Some(profile) = controls.setup_offer() else {
            self.audio_offer.setup_since = None;
            return;
        };
        let name = profile.name();
        let device = profile.audio.as_ref().map(|a| a.device.clone());
        let device = device.unwrap_or_default();
        if self.settings.audio_switch.get(&device) == Some(&false) {
            controls.answer_setup(false);
            return;
        }
        let offer = &mut self.audio_offer;
        let since = *offer.setup_since.get_or_insert_with(Instant::now);
        let sound = offer.devices.contains(&device);
        if busy || (!sound && since.elapsed() < CARD_WAIT) {
            return;
        }
        let answer = Popup::new("setup-offer", &name)
            .cancel("Not Now")
            .primary("Set Up")
            .show(ctx, |ui| {
                popup::lead(ui, "Use it with decks A and B?");
                ui.add_space(Space::M);
                popup::hint(
                    ui,
                    if sound {
                        "Fades sets up its controls, its screen and the sound through its effects."
                    } else {
                        "Its sound card was not found: Fades sets up its controls and its screen."
                    },
                );
                ui.add_space(Space::M);
                crate::widgets::check(ui, &mut offer.dont_ask_setup, "Do not ask again.");
            })
            .answer;
        let Some(answer) = answer else {
            return;
        };
        let yes = answer == Answer::Primary;
        if std::mem::take(&mut offer.dont_ask_setup) {
            self.settings.audio_switch.insert(device, yes);
        }
        let audio = controls.answer_setup(yes);
        if let Some(audio) = audio.filter(|_| sound) {
            self.switch_audio_to(&Offer::Controller(audio));
        }
    }

    /// Whether the question about the failed audio device is up: it waits for
    /// the crash report.
    pub(crate) fn asking_device(&self) -> bool {
        self.crash_ask.is_none()
            && ask_device(
                self.engine.as_ref().err().map(String::as_str),
                self.audio_offer.closed_failure.as_deref(),
            )
    }

    /// While the engine is down, says why and lets the user pick another
    /// output device. Returns whether the question is on screen.
    fn audio_failure(&mut self, ctx: &Context) -> bool {
        if !self.asking_device() {
            return false;
        }
        let error = self.engine.as_ref().err().cloned().unwrap_or_default();
        let mut changed = false;
        let answer = Popup::new("audio-failure", "Audio Unavailable")
            .cancel("Close")
            .primary("Try Again")
            .error(error.clone())
            .show(ctx, |ui| {
                popup::lead(ui, "There is no sound.");
                ui.add_space(Space::M);
                popup::hint(ui, "Choose another output device.");
                changed =
                    crate::prefs::device_combo(ui, &mut self.settings, &self.audio_offer.devices);
            })
            .answer;
        match answer {
            _ if changed => self.change_audio(),
            Some(Answer::Primary) => self.change_audio(),
            Some(Answer::Cancel) => self.audio_offer.closed_failure = Some(error),
            Some(Answer::Extra(_)) | None => {}
        }
        true
    }

    fn consider(&mut self, offer: Offer, devices: &[String]) {
        match decide(offer.device(), &self.settings, devices) {
            Decision::Activate => self.switch_audio_to(&offer),
            Decision::Ask if self.audio_offer.asking.is_none() => {
                self.audio_offer.asking = Some(offer);
                self.audio_offer.dont_ask = false;
            }
            Decision::Nothing | Decision::Ask => {}
        }
    }

    fn switch_audio_to(&mut self, offer: &Offer) {
        activate(&mut self.settings, offer);
        self.change_audio();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_only_the_first_time_then_what_it_had() {
        let mut s = Settings {
            device: Some("Built-in".into()),
            buffer_frames: Some(256),
            ..Settings::default()
        };
        activate(&mut s, &Offer::Controller(flx4()));
        assert_eq!(s.buffer_frames, Some(512), "the first time, its defaults");
        s.buffer_frames = Some(128);
        s.inactive_devices
            .insert("Other".into(), crate::prefs::DeviceAudio::default());
        let other = Audio {
            device: "Other".into(),
            buffer_frames: None,
            ..flx4()
        };
        activate(&mut s, &Offer::Controller(other));
        activate(&mut s, &Offer::Controller(flx4()));
        assert_eq!(s.buffer_frames, Some(128));
        assert!(s.inactive_devices.contains_key("Other"));
    }

    #[test]
    fn a_mixer_card_is_offered_when_it_appears() {
        let devices = ["Built-in".to_owned(), "Xone:43C".to_owned()];
        let offers = new_mixer_cards(&devices, &[]);
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].name(), "XONE 43C");
        assert!(
            new_mixer_cards(&devices, &devices).is_empty(),
            "already there"
        );
        let mut s = Settings::default();
        activate(&mut s, &offers[0]);
        assert_eq!(s.device.as_deref(), Some("Xone:43C"));
        assert!(s.external_mixer.on);
    }

    fn flx4() -> Audio {
        Audio {
            device: "DDJ-FLX4".into(),
            master: (0, 1),
            monitor: (2, 3),
            buffer_frames: Some(512),
            inputs: fades_control::profile::Inputs::NONE,
            decks: None,
        }
    }

    #[test]
    fn a_card_with_inputs_routes_them_the_first_time() {
        let mut s = Settings::default();
        let before = s.input_routing;
        activate(&mut s, &Offer::Controller(flx4()));
        assert_eq!(s.input_routing, before, "no inputs: routing untouched");
        let inputs = fades_control::profile::Inputs {
            decks: [Some((2, 3)), Some((4, 5)), None, None],
            send: Some((6, 7)),
        };
        let mixer = Audio {
            device: "Mixer".into(),
            inputs,
            ..flx4()
        };
        activate(&mut s, &Offer::Controller(mixer));
        assert_eq!(s.input_routing.decks[1], Some((4, 5)));
        assert_eq!(s.input_routing.decks[2], None);
        assert_eq!(s.input_routing.send, Some((6, 7)));
    }

    #[test]
    fn a_device_that_mixes_the_decks_gets_one_on_each_output() {
        let mut s = Settings::default();
        let decks = [Some((0, 1)), Some((2, 3)), None, None];
        let sampler = Audio {
            device: "Sampler".into(),
            decks: Some(decks),
            ..flx4()
        };
        // Picked by hand before, as a plain output.
        let plain = crate::mixer_cards::first_time("Sampler");
        crate::mixer_cards::switch_device(&mut s, "Sampler", plain);
        assert!(!s.external_mixer.on);
        for left in [None, Some("Built-in")] {
            if let Some(left) = left {
                crate::mixer_cards::switch_device(&mut s, left, |s| s.external_mixer.on = false);
            }
            activate(&mut s, &Offer::Controller(sampler.clone()));
            assert!(s.external_mixer.on);
            assert_eq!(s.external_mixer.decks, decks);
            assert_eq!(s.monitor, Monitor::None, "its cue is its own");
            assert_eq!(s.sample_rate, None, "the device's own rate");
        }
        activate(&mut s, &Offer::Controller(flx4()));
        assert!(!s.external_mixer.on, "back to the app's mixer");
    }

    #[test]
    fn a_failed_engine_asks_for_a_device_until_closed() {
        let error = "output device \"Card\" not found";
        assert!(!ask_device(None, None), "the engine runs");
        assert!(ask_device(Some(error), None));
        assert!(!ask_device(Some(error), Some(error)), "closed");
        assert!(
            ask_device(Some("no audio output device available"), Some(error)),
            "a new error asks again"
        );
    }

    #[test]
    fn asks_once_unless_told_for_good() {
        let mut s = Settings::default();
        let there = ["DDJ-FLX4".to_owned()];
        assert_eq!(decide("DDJ-FLX4", &s, &[]), Decision::Nothing, "not there");
        assert_eq!(decide("DDJ-FLX4", &s, &there), Decision::Ask);
        s.audio_switch.insert("DDJ-FLX4".into(), true);
        assert_eq!(decide("DDJ-FLX4", &s, &there), Decision::Activate);
        s.audio_switch.insert("DDJ-FLX4".into(), false);
        assert_eq!(decide("DDJ-FLX4", &s, &there), Decision::Nothing);
        activate(&mut s, &Offer::Controller(flx4()));
        assert_eq!(s.device.as_deref(), Some("DDJ-FLX4"));
        assert_eq!(
            (s.buffer_frames, s.monitor),
            (Some(512), Monitor::Channels(2, 3))
        );
        s.audio_switch.clear();
        assert_eq!(decide("DDJ-FLX4", &s, &there), Decision::Nothing, "in use");
    }
}

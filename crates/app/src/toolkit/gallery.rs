//! Every toolkit piece in one window, laid out like a deck, the mixer and an
//! effect unit, to judge the look before the screens move over.

use eframe::egui::{self, Color32, CornerRadius, Frame, Margin, Sense, Ui, vec2};

use super::{Button, DeckInfo, Fader, Knob, cue_strip, deck_header, label, palette, panel};

const LOOPS: [&str; 7] = ["1/8", "1/4", "1/2", "1", "2", "4", "8"];
const CHANNELS: usize = 2;

/// The deck's switches.
#[derive(Debug, Clone, Copy)]
struct Modes {
    sync: bool,
    master: bool,
    playing: bool,
}

pub struct Gallery {
    fx: [f32; 4],
    fx_on: bool,
    modes: Modes,
    loop_size: usize,
    channel: [[f32; 5]; CHANNELS],
    fader: [f32; CHANNELS],
    tempo: f32,
    crossfader: f32,
    cues: [Option<Color32>; 8],
}

impl Default for Gallery {
    fn default() -> Self {
        let p = palette();
        Self {
            fx: [0.4, 0.6, 0.3, 0.5],
            fx_on: true,
            modes: Modes {
                sync: true,
                master: false,
                playing: true,
            },
            loop_size: 5,
            channel: [[0.5, 0.5, 0.5, 0.5, 0.0]; CHANNELS],
            fader: [0.8, 0.6],
            tempo: 0.0,
            crossfader: 0.0,
            cues: [
                Some(p.lit),
                Some(p.lit),
                Some(p.sound),
                None,
                Some(p.sound),
                Some(p.lit),
                None,
                Some(p.sound),
            ],
        }
    }
}

impl Gallery {
    /// Opens the gallery when `FADES_GALLERY` is set.
    pub fn from_env() -> Option<Self> {
        fades_formats::env::var_os("FADES_GALLERY").map(|_| Self::default())
    }

    pub fn show(&mut self, ctx: &egui::Context) {
        let p = palette();
        egui::Window::new(crate::i18n::tr("Toolkit Gallery"))
            .default_size(vec2(1000.0, 520.0))
            .frame(
                Frame::window(&ctx.global_style())
                    .fill(p.window)
                    .inner_margin(Margin::same(4)),
            )
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = vec2(4.0, 4.0);
                self.fx_unit(ui);
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(560.0);
                        self.deck(ui);
                    });
                    self.mixer(ui);
                });
                panel(ui, |ui| {
                    ui.horizontal(|ui| {
                        label(ui, "Crossfader");
                        ui.add(
                            Fader::new(&mut self.crossfader, -1.0..=1.0, 0.0, 200.0).horizontal(),
                        );
                    });
                });
            });
    }

    fn fx_unit(&mut self, ui: &mut Ui) {
        let p = palette();
        panel(ui, |ui| {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.add(
                        Knob::new(&mut self.fx[0], 0.0..=1.0, 0.0, "D/W")
                            .arc(p.sound)
                            .diameter(36.0),
                    );
                    if ui
                        .add(Button::new("ON").lit(self.fx_on).color(p.sound))
                        .clicked()
                    {
                        self.fx_on = !self.fx_on;
                    }
                });
                for (value, name) in self.fx[1..].iter_mut().zip(["HP", "LP", "Size"]) {
                    ui.vertical(|ui| {
                        ui.add(Knob::new(value, 0.0..=1.0, 0.0, name).arc(p.sound));
                        ui.add(Button::new("RST").text_size(10.0));
                    });
                }
            });
        });
    }

    fn deck(&mut self, ui: &mut Ui) {
        let p = palette();
        panel(ui, |ui| {
            let info = DeckInfo {
                title: "Night Drive (Original Mix)".into(),
                artist: "Example Artist".into(),
                release: "Example Release".into(),
                elapsed_s: 303.0,
                duration_s: 606.0,
                bpm: Some(140.0),
                speed: 1.0 + f64::from(self.tempo) * 0.08,
                letter: 'A',
                color: p.deck(0),
            };
            deck_header(ui, &info);
            ui.horizontal(|ui| {
                if ui.add(Button::new("SYNC").lit(self.modes.sync)).clicked() {
                    self.modes.sync = !self.modes.sync;
                }
                if ui
                    .add(Button::new("MASTER").lit(self.modes.master))
                    .clicked()
                {
                    self.modes.master = !self.modes.master;
                }
            });
            ui.horizontal_top(|ui| {
                let (rect, _) =
                    ui.allocate_exact_size(vec2(ui.available_width() - 34.0, 96.0), Sense::hover());
                ui.painter()
                    .rect_filled(rect, CornerRadius::same(2), p.well);
                ui.add(Fader::new(&mut self.tempo, -1.0..=1.0, 0.0, 96.0));
            });
            if let Some(slot) = cue_strip(ui, &self.cues) {
                self.cues[slot] = if self.cues[slot].is_some() {
                    None
                } else {
                    Some(p.cue)
                };
            }
            ui.horizontal(|ui| {
                let play = if self.modes.playing { "PAUSE" } else { "PLAY" };
                if ui
                    .add(Button::new(play).lit(self.modes.playing).color(p.play))
                    .clicked()
                {
                    self.modes.playing = !self.modes.playing;
                }
                ui.add(Button::new("CUE").color(p.cue));
                ui.add_space(8.0);
                for (i, size) in LOOPS.iter().enumerate() {
                    let button = Button::new(size)
                        .lit(self.loop_size == i)
                        .size(vec2(32.0, 22.0));
                    if ui.add(button).clicked() {
                        self.loop_size = i;
                    }
                }
            });
        });
    }

    fn mixer(&mut self, ui: &mut Ui) {
        let p = palette();
        panel(ui, |ui| {
            ui.horizontal_top(|ui| {
                for c in 0..CHANNELS {
                    ui.vertical(|ui| {
                        let [gain, hi, mid, low, filter] = &mut self.channel[c];
                        ui.add(Knob::new(gain, 0.0..=1.0, 0.5, "Gain").arc(p.text_dim));
                        ui.add(Knob::new(hi, 0.0..=1.0, 0.5, "Hi"));
                        ui.add(Knob::new(mid, 0.0..=1.0, 0.5, "Mid"));
                        ui.add(Knob::new(low, 0.0..=1.0, 0.5, "Lo"));
                        ui.add(Knob::new(filter, -1.0..=1.0, 0.0, "Filter").arc(p.sound));
                        ui.add(Fader::new(&mut self.fader[c], 0.0..=1.0, 1.0, 110.0));
                    });
                }
            });
        });
    }
}

use eframe::egui::{self, Align, DragValue, FontId, Layout, RichText, TextStyle, Ui, vec2};
use fades_engine::{Command, EngineState, MAX_CLOCK_BPM, MIN_CLOCK_BPM, SyncCommand};

use crate::deck_view::DeckView;
use crate::features::Feature;
use crate::i18n::tr;
use crate::select::select;
use crate::{App, key_view, midi_clock, suggest_panel, theme, widgets};

/// Where a row of decks and its mixer were drawn, for the tests: each
/// deck's card (with how far its parts went past their bands) and the
/// mixer's card and strips. Never fed back into the layout.
#[derive(Debug, Default, Clone)]
pub(crate) struct DrawnRow {
    pub decks: Vec<(usize, Option<egui::Rect>, f32)>,
    pub mixer: Option<crate::mixer_view::Drawn>,
    /// The places live inputs left, with their decks.
    pub folded: Vec<(usize, egui::Rect)>,
}

const GLOBAL_BLOCK: f32 = 380.0;
const GLOBAL_TEMPO_WIDTH: f32 = 130.0;
/// The tempo readout: a compact screen centred in its space.
const TEMPO_SCREEN: egui::Vec2 = egui::vec2(120.0, 32.0);
const GLOBAL_TEMPO_SIZE: f32 = 17.0;
const GLOBAL_ROW: f32 = 24.0;
/// The MAIN knob with its meter, over the dynamics button.
const MAIN_WIDTH: f32 = crate::mixer_view::DYNAMICS_WIDTH + 4.0;
/// The master section's content: the tempo screen line and one row.
const GLOBAL_CONTENT: f32 = TEMPO_SCREEN.y + GLOBAL_GAP + GLOBAL_ROW;
const GLOBAL_GAP: f32 = 4.0;
/// One bar of the master meter across the top of the master section. The
/// strip (two bars 1 point apart, 1 point, the dynamics line: 8 points)
/// takes the height the section had spare, so the section keeps its height.
const METER_BAR: f32 = 2.0;
/// The dynamics line under the meter.
const DYNAMICS_LINE: f32 = 2.0;

pub(crate) const BROWSER_MIN: f32 = 120.0;
pub(crate) const GAP: f32 = -theme::BORDER;

fn side_width(ui: &Ui, middle: f32, min: f32) -> f32 {
    crate::layout_plan::side_width(visible_width(ui), middle, min)
}

pub(crate) fn seam(ui: &mut Ui) {
    let spacing = ui.spacing().item_spacing;
    let gap = if ui.layout().main_dir().is_horizontal() {
        spacing.x
    } else {
        spacing.y
    };
    ui.add_space(-gap - theme::BORDER);
}

/// The bar's empty space moves the window, and a double-click on it zooms
/// it, as a title bar would (not in full screen). Registered before the
/// bar's own controls, so they keep their clicks; the system's own moving
/// is kept off them too (see `window_move`).
fn window_grab(ui: &Ui, movable: bool) -> egui::Response {
    let band = eframe::egui::Rect::from_min_size(
        ui.cursor().min,
        eframe::egui::vec2(ui.available_width(), GRAB_HEIGHT),
    );
    let grab = ui.interact(
        band,
        ui.auto_id_with("window grab"),
        eframe::egui::Sense::click_and_drag(),
    );
    let ctx = ui.ctx();
    if movable {
        let (on_band, held) = ctx.input(|i| {
            let pointer = &i.pointer;
            (
                pointer.hover_pos().is_some_and(|p| band.contains(p)),
                pointer.any_down(),
            )
        });
        let on_grab = grab.hovered();
        super::window_move::let_system_move(super::window_move::system_may_move(
            on_band,
            on_grab,
            held && !on_grab,
        ));
    }
    if movable && grab.drag_started() {
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::StartDrag);
    }
    if movable && grab.double_clicked() {
        let zoomed = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
        ctx.send_viewport_cmd(eframe::egui::ViewportCommand::Maximized(!zoomed));
    }
    grab
}

fn visible_width(ui: &Ui) -> f32 {
    ui.clip_rect().width().min(ui.available_width())
}

/// How tall the band that moves the window is, from the bar's top.
const GRAB_HEIGHT: f32 = 32.0;
/// The master meter's length in the app's bar.
const BAR_METER: f32 = 240.0;
/// How thick each of the master meter's two bars and the gain reduction line
/// are in the app's bar: the three, with a point between each, fill the
/// bar's height (the tempo screen's).
const BAR_THICKNESS: f32 = (TEMPO_SCREEN.y - 2.0) / 3.0;
/// Room for the window buttons, which sit in the app's bar on macOS.
const WINDOW_BUTTONS: f32 = 72.0;

/// Where the master section goes. `false`: always in the app's bar, in one
/// row, whether the FX row shows or not; the FX row then holds only its two
/// side panels. Set it to `true` to bring back the earlier layout: the master
/// section between the two FX units while the FX row shows, and in the bar
/// only while it is hidden.
const MASTER_IN_FX_ROW: bool = false;

impl App {
    /// Whether the master section is drawn in the app's bar this frame (else
    /// it is in the FX row, see [`MASTER_IN_FX_ROW`]).
    pub(crate) fn master_in_bar(&self) -> bool {
        !(MASTER_IN_FX_ROW && self.settings.show_fx)
    }

    /// The app's bar: the window buttons' room, then the master section in
    /// one row (see [`MASTER_IN_FX_ROW`]); on the right the layout and the
    /// tooltips switch, with REC beside "?".
    pub(crate) fn top_bar(&mut self, ui: &mut Ui, state: &EngineState) {
        let t = theme::get(ui.ctx());
        let full = self.full_screen.is_on();
        ui.add_space(self.full_screen.top_band());
        let grab = window_grab(ui, !full);
        widgets::panel_menu(&grab, |ui| self.panels_menu(ui));
        ui.horizontal(|ui| {
            ui.add_space(super::full_screen::window_buttons_room(
                full,
                WINDOW_BUTTONS,
            ));
            if self.master_in_bar() {
                self.centred_master_row(ui, state, &t);
            }
            let after_row = ui.cursor().left();
            self.update_notice(ui, state);
            if cfg!(not(target_os = "macos"))
                && widgets::toggle(ui, "⚙", self.prefs.open, t.accent)
                    .on_hover_text(tr("Preferences (Ctrl+,)"))
                    .clicked()
            {
                self.prefs.toggle();
            }
            let between = ui.cursor().left() - after_row;
            let right = ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                self.fullscreen_button(ui, t.accent);
                self.layout_selector(ui);
                if widgets::toggle(ui, "?", self.settings.show_tooltips, t.accent)
                    .on_hover_text(tr("Show tooltips"))
                    .clicked()
                {
                    self.settings.show_tooltips = !self.settings.show_tooltips;
                    crate::theme::set_tooltips(ui.ctx(), self.settings.show_tooltips);
                }
                // With the master section in this bar, REC sits on its right,
                // just before "?".
                if self.master_in_bar() && self.settings.features.on(Feature::MixRecorder) {
                    self.rec_button(ui, &t);
                }
                ui.min_rect().width()
            });
            self.bar_others_width = between + right.inner;
        });
    }

    /// The master section, centred in the bar from its width at the last
    /// frame (one more frame is drawn when that width changes).
    fn centred_master_row(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) {
        let bar = ui.max_rect();
        let at = ui.cursor().left();
        let gap = super::centre::centred_gap((bar.left(), bar.right()), self.master_row_width, at);
        ui.add_space(gap);
        let from = ui.cursor().left();
        self.master_row(ui, state, t);
        // The live key readout after the meter, only when the bar has room
        // for it before its right side (measured at the last frame).
        let spacing = ui.spacing().item_spacing.x;
        let row = (ui.cursor().left() - from - spacing).max(0.0);
        if self.settings.features.on(Feature::LiveKey) {
            let fits = super::live_key::readout_fits(
                (bar.left(), bar.right()),
                at,
                (row, Self::live_key_width(ui)),
                spacing,
                self.bar_others_width,
            );
            if fits {
                self.live_key_readout(ui, TEMPO_SCREEN.y);
            }
        }
        let width = (ui.cursor().left() - from - spacing).max(0.0);
        if (width - self.master_row_width).abs() > 0.5 {
            self.master_row_width = width;
            ui.ctx().request_repaint();
        }
    }

    /// Switches the window to full screen and back.
    fn fullscreen_button(&mut self, ui: &mut Ui, accent: egui::Color32) {
        if widgets::toggle(ui, "⤢", self.full_screen.is_on(), accent)
            .on_hover_text(tr("Full screen"))
            .clicked()
        {
            self.full_screen.switch();
        }
    }

    fn layout_selector(&mut self, ui: &mut Ui) {
        let active = self.active_layout();
        let shown = active.map_or_else(
            || tr("Unsaved layout").to_owned(),
            |i| self.settings.layouts[i].name.clone(),
        );
        let mut picked = None;
        let mut manage = false;
        select("layout-selector", shown)
            .width(150.0)
            .show(ui, |ui| {
                for (i, layout) in self.settings.layouts.iter().enumerate() {
                    if ui
                        .selectable_label(active == Some(i), &layout.name)
                        .clicked()
                    {
                        picked = Some(i);
                    }
                }
                if !self.settings.layouts.is_empty() {
                    ui.separator();
                }
                manage = ui.button(tr("Manage layouts…")).clicked();
            })
            .response
            .on_hover_text(tr("Layout: decks, FX units and what the screen shows"));
        if let Some(i) = picked {
            self.apply_layout(i);
        }
        if manage {
            self.prefs.open_layouts();
        }
    }

    /// The FX row: the left panel (FX unit 1 or the loop recorder) and FX
    /// unit 2, with the master section between them only when
    /// [`MASTER_IN_FX_ROW`] asks for it.
    pub(crate) fn global_row(&mut self, ui: &mut Ui, state: &EngineState) {
        self.prepare_mixer();
        self.fx.set_pattern_steps(&state.fx);
        let row = egui::UiBuilder::new().sense(egui::Sense::click());
        let response = ui.scope_builder(row, |ui| {
            if MASTER_IN_FX_ROW {
                let middle = self.middle_width(visible_width(ui));
                let side = side_width(ui, middle, 200.0);
                self.global_panels(ui, state, (side, middle));
            } else {
                self.fx_sides(ui, state);
            }
        });
        widgets::panel_menu(&response.response, |ui| self.panels_menu(ui));
    }

    /// The right-click panel of the top bar and the FX row: whether the
    /// row shows, 2 or 4 FX units, what its left side holds and each unit's
    /// mode ([`crate::fx_menu`]).
    pub(crate) fn panels_menu(&mut self, ui: &mut Ui) {
        crate::fx_menu::panel(ui, &mut self.settings, &mut self.fx, &mut self.outbox);
    }

    /// The FX row's left panel, `width` wide: FX unit 1, or the loop
    /// recorder when it is chosen there. Returns the panel's height.
    fn left_panel(&mut self, ui: &mut Ui, state: &EngineState, width: f32) -> f32 {
        let units = self.settings.fx_units;
        let recorder = self.settings.global_left_loop_recorder
            && self.settings.features.on(Feature::LoopRecorder);
        ui.allocate_ui_with_layout(vec2(width, 0.0), Layout::top_down(Align::Min), |ui| {
            if recorder {
                self.loop_recorder_panel(ui, state)
            } else {
                self.fx.side(ui, 0, units, &mut self.outbox)
            }
        })
        .inner
    }

    /// The FX row without the master section: the left panel and FX unit 2
    /// split the row's width in two, so neither leaves a hole.
    fn fx_sides(&mut self, ui: &mut Ui, state: &EngineState) {
        let units = self.settings.fx_units;
        ui.horizontal_top(|ui| {
            let half = (visible_width(ui) / 2.0).floor();
            self.left_panel(ui, state, half);
            seam(ui);
            let right = visible_width(ui).max(half);
            ui.allocate_ui_with_layout(vec2(right, 0.0), Layout::top_down(Align::Min), |ui| {
                self.fx.side(ui, 1, units, &mut self.outbox);
            });
        });
    }

    /// The FX row with the master section between the two side panels (the
    /// layout [`MASTER_IN_FX_ROW`] brings back).
    fn global_panels(&mut self, ui: &mut Ui, state: &EngineState, (side, middle): (f32, f32)) {
        let units = self.settings.fx_units;
        ui.horizontal_top(|ui| {
            let fx_height = self.left_panel(ui, state, side);
            seam(ui);
            let master = ui
                .allocate_ui_with_layout(vec2(middle, 0.0), Layout::top_down(Align::Min), |ui| {
                    self.global_block(ui, state, fx_height);
                })
                .response
                .rect;
            seam(ui);
            let right = visible_width(ui).max(side);
            ui.allocate_ui_with_layout(vec2(right, 0.0), Layout::top_down(Align::Min), |ui| {
                self.fx.side(ui, 1, units, &mut self.outbox);
            });
            // The master section's sides stand out from the FX units (drawn
            // last, over the shared edges).
            let t = theme::get(ui.ctx());
            let edge = egui::Stroke::new(theme::BORDER, t.border_strong);
            let sides = [
                master.left() + theme::BORDER / 2.0,
                master.right() - theme::BORDER / 2.0,
            ];
            for x in sides {
                ui.painter().vline(x, master.y_range(), edge);
            }
        });
    }

    /// The master section: across its top the master meter and the
    /// compressor; under it snap and sync on the left, the tempo in the
    /// middle, the main volume and the dynamics button on the right.
    fn global_block(&mut self, ui: &mut Ui, state: &EngineState, height: f32) {
        let t = theme::get(ui.ctx());
        theme::card(&t).show(ui, |ui| {
            ui.set_width(ui.available_width());
            let inner = (height - theme::CARD_CHROME).max(0.0);
            ui.set_min_height(inner);
            // Exact spaces only: the strip at the top, the two lines right
            // under it, filling the height the section had without the strip.
            ui.spacing_mut().item_spacing.y = 0.0;
            self.master_strip(ui, state);
            // The right side holds MAIN; the left side the rest.
            let right = MAIN_WIDTH;
            let side = (ui.available_width() - GLOBAL_TEMPO_WIDTH - right - 6.0).max(0.0);
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing = vec2(3.0, GLOBAL_GAP);
                let column = |align| Layout::top_down(align);
                ui.allocate_ui_with_layout(vec2(side, GLOBAL_CONTENT), column(Align::Min), |ui| {
                    ui.set_min_width(side);
                    self.sync_width = self.sync_column(ui, state, &t);
                });
                ui.allocate_ui_with_layout(
                    vec2(GLOBAL_TEMPO_WIDTH, GLOBAL_CONTENT),
                    column(Align::Center),
                    |ui| {
                        ui.set_min_width(GLOBAL_TEMPO_WIDTH);
                        self.tempo_section(ui, state, &t);
                    },
                );
                ui.allocate_ui_with_layout(
                    vec2(right, GLOBAL_CONTENT),
                    Layout::right_to_left(Align::Min),
                    |ui| {
                        ui.set_min_width(right);
                        // MAIN over the dynamics button.
                        ui.allocate_ui_with_layout(
                            vec2(MAIN_WIDTH, GLOBAL_CONTENT),
                            Layout::top_down(Align::Center),
                            |ui| {
                                ui.spacing_mut().item_spacing.y = 1.0;
                                self.mixer.main_volume(
                                    ui,
                                    crate::toolkit::knob::Caption::Full,
                                    &mut self.outbox,
                                );
                                self.mixer.dynamics(ui, &state.mixer, &mut self.outbox);
                            },
                        );
                    },
                );
            });
        });
    }

    /// Across the section's top: the master meter in two slim bars with the
    /// dynamics line between them (gain reduction, compressor amount).
    fn master_strip(&mut self, ui: &mut Ui, state: &EngineState) {
        ui.scope(|ui| {
            let width = ui.available_width();
            self.master_meter(ui, state, width, (METER_BAR, DYNAMICS_LINE));
        });
    }

    /// The master's left level, the dynamics line, then its right level,
    /// `length` long; the bars `bar` thick, the line `line` thick.
    fn master_meter(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        length: f32,
        (bar, line): (f32, f32),
    ) {
        ui.spacing_mut().item_spacing.y = 1.0;
        let (left, right) = state.mixer.master_peak.split_at(1);
        widgets::meter_across(ui, left, length, bar);
        self.mixer
            .dynamics_line(ui, &state.mixer, (length, line), &mut self.outbox);
        widgets::meter_across(ui, right, length, bar);
    }

    /// SNAP and QUANT, and under them how the clock syncs outside (Link or
    /// an external MIDI clock).
    /// SNAP, QUANT and RT STEM; under them LINK (or EXT) with the clock
    /// out's START and SYNC and the ⋯ menu on the same line.
    /// Returns the width its rows need.
    fn sync_column(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) -> f32 {
        let first = ui.horizontal(|ui| {
            self.snap_quantize(ui, t);
            self.realtime_stems_toggle(ui, t);
            if self.settings.features.on(Feature::MixRecorder) {
                self.rec_button(ui, t);
            }
        });
        let external = self.settings.features.on(Feature::ExternalSync);
        let second = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            if external && self.settings.clock_source_link {
                self.link_toggles(ui, t.accent);
            } else if external {
                self.ext_button(ui, &state.sync, t.accent);
            }
            let clock_out = self.settings.midi_clock_send && external;
            if clock_out {
                self.midi_clock_resync(ui, t.accent);
            }
            self.clock_more(ui, state, clock_out, t);
        });
        if external && self.settings.clock_source_link {
            self.link_phase(ui, t.accent);
        }
        first
            .response
            .rect
            .width()
            .max(second.response.rect.width())
    }

    /// RT STEM: separate tracks without stems as they load.
    fn realtime_stems_toggle(&mut self, ui: &mut Ui, t: &theme::Theme) {
        if !self.settings.features.on(Feature::Stems) {
            return;
        }
        let on = self.settings.realtime_stems;
        let icon = crate::toolkit::Button::icon(crate::toolkit::button::Icon::Stems)
            .lit(on)
            .color(t.accent)
            .size(vec2(30.0, 22.0));
        if ui
            .add(icon)
            .on_hover_text(tr(
                "Realtime stems: a track without stems is separated while it plays",
            ))
            .clicked()
        {
            self.settings.realtime_stems = !on;
        }
    }

    fn ext_button(&mut self, ui: &mut Ui, sync: &fades_engine::SyncState, accent: egui::Color32) {
        let lit = match (sync.external, sync.external_playing) {
            (true, true) => widgets::Lit::On,
            (true, false) => widgets::Lit::Half,
            _ => widgets::Lit::Off,
        };
        if widgets::toggle_lit(ui, "EXT", lit, accent)
            .on_hover_text(tr("Sync the master clock to an external MIDI clock"))
            .clicked()
        {
            self.outbox
                .push(Command::Sync(SyncCommand::SetExternal(!sync.external)));
        }
    }

    fn snap_quantize(&mut self, ui: &mut Ui, t: &theme::Theme) {
        if widgets::icon_toggle(
            ui,
            crate::toolkit::Icon::Magnet,
            self.settings.snap,
            t.accent,
        )
        .on_hover_text(tr("Snap: cue, hotcue and loop points snap to beats"))
        .clicked()
        {
            self.settings.snap = !self.settings.snap;
            self.send_deck_settings();
        }
        if widgets::icon_toggle(
            ui,
            crate::toolkit::Icon::Quantize,
            self.settings.quantize,
            t.accent,
        )
        .on_hover_text(tr("Quantize: jumps keep the beat phase"))
        .clicked()
        {
            self.settings.quantize = !self.settings.quantize;
            self.send_deck_settings();
        }
    }

    fn tempo_section(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) {
        let (space, _) = ui.allocate_exact_size(
            vec2(GLOBAL_TEMPO_WIDTH, TEMPO_SCREEN.y),
            egui::Sense::hover(),
        );
        let rect = egui::Rect::from_center_size(space.center(), TEMPO_SCREEN);
        self.tempo_screen(ui, state, rect, t);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            // AUTO and MASTER together span the tempo box, edge to edge.
            ui.add_space((GLOBAL_TEMPO_WIDTH - TEMPO_SCREEN.x) / 2.0);
            self.auto_and_master(ui, state, t);
        });
    }

    /// The tempo in `rect`: the clock's, to drag, or the master's.
    fn tempo_screen(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        rect: egui::Rect,
        t: &theme::Theme,
    ) {
        let sync = state.sync;
        let clock = sync.master.is_none();
        if clock && !sync.external {
            let drag = ui.scope(|ui| {
                let style = ui.style_mut();
                style
                    .text_styles
                    .insert(TextStyle::Monospace, FontId::monospace(GLOBAL_TEMPO_SIZE));
                style.drag_value_text_style = TextStyle::Monospace;
                ui.put(
                    rect,
                    DragValue::new(&mut self.clock_bpm)
                        .range(MIN_CLOCK_BPM..=MAX_CLOCK_BPM)
                        .speed(0.05)
                        .fixed_decimals(2),
                )
            });
            if drag.inner.changed() {
                self.outbox
                    .push(Command::Sync(SyncCommand::SetClockBpm(self.clock_bpm)));
            }
        } else {
            let leader = match sync.master {
                Some(deck) => format!("Tempo master: deck {}", fades_control::deck_letter(deck)),
                None if sync.external => "Tempo master: external MIDI clock".to_owned(),
                None => "Tempo master: internal clock".to_owned(),
            };
            ui.put(
                rect,
                egui::Label::new(
                    RichText::new(format!("{:.2}", sync.clock_bpm))
                        .monospace()
                        .size(GLOBAL_TEMPO_SIZE)
                        .color(t.text),
                ),
            )
            .on_hover_text(leader);
        }
    }

    /// AUTO and MASTER, side by side, as wide together as the tempo box.
    fn auto_and_master(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) {
        let clock = state.sync.master.is_none();
        {
            let half = (TEMPO_SCREEN.x - 3.0) / 2.0;
            if widgets::toggle_sized(ui, "AUTO", self.settings.auto_master, t.accent, half)
                .on_hover_text(tr(
                    "Auto Master Mode: when the tempo master stops, a playing deck takes over",
                ))
                .clicked()
            {
                self.settings.auto_master = !self.settings.auto_master;
                self.send_deck_settings();
            }
            let master = ui
                .add_enabled_ui(!self.settings.auto_master, |ui| {
                    widgets::toggle_sized(ui, "MASTER", clock, t.accent, half)
                        .on_hover_text(tr("Make the internal clock the tempo master"))
                })
                .inner;
            if master.clicked() && !clock {
                self.outbox
                    .push(Command::Sync(SyncCommand::SetMaster(None)));
            }
        }
    }

    /// The master section in one row, for the app's bar (REC goes to the
    /// bar's right side): the sync buttons,
    /// the tempo with AUTO and MASTER, MAIN and the dynamics button, then on
    /// the right the master meter over the dynamics line.
    fn master_row(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) {
        self.snap_quantize(ui, t);
        self.realtime_stems_toggle(ui, t);
        let external = self.settings.features.on(Feature::ExternalSync);
        if external && self.settings.clock_source_link {
            self.link_toggles(ui, t.accent);
        } else if external {
            self.ext_button(ui, &state.sync, t.accent);
        }
        let clock_out = self.settings.midi_clock_send && external;
        if clock_out {
            self.midi_clock_resync(ui, t.accent);
        }
        self.clock_extras(ui, state, clock_out, t);
        let (rect, _) = ui.allocate_exact_size(TEMPO_SCREEN, egui::Sense::hover());
        self.tempo_screen(ui, state, rect, t);
        self.auto_and_master(ui, state, t);
        self.mixer
            .main_volume(ui, crate::toolkit::knob::Caption::None, &mut self.outbox);
        self.mixer.dynamics(ui, &state.mixer, &mut self.outbox);
        ui.vertical(|ui| {
            self.master_meter(ui, state, BAR_METER, (BAR_THICKNESS, BAR_THICKNESS));
        });
    }

    /// The clock's less used controls, in a panel under "⋯": the beat tick,
    /// tap tempo, and the MIDI clock's start/stop and offset.
    fn clock_more(&mut self, ui: &mut Ui, state: &EngineState, clock_out: bool, t: &theme::Theme) {
        let more = ui
            .add(crate::toolkit::Button::new("⋯").lit(state.master_tick || self.tap.engaged()))
            .on_hover_text(tr("Beat tick, tap tempo, MIDI clock start and offset"));
        egui::Popup::menu(&more)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    self.clock_extras(ui, state, clock_out, t);
                });
            });
    }

    /// The clock's less used controls themselves: the MIDI clock's
    /// start/stop, the beat tick, tap tempo and the MIDI clock's offset.
    fn clock_extras(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        clock_out: bool,
        t: &theme::Theme,
    ) {
        if clock_out {
            self.midi_clock_play(ui, state.midi_clock_running, t.accent);
        }
        if widgets::toggle(ui, "TICK", state.master_tick, t.accent)
            .on_hover_text(tr("A click on each clock beat, in the headphones"))
            .clicked()
        {
            self.outbox.push(Command::MasterTick(!state.master_tick));
        }
        let tap = ui
            .add_enabled_ui(!state.sync.external, |ui| {
                widgets::toggle(ui, "TAP", self.tap.engaged(), t.accent)
                    .on_hover_text(tr("Tap the clock tempo"))
            })
            .inner;
        if tap.clicked() {
            self.master_tap();
        }
        if self.settings.midi_clock_send {
            let ms = &mut self.settings.midi_clock_offset_ms;
            if ui
                .add(egui::DragValue::new(ms).range(-1000..=1000).suffix(" ms"))
                .on_hover_text(tr("MIDI clock offset: positive sends earlier"))
                .changed()
            {
                midi_clock::MidiClock::set_offset_ms(*ms, &mut self.outbox);
            }
        }
    }

    /// The MIDI clock output's start/stop.
    fn midi_clock_play(&mut self, ui: &mut Ui, running: bool, accent: egui::Color32) {
        let lit = match (self.midi_clock.send, running) {
            (true, true) => widgets::Lit::On,
            (true, false) => widgets::Lit::Half,
            _ => widgets::Lit::Off,
        };
        let hover = self.midi_clock.error.as_deref().map_or_else(
            || "MIDI clock: Start on the next beat, or Stop".to_owned(),
            |e| format!("MIDI clock output: {e}"),
        );
        let play = crate::toolkit::Button::icon(crate::toolkit::Icon::Play)
            .color(accent)
            .size(vec2(30.0, 22.0))
            .state(lit);
        if ui.add(play).on_hover_text(hover).clicked() {
            let on = !self.midi_clock.send;
            self.midi_clock.set_send(on, &mut self.outbox);
        }
    }

    /// Restarts the MIDI clock devices in step.
    fn midi_clock_resync(&mut self, ui: &mut Ui, accent: egui::Color32) {
        let resync = crate::toolkit::Button::icon(crate::toolkit::Icon::Sync)
            .color(accent)
            .size(vec2(30.0, 22.0));
        if ui
            .add(resync)
            .on_hover_text(tr(
                "Stop the MIDI clock devices and start them again on the next beat",
            ))
            .clicked()
        {
            midi_clock::MidiClock::resync(&mut self.outbox);
        }
    }

    pub(crate) fn master_tap(&mut self) {
        if let Some(bpm) = self.tap.tap(self.epoch.elapsed().as_secs_f64()) {
            self.clock_bpm = bpm;
            self.outbox
                .push(Command::Sync(SyncCommand::SetClockBpm(bpm)));
        }
    }

    pub(crate) fn status_bar(&mut self, ui: &mut Ui) {
        let t = theme::get(ui.ctx());
        ui.horizontal(|ui| match &mut self.engine {
            Ok(engine) => {
                let info = engine.info().clone();
                let stats = engine.controller().stats();
                let dim = |text: String| RichText::new(text).size(11.0).color(t.text_dim);
                let (dot, health) = if engine.lost() {
                    (t.danger, "device unplugged, waiting for it")
                } else if stats.xruns == 0 && stats.overruns == 0 {
                    (t.play, "audio ok")
                } else {
                    (t.danger, "dropouts")
                };
                ui.label(RichText::new("●").color(dot).size(10.0));
                ui.label(dim(format!("{health} · {}", info.device)));
                // Fixed-width digits and padded numbers: the line stays put
                // while the load and latency change.
                ui.label(
                    dim(format!(
                        "{} Hz · {} · {:>5.1} ms · load {:>5.1} %",
                        info.sample_rate,
                        info.buffer_frames
                            .map_or_else(|| "?".into(), |f| format!("{f} samples")),
                        stats.output_latency.as_secs_f64() * 1e3,
                        stats.load_permille as f64 / 10.0,
                    ))
                    .monospace(),
                );
                ui.label(dim(format!(
                    "xruns {} · overruns {}",
                    stats.xruns, stats.overruns
                )));
                ui.label(dim(info.monitor.map_or_else(
                    || "phones: none (2-channel device)".to_owned(),
                    |(l, r)| format!("phones: outputs {}/{}", l + 1, r + 1),
                )));
            }
            Err(e) => {
                let wait = if self.audio_missing {
                    " (it starts when the device is plugged in)"
                } else {
                    ""
                };
                ui.colored_label(t.danger, format!("Audio unavailable: {e}{wait}"));
            }
        });
    }

    fn deck_analysis_status(&self, ui: &mut Ui) {
        let decks: Vec<char> = self
            .decks
            .iter()
            .filter(|d| d.is_analysing())
            .map(crate::deck_view::DeckView::letter)
            .collect();
        if let Some(text) = crate::deck_view::analysing_text(&decks) {
            ui.add(
                egui::ProgressBar::new(0.0)
                    .desired_width(160.0)
                    .animate(true)
                    .text(text),
            );
        }
    }

    pub(crate) fn status_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            self.status_bar(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                self.browser.progress(ui);
                self.deck_analysis_status(ui);
            });
        });
    }

    /// The master section's width: as wide as the mixer, and never
    /// narrower than its own content (so the FX units beside it keep their
    /// room).
    fn middle_width(&self, width: f32) -> f32 {
        let content = self.sync_width + GLOBAL_TEMPO_WIDTH + MAIN_WIDTH + 12.0 + 6.0 + 6.0;
        GLOBAL_BLOCK
            .max(self.layout_plan(width).mixer_width())
            .max(content + theme::CARD_CHROME)
    }

    pub(crate) fn key_view(&self, state: &EngineState) -> key_view::KeyView {
        let reference = key_view::reference_deck(
            state.sync.master,
            self.focus.deck,
            self.settings.key_reference_focus,
        )
        .filter(|&d| state.decks.get(d).is_some_and(|s| s.keylock))
        // The master may be the editor's deck, which has no view here.
        .and_then(|d| self.decks.get(d)?.key_text())
        .and_then(fades_formats::nml::MusicalKey::parse);
        key_view::KeyView {
            notation: fades_formats::nml::KeyNotation::from_value(self.settings.key_notation),
            highlight: self.settings.key_highlight,
            reference,
        }
    }

    pub(crate) fn suggestion_master(
        &mut self,
        state: &EngineState,
    ) -> Option<suggest_panel::Master> {
        let deck = state.sync.master?;
        Some(suggest_panel::Master {
            deck,
            // The editor's deck (`EDITOR`) has no view: no suggestions.
            track_id: self.decks.get(deck)?.track_id()?,
            bpm: state.decks[deck].effective_bpm(),
        })
    }

    /// As soon as one deck on display shows its big view in a strip, every
    /// deck on display does, all as tall as the tallest
    /// (`deck_view::strip::shared`). Only how the decks show: their stored
    /// sizes stay.
    pub(crate) fn share_strips(&mut self) {
        let live: Vec<bool> = self.decks.iter().map(|d| d.live).collect();
        let arrangement = crate::arrangement::arrange(self.settings.deck_count, &live);
        let shown: Vec<usize> = arrangement
            .decks
            .iter()
            .flatten()
            .flatten()
            .copied()
            .collect();
        let asked: Vec<_> = (0..self.decks.len())
            .map(|d| shown.contains(&d).then(|| self.decks[d].strip_asked()))
            .collect();
        let given = crate::deck_view::strip::shared(&asked);
        for (deck, wave) in self.decks.iter_mut().zip(given) {
            deck.give_strip(wave);
        }
    }

    /// Where the decks and the mixer go in rows `width` wide: worked out
    /// from what each deck and channel shows, before anything is drawn.
    pub(crate) fn layout_plan(&self, width: f32) -> crate::layout_plan::Plan {
        let live: Vec<bool> = self.decks.iter().map(|d| d.live).collect();
        let arrangement = crate::arrangement::arrange(self.settings.deck_count, &live);
        let decks: Vec<_> = self.decks.iter().map(DeckView::shape).collect();
        crate::layout_plan::plan(&crate::layout_plan::Input {
            width,
            arrangement: &arrangement,
            decks: &decks,
            channels: std::array::from_fn(|i| self.mixer.channel(i)),
            facts: self.mixer.facts(),
            crossfader: self.settings.show_crossfader,
            strips: std::array::from_fn(|d| self.decks.get(d).and_then(DeckView::parallel_strip)),
            room: self.decks_room,
        })
    }

    /// The place a live input on C or D left in its row: a caption, and
    /// the deck's menu on a right-click, to turn it back into a deck.
    fn folded_place(&mut self, ui: &mut Ui, deck: usize) -> egui::Rect {
        let rect = ui.max_rect();
        let id = egui::Id::unique(("folded deck", deck));
        let response = ui.interact(rect, id, egui::Sense::click());
        let caption = format!(
            "{} {}: {}",
            tr("Deck"),
            self.decks[deck].letter(),
            tr("live input · right-click to change")
        );
        let caption_at = crate::live_input::folded(&mut self.decks[deck], ui, rect);
        ui.painter().text(
            caption_at,
            egui::Align2::CENTER_CENTER,
            caption,
            FontId::proportional(12.0),
            theme::get(ui.ctx()).text_dim,
        );
        widgets::panel_menu(&response, |ui| self.decks[deck].deck_menu(ui));
        rect
    }

    pub(crate) fn decks_and_mixer(&mut self, ui: &mut Ui, state: &EngineState) {
        self.prepare_mixer();
        self.feed_live_views();
        let row_width = visible_width(ui);
        let live: Vec<bool> = self.decks.iter().map(|d| d.live).collect();
        let arrangement = crate::arrangement::arrange(self.settings.deck_count, &live);
        let folded: [bool; 4] =
            std::array::from_fn(|d| crate::arrangement::folded(d, self.settings.deck_count, &live));
        let plan = self.layout_plan(row_width);
        let rows = plan.rows.len();
        // Where the block starts: the browser goes under it, the plan's
        // height further down (`App::decks_bottom`).
        self.decks_top = ui.cursor().top();
        let mut actions = Vec::new();
        self.drawn_rows.clear();
        self.mixer.drawn_columns.clear();
        self.mixer.drawn_routing = [None; 4];
        // Row by row: the row's long waveforms (or stem lanes) above its
        // decks; with two rows, A and B's below theirs, so that all of them
        // sit between the two rows.
        for (n, row) in plan.rows.iter().enumerate() {
            if n > 0 {
                seam(ui);
            }
            let below = rows > 1 && n == 0;
            if !below {
                self.row_waves(ui, state, (arrangement.decks[n], false), row_width);
            }
            let mut drawn = DrawnRow::default();
            ui.horizontal_top(|ui| {
                for column in 0..3 {
                    if column > 0 {
                        seam(ui);
                    }
                    let size = vec2(row.widths[column], row.height);
                    ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                        // Every column fills the row (a live input that
                        // joined the mixer leaves its place empty). Before
                        // the contents: egui counts it from the cursor.
                        ui.set_min_height(row.height);
                        if column == 1 {
                            drawn.mixer = Some(self.mixer.ui(
                                ui,
                                &arrangement.mixer[n],
                                &row.mixer,
                                state,
                                (&mut self.outbox, &mut actions),
                                &mut crate::mixer_view::StripMenu {
                                    folded,
                                    show: &mut |d, ui| self.decks[d].deck_menu(ui),
                                    layout: &mut |ui| {
                                        crate::mixer_menu::panel(ui, &mut self.settings);
                                    },
                                },
                            ));
                        } else if let Some((deck, placed)) = row.decks[usize::from(column == 2)] {
                            let view = &mut self.decks[deck];
                            view.place(placed);
                            view.sample_state = state.sample_deck[deck];
                            view.ui(ui, &state.decks[deck], &state.sync, &mut self.outbox);
                            drawn.decks.push((deck, view.card_rect(), view.overflow));
                        } else if let Some(deck) = crate::arrangement::left_empty(
                            arrangement.decks[n],
                            usize::from(column == 2),
                        ) {
                            let place = self.folded_place(ui, deck);
                            drawn.folded.push((deck, place));
                        }
                    });
                }
            });
            self.drawn_rows.push(drawn);
            if below {
                self.row_waves(ui, state, (arrangement.decks[n], true), row_width);
            }
        }
        for (action, trigger) in actions {
            self.execute(action, trigger, state);
        }
        self.apply_picked_input();
    }

    /// The strips of one row's decks, full width, one under the other: each
    /// deck's big view there, the waveform or the stem lanes with their
    /// controls. `below` the decks the seams come before the strips.
    fn row_waves(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (decks, below): ([Option<usize>; 2], bool),
        width: f32,
    ) {
        let t = theme::get(ui.ctx());
        for deck in decks.into_iter().flatten() {
            if let Some(h) = self.decks[deck].parallel_strip() {
                if below {
                    seam(ui);
                }
                ui.allocate_ui(vec2(width, h), |ui| {
                    let wave = theme::card(&t).inner_margin(0).show(ui, |ui| {
                        self.decks[deck].strip_above(ui, &state.decks[deck], h, &mut self.outbox);
                    });
                    self.decks[deck].wave_drop(ui, &wave.response);
                });
                if !below {
                    seam(ui);
                }
            }
        }
    }

    /// What the mixer strips need to know this frame.
    pub(crate) fn prepare_mixer(&mut self) {
        self.mixer.fx_units = self.settings.fx_units;
        self.mixer.inputs = self.engine.as_ref().map_or(0, |e| e.info().inputs);
        self.mixer.live = std::array::from_fn(|d| self.decks.get(d).is_some_and(|deck| deck.live));
        self.mixer.routing = std::array::from_fn(|d| self.settings.input_routing.decks[d]);
        self.mixer.stems = std::array::from_fn(|i| {
            self.decks
                .get(i)
                .and_then(crate::deck_view::DeckView::stem_overlays)
        });
    }
}

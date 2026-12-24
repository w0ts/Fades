use crate::toolkit::Type;
use eframe::egui::{self, Align, FontId, Layout, RichText, Ui, vec2};
use fades_engine::{Command, EngineState, MAX_CLOCK_BPM, MIN_CLOCK_BPM, SyncCommand};

use super::{bar_rows, tempo_box};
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
/// A phone's tempo box, in two cells of its toggles' group: two thirds of
/// the number's size.
pub(super) const PHONE_TEMPO_SIZE: f32 = GLOBAL_TEMPO_SIZE * 2.0 / 3.0;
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
/// The dynamics button under MAIN in the FX row, where room is short.
const FX_ROW_DYNAMICS: f32 = 18.0;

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
fn window_grab(ui: &Ui, movable: bool, height: f32) -> egui::Response {
    let band = eframe::egui::Rect::from_min_size(
        ui.cursor().min,
        eframe::egui::vec2(ui.available_width(), height),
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

/// The master meter's length in the app's bar.
const BAR_METER: f32 = 240.0;
/// How thick the gain reduction line between the master meter's two bars is
/// in the app's bar: thin, but wide enough to grab its threshold mark.
const BAR_DYNAMICS_LINE: f32 = 4.0;
/// How thick each of the master meter's two bars is in the app's bar: the
/// two and the gain reduction line, a point apart, fill a button's height.
const BAR_THICKNESS: f32 = (widgets::TOGGLE_HEIGHT - BAR_DYNAMICS_LINE - 2.0) / 2.0;
/// The main knob's dial in the app's bar: with the room a knob without a
/// caption keeps under it, as tall as a button.
const BAR_KNOB: f32 = widgets::TOGGLE_HEIGHT - crate::toolkit::knob::Caption::None.size().1;
/// Room for the window buttons, which sit in the app's bar on macOS.
const WINDOW_BUTTONS: f32 = 72.0;

/// Where the master section goes. `false`: always in the app's bar, in one
/// row, whether the FX row shows or not; the FX row then holds only its two
/// side panels. Set it to `true` to bring back the earlier layout: the master
/// section between the two FX units while the FX row shows, and in the bar
/// only while it is hidden.
const MASTER_IN_FX_ROW: bool = false;

/// The room the tempo box in the app's bar leaves each side of its number.
const BAR_TEMPO_PAD: f32 = 3.0;

/// The tempo box in the app's bar: tight around its widest number (the
/// digits are all as wide), as tall as the bar's buttons.
fn bar_tempo_size(ui: &Ui) -> egui::Vec2 {
    let text = ui
        .painter()
        .layout_no_wrap(
            "000.00".to_owned(),
            FontId::monospace(GLOBAL_TEMPO_SIZE),
            crate::toolkit::ink::Ink::Text.color(),
        )
        .size();
    crate::toolkit::button::filled_size(ui)
        .unwrap_or_else(|| vec2(text.x + 2.0 * BAR_TEMPO_PAD, widgets::TOGGLE_HEIGHT))
}

/// A break between groups of buttons in a column of equal ones.
fn section_break(ui: &mut Ui) {
    if crate::toolkit::button::filled_size(ui).is_some() {
        ui.add_space(SECTION_GAP);
    }
}

/// The room between the groups of a column of equal buttons.
const SECTION_GAP: f32 = 14.0;
/// The room between the buttons of a row in a phone's column.
pub(super) const PHONE_ROW_GAP: f32 = 4.0;

/// Which part of the master section a row of the app's bar holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BarPart {
    /// Both groups, in one row.
    Both,
    /// The tools, tempo and sync: the first of two rows.
    Tools,
    /// The main knob, dynamics and meter: the second of two rows.
    Master,
}

/// Keeps `width` as measured this frame in `slot`; one more frame is drawn
/// when it changed.
fn remember(ui: &Ui, slot: &mut f32, width: f32) {
    if (width - *slot).abs() > 0.5 {
        *slot = width;
        ui.ctx().request_repaint();
    }
}

impl App {
    /// Whether the master section is drawn in the app's bar this frame (else
    /// it is in the FX row, see [`MASTER_IN_FX_ROW`]).
    pub(crate) fn master_in_bar(&self) -> bool {
        !(MASTER_IN_FX_ROW && self.settings.show_fx)
    }

    /// The app's bar: the window buttons' room, then the master section in
    /// one row (see [`MASTER_IN_FX_ROW`]); on the right the layout and the
    /// tooltips switch, with REC beside "?". When that does not fit across
    /// the window, two rows (see [`super::bar_rows`]): the tools, tempo and
    /// sync on the first, the master section and the right side on the
    /// second.
    pub(crate) fn top_bar(&mut self, ui: &mut Ui, state: &EngineState) {
        self.top_bar_in(ui, state, false);
    }

    /// The bar's controls; `contained`: in a container of their own (the
    /// compact hub's), not in a bar at the window's top, so with no room kept
    /// for the window buttons, and no moving the window by the bar.
    pub(crate) fn top_bar_in(&mut self, ui: &mut Ui, state: &EngineState, contained: bool) {
        let t = theme::get(ui.ctx());
        let full = contained || self.full_screen.is_on();
        let left = ui.cursor().left();
        let span = (left, left + ui.available_width());
        let spacing = ui.spacing().item_spacing.x;
        let at = left + super::full_screen::window_buttons_room(full, WINDOW_BUTTONS);
        let rows = if self.master_in_bar() {
            bar_rows::rows(span, at, self.bar_widths, spacing)
        } else {
            1
        };
        if rows != self.bar_rows {
            self.bar_rows = rows;
            ui.ctx().request_repaint();
        }
        let height = bar_rows::height(rows);
        let grab = window_grab(ui, !full, height);
        widgets::panel_menu(&grab, |ui| self.panels_menu(ui));
        // Each row as tall as its tallest control from the start, so every
        // control of a row is centred on the same line (a plain
        // `horizontal` centres the controls before the tempo screen on a
        // shorter row).
        let size = vec2(ui.available_width(), height);
        ui.allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
            ui.set_min_height(height);
            let row = vec2(ui.available_width(), bar_rows::ROW);
            ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                ui.add_space(super::full_screen::window_buttons_room(
                    full,
                    WINDOW_BUTTONS,
                ));
                let part = if rows == 1 {
                    BarPart::Both
                } else {
                    BarPart::Tools
                };
                if self.master_in_bar() {
                    let bar = ui.max_rect();
                    let area = (bar.left(), bar.right());
                    self.centred_master_row(ui, state, &t, (part, area), !contained);
                }
                if rows == 1 {
                    self.bar_right(ui, state, &t);
                }
            });
            if rows == 2 {
                ui.add_space(bar_rows::ROW_GAP - ui.spacing().item_spacing.y);
                ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
                    let bar = ui.max_rect();
                    let area = (bar.left(), bar.right());
                    self.centred_master_row(ui, state, &t, (BarPart::Master, area), !contained);
                    self.bar_right(ui, state, &t);
                });
            }
        });
    }

    /// The bar in the strip beside a camera housing, in one row as tall as
    /// the strip: the tools left of the housing, the master section and the
    /// right side right of it.
    pub(super) fn bar_around_notch(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        t: &theme::Theme,
        around: super::notch::Around,
    ) {
        if self.bar_rows != 1 {
            self.bar_rows = 1;
            ui.ctx().request_repaint();
        }
        let grab = window_grab(ui, false, around.row);
        widgets::panel_menu(&grab, |ui| self.panels_menu(ui));
        let row = vec2(ui.available_width(), around.row);
        ui.allocate_ui_with_layout(row, Layout::left_to_right(Align::Center), |ui| {
            ui.set_min_height(around.row);
            self.centred_master_row(ui, state, t, (BarPart::Tools, around.tools), true);
            ui.add_space((around.rest.0 - ui.cursor().left()).max(0.0));
            self.centred_master_row(ui, state, t, (BarPart::Master, around.rest), true);
            self.bar_right(ui, state, t);
        });
    }

    /// The bar right of the master section: the update notice (and the
    /// preferences off macOS), then on the right the layout, the tooltips
    /// switch and REC.
    fn bar_right(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) {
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
            // On macOS the window's own green button does it.
            if cfg!(not(target_os = "macos")) {
                self.fullscreen_button(ui, t.accent);
            }
            // As tall as the bar's buttons, its text centred in them.
            ui.scope(|ui| {
                ui.spacing_mut().interact_size.y = widgets::TOGGLE_HEIGHT;
                ui.spacing_mut().button_padding.y = 0.0;
                self.layout_selector(ui);
            });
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
                self.rec_button(ui, t);
            }
            // SET beside REC; it never starts REC.
            if self.master_in_bar() {
                self.set_button(ui, t, false);
            }
            ui.min_rect().width()
        });
        let others = between + right.inner;
        remember(ui, &mut self.bar_widths.others, others);
    }

    /// The master section's `part`, centred in `area` (across the bar,
    /// or a side of a camera housing) from its width at the last frame (one
    /// more frame is drawn when that width changes), clear of the bar's
    /// right side.
    fn centred_master_row(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        t: &theme::Theme,
        (part, area): (BarPart, (f32, f32)),
        icons: bool,
    ) {
        let at = ui.cursor().left();
        let spacing = ui.spacing().item_spacing.x;
        let last = if part == BarPart::Tools {
            self.bar_widths.tools
        } else {
            self.master_row_width
        };
        let right_side = if part == BarPart::Tools {
            0.0
        } else {
            self.bar_widths.others
        };
        let gap = bar_rows::centred_gap(area, at, last, (right_side, spacing));
        ui.add_space(gap);
        let from = ui.cursor().left();
        if part != BarPart::Master {
            // Sync and Share open the tools, a group of their own.
            if icons {
                self.sync_share_icons(ui, t);
                ui.add_space(crate::toolkit::Space::XL);
            }
            self.tools_group(ui, state, t);
            let tools = (ui.cursor().left() - from - spacing).max(0.0);
            remember(ui, &mut self.bar_widths.tools, tools);
        }
        if part == BarPart::Tools {
            return;
        }
        let master_from = ui.cursor().left();
        self.master_group(ui, state);
        let master = (ui.cursor().left() - master_from - spacing).max(0.0);
        remember(ui, &mut self.bar_widths.master, master);
        // The live key readout after the meter, only when the bar has room
        // for it before its right side (measured at the last frame).
        let row = (ui.cursor().left() - from - spacing).max(0.0);
        if self.settings.features.on(Feature::LiveKey) {
            let fits = super::live_key::readout_fits(
                area,
                at,
                (row, Self::live_key_width(ui)),
                spacing,
                self.bar_widths.others,
            );
            if fits {
                self.live_key_readout(ui, bar_rows::ROW);
            }
        }
        let width = (ui.cursor().left() - from - spacing).max(0.0);
        remember(ui, &mut self.master_row_width, width);
    }

    /// Switches the window to full screen and back.
    fn fullscreen_button(&mut self, ui: &mut Ui, accent: egui::Color32) {
        if widgets::toggle(ui, "⤢", self.full_screen.is_on(), accent)
            .on_hover_text(tr("Full screen"))
            .clicked()
        {
            self.full_screen.switch("the button");
        }
    }

    pub(super) fn layout_selector(&mut self, ui: &mut Ui) {
        let active = self.active_layout();
        let shown = self.layout_name_shown();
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
            self.switch_layout(i);
        }
        if manage {
            self.prefs.open_layouts();
        }
    }

    /// The FX row: the left panel (FX unit 1 or the loop recorder) and FX
    /// unit 2, with the master section between them only when
    /// [`MASTER_IN_FX_ROW`] asks for it.
    pub(crate) fn global_row(&mut self, ui: &mut Ui, state: &EngineState) {
        self.prepare_mixer(state);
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

    /// The FX page of a touch screen: the units as cards, as many across as
    /// the room holds (`FxView::touch_page`).
    pub(crate) fn fx_page(&mut self, ui: &mut Ui, state: &EngineState) {
        self.prepare_mixer(state);
        self.fx.set_pattern_steps(&state.fx);
        let recorder = self.settings.global_left_loop_recorder
            && self.settings.features.on(Feature::LoopRecorder);
        if recorder {
            self.loop_recorder_panel(ui, state);
        }
        let letters = std::array::from_fn(|d| self.decks[d].letter());
        let decks = crate::fx_view::Decks {
            count: self.settings.deck_count,
            letters: &letters,
        };
        let units = self.settings.fx_units;
        self.fx
            .touch_page(ui, (units, recorder), &decks, &mut self.outbox);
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
            if !self.mixer.external() {
                self.master_strip(ui, state);
            }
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
                                    (
                                        crate::toolkit::knob::Caption::Full,
                                        crate::toolkit::knob::DIAMETER,
                                    ),
                                    &mut self.outbox,
                                );
                                if !self.mixer.external() {
                                    self.mixer.dynamics(
                                        ui,
                                        &state.mixer,
                                        FX_ROW_DYNAMICS,
                                        &mut self.outbox,
                                    );
                                }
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
            self.set_button(ui, t, false);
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
            self.clock_more(ui, state, t);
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
        self.tempo_screen(ui, state, rect, t, GLOBAL_TEMPO_SIZE);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            // AUTO and MASTER together span the tempo box, edge to edge.
            ui.add_space((GLOBAL_TEMPO_WIDTH - TEMPO_SCREEN.x) / 2.0);
            self.auto_and_master(ui, state, t);
        });
    }

    /// The tempo in `rect`: the clock's, or the master's. A click taps the
    /// clock's tempo (as a controller's tap button does); with the clock as
    /// the tempo master a drag changes it and a double-click types it.
    pub(super) fn tempo_screen(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        rect: egui::Rect,
        t: &theme::Theme,
        font: f32,
    ) {
        let sync = state.sync;
        let clock = sync.master.is_none() && !sync.external;
        let id = ui.make_persistent_id("tempo box");
        if clock && ui.data(|d| d.get_temp::<String>(id)).is_some() {
            self.tempo_typing(ui, id, rect, font);
            return;
        }
        // On a phone the box stands in a column that scrolls: a finger's
        // drag there scrolls it and does not move the tempo.
        let sense = if crate::phone::on(ui.ctx()) {
            egui::Sense::click()
        } else {
            egui::Sense::click_and_drag()
        };
        let response = ui.interact(rect, id, sense);
        let bpm = if clock {
            self.clock_bpm
        } else {
            sync.clock_bpm
        };
        let shown = response.hovered() && clock;
        ui.painter()
            .rect_filled(rect, 0.0, if shown { t.control_hover } else { t.control });
        // While taps are being counted, an outline in the accent.
        if self.tap.engaged() {
            ui.painter().rect_stroke(
                rect,
                0.0,
                egui::Stroke::new(1.0, t.accent),
                egui::StrokeKind::Inside,
            );
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("{bpm:.2}"),
            FontId::monospace(font),
            t.text,
        );
        crate::learn_mode::tag(ui, rect, fades_control::Action::MasterTap);
        match tempo_box::gesture(tempo_box::Pointer::of(&response), clock, sync.external) {
            tempo_box::Gesture::Type => {
                ui.data_mut(|d| d.insert_temp(id, format!("{:.2}", self.clock_bpm)));
            }
            tempo_box::Gesture::Tap => self.master_tap(),
            tempo_box::Gesture::Drag(points) => {
                self.clock_bpm =
                    (self.clock_bpm + f64::from(points) * 0.05).clamp(MIN_CLOCK_BPM, MAX_CLOCK_BPM);
                self.outbox
                    .push(Command::Sync(SyncCommand::SetClockBpm(self.clock_bpm)));
            }
            tempo_box::Gesture::None => {}
        }
        let leader = match sync.master {
            Some(deck) => format!("Tempo master: deck {}", fades_control::deck_letter(deck)),
            None if sync.external => "Tempo master: external MIDI clock".to_owned(),
            None => "Tempo master: internal clock".to_owned(),
        };
        let hint = if sync.external {
            leader
        } else {
            format!(
                "{}\n{leader}",
                tr("Click to tap the tempo, double-click to type it")
            )
        };
        response.on_hover_text(hint);
    }

    /// The clock's tempo typed into the tempo box: Enter or a click
    /// elsewhere sets it, Esc leaves it as it was.
    fn tempo_typing(&mut self, ui: &mut Ui, id: egui::Id, rect: egui::Rect, font: f32) {
        let mut text = ui.data(|d| d.get_temp::<String>(id)).unwrap_or_default();
        let edit = egui::TextEdit::singleline(&mut text)
            .id(id.with("typing"))
            .font(FontId::monospace(font))
            .align(egui::Align2::CENTER_CENTER)
            .margin(egui::Margin::ZERO)
            .desired_width(rect.width());
        let response = ui.put(rect, edit);
        if !response.has_focus() && !response.lost_focus() {
            response.request_focus();
        }
        if response.lost_focus() {
            ui.data_mut(|d| d.remove_temp::<String>(id));
            let cancelled = ui.input(|i| i.key_pressed(egui::Key::Escape));
            if let Some(bpm) = tempo_box::typed(&text).filter(|_| !cancelled) {
                self.clock_bpm = bpm;
                self.outbox
                    .push(Command::Sync(SyncCommand::SetClockBpm(bpm)));
            }
        } else {
            ui.data_mut(|d| d.insert_temp(id, text));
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

    /// The master section's first group in the app's bar: the sync
    /// buttons and the tempo with AUTO and MASTER.
    pub(super) fn tools_group(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) {
        self.snap_quantize(ui, t);
        self.realtime_stems_toggle(ui, t);
        // The tools apart from the sync buttons, in the bar as in a column.
        ui.add_space(SECTION_GAP);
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
        self.clock_extras(ui, state, t);
        section_break(ui);
        let (rect, _) = ui.allocate_exact_size(bar_tempo_size(ui), egui::Sense::hover());
        self.tempo_screen(ui, state, rect, t, GLOBAL_TEMPO_SIZE);
        self.auto_and_master(ui, state, t);
    }

    /// The same controls for a touch column: the toggles `columns` across (a
    /// phone's one, a tablet's two), a tablet's gear across the whole width and
    /// its tempo (a phone's stand at the column's foot), then AUTO and MASTER
    /// side by side; each row `row` tall and the groups `gap` apart.
    pub(super) fn tools_group_pairs(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        t: &theme::Theme,
        (row, gap): (f32, f32),
        columns: f32,
    ) {
        let width = ui.available_width();
        let phone = crate::phone::on(ui.ctx());
        ui.spacing_mut().item_spacing.x = PHONE_ROW_GAP;
        let across = |n: f32| ((width - (n - 1.0) * PHONE_ROW_GAP) / n).floor();
        crate::toolkit::button::fill_size(ui, vec2(across(columns), row), |ui| {
            ui.horizontal_wrapped(|ui| {
                self.snap_quantize(ui, t);
                self.realtime_stems_toggle(ui, t);
                let external = self.settings.features.on(Feature::ExternalSync);
                if external && self.settings.clock_source_link {
                    self.link_toggles(ui, t.accent);
                } else if external {
                    self.ext_button(ui, &state.sync, t.accent);
                }
                if external && self.settings.midi_clock_send {
                    self.midi_clock_resync(ui, t.accent);
                }
                // REC and SET close the group (off a touch screen they are the
                // master strip's and the bar's). SET takes what its row has
                // left, so an odd number of toggles leaves no gap.
                if super::hub::phone_library(ui.ctx()) {
                    if self.phone_rec_in_column() {
                        self.rec_button_sized(ui, t, true);
                    }
                    self.set_button(ui, t, true);
                }
            });
        });
        if super::hub::phone_library(ui.ctx()) && !phone {
            self.hub_gear_button(ui, vec2(width, row));
        }
        ui.add_space(gap);
        if !phone {
            crate::toolkit::button::fill_size(ui, vec2(width, row), |ui| {
                let (rect, _) = ui.allocate_exact_size(bar_tempo_size(ui), egui::Sense::hover());
                self.tempo_screen(ui, state, rect, t, GLOBAL_TEMPO_SIZE);
            });
        }
        crate::toolkit::button::fill_size(ui, vec2(across(2.0), row), |ui| {
            ui.horizontal(|ui| self.auto_and_master(ui, state, t));
        });
    }

    /// The master section's second group in the app's bar (REC goes to the
    /// bar's right side): MAIN and the dynamics button, then the master
    /// meter over the dynamics line.
    pub(super) fn master_group(&mut self, ui: &mut Ui, state: &EngineState) {
        // In a space a button's height, centred on the row like the buttons.
        let knob = vec2(
            crate::toolkit::knob::width(BAR_KNOB),
            widgets::TOGGLE_HEIGHT,
        );
        ui.allocate_ui_with_layout(knob, Layout::left_to_right(Align::Center), |ui| {
            self.mixer.main_volume(
                ui,
                (crate::toolkit::knob::Caption::None, BAR_KNOB),
                &mut self.outbox,
            );
        });
        if self.mixer.external() {
            return;
        }
        self.mixer
            .dynamics(ui, &state.mixer, widgets::TOGGLE_HEIGHT, &mut self.outbox);
        let meter = vec2(BAR_METER, widgets::TOGGLE_HEIGHT);
        ui.allocate_ui_with_layout(meter, Layout::top_down(Align::Min), |ui| {
            self.master_meter(ui, state, BAR_METER, (BAR_THICKNESS, BAR_DYNAMICS_LINE));
        });
    }

    /// The clock's less used controls, in a panel under "⋯": the metronome
    /// tick and the MIDI clock's start/stop.
    fn clock_more(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) {
        let more = ui
            .add(crate::toolkit::Button::new("⋯").lit(state.master_tick))
            .on_hover_text(tr("Metronome tick and MIDI clock start"));
        egui::Popup::menu(&more)
            .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 3.0;
                    self.clock_extras(ui, state, t);
                });
            });
    }

    /// The clock's less used controls themselves: the MIDI clock's
    /// start/stop and the metronome tick (a click on the tempo box taps
    /// the tempo; the MIDI clock's offsets are in the preferences).
    fn clock_extras(&mut self, ui: &mut Ui, state: &EngineState, t: &theme::Theme) {
        let tick = widgets::icon_toggle(
            ui,
            crate::toolkit::Icon::MetronomeTick,
            state.master_tick,
            t.accent,
        );
        crate::learn_mode::tag(ui, tick.rect, fades_control::Action::MasterTick);
        if tick.on_hover_text(tr("Metronome tick")).clicked() {
            self.outbox.push(Command::MasterTick(!state.master_tick));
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
        let wanted = self.settings.audio_config().device;
        let health = &mut self.audio_health;
        ui.horizontal(|ui| match &mut self.engine {
            Ok(engine) => {
                let stats = engine.controller().stats();
                let dropouts = health.dropouts(&stats);
                let load = health.load(&stats, std::time::Instant::now());
                let dim = |text: String| RichText::new(text).size(Type::CAPTION).color(t.text_dim);
                let (dot, words) = if engine.lost() {
                    (t.danger, crate::audio_trouble::lost(wanted.as_deref()))
                } else if engine.resting() {
                    (t.text_dim, "audio idle".to_owned())
                } else if dropouts.none() {
                    (t.play, "audio ok".to_owned())
                } else {
                    (t.danger, "dropouts".to_owned())
                };
                let figures = egui::UiBuilder::new().sense(egui::Sense::click());
                let figures = ui.scope_builder(figures, |ui| {
                    // A click clears the figures, it does not select them.
                    ui.style_mut().interaction.selectable_labels = false;
                    ui.horizontal(|ui| {
                        ui.label(RichText::new("●").color(dot).size(Type::SMALL));
                        // The device, sample rate, buffer and latency are in
                        // the preferences; the bar keeps what changes while
                        // playing.
                        ui.label(dim(words));
                        ui.label(dim(format!("load {load:>3} %")).monospace());
                        ui.label(dim(format!(
                            "xruns {} · overruns {}",
                            dropouts.xruns, dropouts.overruns
                        )));
                    });
                });
                let figures = figures
                    .response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_text(tr("Click to clear the dropouts counted"));
                if figures.clicked() {
                    health.clear(&stats);
                }
            }
            Err(e) if e == super::settings::RESTARTING => {
                ui.colored_label(t.text_dim, tr("The sound is starting again…"));
            }
            Err(e) => {
                ui.colored_label(t.danger, e.as_str());
            }
        });
    }

    /// The decks analysing the track they loaded, as one job of the status
    /// row (how far is not known).
    pub(super) fn deck_analysis_job(&self) -> Option<crate::background_jobs::Job> {
        let decks: Vec<char> = self
            .decks
            .iter()
            .filter(|d| d.is_analysing())
            .map(crate::deck_view::DeckView::letter)
            .collect();
        let text = crate::deck_view::analysing_text(&decks)?;
        Some(crate::background_jobs::Job::new(
            crate::background_jobs::JobKind::DeckAnalysis,
            &text,
        ))
    }

    pub(crate) fn status_row(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            self.status_bar(ui);
            self.browser.list_status(ui);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                #[cfg(not(target_os = "macos"))]
                self.browser.import_buttons(ui);
                let decks: Vec<_> = self.deck_analysis_job().into_iter().collect();
                self.browser.progress(ui, &decks);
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

    /// As soon as one deck of a row (A/B, C/D) on display shows its big
    /// view in a strip, the row's other deck on display does too, as tall
    /// (`deck_view::strip::shared`); each row on its own, as each keeps
    /// its own big view. Only how the decks show: their stored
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
        for lead in (0..asked.len()).step_by(2) {
            let row = lead..(lead + 2).min(asked.len());
            let given = crate::deck_view::strip::shared(&asked[row.clone()]);
            for (deck, wave) in self.decks[row].iter_mut().zip(given) {
                deck.give_strip(wave);
            }
        }
    }

    /// Where the decks and the mixer go in rows `width` wide: worked out
    /// from what each deck and channel shows, before anything is drawn.
    pub(crate) fn layout_plan(&self, width: f32) -> crate::layout_plan::Plan {
        self.layout_plan_in(width, self.decks_room)
    }

    /// [`Self::layout_plan`] with `room` for the block's height.
    pub(crate) fn layout_plan_in(&self, width: f32, room: f32) -> crate::layout_plan::Plan {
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
            room,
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
            FontId::proportional(Type::CAPTION),
            theme::get(ui.ctx()).text_dim,
        );
        widgets::panel_menu(&response, |ui| self.decks[deck].deck_menu(ui));
        rect
    }

    pub(crate) fn decks_and_mixer(&mut self, ui: &mut Ui, state: &EngineState) {
        self.prepare_mixer(state);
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
            let left = ui.cursor().left();
            let tint = crate::deck_tint::Tint::of_row(
                self.settings.deck_tint,
                self.settings.deck_tint_cover,
                [0, 1].map(|side| row.decks[side].map(|(deck, _)| deck)),
                egui::Rangef::new(left, left + row_width),
            );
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
                            self.mixer.tint = tint;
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
                            view.tint = tint;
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
        if let Some(last) = plan.rows.last() {
            let left = ui.cursor().left();
            let across = egui::Rangef::new(left, left + row_width);
            self.strip_edges(ui, self.decks_top + last.top, across);
        }
        for (action, trigger) in actions {
            self.execute(action, trigger, state);
        }
        self.apply_picked_input();
    }

    /// The strips of one row's decks, full width, one under the other: each
    /// deck's big view there, the waveform or the stem lanes with their
    /// controls. `below` the decks the seams come before the strips.
    pub(super) fn row_waves(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (decks, below): ([Option<usize>; 2], bool),
        width: f32,
    ) {
        let t = theme::get(ui.ctx());
        if let Some((a, b, h, shared)) = self.interleaved(decks) {
            if below {
                seam(ui);
            }
            ui.allocate_ui(vec2(width, h), |ui| {
                theme::card(&t).inner_margin(0).show(ui, |ui| {
                    let whole =
                        egui::Rect::from_min_size(ui.cursor().min, vec2(ui.available_width(), h));
                    ui.allocate_rect(whole, egui::Sense::hover());
                    for (deck, upper) in [(a, true), (b, false)] {
                        let state = &state.decks[deck];
                        self.decks[deck].strip_interleaved(
                            ui,
                            state,
                            (whole, upper, shared),
                            &mut self.outbox,
                        );
                    }
                });
            });
            if !below {
                seam(ui);
            }
            return;
        }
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

    /// The two decks of a row whose strips show as one, interleaved, its
    /// height (as tall as both strips stacked) and how they share it: when both decks can
    /// ([`crate::deck_view::DeckView::interleaves`]).
    fn interleaved(
        &self,
        decks: [Option<usize>; 2],
    ) -> Option<(usize, usize, f32, crate::deck_view::Shared)> {
        let [Some(a), Some(b)] = decks else {
            return None;
        };
        let (one, two) = (&self.decks[a], &self.decks[b]);
        if !(one.interleaves() && two.interleaves()) {
            return None;
        }
        let shared = crate::deck_view::Shared {
            stems: one.interleaves_stems() && two.interleaves_stems(),
            controls: one.strip_controls() || two.strip_controls(),
            small: one.small_strip() || two.small_strip(),
        };
        // Two strips stacked have one border more between them.
        let height = one.parallel_strip()? + two.parallel_strip()? + theme::BORDER;
        Some((a, b, height, shared))
    }

    /// What the mixer strips need to know this frame.
    pub(crate) fn prepare_mixer(&mut self, state: &EngineState) {
        for (deck, &peaks) in self.decks.iter_mut().zip(&state.stem_peaks) {
            deck.stem_peaks = peaks;
        }
        self.mixer.fx_units = self.settings.fx_units;
        self.mixer.inputs = self.engine.as_ref().map_or(0, |e| e.info().inputs);
        crate::mixer_view::read_peaks(
            self.engine.as_ref().ok().and_then(|e| e.input_meters()),
            &mut self.mixer.input_peaks,
        );
        self.mixer.live = std::array::from_fn(|d| self.decks.get(d).is_some_and(|deck| deck.live));
        self.mixer.no_key = std::array::from_fn(|d| {
            self.decks
                .get(d)
                .is_some_and(|deck| deck.live || deck.dn2.look.is_some())
        });
        // Only the touch hub's Mixer page has both (`hub_frame` sets it).
        self.mixer.stem_place = crate::mixer_layout::StemPlace::Switch;
        self.mixer.stems = std::array::from_fn(|i| {
            self.decks
                .get(i)
                .and_then(crate::deck_view::DeckView::stem_overlays)
        });
        self.mixer.stems_usable = std::array::from_fn(|i| {
            self.decks
                .get(i)
                .is_some_and(crate::deck_view::DeckView::stems_usable)
        });
        self.mixer.stem_meters = std::array::from_fn(|i| {
            std::array::from_fn(|stem| self.decks.get(i).map_or(0.0, |d| d.stem_meter(stem)))
        });
    }
}

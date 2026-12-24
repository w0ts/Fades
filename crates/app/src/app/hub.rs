//! The compact hub's drawing (rules in `crate::hub`): the bar's controls in
//! a container of their own, then one thing on the screen: the mixer with a
//! column of buttons on its right (the decks, the FX, the library, the
//! preferences), or the screen one of them opened, with a back button.

use crate::toolkit::{Space, Type};
use eframe::egui::{self, Align, CentralPanel, Layout, Panel, Ui, vec2};
use fades_engine::{DECKS, EngineState};

use super::DrawnRow;
use crate::deck_view::heights;
use crate::hub::{self, Slide};
use crate::i18n::tr;
use crate::learn_mode::live;
use crate::mixer_layout::{self, CARD_MARGINS, RowMixer, STRIP_GAP};
use crate::suggest_panel;
use crate::{App, theme, watchdog};

/// What a phone's main screen shows of its decks: a pair (A/B or C/D) with
/// waves and stem controls, or all of them without. Only for the session.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum PhoneShows {
    #[default]
    Pair,
    All,
}

/// How the hub drew last frame.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum HubForm {
    Desktop,
    Phone,
}

impl HubForm {
    fn of(phone: bool) -> Self {
        if phone { Self::Phone } else { Self::Desktop }
    }
}

/// A button of the hub's column: big enough for a finger, and never taller
/// or wider than is good to look at.
pub(super) const BUTTON_HEIGHT: f32 = 48.0;
/// The width of the column of buttons: one button, every control on its own row.
const HUB_COLUMN: f32 = 104.0;
/// The column on a phone: wide enough for three toggles or AUTO and MASTER across (a
/// phone has the width, not the height).
const PHONE_HUB_COLUMN: f32 = 140.0;
/// The space between a phone's buttons.
pub(super) const PHONE_GAP: f32 = 1.5;
/// The space between an iPad's buttons, which stand in groups.
pub(super) const TOUCH_GROUP_GAP: f32 = Space::XS;
/// The extra room between an iPad's screen buttons and the controls under
/// them, on top of `TOUCH_GROUP_GAP` (6 + 2 = 8 pt).
const TOUCH_SECTION_GAP: f32 = Space::M;
/// The extra room between a phone's column of buttons (Main / AB / CD,
/// Library, FX, the gear) and the controls under them (snap, quantize,
/// tempo...), on top of `PHONE_GAP`: a finger aiming at one does not hit the
/// other (12 + 4 = 16 pt).
const PHONE_SECTION_GAP: f32 = 0.0;
/// What a button of the touch screens' deck choice asks the main screen to show.
#[derive(Clone, Copy, PartialEq, Eq)]
enum MainChoice {
    Ab,
    Cd,
    All,
}
/// The back button over a screen's top left corner, and the room the screens
/// with text there leave under it.
const BACK_WIDTH: f32 = 44.0;
const BACK_HEIGHT: f32 = 34.0;
/// The master strip's width, and the height of what stands over its fader.
const MASTER_WIDTH: f32 = 96.0;
/// A phone has no master strip: its main fader stands in the island's strip
/// of the mixer screen, its meters in the strip at the right edge.
const PHONE_MASTER_WIDTH: f32 = 0.0;
const MASTER_HEAD: f32 = 24.0;
/// The width of the gain-reduction bar beside the master meter.
const DYNAMICS_WIDTH: f32 = 18.0;
/// The space between the buttons, and between them and the mixer.
const GAP: f32 = 8.0;
/// How long the FX page the hardware brought up stays after its last touch.
const FX_PAGE_STAY: std::time::Duration = std::time::Duration::from_secs(1);
/// The least height of the right column's buttons: a finger's.
const TOUCH_BUTTON: f32 = 44.0;
/// The master strip's dynamics button: twice a toggle's height.
const DYNAMICS_HEIGHT: f32 = 2.0 * crate::widgets::TOGGLE_HEIGHT;
impl App {
    /// Whether the compact hub is the layout: always on a touch device, a
    /// choice elsewhere.
    pub(crate) fn compact_hub(&self) -> bool {
        cfg!(target_os = "ios") || self.settings.compact_hub
    }

    /// A track loaded from the library opens its deck's screen in the hub.
    pub(crate) fn show_deck_after_load(&mut self, deck: usize) {
        self.browser.set_load_target(None);
        if !self.compact_hub() {
            return;
        }
        // Back to the screen the library was opened from, or to the one that
        // shows the deck when that one does not.
        let from = self.hub_before_library.take();
        let count = self.settings.deck_count.min(DECKS);
        self.hub_slide = match from {
            Some(Slide::Deck(shown)) if shown != deck && deck < count => Some(Slide::Deck(deck)),
            other => other,
        };
        if self.hub_slide.is_none() && self.settings.hub_main {
            self.show_deck_on_main(deck);
        }
    }

    /// The A/B or C/D pair of the main screen follows the controller's deck
    /// layer buttons (a change of the layers, not their state), on a phone
    /// and a tablet alike; on the four decks nothing switches.
    fn follow_controller_layers(&mut self) {
        // A controller that is gone (or flickering in and out) changes
        // nothing: only a real move of its layer does.
        let Some(now) = self
            .controls
            .as_ref()
            .and_then(crate::controls::Controls::layer_pair)
        else {
            return;
        };
        let before = self.layers_seen.replace(now);
        let Some(before) = before.filter(|b| *b != now) else {
            return;
        };
        // Either side's layer button counts: the side that moved decides.
        let side = usize::from(before[0] == now[0]);
        let upper = now[side] >= 2;
        if self.settings.deck_count.min(DECKS) <= 2 {
            return;
        }
        // On all four decks the screen has nothing to switch to.
        if self.shows_four(self.hub_form == HubForm::Phone) {
            return;
        }
        log::info!("hub: layers {before:?} -> {now:?}: main screen follows");
        self.settings.main_cd = upper;
    }

    /// Makes the performance screen show `deck`: the other pair (nothing to do
    /// on the four decks).
    pub(super) fn show_deck_on_main(&mut self, deck: usize) {
        let phone = self.hub_form == HubForm::Phone;
        let first = self.main_first(phone);
        if (first..first + self.main_deck_count(phone)).contains(&deck) {
            return;
        }
        log::info!("hub: deck {deck} shown on the main screen");
        self.settings.main_cd = deck >= 2;
    }

    /// Leaves the screen's unsafe edges (the status bar, the notch, the home
    /// indicator) to the system: touches there never reach the app. No
    /// room is taken where the insets are zero (the desktop). `bottom`:
    /// whether the foot is left too; the hub's mixer screen runs its panels
    /// down to the edge instead, with the controls above the inset.
    ///
    /// On a phone the screen's own colour fills the whole window first (no
    /// black bar where the insets are), and the panels leave `phone_margins`:
    /// the full inset on the right (the column of buttons) and on the left;
    /// the island's strip (covers, the library's two buttons, the mixer's
    /// fader) is as wide on every screen.
    ///
    /// The inset opposite the island (`phone::meter_side`) is the meter strip
    /// of the mixer and Main screens: the master's levels, the compressor's
    /// gain reduction and its threshold, in `strip_width`.
    pub(crate) fn keep_out_of_safe_area(&mut self, ui: &mut Ui, state: &EngineState, bottom: bool) {
        let mut insets = ui.ctx().input(egui::InputState::safe_area_insets).0;
        // The setup has the screen to itself: no strips beside it.
        let phone = crate::phone::on(ui.ctx()) && !self.full_page();
        if phone {
            insets = crate::phone::phone_margins(insets, crate::phone::metrics(ui.ctx())).controls;
        }
        let strip = phone
            && !self.mixer.external()
            && matches!(self.hub_slide, None | Some(Slide::Library | Slide::Fx));
        self.mixer.master_meters.clear();
        self.mixer.master_strip = None;
        if phone {
            let t = theme::get(ui.ctx());
            ui.painter()
                .rect_filled(ui.ctx().viewport_rect(), 0.0, t.surface);
            debug_assert_eq!(crate::phone::meter_side(), crate::phone::Side::Right);
        }
        let empty = egui::Frame::new();
        if insets.top > 0.0 {
            Panel::top("safe top")
                .frame(empty)
                .exact_size(insets.top)
                .show(ui, |_| {});
        }
        if bottom && insets.bottom > 0.0 {
            Panel::bottom("safe bottom")
                .frame(empty)
                .exact_size(insets.bottom)
                .show(ui, |_| {});
        }
        if insets.left > 0.0 {
            Panel::left("safe left")
                .frame(empty)
                .exact_size(insets.left)
                .show(ui, |ui| {
                    // Only the decks screen has them, of the pair it shows.
                    if phone && self.hub_slide.is_none() && self.settings.hub_main {
                        self.phone_covers(ui);
                    } else if phone && self.hub_slide == Some(Slide::Library) {
                        self.phone_island_buttons(ui);
                    } else if phone && self.hub_slide.is_none() && !self.settings.hub_main {
                        self.phone_island_fader(ui);
                    }
                });
        }
        if insets.right > 0.0 {
            Panel::right("safe right")
                .frame(empty)
                .exact_size(insets.right)
                .show(ui, |ui| {
                    if strip {
                        self.phone_meter_strip(ui, state, insets.bottom);
                    }
                });
        }
    }

    /// Opens the library to load onto `deck`.
    pub(super) fn open_library_for(&mut self, deck: usize) {
        if self.hub_slide != Some(Slide::Library) {
            self.toggle_library();
        }
        self.browser.set_load_target(Some(deck));
    }

    /// The covers of the two decks the decks screen shows (A and B, or C and
    /// D) in the island's strip, the first over the second, each filling its
    /// half (cropped): a tap opens the library to load there.
    fn phone_covers(&mut self, ui: &mut Ui) {
        let panel = ui.max_rect();
        let t = theme::get(ui.ctx());
        let first = self.main_first(true);
        let decks = self
            .settings
            .deck_count
            .min(DECKS)
            .saturating_sub(first)
            .min(2);
        let half = panel.height() / 2.0;
        for (n, deck) in (first..first + decks).enumerate() {
            let rect = egui::Rect::from_min_size(
                egui::pos2(panel.left(), panel.top() + half * n as f32),
                vec2(panel.width(), half),
            )
            .shrink(1.0);
            let response = ui.interact(
                rect,
                ui.scope_id().with(("island cover", deck)),
                egui::Sense::click(),
            );
            match self.decks[deck].cover_handle(ui.ctx()) {
                Some(texture) => crate::covers::paint_filled(ui.painter(), rect, &texture),
                None => crate::covers::paint(ui.painter(), rect, None, t.deck(deck)),
            }
            if response.clicked() {
                self.open_library_for(deck);
            }
        }
    }

    /// The meter strip in the panel `ui`: the vertical middle of the screen,
    /// a corner's radius clear of the rounded corners at both ends.
    fn phone_meter_strip(&mut self, ui: &mut Ui, state: &EngineState, foot: f32) {
        let panel = ui.max_rect();
        let screen = ui.ctx().viewport_rect();
        let corner = crate::phone::metrics(ui.ctx()).corner;
        let rect = egui::Rect::from_x_y_ranges(
            panel.x_range(),
            (screen.top() + corner)..=(screen.bottom() - foot.max(corner)),
        );
        // COMP+LIM at the foot of the strip, a finger tall.
        let row = crate::phone::metrics(ui.ctx()).row.min(rect.height() / 4.0);
        let (meters, button) = (
            egui::Rect::from_min_max(
                rect.min,
                egui::pos2(rect.right(), rect.bottom() - row - PHONE_GAP),
            ),
            egui::Rect::from_min_max(egui::pos2(rect.left(), rect.bottom() - row), rect.max),
        );
        self.mixer
            .meter_strip(ui, &state.mixer, meters, &mut self.outbox);
        let mut child = ui.new_child(egui::UiBuilder::new().max_rect(button));
        self.mixer.dynamics_sized(
            &mut child,
            &state.mixer,
            (button.width(), row),
            &mut self.outbox,
        );
    }

    /// `hub_mixer`, the Mixer page of a tablet (`page`) with the EQ and the
    /// stem volumes together when its room allows both; otherwise, and on
    /// the other screens, the STEM switch of each strip chooses.
    fn plan_hub_mixer(
        &mut self,
        space: (f32, f32),
        page: bool,
        phone: bool,
    ) -> (Vec<usize>, RowMixer, f32, f32) {
        if page && !phone {
            self.mixer.stem_place = mixer_layout::StemPlace::Beside;
            let planned = self.hub_mixer(space, phone);
            if planned.1.stems == mixer_layout::StemPlace::Beside {
                return planned;
            }
        }
        self.mixer.stem_place = mixer_layout::StemPlace::Switch;
        self.hub_mixer(space, phone)
    }

    /// The mixer's strips, in deck order, and the form and height they take
    /// in `height`: the least the strips need when that is more.
    /// A phone has no room for the crossfader: it is neither drawn nor given
    /// room there (the setting itself is left as it is).
    pub(super) fn hub_mixer(
        &self,
        (width, height): (f32, f32),
        phone: bool,
    ) -> (Vec<usize>, RowMixer, f32, f32) {
        let order = mixer_order(self.settings.deck_count.min(DECKS));
        let channels: Vec<_> = order.iter().map(|&d| self.mixer.channel(d)).collect();
        let (facts, crossfader) = (self.mixer.facts(), self.settings.show_crossfader && !phone);
        // The crossfader's own card takes a margin and a gap more.
        let spare = if crossfader {
            CARD_MARGINS + mixer_layout::CROSSFADER_GAP
        } else {
            0.0
        };
        let height = (height - spare).max(0.0);
        // Three columns a strip where the width allows (landscape), the two
        // columns of the other layouts where it does not.
        let three = mixer_layout::Form {
            layout: mixer_layout::Layout::Three,
            side: true,
        };
        // The stem volumes' column beside every EQ (`MixerView::stems_beside`)
        // needs the three-column strips and their room.
        let stems_extra = if self.mixer.stem_place == mixer_layout::StemPlace::Beside {
            order.len() as f32 * mixer_layout::stem_column_width()
        } else {
            0.0
        };
        let fits = |form: mixer_layout::Form| {
            let extra = if form == three { stems_extra } else { 0.0 };
            let strips = (order.len(), mixer_layout::gone_count(&channels, facts));
            let wide =
                mixer_layout::row_width_of(form.layout, form.side, strips) + CARD_MARGINS + extra;
            let tall = mixer_layout::least_height_in(&channels, facts, crossfader, form);
            wide <= width && tall <= height
        };
        let single = mixer_layout::Form {
            layout: mixer_layout::Layout::Single,
            side: true,
        };
        let picked = mixer_layout::pick(&channels, facts, (height, crossfader), false);
        let form = [three, single, picked]
            .into_iter()
            .chain(
                [mixer_layout::Layout::Compact, mixer_layout::Layout::Mini]
                    .map(|layout| mixer_layout::Form { layout, side: true }),
            )
            .find(|&form| fits(form))
            .unwrap_or(picked);
        let least = mixer_layout::least_height_in(&channels, facts, crossfader, form);
        let height = height.max(least);
        let mut row = mixer_layout::row_mixer_in((&channels, facts), (height, crossfader), form);
        row.xf_card = true;
        if self.mixer.stem_place == mixer_layout::StemPlace::Beside && form == three && fits(three)
        {
            row.width += stems_extra;
            row.stems = mixer_layout::StemPlace::Beside;
        }
        (order, row, height + spare, least)
    }

    /// Every screen's panels reach the screen's foot, its controls stop
    /// above the home indicator: the room under them, which the screen
    /// fills with its own colour (no empty bar).
    /// How far above the screen's bottom edge the controls end: the system's
    /// inset, and on a phone only `phone::EDGE_MARGIN` of it.
    fn floor_margin(ctx: &egui::Context) -> f32 {
        let insets = ctx.input(egui::InputState::safe_area_insets).0;
        if crate::phone::on(ctx) {
            crate::phone::phone_margins(insets, crate::phone::metrics(ctx))
                .controls
                .bottom
        } else {
            insets.bottom
        }
    }

    fn hub_foot(&mut self, ui: &Ui) -> f32 {
        let foot = Self::floor_margin(ui.ctx());
        self.mixer.foot = foot;
        foot
    }

    /// The decks draw as performance decks on the main screen only, and
    /// take their strip above them from it.
    fn hub_decks_start(&mut self) {
        for deck in &mut self.decks {
            deck.set_touch_hub(true);
            deck.set_perform(crate::deck_view::Perform::Off);
            deck.set_strip_height(None);
            deck.set_bottom_margin(None);
            // Every deck's big wave stands above the decks, on every screen.
            deck.give_strip(crate::deck_view::WaveAbove::Big);
        }
    }

    /// Off the hub the decks go back to the desktop's own look: what the hub
    /// sets on them (the touch look, the performance form). The strips' heights
    /// are the desktop's already (`strip_size`).
    pub(crate) fn hub_decks_end(&mut self) {
        for deck in &mut self.decks {
            deck.set_touch_hub(false);
            deck.set_perform(crate::deck_view::Perform::Off);
        }
    }

    /// The tab bar's panel along the top of the screen.
    fn hub_tabs_panel(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        decks: (&[usize], [bool; DECKS]),
        width: f32,
    ) {
        Panel::top("hub tabs")
            .frame(egui::Frame::new())
            .exact_size(BUTTON_HEIGHT)
            .show(ui, |ui| self.hub_tab_bar(ui, state, decks, width));
    }

    /// Whether the library is what the window shows: the compact hub's
    /// Library page, or the desktop's maximized browser.
    pub(crate) fn browsing(&self) -> bool {
        if self.compact_hub() {
            self.hub_slide == Some(Slide::Library)
        } else {
            self.browser_maximized
        }
    }

    /// A control of the hardware played an FX unit: the FX page comes up,
    /// and goes back to the screen it came from one second after the last
    /// touch (the compact hub only).
    pub(crate) fn show_fx_page(&mut self) {
        if !self.compact_hub() {
            return;
        }
        let until = std::time::Instant::now() + FX_PAGE_STAY;
        let from = match self.fx_back {
            Some((from, _)) if self.hub_slide == Some(Slide::Fx) => from,
            _ if self.hub_slide == Some(Slide::Fx) => {
                // Opened by hand: it stays.
                return;
            }
            _ => self.hub_slide,
        };
        self.fx_back = Some((from, until));
        self.hub_slide = Some(Slide::Fx);
    }

    /// Back from the FX page the hardware brought up, once its time is out.
    fn fx_page_return(&mut self, ctx: &egui::Context) {
        let Some((from, until)) = self.fx_back else {
            return;
        };
        if self.hub_slide != Some(Slide::Fx) {
            // The user went elsewhere.
            self.fx_back = None;
        } else if std::time::Instant::now() >= until {
            self.hub_slide = from;
            self.fx_back = None;
        } else {
            ctx.request_repaint_after(until - std::time::Instant::now());
        }
    }

    pub(crate) fn hub_frame(&mut self, ui: &mut Ui, state: &EngineState) {
        self.hub_form = HubForm::of(crate::phone::on(ui.ctx()));
        self.fx_page_return(ui.ctx());
        self.follow_controller_layers();
        self.watchdog_phase(watchdog::Phase::Panels);
        let room = ui.available_rect_before_wrap();
        let main = self.hub_slide.is_none() && self.settings.hub_main;
        let foot = self.hub_foot(ui);
        self.prepare_mixer(state);
        self.feed_live_views();
        let live: Vec<bool> = self.decks.iter().map(|d| d.live).collect();
        let count = self.settings.deck_count;
        let folded: [bool; DECKS] =
            std::array::from_fn(|d| crate::arrangement::folded(d, count, &live));
        self.hub_slide = hub::still_open(self.hub_slide, count, |d| folded[d]);
        if !matches!(self.hub_slide, Some(Slide::Deck(_))) {
            self.hub_trim = 0.0;
        }
        // What the master strip and the buttons leave goes to the mixer.
        let beside = master_width(ui.ctx()) + hub_column(ui.ctx()) + 5.0 * GAP;
        let fx = self
            .hub_fx_row
            .filter(|_| self.hub_slide.is_none() && !main)
            .unwrap_or(0.0);
        self.hub_decks_start();
        let space = (
            room.width() - beside,
            (room.height() - BUTTON_HEIGHT - fx - foot).max(0.0),
        );
        let page = self.hub_slide.is_none() && !main;
        let planned = self.plan_hub_mixer(space, page, crate::phone::on(ui.ctx()));
        let (order, row, height, _) = planned;
        let row = row.widened(
            room.width() - beside - (row.width + CARD_MARGINS),
            order.len(),
        );
        self.watchdog_phase(watchdog::Phase::Browser);
        let (playing, master) = self.prepare_browser(state);
        self.drawn_rows.clear();
        let mut drawn = DrawnRow::default();
        self.watchdog_phase(watchdog::Phase::Centre);
        // The main screen has no tab bar (its buttons are in the column).
        // Nor has the library when it is reached from the main screen: the
        // column of buttons stays on its right.
        // A touch screen's library always has the column beside it.
        let side = main_side(self.settings.hub_main, self.hub_slide)
            || (phone_library(ui.ctx())
                && matches!(self.hub_slide, Some(Slide::Library | Slide::Fx)));
        let tabs = if main { 0.0 } else { BUTTON_HEIGHT };
        // A touch screen's column of buttons stands in the same place on every
        // screen: at the right, from the very top (the mixer's and a deck's
        // tabs and screens take what is left of the width).
        let column_panel = phone_library(ui.ctx()) && !side;
        if column_panel {
            self.hub_column_panel(ui, state, room.height() - foot);
        }
        if !side {
            self.hub_tabs_panel(ui, state, (&order, folded), row.width + CARD_MARGINS);
        }
        if let Some(slide) = self.hub_slide {
            let side = side && matches!(slide, Slide::Library | Slide::Fx);
            let high = if side { room.height() - foot } else { 0.0 };
            self.hub_slide_screen(ui, state, (slide, high), (playing, master), &mut drawn);
        } else {
            if self.hub_fx_row.is_some() && !main {
                self.hub_fx_panel(
                    ui,
                    state,
                    room.height() * 0.45,
                    row.width + CARD_MARGINS + master_width(ui.ctx()) + ui.spacing().item_spacing.x,
                );
            }
            CentralPanel::default()
                .frame(egui::Frame::new())
                .show(ui, |ui| {
                    if main {
                        let heights = (room.height() - tabs, foot);
                        self.hub_main_start(ui, state, heights, (folded, &mut drawn));
                        return;
                    }
                    // The mixer is laid out for the room there is; when even
                    // its smallest form is taller, the screen scrolls (a touch
                    // screen never does: a finger on a fader would drag it).
                    let mut scrolled = |ui: &mut Ui| {
                        let column =
                            (!column_panel).then(|| room.height() - BUTTON_HEIGHT - fx - foot);
                        self.hub_mixer_row(
                            ui,
                            state,
                            (&order, &row, height),
                            (folded, column),
                            &mut drawn,
                        );
                    };
                    if column_panel {
                        scrolled(ui);
                    } else {
                        egui::ScrollArea::vertical().show(ui, scrolled);
                    }
                });
        }
        if side && matches!(self.hub_slide, Some(Slide::Library | Slide::Fx)) {
            paint_library_foot(ui, room, foot);
        }
        self.hub_tasks(ui.ctx());
        if self.hub_slide != Some(Slide::Library) {
            // The library draws its own dialogs; the other screens need this one.
            self.browser.stem_model_dialog(ui.ctx());
        }
        self.drawn_rows.push(drawn);
        self.apply_picked_input();
    }

    /// One screen, one thing: the whole window, with a way back. A positive
    /// `high` is the library reached from the main screen, with the column
    /// of buttons on its right.
    fn hub_slide_screen(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (slide, high): (Slide, f32),
        (playing, master): ([bool; DECKS], Option<suggest_panel::Master>),
        drawn: &mut DrawnRow,
    ) {
        let t = theme::get(ui.ctx());
        let side = high > 0.0;
        let frame = if side {
            egui::Frame::new()
        } else {
            // The foot (the home indicator's room) is inside the frame, in
            // the screen's own colour.
            let foot = self.mixer.foot.round().clamp(0.0, 100.0) as i8;
            let (fill, margin) = match slide {
                Slide::Deck(deck) if self.settings.deck_tint => (
                    t.surface.blend(t.deck_wash(deck)),
                    egui::Margin {
                        bottom: foot,
                        ..egui::Margin::ZERO
                    },
                ),
                Slide::Deck(_) => (
                    t.surface,
                    egui::Margin {
                        bottom: foot,
                        ..egui::Margin::ZERO
                    },
                ),
                Slide::Library | Slide::Fx => (
                    t.surface,
                    egui::Margin {
                        left: 10,
                        right: 10,
                        top: 8,
                        bottom: 8i8.saturating_add(foot),
                    },
                ),
            };
            egui::Frame::new().fill(fill).inner_margin(margin)
        };
        CentralPanel::default().frame(frame).show(ui, |ui| {
            if self.back_requested(ui.ctx(), false) {
                self.hub_slide = None;
            }
            if side {
                self.hub_library_row(ui, state, slide, (playing, master), (high, drawn));
            } else {
                self.hub_slide_contents(ui, state, slide, (playing, master), drawn);
            }
            if self.browser.take_cards_click() {
                self.settings.match_cards = Some(!self.settings.cards_shown(true));
            }
        });
    }

    /// The mixer screen's row: the strips, the master strip and, unless it
    /// stands in a panel of its own, the column of buttons (`column`: its height).
    fn hub_mixer_row(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (order, row, height): (&[usize], &RowMixer, f32),
        (folded, column): ([bool; DECKS], Option<f32>),
        drawn: &mut DrawnRow,
    ) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                drawn.mixer = Some(self.hub_mixer_column(ui, state, (order, row, height), folded));
            });
            if !crate::phone::on(ui.ctx()) {
                ui.vertical(|ui| self.hub_master_strip(ui, state, height));
            }
            if let Some(column) = column {
                ui.add_space(GAP);
                self.hub_right_column(ui, state, column);
            }
        });
    }

    /// The column of buttons as a panel at the right edge, `height` tall.
    fn hub_column_panel(&mut self, ui: &mut Ui, state: &EngineState, height: f32) {
        Panel::right("hub column")
            .frame(egui::Frame::new())
            .exact_size(hub_column(ui.ctx()) + GAP)
            .show(ui, |ui| self.hub_right_column(ui, state, height));
    }

    /// The library reached from the main screen: the library with the
    /// column of buttons on its right, as on the main screen.
    fn hub_library_row(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        slide: Slide,
        (playing, master): ([bool; DECKS], Option<suggest_panel::Master>),
        (high, drawn): (f32, &mut DrawnRow),
    ) {
        let t = theme::get(ui.ctx());
        ui.horizontal_top(|ui| {
            let wide = ui.available_width()
                - hub_column(ui.ctx())
                - GAP
                - 2.0 * ui.spacing().item_spacing.x;
            ui.allocate_ui_with_layout(vec2(wide, high), Layout::top_down(Align::Min), |ui| {
                egui::Frame::new()
                    .fill(t.surface)
                    .inner_margin(egui::Margin::symmetric(10, 8))
                    .show(ui, |ui| {
                        ui.set_min_size(vec2(wide - 20.0, high - 16.0));
                        self.hub_slide_contents(ui, state, slide, (playing, master), drawn);
                    });
            });
            ui.add_space(GAP);
            let foot = self.mixer.foot;
            let column = if crate::phone::on(ui.ctx()) {
                high
            } else {
                high + foot - HOME_BAR.min(foot)
            };
            self.hub_right_column(ui, state, column);
        });
    }

    /// The FX row under the tabs, over the mixer, which takes what is left;
    /// at most `most` tall (it scrolls past that).
    fn hub_fx_panel(&mut self, ui: &mut Ui, state: &EngineState, most: f32, width: f32) {
        // The panel is as tall as the row was last frame (a first guess
        // the first time); the row's own height says how tall it needs.
        let height = self
            .hub_fx_row
            .map_or(most, |h| h.min(most))
            .max(BUTTON_HEIGHT);
        let mut needed = height;
        Panel::top("hub fx")
            .frame(egui::Frame::new())
            .exact_size(height)
            .show(ui, |ui| {
                // As wide as the mixer and its master strip; wider content
                // scrolls across.
                ui.set_max_width(width);
                let out = egui::ScrollArea::both()
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.global_row(ui, state));
                needed = (out.content_size.y + 2.0 * GAP).min(most);
            });
        if (needed - height).abs() > 0.5 {
            ui.ctx().request_repaint();
        }
        self.hub_fx_row = Some(needed);
    }

    /// Whether the way back was taken this frame: a swipe in from the
    /// screen's left edge, or (with `button`) the small button over its top left corner.
    pub(crate) fn back_requested(&mut self, ctx: &egui::Context, button: bool) -> bool {
        let (pressed, latest, released) = ctx.input(|i| {
            (
                i.pointer.press_origin().filter(|_| i.pointer.any_pressed()),
                i.pointer.latest_pos(),
                i.pointer.any_released(),
            )
        });
        if let Some(at) = pressed {
            self.hub_swipe = Some((at, at));
        }
        if let (Some((from, _)), Some(now)) = (self.hub_swipe, latest) {
            self.hub_swipe = Some((from, now));
        }
        let mut back = false;
        if released && let Some((from, to)) = self.hub_swipe.take() {
            back = hub::back_swipe((from.x, from.y), (to.x, to.y));
        }
        if !button {
            return back;
        }
        let corner = ctx.content_rect().min + vec2(8.0, 8.0 + BUTTON_HEIGHT);
        egui::Area::new(egui::Id::unique("hub back"))
            .order(egui::Order::Tooltip)
            .fixed_pos(corner)
            .show(ctx, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(vec2(BACK_WIDTH, BACK_HEIGHT), egui::Sense::click());
                let t = theme::get(ui.ctx());
                ui.painter()
                    .rect_filled(rect, 6.0, t.surface.gamma_multiply(0.8));
                let (c, h) = (rect.center(), 7.0);
                let stroke = egui::Stroke::new(2.5, t.text);
                let tip = c + vec2(-h / 2.0, 0.0);
                ui.painter().line_segment([tip, tip + vec2(h, -h)], stroke);
                ui.painter().line_segment([tip, tip + vec2(h, h)], stroke);
                self.hub_back = rect;
                back |= response.on_hover_text(tr("Back")).clicked();
            });
        back
    }

    fn hub_slide_contents(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        slide: Slide,
        (playing, master): ([bool; DECKS], Option<suggest_panel::Master>),
        drawn: &mut DrawnRow,
    ) {
        match slide {
            Slide::Deck(deck) => self.hub_deck(ui, state, deck, drawn),
            Slide::Fx => {
                egui::ScrollArea::vertical()
                    .id_salt("fx page")
                    .auto_shrink([false, false])
                    .show(ui, |ui| self.fx_page(ui, state));
            }
            Slide::Library => {
                let phone = phone_library(ui.ctx());
                self.browser.set_phone(phone);
                self.browser
                    .set_ipad_bar(phone && !crate::phone::on(ui.ctx()));
                // A tap on a track opens its card (and a finger drag scrolls
                // the list): always, in the hub.
                self.browser.set_cards(true);
                self.browser
                    .set_matches_bar(self.settings.cards_shown(phone));
                let actions = self
                    .browser
                    .ui(ui, (self.settings.deck_count, playing), master);
                self.addon_page(ui);
                self.track_editor_page(ui, state);
                self.handle_browser_actions(actions);
            }
        }
    }

    /// The column right of the mixer, as tall as the screen: the top bar's
    /// controls in a container of their own, then the buttons of the FX, the
    /// library and the preferences.
    fn hub_right_column(&mut self, ui: &mut Ui, state: &EngineState, height: f32) {
        let width = hub_column(ui.ctx());
        // A phone's buttons are a finger's (`phone::ROW`) and closer together:
        // its height is what is short.
        let phone = crate::phone::on(ui.ctx());
        let (button, gap) = if phone {
            (crate::phone::metrics(ui.ctx()).row, PHONE_GAP)
        } else if phone_library(ui.ctx()) {
            (BUTTON_HEIGHT, TOUCH_GROUP_GAP)
        } else {
            (BUTTON_HEIGHT, GAP)
        };
        let size = vec2(width, button);
        // Preferences stop here and leave the column as the way back.
        self.hub_column_left = Some(ui.cursor().left());
        let side = main_side(self.settings.hub_main, self.hub_slide);
        let on_main = side && self.hub_slide.is_none();
        // The main screen's own two buttons, where its tabs would be.
        let touch = phone_library(ui.ctx());
        ui.allocate_ui_with_layout(vec2(width, height), Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = gap;
            // A phone shows its pages or its tools, one side at a time.
            let pages = !(phone && self.phone_column == super::PhoneColumn::Tools);
            if touch && pages {
                self.touch_screen_buttons(ui, state, size, phone);
            } else if touch {
                // The tools stand in the part that scrolls (`hub_column_rest`).
            } else if side {
                let back = column_button(tr("Main"), on_main);
                // Over the preferences it only goes back.
                if live::clicked(&ui.add_sized(size, back)) && !(self.leave_prefs() && on_main) {
                    // From the library, back to the main screen; on it, over
                    // to the mixer.
                    if on_main {
                        self.settings.hub_main = false;
                    } else {
                        self.hub_slide = None;
                    }
                }
                self.hub_button(ui, tr("Library"), Slide::Library, size);
            }
            let open = if on_main {
                self.main_fx.is_some()
            } else {
                self.hub_fx_row.is_some() && self.hub_slide.is_none()
            };
            // A touch screen's FX is a page of its own; the desktop's hub
            // opens its strip.
            let pressed = if touch {
                if pages {
                    self.hub_button(ui, "FX", Slide::Fx, size);
                    self.hub_button(ui, tr("Library"), Slide::Library, size);
                }
                false
            } else {
                live::clicked(&ui.add_sized(size, column_button("FX", open)))
            };
            let pressed = pressed && !(self.leave_prefs() && open);
            if pressed && on_main {
                // On the main screen the strip opens there.
                self.main_fx = (!open).then_some(self.main_fx.unwrap_or(BUTTON_HEIGHT));
            } else if pressed && self.settings.hub_main {
                // From a screen of the main side: back to it, strip open.
                self.hub_slide = None;
                self.main_fx = Some(self.main_fx.unwrap_or(BUTTON_HEIGHT));
            } else if pressed {
                self.hub_slide = None;
                self.hub_fx_row = (!open).then_some(self.hub_fx_row.unwrap_or(0.0));
            }
            let main_screen = self.settings.hub_main && self.hub_slide.is_none();
            if !phone {
                // (A touch screen's gear stands under its group of toggles.)
                if !touch {
                    self.hub_gear_button(ui, size);
                }
                if main_screen && !touch {
                    let label = format!("{} {}", self.main_deck_count(phone), tr("decks"));
                    if live::clicked(&ui.add_sized(size, column_button(&label, false))) {
                        self.settings.main_four = !self.settings.main_four;
                    }
                }
            }
            ui.add_space(
                gap + if phone {
                    PHONE_SECTION_GAP
                } else if touch {
                    TOUCH_SECTION_GAP
                } else {
                    0.0
                },
            );
            self.hub_column_rest(ui, state, size, (phone, touch));
        });
    }

    /// What the column's buttons leave: the controls (a phone's foot), then
    /// the meters and, off a touch device, the way out. They scroll only
    /// when even their compact form is taller.
    fn hub_column_rest(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        size: egui::Vec2,
        (phone, touch): (bool, bool),
    ) {
        let width = size.x;
        // Off a touch device the hub is a choice, with a way out of it.
        let way_out = !cfg!(target_os = "ios");
        // A phone's tempo and side switch stand at the column's very foot,
        // under what scrolls.
        let foot = if phone {
            super::phone_column::foot_height(size, ui.spacing().item_spacing.y)
        } else {
            0.0
        };
        let gap = ui.spacing().item_spacing.y;
        egui::ScrollArea::vertical()
            .max_height((ui.available_height() - foot - gap).max(BUTTON_HEIGHT))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                if phone {
                    // The clock, the battery and the meters on the pages
                    // side only: the tools take the whole column.
                    if self.phone_column == super::PhoneColumn::Tools {
                        self.phone_tools_grid(ui, state, size);
                    } else {
                        self.phone_foot(ui, width);
                    }
                } else {
                    crate::toolkit::button::fill_size(ui, vec2(width, TOUCH_BUTTON), |ui| {
                        self.hub_controls(ui, state);
                    });
                    // An iPad's column ends with the audio load and the
                    // graphics processor, small, under its last button.
                    if touch {
                        self.hub_meters(ui, width);
                    }
                }
                if way_out
                    && ui
                        .add_sized(size, column_button(tr("Desktop layout"), false))
                        .clicked()
                {
                    self.settings.compact_hub = false;
                }
            });
        if phone {
            ui.add_space((ui.available_height() - foot).max(0.0));
            self.phone_column_foot(ui, state, size);
        }
    }

    /// The running tasks: a touch screen has them in its column
    /// (`hub_meters`), here only their open popup; elsewhere their bars over
    /// the foot of the screen.
    fn hub_tasks(&mut self, ctx: &egui::Context) {
        if phone_library(ctx) {
            let decks: Vec<_> = self.deck_analysis_job().into_iter().collect();
            self.browser.jobs_popup(ctx, &decks);
        } else {
            self.browser.jobs_overlay(ctx);
        }
    }

    /// The two small meters of a touch screen's column: the audio load and the
    /// graphics processor. They move with the frames the screen draws
    /// anyway: they ask for none of their own.
    fn hub_meters(&mut self, ui: &mut Ui, width: f32) {
        let load = self
            .engine
            .as_mut()
            .ok()
            .map(|e| e.controller().stats().load_permille);
        self.prefs.meters.set_audio_load(load);
        self.prefs.meters.touch();
        // A phone's column is short: its meters go without the space over
        // them and without their history lines.
        let phone = crate::phone::on(ui.ctx());
        if !phone {
            ui.add_space(Space::L);
        }
        crate::meters::column(ui, &self.prefs.meters.snapshot(), width, phone);
        // The tasks running now, under the graphics processor.
        let decks: Vec<_> = self.deck_analysis_job().into_iter().collect();
        self.browser.jobs_column(ui, &decks, width);
    }

    /// A phone's column under AUTO and MASTER: the clock and the battery,
    /// then the same two meters as an iPad's; where they do not fit, the
    /// column scrolls to them.
    fn phone_foot(&mut self, ui: &mut Ui, width: f32) {
        self.phone_status(ui, width);
        self.hub_meters(ui, width);
    }

    /// The clock and the battery under MASTER, small, in one row: the system's
    /// status bar is hidden on a phone. The clock repaints once a minute.
    fn phone_status(&self, ui: &mut Ui, width: f32) {
        use crate::status_bar::{battery_ink, battery_label, clock_label, until_next_minute};
        use crate::toolkit::ink::rich;
        let status = (self.status_source)();
        if let Some(clock) = status.clock {
            ui.ctx().request_repaint_after(until_next_minute(clock));
        }
        if status.clock.is_none() && status.battery.is_none() {
            return;
        }
        // Twice the small size; the two share a row when they fit the
        // column, else the battery goes under the clock.
        let size = Type::SMALL * 2.0;
        let clock = status
            .clock
            .map(|c| rich(clock_label(c), crate::toolkit::ink::Ink::Dim).size(size));
        let battery = status
            .battery
            .map(|b| rich(battery_label(b), battery_ink(b)).size(size));
        let measure_ink = ui.visuals().text_color();
        let wide = |text: &egui::RichText| {
            ui.painter()
                .layout_no_wrap(
                    text.text().to_owned(),
                    egui::FontId::proportional(size),
                    measure_ink,
                )
                .size()
                .x
        };
        let both = clock.as_ref().map_or(0.0, wide) + battery.as_ref().map_or(0.0, wide);
        if both + Space::L <= width {
            ui.allocate_ui_with_layout(
                vec2(width, size * 1.4),
                Layout::left_to_right(Align::Center),
                |ui| {
                    if let Some(clock) = clock {
                        ui.label(clock);
                    }
                    if let Some(battery) = battery {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            ui.label(battery);
                        });
                    }
                },
            );
        } else {
            ui.allocate_ui_with_layout(
                vec2(width, size * 2.8),
                Layout::top_down(Align::Min),
                |ui| {
                    if let Some(clock) = clock {
                        ui.label(clock);
                    }
                    if let Some(battery) = battery {
                        ui.label(battery);
                    }
                },
            );
        }
    }

    /// The touch screens' first buttons: the decks screen's pairs (A/B and
    /// C/D, two decks at a time; an iPad adds A/B/C/D), Library and Mixer.
    pub(super) fn touch_screen_buttons(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        size: egui::Vec2,
        phone: bool,
    ) {
        let screen = self.hub_slide.is_none() && self.settings.hub_main;
        let more = self.settings.deck_count.min(DECKS) > 2;
        let first = self.main_first(phone);
        let warning_s = self.settings.end_warning_s;
        let four = self.shows_four(phone);
        // The same three choices on both: A/B and C/D (two decks), A/B/C/D
        // (all four at once; a phone's without waves and stem controls).
        let mut choices = vec![(MainChoice::Ab, "A/B", !four && first == 0)];
        if more {
            choices.push((MainChoice::Cd, "C/D", !four && first == 2));
            choices.push((MainChoice::All, "A/B/C/D", four));
        }
        for (choice, label, on) in choices {
            let response = ui.add_sized(size, column_button(label, screen && on));
            // A pair shows its two decks' levels; the four have their own.
            match choice {
                MainChoice::Ab => pair_indicators(ui, response.rect, (state, warning_s), 0),
                MainChoice::Cd => pair_indicators(ui, response.rect, (state, warning_s), 2),
                MainChoice::All => {}
            }
            if live::clicked(&response) {
                self.leave_prefs();
                self.settings.hub_main = true;
                self.hub_slide = None;
                self.settings.main_cd = choice == MainChoice::Cd;
                let all = choice == MainChoice::All;
                if phone {
                    self.phone_shows = if all {
                        PhoneShows::All
                    } else {
                        PhoneShows::Pair
                    };
                } else {
                    self.settings.main_four = all;
                }
            }
        }
        let mixer = column_button(
            tr("Mixer"),
            self.hub_slide.is_none() && !self.settings.hub_main,
        );
        if live::clicked(&ui.add_sized(size, mixer)) {
            self.leave_prefs();
            self.settings.hub_main = false;
            self.hub_slide = None;
        }
    }

    /// Whether a phone's group of toggles carries the REC button: with the
    /// recorder on. It takes the place of the master strip's.
    pub(super) fn phone_rec_in_column(&self) -> bool {
        self.settings
            .features
            .on(crate::features::Feature::MixRecorder)
    }

    /// The tabs along the top of every screen, over the columns of the main
    /// one: the decks over the mixer, MAIN over the master strip, the
    /// library over the buttons.
    fn hub_tab_bar(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (order, folded): (&[usize], [bool; DECKS]),
        mixer_width: f32,
    ) {
        ui.horizontal_top(|ui| {
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                self.hub_deck_tabs(ui, state, (order, folded), mixer_width);
            });
            let name = if self.settings.hub_main {
                "Main"
            } else {
                "Mixer"
            };
            let main = column_button(tr(name), self.hub_slide.is_none());
            let touch = phone_library(ui.ctx());
            let main = if touch {
                // A touch screen's Decks, Library and Mixer are in the right
                // column: only the deck tabs stand here.
                let (_, response) = ui.allocate_exact_size(
                    vec2(master_width(ui.ctx()), BUTTON_HEIGHT),
                    egui::Sense::hover(),
                );
                response
            } else {
                ui.add_sized(vec2(master_width(ui.ctx()), BUTTON_HEIGHT), main)
            };
            if self.hub_slide.is_some() && !touch && !self.mixer.external() {
                // Off the mixer, the master's level and its gain reduction.
                let m = &state.mixer;
                let level = m.master_peak.iter().copied().fold(0.0, f32::max);
                let cut = crate::mixer_view::reduction_share(m.compressor_db + m.limiter_db);
                let at = main.rect.shrink2(vec2(6.0, 0.0));
                tab_meter(ui, at, main.rect.bottom() - 10.0, (level, cut));
            }
            if live::clicked(&main) {
                // Off the main screens, back to the one last used; on one,
                // over to the other.
                if self.hub_slide.take().is_none() {
                    self.settings.hub_main = !self.settings.hub_main;
                }
            }
            if !touch {
                ui.add_space(GAP);
                let slot = vec2(hub_column(ui.ctx()), BUTTON_HEIGHT);
                self.hub_button(ui, tr("Library"), Slide::Library, slot);
            }
        });
    }

    /// The controls of the app's top bar, in a card, one group under the
    /// other (the bar is a row, which a touch screen has no room for).
    /// The master as a strip beside the channels, as tall as they are: its
    /// level meter and main volume fader standing up, the dynamics and the
    /// recorder under them.
    fn hub_master_strip(&mut self, ui: &mut Ui, state: &EngineState, height: f32) {
        let t = theme::get(ui.ctx());
        // A phone's REC is in the column of buttons instead.
        let recorder = self
            .settings
            .features
            .on(crate::features::Feature::MixRecorder)
            && !phone_library(ui.ctx());
        let feet = if crate::phone::on(ui.ctx()) || self.mixer.external() {
            0.0
        } else {
            DYNAMICS_HEIGHT + GAP
        } + if recorder {
            crate::widgets::TOGGLE_HEIGHT + GAP
        } else {
            0.0
        };
        let phone = crate::phone::on(ui.ctx());
        // A phone's COMP+LIM stands at the strip's foot, just over the home
        // indicator: the meters take the room found under it last frame.
        let slack = if phone { self.mixer.master_slack } else { 0.0 };
        let length =
            (height - theme::CARD_CHROME - MASTER_HEAD - feet - 4.0 * GAP + slack).max(80.0);
        theme::card(&t).show(ui, |ui| {
            let master = master_width(ui.ctx());
            ui.set_width(master - theme::CARD_CHROME);
            ui.set_min_height(height - theme::CARD_CHROME + self.mixer.foot);
            ui.spacing_mut().item_spacing.y = GAP;
            crate::toolkit::text::caption(ui, tr("MAIN"));
            ui.horizontal_top(|ui| {
                if !phone && !self.mixer.external() {
                    crate::widgets::meter(ui, &state.mixer.master_peak, length);
                    self.mixer.dynamics_column(
                        ui,
                        &state.mixer,
                        (DYNAMICS_WIDTH, length),
                        &mut self.outbox,
                    );
                }
                if self.mixer.external() {
                    // Alone, the fader stands in the middle of the strip.
                    ui.vertical_centered(|ui| {
                        self.mixer.main_fader(ui, length, &mut self.outbox);
                    });
                } else {
                    self.mixer.main_fader(ui, length, &mut self.outbox);
                }
            });
            // The dynamics button across the strip, twice as tall as a toggle.
            let across = master - theme::CARD_CHROME;
            if !phone && !self.mixer.external() {
                self.mixer.dynamics_sized(
                    ui,
                    &state.mixer,
                    (across, DYNAMICS_HEIGHT),
                    &mut self.outbox,
                );
            }
            if recorder {
                crate::toolkit::button::fill_size(ui, vec2(across, 0.0), |ui| {
                    self.rec_button(ui, &t);
                });
            }
            if phone {
                let floor = ui.ctx().viewport_rect().bottom() - Self::floor_margin(ui.ctx());
                let left = floor - (ui.cursor().top() - ui.spacing().item_spacing.y);
                if left.abs() > 0.5 {
                    self.mixer.master_slack = (slack + left).clamp(0.0, 300.0);
                    ui.ctx().request_repaint();
                }
            }
        });
    }

    /// The buttons under the gear, all as wide as the column, in groups.
    fn hub_controls(&mut self, ui: &mut Ui, state: &EngineState) {
        let t = theme::get(ui.ctx());
        let touch = phone_library(ui.ctx());
        // A tablet's toggles go two across.
        ui.vertical(|ui| {
            self.tools_group_pairs(ui, state, &t, (TOUCH_BUTTON, TOUCH_GROUP_GAP), 2.0);
        });
        ui.add_space(Space::XL);
        ui.vertical(|ui| {
            // A touch screen has no hover, so no tooltips to switch.
            if !touch
                && crate::widgets::toggle(ui, "?", self.settings.show_tooltips, t.accent)
                    .on_hover_text(tr("Show tooltips"))
                    .clicked()
            {
                self.settings.show_tooltips = !self.settings.show_tooltips;
                crate::theme::set_tooltips(ui.ctx(), self.settings.show_tooltips);
            }
        });
        if !touch {
            ui.add_space(Space::XL);
            self.layout_selector(ui);
        }
    }

    /// The deck buttons as tabs on the mixer: one over each strip, each in
    /// its deck's colour, dimmed while the deck does not play, with the
    /// track's progress along its foot; as wide together as the mixer's card.
    fn hub_deck_tabs(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (order, folded): (&[usize], [bool; DECKS]),
        width: f32,
    ) {
        let t = theme::get(ui.ctx());
        // Each tab stands over its strip: the strips' slots, the first tab
        // taking the card's left margin and the last its right one.
        let count = order.len().max(1) as f32;
        let slot = (width - CARD_MARGINS - (count - 1.0) * STRIP_GAP) / count;
        let edge = CARD_MARGINS / 2.0;
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // Where the tabs reached so far, from the card's left edge. The
            // slots are screen positions: the tabs' own start (after the
            // safe area's panel) is taken off them.
            let origin = ui.cursor().left();
            let mut reached = 0.0;
            for (n, &deck) in order.iter().enumerate() {
                // Over its strip's slot, as the mixer drew it last frame:
                // from where the last tab ended (the card's margin goes to the
                // first). The last slot ends at the card's edge as drawn, which
                // can be wider than the planned width: the last tab follows the
                // card, so it stands over its strip and the buttons after the
                // tabs over their columns.
                let wide =
                    if let Some(&(_, _, right)) = self.mixer.slots.iter().find(|s| s.0 == deck) {
                        let end = right - origin;
                        let wide = (end - reached).max(0.0);
                        reached = end;
                        wide
                    } else {
                        let first = if n == 0 { edge } else { 0.0 };
                        let last = if n + 1 == order.len() {
                            edge
                        } else {
                            STRIP_GAP
                        };
                        first + slot + last
                    };
                let (rect, response) =
                    ui.allocate_exact_size(vec2(wide, BUTTON_HEIGHT), egui::Sense::click());
                if folded[deck] {
                    continue;
                }
                let info = &state.decks[deck];
                let (fill, ink) = if info.playing {
                    (t.deck_wash(deck).lerp_to_gamma(t.deck(deck), 0.35), t.text)
                } else {
                    (t.deck_wash(deck), t.text.gamma_multiply(0.55))
                };
                ui.painter().rect_filled(rect, 0.0, fill);
                // The progress is the tab's background, over its whole height.
                let done = hub::progress(info.position_s, info.duration_s);
                let played =
                    egui::Rect::from_min_size(rect.min, vec2(rect.width() * done, rect.height()));
                ui.painter()
                    .rect_filled(played, 0.0, t.deck(deck).gamma_multiply(0.5));
                if self.hub_slide.is_some() {
                    let level =
                        crate::mixer_view::channel_meter_level(state.mixer.channel_peaks[deck]);
                    let at = rect.shrink2(vec2(6.0, 0.0));
                    tab_meter(ui, at, rect.bottom() - 10.0, (level, 0.0));
                }
                // The letter and the play state on the first line, the
                // track's title under them, the progress along the foot.
                let body = rect.shrink2(vec2(6.0, 0.0));
                let painter = ui.painter().with_clip_rect(body.expand2(vec2(6.0, 0.0)));
                let letter = painter.text(
                    egui::pos2(body.center().x - 9.0, rect.top() + 14.0),
                    egui::Align2::CENTER_CENTER,
                    self.decks[deck].letter(),
                    egui::FontId::proportional(Type::HEADING),
                    ink,
                );
                // The play state, drawn only while playing: a triangle.
                if info.playing {
                    let mark = egui::Rect::from_center_size(
                        egui::pos2(letter.right() + 16.0, letter.center().y),
                        vec2(10.0, 11.0),
                    );
                    painter.add(egui::Shape::convex_polygon(
                        vec![mark.left_top(), mark.left_bottom(), mark.right_center()],
                        ink,
                        egui::Stroke::NONE,
                    ));
                }
                painter.text(
                    egui::pos2(body.center().x, rect.top() + 33.0),
                    egui::Align2::CENTER_CENTER,
                    elide(self.decks[deck].track_label(), body.width(), 12.0),
                    egui::FontId::proportional(Type::CAPTION),
                    ink,
                );
                if live::clicked(&response) {
                    self.hub_slide = hub::tapped(self.hub_slide, Slide::Deck(deck));
                }
            }
        });
    }

    /// Closes the preferences from the column; true when they were open.
    fn leave_prefs(&mut self) -> bool {
        std::mem::take(&mut self.prefs.open)
    }

    /// The preferences: an icon, drawn here because the fonts have no gear.
    /// In learn mode its place is Done's.
    pub(super) fn hub_gear_button(&mut self, ui: &mut Ui, size: egui::Vec2) {
        let response = ui.add(
            crate::toolkit::Button::new("")
                .lit(self.prefs.open)
                .size(size),
        );
        let colour = ui.style().interact(&response).fg_stroke.color;
        draw_gear(ui.painter(), response.rect.center(), colour);
        self.hub_gear = response.rect;
        live::place_done(&response, phone_library(ui.ctx()));
        if response.on_hover_text(tr("Preferences")).clicked() {
            self.prefs.toggle();
        }
    }

    /// The compact hub shows its library.
    pub(crate) fn library_open(&self) -> bool {
        self.hub_slide == Some(Slide::Library)
    }

    /// The Library button: opens the library, remembering the screen it
    /// came from; pressed again, goes back to that screen.
    pub(crate) fn toggle_library(&mut self) {
        if self.hub_slide == Some(Slide::Library) {
            self.hub_slide = self.hub_before_library.take();
        } else {
            self.hub_before_library = self.hub_slide;
            self.hub_slide = Some(Slide::Library);
        }
    }

    /// On a phone's mixer screen: the main fader stands in the island's
    /// strip, a corner's radius clear of the screen's ends.
    fn phone_island_fader(&mut self, ui: &mut Ui) {
        let panel = ui.max_rect();
        let corner = crate::phone::metrics(ui.ctx()).corner;
        let length = (panel.height() - 2.0 * corner).max(80.0);
        let rect = egui::Rect::from_center_size(panel.center(), vec2(panel.width(), length));
        let mut inner = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(rect)
                .layout(Layout::top_down(Align::Center)),
        );
        self.mixer.main_fader(&mut inner, length, &mut self.outbox);
    }

    /// On a phone with the library open: its two small buttons stand in the
    /// island's strip, one over the other: `<` / `>` folds the sources pane,
    /// Cards shows or hides the Next area's cards and the buttons above the
    /// list.
    fn phone_island_buttons(&mut self, ui: &mut Ui) {
        let panel = ui.max_rect();
        let on = self.settings.cards_shown(true);
        let half = panel.height() / 2.0;
        let rect = |n: f32| {
            egui::Rect::from_min_size(
                egui::pos2(panel.left(), panel.top() + half * n),
                vec2(panel.width(), half),
            )
            .shrink(1.0)
        };
        let (icon, hint) = crate::browser::border_tabs::fold_look(self.browser.sources_hidden());
        let fold = ui
            .put(rect(0.0), crate::toolkit::Button::icon(icon))
            .on_hover_text(tr(hint));
        if fold.clicked() {
            self.browser.toggle_sources();
        }
        let cards = crate::toolkit::Button::icon(crate::toolkit::Icon::Cards).lit(on);
        let cards = ui.put(rect(1.0), cards).on_hover_text(tr(
            "Show or hide the matching cards and the buttons over the list",
        ));
        if cards.clicked() {
            self.settings.match_cards = Some(!on);
        }
    }

    fn hub_button(&mut self, ui: &mut Ui, label: &str, slide: Slide, size: egui::Vec2) {
        let on = self.hub_slide == Some(slide);
        if live::clicked(&ui.add_sized(size, column_button(label, on))) {
            // Over the preferences, the shown screen's button only goes back.
            if self.leave_prefs() && on {
                return;
            }
            if slide == Slide::Library {
                self.toggle_library();
            } else {
                self.hub_slide = hub::tapped(self.hub_slide, slide);
            }
            // A cover's choice of deck lasts only for that visit.
            self.browser.set_load_target(None);
        }
    }

    fn hub_mixer_column(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (order, row, height): (&[usize], &RowMixer, f32),
        folded: [bool; DECKS],
    ) -> crate::mixer_view::Drawn {
        self.mixer.drawn_columns.clear();
        self.mixer.drawn_routing = [None; DECKS];
        self.mixer.tint = self.settings.deck_tint.into();
        let mut actions = Vec::new();
        let size = vec2(row.width + CARD_MARGINS, height);
        let drawn = ui
            .allocate_ui_with_layout(size, Layout::top_down(Align::Min), |ui| {
                ui.set_min_height(height);
                self.mixer.ui(
                    ui,
                    order,
                    row,
                    state,
                    (&mut self.outbox, &mut actions),
                    &mut crate::mixer_view::StripMenu {
                        folded,
                        show: &mut |d, ui| self.decks[d].deck_menu(ui),
                        layout: &mut |ui| crate::mixer_menu::panel(ui, &mut self.settings),
                    },
                )
            })
            .inner;
        for (action, trigger) in actions {
            self.execute(action, trigger, state);
        }
        drawn
    }

    /// Deck `deck` in the panel: its strip above (when its big view goes
    /// there), then the deck as tall as the panel leaves it.
    /// The main screen in the room under the tabs (none on it), with its
    /// column of buttons. The decks reach down into the home indicator's
    /// room, leaving only its bar (`HOME_BAR`), whatever their count.
    fn hub_main_start(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (room, foot): (f32, f32),
        (folded, drawn): ([bool; DECKS], &mut DrawnRow),
    ) {
        // A phone's last deck has its own way down to the edge (`hub_main_row`).
        let phone = crate::phone::on(ui.ctx());
        let reach = if phone {
            0.0
        } else {
            (foot - HOME_BAR).max(0.0)
        };
        let high = room - foot + reach;
        self.hub_main_row(ui, state, (high, foot - reach, reach), (folded, drawn));
    }

    /// The performance screen and the column of buttons beside it.
    fn hub_main_row(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (high, foot, reach): (f32, f32, f32),
        (folded, drawn): ([bool; DECKS], &mut DrawnRow),
    ) {
        ui.horizontal_top(|ui| {
            let wide = ui.available_width()
                - hub_column(ui.ctx())
                - GAP
                - 2.0 * ui.spacing().item_spacing.x;
            // A phone's last deck runs down to the screen's edge, its controls
            // a margin above it: the foot is part of the deck's room.
            let phone = crate::phone::on(ui.ctx());
            let (room, foot_band) = if phone {
                (high + foot, 0.0)
            } else {
                (high, foot)
            };
            ui.allocate_ui_with_layout(vec2(wide, room), Layout::top_down(Align::Min), |ui| {
                self.hub_main_screen(ui, state, (wide, room, foot_band), (folded, drawn));
            });
            ui.add_space(GAP);
            // An iPad's column reaches down to the home indicator too, so
            // all its buttons fit.
            let column = if phone {
                high - reach
            } else {
                high + foot - HOME_BAR.min(foot + reach)
            };
            self.hub_right_column(ui, state, column);
        });
    }

    /// The first deck the performance screen shows: A, or with more than two
    /// decks and a pair chosen (a phone always shows one), C (the C/D button).
    pub(crate) fn main_first(&self, phone: bool) -> usize {
        if !self.shows_four(phone)
            && self.settings.main_cd
            && self.settings.deck_count.min(DECKS) > 2
        {
            2
        } else {
            0
        }
    }

    /// Whether the performance screen shows all the decks instead of a
    /// pair: more than two decks and the choice made. An iPad keeps the
    /// choice in its settings (`main_four`); a phone's is its own and is
    /// not saved, so neither one's setting starts or stops the other's.
    pub(crate) fn shows_four(&self, phone: bool) -> bool {
        let chosen = if phone {
            self.phone_shows == PhoneShows::All
        } else {
            self.settings.main_four
        };
        chosen && self.settings.deck_count.min(DECKS) > 2
    }

    /// Whether decks A and B are the ones on screen while C and D are quiet
    /// (nothing plays there and no live input comes in): their mixer knobs
    /// are then free for A's and B's stems.
    pub(crate) fn pair_shown(&self, state: &EngineState) -> bool {
        let phone = self.hub_form == HubForm::Phone;
        let chosen = self.settings.hub_main
            && !self.shows_four(phone)
            && self.main_first(phone) == 0
            && !matches!(self.hub_slide, Some(Slide::Deck(deck)) if deck >= 2);
        let quiet = |d: usize| {
            !self.playing[d]
                && !self.decks[d].live
                && state.sample_deck[d].as_ref().is_none_or(|s| !s.playing)
        };
        self.compact_hub() && chosen && (2..DECKS).all(quiet)
    }

    /// How many decks the performance screen shows: four or two.
    pub(super) fn main_deck_count(&self, phone: bool) -> usize {
        let most = if self.shows_four(phone) { 4 } else { 2 };
        self.settings
            .deck_count
            .min(DECKS)
            .saturating_sub(self.main_first(phone))
            .min(most)
    }

    /// A phone's decks here have PLAY (the others, on their own screens, are
    /// drawn as ever); `lean` (four on a phone) leaves out the stem controls
    /// and the strip above.
    fn prepare_main_decks(&mut self, shown: &[usize], (touch, lean): (bool, bool), row: f32) {
        for (d, view) in self.decks.iter_mut().enumerate() {
            view.set_phone_main(touch && shown.contains(&d), row);
            view.set_stems_hidden(lean);
            if lean {
                view.give_strip(crate::deck_view::WaveAbove::Off);
            }
        }
    }

    /// The performance screen: the decks' big waves one over the other,
    /// then the decks one over the other, each with its track, sync row,
    /// whole-track strip and pads. It fills the screen: with two decks they
    /// have their full header and the waves take the rest, with four the
    /// decks are compact and the waves shrink to fit.
    fn hub_main_screen(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        (width, height, foot): (f32, f32, f32),
        (folded, drawn): ([bool; DECKS], &mut DrawnRow),
    ) {
        use crate::deck_view::heights;
        let top = ui.cursor().top();
        let phone = crate::phone::on(ui.ctx());
        let touch = phone_library(ui.ctx());
        let metrics = crate::phone::metrics(ui.ctx());
        let first = self.main_first(phone);
        let shown: Vec<usize> = (first..first + self.main_deck_count(phone))
            .filter(|&d| !folded[d])
            .collect();
        // A phone's four decks: no waves, no stem controls, only what fits.
        let lean = phone && self.shows_four(phone);
        self.prepare_main_decks(&shown, (touch, lean), metrics.row);
        let plan = self.main_plan(&shown, (width, height), (phone, lean));
        let (how, really) = (plan.how, &plan.really);
        // With no wave to take it, the decks take what the screen has left,
        // so the last one ends at the foot.
        let waved = !lean
            && shown
                .iter()
                .any(|&d| self.decks[d].parallel_strip().is_some());
        let spare = if waved {
            0.0
        } else {
            (height - self.main_trim - plan.strip_above - plan.planned.iter().sum::<f32>()).max(0.0)
        };
        let each = spare / shown.len().max(1) as f32;
        let heights_of: Vec<f32> = plan.planned.iter().map(|h| h + each).collect();
        let waves = main_wave_height(
            height - self.main_trim - plan.strip_above,
            really,
            shown.len(),
        );
        let order = self.main_order(ui.ctx(), &shown, phone);
        let half = order.len() / 2;
        let strip_waves = !lean && self.main_fx.is_some() && plan.strip_above == 0.0;
        // Two decks interleaved share one strip, where the waves meet.
        let pairs = self.main_pairs(if lean || strip_waves { &[] } else { &shown }, waves);
        let paired = |deck: usize| pairs.iter().any(|p| p.contains(&deck));
        let mut used_bottom = top;
        egui::ScrollArea::vertical()
            .id_salt("hub main screen")
            // A finger on a deck drags a wave or a knob, never the screen.
            .scroll_source(egui::containers::scroll_area::ScrollSource {
                drag: egui::containers::scroll_area::DragScroll::Never,
                ..egui::containers::scroll_area::ScrollSource::ALL
            })
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                if plan.strip_above > 0.0 {
                    self.main_fx_strip(ui, state, vec2(width, plan.strip_above));
                }
                if strip_waves {
                    // The strip stands where the waves were.
                    let room = vec2(width, waves * shown.len() as f32);
                    self.main_fx_strip(ui, state, room);
                }
                let split = heights::split(width);
                let mut seamed = true;
                for (n, &deck) in order.iter().enumerate() {
                    let at = shown.iter().position(|&d| d == deck).unwrap_or(0);
                    if n == half {
                        seamed = self.main_pair_waves(ui, state, &pairs, (width, seamed));
                    }
                    if !lean && !strip_waves && n >= half && !paired(deck) {
                        self.main_wave(ui, state, deck, waves, width);
                        seamed = true;
                    }
                    let view = &mut self.decks[deck];
                    view.set_perform(how);
                    view.place(heights::Placed {
                        height: heights_of[at],
                        zoom: 0.0,
                        split,
                        compact: true,
                    });
                    view.sample_state = state.sample_deck[deck];
                    view.tint = self.settings.deck_tint.into();
                    if !seamed {
                        super::layout::seam(ui);
                    }
                    ui.allocate_ui(vec2(width, heights_of[at]), |ui| {
                        view.ui(ui, &state.decks[deck], &state.sync, &mut self.outbox);
                    });
                    seamed = false;
                    drawn.decks.push((deck, view.card_rect(), view.overflow));
                    if !lean && !strip_waves && n < half && !paired(deck) {
                        super::layout::seam(ui);
                        self.main_wave(ui, state, deck, waves, width);
                        seamed = true;
                    }
                }
                used_bottom = ui.min_rect().bottom();
            });
        // Whatever the decks and waves overflowed or left over goes to the
        // waves next frame, so the last deck ends exactly at the foot.
        let off = used_bottom - (top + height);
        if off.abs() > 0.5 {
            self.main_trim = (self.main_trim + off).clamp(0.0, 400.0);
            ui.ctx().request_repaint();
        }
        self.paint_main_foot(ui, shown.last().copied(), foot);
    }

    /// The decks `shown` from top to bottom, as the mixer has them (C A B D
    /// with four): the upper half's waves go under their decks and the lower
    /// half's over theirs, so the waves meet in the middle.
    fn main_order(&mut self, ctx: &egui::Context, shown: &[usize], phone: bool) -> Vec<usize> {
        let order: Vec<usize> = mixer_order(DECKS)
            .into_iter()
            .filter(|d| shown.contains(d))
            .collect();
        for (n, &deck) in order.iter().enumerate() {
            let last = phone && n + 1 == order.len();
            let margin = last.then(|| crate::phone::metrics(ctx).edge.round() as i8);
            self.decks[deck].set_bottom_margin(margin);
        }
        order
    }

    /// The strips of the interleaved `pairs`, one under the other, each with
    /// the seam after it (and one before the first when none is there yet,
    /// `seamed`). Returns whether a seam is the last thing drawn.
    fn main_pair_waves(
        &mut self,
        ui: &mut Ui,
        state: &EngineState,
        pairs: &[[usize; 2]],
        (width, mut seamed): (f32, bool),
    ) -> bool {
        for pair in pairs {
            if !seamed {
                super::layout::seam(ui);
            }
            self.row_waves(ui, state, (pair.map(Some), false), width);
            seamed = true;
        }
        seamed
    }

    /// Gives `deck` its big strip on the main screen, `waves` tall.
    fn give_main_strip(&mut self, deck: usize, waves: f32) {
        self.decks[deck].give_strip(crate::deck_view::WaveAbove::Big);
        self.decks[deck].set_strip_height(Some(waves));
    }

    /// The pairs of the decks `shown` that are interleaved, each deck with
    /// its strip, `waves` tall, given.
    fn main_pairs(&mut self, shown: &[usize], waves: f32) -> Vec<[usize; 2]> {
        for &deck in shown {
            self.give_main_strip(deck, waves);
        }
        DECK_PAIRS
            .into_iter()
            .filter(|pair| {
                pair.iter()
                    .all(|d| shown.contains(d) && self.decks[*d].interleaves())
            })
            .collect()
    }

    /// One deck's big wave, `waves` tall, with the seam after it.
    fn main_wave(&mut self, ui: &mut Ui, state: &EngineState, deck: usize, waves: f32, width: f32) {
        self.give_main_strip(deck, waves);
        self.row_waves(ui, state, ([Some(deck), None], false), width);
    }

    /// Gives the theme the colours of the covers while the decks are tinted
    /// by them (`Settings::deck_tint_cover`), and each Overbridge deck the
    /// colour of its box (`theme::func_colour`).
    pub(crate) fn sync_cover_colours(&self, ctx: &egui::Context) {
        let on = self.settings.deck_tint && self.settings.deck_tint_cover;
        let colour = |deck: usize| {
            let view = self.decks.get(deck).filter(|_| on)?;
            view.cover_colour()
        };
        theme::set_covers(ctx, std::array::from_fn(colour));
        let boxed = |deck: usize| {
            let chosen = self.decks.get(deck)?.dn2.look.as_ref()?.chosen.as_ref()?;
            theme::func_colour(chosen.usb_pid)
        };
        theme::set_boxes(ctx, std::array::from_fn(boxed));
    }

    /// The room under the decks (the home indicator's) in the last deck's
    /// colour, so the screen has no black bar at its foot.
    fn paint_main_foot(&self, ui: &Ui, last: Option<usize>, foot: f32) {
        let t = theme::get(ui.ctx());
        // The deck card's own colour (`DeckView::ui`), so no darker band shows.
        let card = theme::card(&t).fill;
        let fill = match last {
            Some(deck) if self.settings.deck_tint => card.blend(t.deck_wash(deck)),
            _ => card,
        };
        let area = ui.max_rect();
        let rect =
            egui::Rect::from_x_y_ranges(area.x_range(), area.bottom()..=area.bottom() + foot);
        ui.painter().rect_filled(rect, 0.0, fill);
    }

    fn hub_deck(&mut self, ui: &mut Ui, state: &EngineState, deck: usize, drawn: &mut DrawnRow) {
        let width = ui.available_width();
        // The big waves that stand outside their decks, the four one over the
        // other between the tabs and the deck.
        // A phone has no room for the others': only this deck's.
        let waves: Vec<usize> = if crate::phone::on(ui.ctx()) {
            vec![deck]
        } else {
            (0..self.settings.deck_count.min(DECKS)).collect()
        };
        for [a, b] in DECK_PAIRS {
            let [a, b] = [a, b].map(|d| waves.contains(&d).then_some(d));
            self.row_waves(ui, state, ([a, b], false), width);
        }
        let split = heights::split(width);
        let shape = self.decks[deck].shape();
        // What the deck drew over the foot of the screen last frame comes
        // off the waveform now, until it fits.
        let room = ui.available_height() - self.hub_trim;
        let short = room < shape.least(false, split);
        let height = room.max(shape.least(short, split));
        let view = &mut self.decks[deck];
        view.place(shape.place(height, short, split));
        view.sample_state = state.sample_deck[deck];
        view.tint = self.settings.deck_tint.into();
        let foot = ui.max_rect().bottom();
        let used = ui.allocate_ui(vec2(width, height), |ui| {
            view.ui(ui, &state.decks[deck], &state.sync, &mut self.outbox);
        });
        self.hub_trim = (self.hub_trim + used.response.rect.bottom() - foot).clamp(0.0, 400.0);
        drawn.decks.push((deck, view.card_rect(), view.overflow));
    }
}

/// Whether the main side of the hub shows its column of buttons instead of
/// the tab bar: the main screen, and the library reached from it.
/// The width of the hub's right column.
fn master_width(ctx: &egui::Context) -> f32 {
    if crate::phone::on(ctx) {
        PHONE_MASTER_WIDTH
    } else {
        MASTER_WIDTH
    }
}

fn hub_column(ctx: &egui::Context) -> f32 {
    if crate::phone::on(ctx) {
        PHONE_HUB_COLUMN
    } else {
        HUB_COLUMN
    }
}

fn main_side(hub_main: bool, slide: Option<Slide>) -> bool {
    hub_main && matches!(slide, None | Some(Slide::Library))
}

/// The strips' order in the hub's mixer: the third deck left of the first,
/// the fourth right of the second (C, A, B, D), as on a four-channel mixer.
/// The library beside the buttons: its foot in the screen's colour.
fn paint_library_foot(ui: &Ui, room: egui::Rect, foot: f32) {
    // An iPad's column reaches down through the foot: the bar stops short
    // of it.
    let right = if crate::phone::on(ui.ctx()) {
        f32::INFINITY
    } else {
        room.right() - hub_column(ui.ctx()) - 2.0 * GAP
    };
    let t = theme::get(ui.ctx());
    let screen = ui.ctx().content_rect();
    let x = screen.left()..=screen.right().min(right);
    let bar = egui::Rect::from_x_y_ranges(x, (room.bottom() - foot)..=room.bottom());
    ui.painter().rect_filled(bar, 0.0, t.surface);
}

/// Whether the library has the phone's form: its buttons in the hub's column,
/// no row of its own. An iPad has it too, so the two screens are the same.
pub(super) fn phone_library(ctx: &egui::Context) -> bool {
    crate::phone::on(ctx)
        || ctx
            .data(|d| d.get_temp::<bool>(touch_screen_id()))
            .unwrap_or(cfg!(target_os = "ios"))
}

/// A button of the column of buttons. No outline: it would be drawn inside
/// the button, dark on the dark screen, and the button would look narrower
/// than the toolkit's in the same column.
fn column_button(label: &str, on: bool) -> egui::Button<'_> {
    egui::Button::new(label)
        .selected(on)
        .stroke(egui::Stroke::NONE)
        .corner_radius(crate::toolkit::button::RADIUS)
}

fn touch_screen_id() -> egui::Id {
    egui::Id::unique("hub on a touch screen")
}

/// Draws the hub as an iPad does, wherever the test runs.
#[cfg(test)]
pub(super) fn draw_as_touch_screen(ctx: &egui::Context) {
    ctx.data_mut(|d| d.insert_temp(touch_screen_id(), true));
}

/// The decks that are interleaved with each other.
const DECK_PAIRS: [[usize; 2]; 2] = [[0, 1], [2, 3]];

fn mixer_order(count: usize) -> Vec<usize> {
    let (outer, inner): (Vec<usize>, Vec<usize>) = (0..count).partition(|&d| d >= 2);
    let left = outer.iter().copied().filter(|d| d % 2 == 0);
    let right = outer.iter().copied().filter(|d| d % 2 == 1);
    left.chain(inner).chain(right).collect()
}

/// The height of each deck's big wave on the main screen: what the `decks`
/// (each as tall as its entry) leave of `height`, shared out, never under a
/// readable strip nor over a tall one.
fn main_wave_height(height: f32, decks: &[f32], count: usize) -> f32 {
    let used: f32 = decks.iter().sum();
    let each = (height - used) / count.max(1) as f32;
    each.clamp(MAIN_WAVE_LEAST, MAIN_WAVE_MOST)
}

/// The shortest and the tallest big wave on the main screen.
const MAIN_WAVE_LEAST: f32 = 28.0;
/// The home indicator's bar, which the last deck leaves free.
const HOME_BAR: f32 = 8.0;
const MAIN_WAVE_MOST: f32 = 900.0;

/// A gear: a ring with eight teeth.
fn draw_gear(painter: &egui::Painter, centre: egui::Pos2, colour: egui::Color32) {
    let (ring, tooth, reach) = (7.0, 2.5, 11.0);
    let stroke = egui::Stroke::new(2.0, colour);
    painter.circle_stroke(centre, ring, stroke);
    for i in 0..8 {
        let angle = i as f32 * std::f32::consts::FRAC_PI_4;
        let dir = vec2(angle.cos(), angle.sin());
        painter.line_segment(
            [centre + dir * (ring + tooth - 1.0), centre + dir * reach],
            egui::Stroke::new(3.0, colour),
        );
    }
}

/// `text` cut to fit `width` points at `size`, with an ellipsis (a rough
/// per-letter width: the exact one needs the fonts, and a tab only has to
/// keep its title inside).
fn elide(text: &str, width: f32, size: f32) -> String {
    let room = (width / (size * 0.55)).floor().max(1.0) as usize;
    if text.chars().count() <= room {
        return text.to_owned();
    }
    let kept: String = text.chars().take(room.saturating_sub(1)).collect();
    format!("{kept}\u{2026}")
}

/// The standard level meter lying along the foot of a tab, `at.width()`
/// long, its top at `top`; under it, from the right, the share of gain
/// reduction (the master's) in the dynamics' colour.
fn tab_meter(ui: &mut Ui, at: egui::Rect, top: f32, (level, cut): (f32, f32)) {
    let bar = egui::Rect::from_min_size(egui::pos2(at.left(), top), vec2(at.width(), 4.0));
    ui.scope_builder(egui::UiBuilder::new().max_rect(bar), |ui| {
        crate::widgets::meter_across(ui, &[level], at.width(), 4.0);
    });
    if cut > 0.0 {
        let width = at.width() * cut;
        let piece =
            egui::Rect::from_min_size(egui::pos2(at.right() - width, top - 4.0), vec2(width, 3.0));
        ui.painter()
            .rect_filled(piece, 0.0, crate::toolkit::palette().danger);
    }
}

/// A phone's A/B or C/D button, or the iPad's A/B (decks A and B) or A/B/C/D
/// (only C and D, the others are on the A/B button) shows its two decks: a turning mark on the
/// left for the first and on the right for the second while they play, and
/// a tiny level meter along the top for the first, along the foot for the
/// second. Just inside each meter runs the deck's track progress (the top
/// half of the button is the first deck, the bottom half the second); it
/// flashes in the danger colour, that half only, in the track end warning.
fn pair_indicators(
    ui: &Ui,
    rect: egui::Rect,
    (state, warning_s): (&EngineState, f64),
    first: usize,
) {
    let painter = ui.painter_at(rect);
    let ink = ui.visuals().text_color();
    let time = ui.input(|i| i.time) as f32;
    for (side, deck) in [first, first + 1].into_iter().enumerate() {
        let Some(info) = state.decks.get(deck) else {
            continue;
        };
        let level = crate::mixer_view::channel_meter_level(state.mixer.channel_peaks[deck]);
        let bar = egui::Rect::from_min_size(
            egui::pos2(
                rect.left() + 4.0,
                if side == 0 {
                    rect.top() + 2.0
                } else {
                    rect.bottom() - 4.0
                },
            ),
            vec2((rect.width() - 8.0) * level.clamp(0.0, 1.0), 2.0),
        );
        painter.rect_filled(bar, 1.0, ink.gamma_multiply(0.8));
        pair_progress(ui, &painter, rect, side, (info, warning_s));
        if info.playing {
            let r = 5.0;
            let x = if side == 0 {
                rect.left() + 4.0 + r
            } else {
                rect.right() - 4.0 - r
            };
            let centre = egui::pos2(x, rect.center().y);
            let turn = time * std::f32::consts::TAU * 0.8;
            let points = (0..=10)
                .map(|n| {
                    let a = turn + n as f32 * 0.3;
                    centre + vec2(a.cos(), a.sin()) * r
                })
                .collect();
            painter.add(egui::Shape::line(points, egui::Stroke::new(1.5, ink)));
            crate::repaint::moving(ui.ctx());
        }
    }
}

/// One deck's track progress on its pair button: a bar filling the
/// button's top half (`side` 0) or bottom half (1) below or above its level
/// meter, behind the label,
/// filled from the left by the share of the track played; in the track end
/// warning's lit phase the half turns danger. Repaints only while the deck
/// plays.
fn pair_progress(
    ui: &Ui,
    painter: &egui::Painter,
    rect: egui::Rect,
    side: usize,
    (info, warning_s): (&fades_engine::DeckState, f64),
) {
    let ink = ui.visuals().text_color();
    // The deck's half of the button, without the strip its level meter takes.
    let (top, bottom) = if side == 0 {
        (rect.top() + 4.0, rect.center().y)
    } else {
        (rect.center().y, rect.bottom() - 4.0)
    };
    let track = egui::Rect::from_min_max(
        egui::pos2(rect.left() + 4.0, top),
        egui::pos2(rect.right() - 4.0, bottom),
    );
    let flash = crate::track_end::flash_on(info, warning_s);
    let (back, fill) = if flash {
        let danger = crate::toolkit::palette().danger;
        (danger, danger)
    } else {
        (ink.gamma_multiply(0.1), ink.gamma_multiply(0.3))
    };
    painter.rect_filled(track, 1.0, back);
    let width = track.width() * crate::track_end::progress(info);
    if width > 0.0 {
        painter.rect_filled(
            egui::Rect::from_min_size(track.min, vec2(width, track.height())),
            1.0,
            fill,
        );
    }
    if info.playing {
        crate::repaint::moving(ui.ctx());
    }
}

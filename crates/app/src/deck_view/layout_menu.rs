//! The deck's right-click panel: every layout choice at once, in columns
//! side by side, one button per choice. It shows or hides the deck's
//! parts and sets the deck layout options of Preferences (Decks Layout),
//! which it shares. The layout is the same on every deck: the app carries
//! a change made here to the others.

use eframe::egui::{Popup, PopupCloseBehavior, Pos2, Rangef, Rect, Response, Ui, vec2};

use crate::i18n::tr;
use crate::status::DeckType;
use crate::toolkit::{self, Icon};
use crate::waveform::{WaveMode, WaveStyle};
use crate::widgets;

use super::parts::{Area, Column, Entry, Item, LayoutEdit, focus_column, offers, panel_anchor};
use super::readouts::Readout;
use super::{BigView, DeckEvent, DeckSize, DeckView, StemPlace, WaveAbove};

/// The text size of the panel's buttons (the cue and mixer menus' too).
pub(crate) const TEXT: f32 = 11.5;
/// The height of the panel's buttons.
pub(crate) const ROW: f32 = 22.0;
/// The narrowest column.
pub(crate) const MIN_COLUMN: f32 = 96.0;
/// The room between two buttons of a column.
pub(crate) const ROW_GAP: f32 = 2.0;
/// The room above a group's caption, after the group before it.
pub(crate) const GROUP_GAP: f32 = 6.0;

/// The waveform modes the decks show: the big view's and the track
/// overview's.
#[derive(Debug, Clone, Copy)]
struct Looks {
    big: WaveMode,
    overview: WaveMode,
}

impl DeckView {
    /// The panel on a right-click of `response`, over `area`: opened with
    /// that area's column under the pointer. Returns the panel's rectangle
    /// while it is open.
    pub(super) fn layout_popup(&mut self, response: &Response, area: Area) -> Option<Rect> {
        self.layout_popup_with(response, area, |_, _| {})
    }

    /// [`Self::layout_popup`] with `before` drawn above the panel (a
    /// track's own action).
    pub(super) fn layout_popup_with(
        &mut self,
        response: &Response,
        area: Area,
        before: impl FnOnce(&mut Self, &mut Ui),
    ) -> Option<Rect> {
        let ctx = response.ctx.clone();
        let id = Popup::default_response_id(response);
        let (click_id, measured_id) = (id.with("click"), id.with("measured"));
        if response.secondary_clicked()
            && let Some(pointer) = ctx.pointer_hover_pos()
        {
            ctx.data_mut(|d| d.insert_temp(click_id, pointer));
        }
        let mut popup =
            Popup::context_menu(response).close_behavior(PopupCloseBehavior::CloseOnClickOutside);
        let click = ctx.data(|d| d.get_temp::<Pos2>(click_id));
        let measured = ctx.data(|d| d.get_temp::<(Rangef, f32)>(measured_id));
        if let (Some(pointer), Some((column, width))) = (click, measured) {
            popup = popup.anchor(panel_anchor(pointer, column, width, ctx.content_rect()));
        }
        let shown = popup.show(|ui| {
            before(self, ui);
            self.layout_menu(ui, area)
        })?;
        let rect = shown.response.rect;
        // The column's place in the panel, for the next frame's anchor
        // (the panel's first frame is measured, not shown).
        let placed = shown.inner.map(|column| {
            let span = Rangef::new(column.min - rect.left(), column.max - rect.left());
            (span, rect.width())
        });
        ctx.data_mut(|d| match placed {
            Some(placed) => {
                d.insert_temp(measured_id, placed);
            }
            None => d.remove::<(Rangef, f32)>(measured_id),
        });
        Some(rect)
    }

    /// The panel's columns, the same order for every `area`. A readout
    /// switch leaves it open; any other choice closes it. Returns where
    /// `area`'s own column is, left to right.
    pub(super) fn layout_menu(&mut self, ui: &mut Ui, area: Area) -> Option<Rangef> {
        let looks = Looks {
            big: WaveStyle::get(ui.ctx()).mode,
            overview: WaveStyle::overview(ui.ctx()).mode,
        };
        let focus = focus_column(area);
        let mut span = None;
        ui.horizontal_top(|ui| {
            for (n, column) in Column::ALL.into_iter().enumerate() {
                if n > 0 {
                    ui.separator();
                }
                let shown = ui.vertical(|ui| self.menu_column(ui, column, looks));
                if focus == Some(column) {
                    span = Some(shown.response.rect.x_range());
                }
            }
        });
        span
    }

    fn menu_column(&mut self, ui: &mut Ui, column: Column, looks: Looks) {
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        let width = items_width(ui, column.items());
        ui.set_width(width);
        for (n, &item) in column.items().iter().enumerate() {
            if n > 0 {
                ui.add_space(GROUP_GAP);
            }
            widgets::caption(ui, tr(item.caption()));
            for entry in self.menu_entries(item) {
                self.menu_button(ui, entry, width, looks);
            }
        }
    }

    /// The entries of `item` this deck offers.
    fn menu_entries(&self, item: Item) -> Vec<Entry> {
        let current = self.deck_type();
        item.entries()
            .into_iter()
            .filter(|&entry| match entry {
                Entry::DeckType(t) => offers(t, current, self.sample_decks),
                _ => true,
            })
            .collect()
    }

    fn menu_button(&mut self, ui: &mut Ui, entry: Entry, width: f32, looks: Looks) {
        let on = self.entry_on(entry, looks);
        let button = panel_button(entry_icon(entry), tr(entry.label()), on, width);
        let response = ui.add_enabled(self.entry_enabled(entry), button);
        let response = with_hint(response, entry);
        if response.clicked() {
            self.apply_entry(entry, on);
            if !entry.keeps_open() {
                ui.close();
            }
        }
    }

    /// Whether `entry` is on (a switch) or the one picked (a choice).
    fn entry_on(&self, entry: Entry, looks: Looks) -> bool {
        match entry {
            Entry::Readout(readout) => self.parts.readouts.shows(readout),
            Entry::BigView(view) => self.parts.big_view == view,
            // A hidden big view is in none of the places. The position is
            // the decks' choice, lit on every size.
            Entry::Above(wave) => {
                self.parts.position == wave && self.parts.big_view != BigView::Off
            }
            // One look of the big view lit: a mode while it shows the
            // waveform, else the lanes (or none, hidden).
            Entry::WaveMode(mode) => self.parts.big_view == BigView::Waveform && looks.big == mode,
            Entry::Overview(mode) => looks.overview == mode,
            Entry::StemPlace(place) => self.parts.stem_place(self.own_position()) == place,
            Entry::Size(size) => self.size.picked() == size,
            Entry::DeckType(deck_type) => self.deck_type() == deck_type,
            Entry::DeckCount => self.deck_count == 4,
        }
    }

    /// The stem lanes need stems.
    fn entry_enabled(&self, entry: Entry) -> bool {
        self.show_stems || entry != Entry::BigView(BigView::StemLanes)
    }

    /// What a click on `entry` does; `on` is whether it was on.
    fn apply_entry(&mut self, entry: Entry, on: bool) {
        match entry {
            Entry::Readout(readout) => self.parts = self.parts.with_readout(readout, !on),
            Entry::BigView(view) => self.parts = self.parts.with_big_view(view),
            // A position never changes the size.
            Entry::Above(wave) => {
                let view = self.parts.big_view.unhidden(self.show_stems);
                self.parts = self.parts.with_big_view(view).with_position(wave);
            }
            Entry::WaveMode(mode) => {
                self.parts = self.parts.with_big_view(BigView::Waveform);
                self.layout(LayoutEdit::WaveMode(mode));
            }
            Entry::Overview(mode) => self.layout(LayoutEdit::OverviewMode(mode)),
            Entry::StemPlace(place) => self.parts = self.parts.with_stem_place(place),
            // A size never moves the big view.
            Entry::Size(size) => self.set_size(self.size.pick(size)),
            Entry::DeckType(deck_type) if deck_type != self.deck_type() => {
                self.layout(LayoutEdit::DeckType {
                    deck: self.index,
                    deck_type,
                });
            }
            Entry::DeckType(_) => {}
            Entry::DeckCount => self.layout(LayoutEdit::DeckCount(if on { 2 } else { 4 })),
        }
    }

    /// The Big View position action: a click on the position it picks
    /// (`position_toggled`), in the deck or above the decks in the strip
    /// last picked.
    pub(crate) fn toggle_big_view_position(&mut self) {
        let hidden = self.parts.big_view == BigView::Off;
        let p = self.parts;
        let wave = super::position_toggled(p.position, hidden, p.above_size);
        // A position is a choice: whether it was on changes nothing.
        self.apply_entry(Entry::Above(wave), false);
    }

    /// A click on the size `size` in the panel.
    #[cfg(test)]
    pub(crate) fn pick_size(&mut self, size: DeckSize) {
        self.apply_entry(Entry::Size(size), false);
    }

    /// A click on the position `wave` in the panel.
    #[cfg(test)]
    pub(crate) fn pick_position(&mut self, wave: WaveAbove) {
        self.apply_entry(Entry::Above(wave), false);
    }

    fn deck_type(&self) -> DeckType {
        if self.live {
            DeckType::LiveInput
        } else if self.sample_deck.is_some() {
            DeckType::Sample
        } else {
            DeckType::Track
        }
    }

    fn layout(&mut self, edit: LayoutEdit) {
        self.events.push(DeckEvent::Layout(edit));
    }
}

/// A button of the panel: its icon and text, lit when `on`, `width` wide
/// (the Track Editor's look panel too).
pub(crate) fn panel_button(icon: Icon, text: &str, on: bool, width: f32) -> toolkit::Button<'_> {
    toolkit::Button::icon_text(icon, text)
        .lit(on)
        .text_size(TEXT)
        .size(vec2(width, ROW))
}

/// The panel's waveform group, its caption and a button per mode, for
/// another panel (the Track Editor's): the mode clicked.
pub(crate) fn wave_mode_group(ui: &mut Ui, current: WaveMode, width: f32) -> Option<WaveMode> {
    widgets::caption(ui, tr(Item::Waveform.caption()));
    let mut picked = None;
    for entry in Item::Waveform.entries() {
        let Entry::WaveMode(mode) = entry else {
            continue;
        };
        let button = panel_button(entry_icon(entry), tr(entry.label()), mode == current, width);
        if ui.add(button).clicked() {
            picked = Some(mode);
        }
    }
    picked
}

/// The width of the waveform group's column.
pub(crate) fn wave_mode_width(ui: &Ui) -> f32 {
    items_width(ui, &[Item::Waveform])
}

/// The width of a column of `items`: its widest button or caption.
fn items_width(ui: &Ui, items: &[Item]) -> f32 {
    items
        .iter()
        .flat_map(|item| {
            let caption = widgets::hud_job(
                tr(item.caption()),
                10.0,
                widgets::LABEL_TRACKING,
                ui.visuals().text_color(),
            );
            let caption = ui.painter().layout_job(caption).size().x;
            let buttons = item
                .entries()
                .into_iter()
                .map(|e| toolkit::button::icon_text_width(ui, tr(e.label()), TEXT));
            std::iter::once(caption).chain(buttons)
        })
        .fold(MIN_COLUMN, f32::max)
}

/// The longer text of a short entry, or why it is off.
fn with_hint(response: Response, entry: Entry) -> Response {
    match entry {
        Entry::Readout(readout) if readout.label() != entry.label() => {
            response.on_hover_text(tr(readout.label()))
        }
        Entry::BigView(BigView::StemLanes) => response
            .on_hover_text(tr("A track without stems shows the waveform."))
            .on_disabled_hover_text(tr("Stems are switched off (Features)")),
        Entry::Above(WaveAbove::Small) => response.on_hover_text(tr(
            "The small strip above the decks shows the waveform, without the stem lanes.",
        )),
        Entry::Above(wave) => response.on_hover_text(tr(wave.name())),
        Entry::StemPlace(StemPlace::OnBigView) => response.on_hover_text(tr(
            "The stems' controls in front of the big view's lanes, in the deck or above it.",
        )),
        Entry::StemPlace(StemPlace::InDeck) => {
            response.on_hover_text(tr("The stems' controls on a row of the deck."))
        }
        _ => response,
    }
}

/// The icon of each entry, one of its own.
fn entry_icon(entry: Entry) -> Icon {
    match entry {
        Entry::Readout(readout) => readout_icon(readout),
        Entry::BigView(BigView::Waveform) => Icon::Wave,
        Entry::BigView(BigView::StemLanes) | Entry::StemPlace(StemPlace::OnBigView) => Icon::Lanes,
        Entry::BigView(BigView::Off) => Icon::Off,
        Entry::Above(WaveAbove::Off) => Icon::WaveInDeck,
        Entry::Above(WaveAbove::Small) => Icon::WaveAboveSmall,
        Entry::Above(WaveAbove::Big) => Icon::WaveAboveBig,
        Entry::StemPlace(StemPlace::InDeck) => Icon::Sliders,
        Entry::WaveMode(mode) | Entry::Overview(mode) => mode_icon(mode),
        Entry::Size(DeckSize::Micro) => Icon::BoxSmall,
        Entry::Size(DeckSize::Essential) => Icon::BoxMedium,
        Entry::Size(_) => Icon::BoxLarge,
        Entry::DeckType(DeckType::Track) => Icon::Record,
        Entry::DeckType(DeckType::Sample) => Icon::Pads,
        Entry::DeckType(DeckType::LiveInput) => Icon::Mic,
        Entry::DeckCount => Icon::FourDecks,
    }
}

/// A waveform mode's icon, the same for the big view and the overview.
fn mode_icon(mode: WaveMode) -> Icon {
    match mode {
        WaveMode::ThreeBand => Icon::Bands,
        WaveMode::Spectrum => Icon::Spectrum,
        WaveMode::Mono => Icon::Mono,
        WaveMode::Stems => Icon::Stems,
        WaveMode::Spectrogram => Icon::Spectrogram,
        WaveMode::FullSpectrogram => Icon::FullSpectrogram,
    }
}

fn readout_icon(readout: Readout) -> Icon {
    match readout {
        Readout::Tempo => Icon::Metronome,
        Readout::Pitch => Icon::Fader,
        Readout::TrackBpm => Icon::Note,
        Readout::TimeLeft => Icon::Hourglass,
        Readout::TimeElapsed => Icon::Clock,
        Readout::BeatsToEnd => Icon::Beats,
        Readout::NextCue => Icon::Flag,
        Readout::Key => Icon::Sharp,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use eframe::egui;

    use super::*;

    fn all_entries() -> Vec<Entry> {
        Column::ALL
            .iter()
            .flat_map(|c| c.items())
            .flat_map(|i| i.entries())
            .collect()
    }

    /// The modes the menu tests show: 3 bands for both views.
    const LOOKS: Looks = Looks {
        big: WaveMode::ThreeBand,
        overview: WaveMode::ThreeBand,
    };

    #[test]
    fn every_entry_of_a_group_has_an_icon_of_its_own_and_a_look_the_same_in_both() {
        let entries = all_entries();
        for item in Column::ALL.iter().flat_map(|c| c.items()) {
            let icons: HashSet<Icon> = item.entries().into_iter().map(entry_icon).collect();
            assert_eq!(icons.len(), item.entries().len(), "{item:?}");
        }
        let icons: HashSet<Icon> = entries.iter().map(|&e| entry_icon(e)).collect();
        assert_eq!(
            icons.len(),
            entries.len() - WaveMode::ALL.len() - 1,
            "the overview's looks are the big view's, and the controls on the \
             big view show the lanes"
        );
        assert_eq!(
            entry_icon(Entry::StemPlace(StemPlace::OnBigView)),
            entry_icon(Entry::BigView(BigView::StemLanes))
        );
        for mode in WaveMode::ALL {
            assert_eq!(
                entry_icon(Entry::Overview(mode)),
                entry_icon(Entry::WaveMode(mode))
            );
        }
    }

    #[test]
    fn readouts_switch_and_choices_apply_at_once() {
        let mut deck = DeckView::new(0);
        let tempo = Entry::Readout(Readout::Tempo);
        let was = deck.entry_on(tempo, LOOKS);
        deck.apply_entry(tempo, was);
        assert_eq!(deck.entry_on(tempo, LOOKS), !was);
        deck.apply_entry(Entry::BigView(BigView::Off), false);
        assert_eq!(deck.parts.big_view, BigView::Off);
        let hidden = Entry::BigView(BigView::Off);
        assert!(deck.entry_on(hidden, LOOKS));
        assert!(
            !deck.entry_on(Entry::Above(WaveAbove::Off), LOOKS),
            "hidden is the one position lit"
        );
        deck.apply_entry(Entry::Above(WaveAbove::Big), false);
        assert_eq!(deck.parts.position, WaveAbove::Big);
        assert_eq!(deck.size, DeckSize::Full, "a position is not a size");
        assert_eq!(deck.parts.big_view, BigView::StemLanes, "shown again");
        assert!(deck.entry_on(Entry::Above(WaveAbove::Big), LOOKS));
        assert!(!deck.entry_on(hidden, LOOKS));
        deck.apply_entry(Entry::Size(DeckSize::Full), true);
        assert_eq!(deck.parts.position, WaveAbove::Big, "Full keeps it");
        deck.apply_entry(Entry::Size(DeckSize::Micro), false);
        assert_eq!(deck.size, DeckSize::Micro);
        assert_eq!(deck.parts.position, WaveAbove::Big, "Micro keeps it too");
        assert!(
            deck.entry_on(Entry::Above(WaveAbove::Big), LOOKS),
            "still lit"
        );
        deck.apply_entry(Entry::Above(WaveAbove::Small), false);
        assert_eq!(deck.size, DeckSize::Micro, "a position on Micro");
        deck.apply_entry(Entry::Size(DeckSize::Full), false);
        assert_eq!(deck.parts.position, WaveAbove::Small);
        assert!(deck.events.is_empty(), "the deck's own parts");
        deck.apply_entry(Entry::DeckType(DeckType::Track), true);
        assert!(deck.events.is_empty(), "already a track deck");
        deck.apply_entry(Entry::DeckType(DeckType::Sample), false);
        deck.apply_entry(Entry::WaveMode(WaveMode::Mono), false);
        deck.apply_entry(Entry::Overview(WaveMode::Spectrogram), false);
        deck.apply_entry(Entry::DeckCount, false);
        let edits: Vec<LayoutEdit> = deck
            .events
            .iter()
            .filter_map(|e| match e {
                DeckEvent::Layout(edit) => Some(*edit),
                _ => None,
            })
            .collect();
        assert_eq!(
            edits,
            [
                LayoutEdit::DeckType {
                    deck: 0,
                    deck_type: DeckType::Sample
                },
                LayoutEdit::WaveMode(WaveMode::Mono),
                LayoutEdit::OverviewMode(WaveMode::Spectrogram),
                LayoutEdit::DeckCount(4),
            ]
        );
    }

    #[test]
    fn the_big_view_lights_one_look_and_a_mode_shows_the_waveform() {
        let mut deck = DeckView::new(0);
        let lanes = Entry::BigView(BigView::StemLanes);
        let bands = Entry::WaveMode(WaveMode::ThreeBand);
        assert_eq!(deck.parts.big_view, BigView::StemLanes);
        assert!(deck.entry_on(lanes, LOOKS));
        assert!(!deck.entry_on(bands, LOOKS), "the lanes, not the mode");
        assert!(deck.entry_on(Entry::Overview(WaveMode::ThreeBand), LOOKS));
        deck.apply_entry(bands, false);
        assert_eq!(deck.parts.big_view, BigView::Waveform);
        assert!(deck.entry_on(bands, LOOKS) && !deck.entry_on(lanes, LOOKS));
        deck.apply_entry(Entry::BigView(BigView::Off), false);
        assert!(!deck.entry_on(bands, LOOKS), "hidden: no look lit");
        deck.apply_entry(Entry::WaveMode(WaveMode::Mono), false);
        assert_eq!(deck.parts.big_view, BigView::Waveform, "a look shows it");
        deck.apply_entry(Entry::Overview(WaveMode::Mono), false);
        assert_eq!(deck.parts.big_view, BigView::Waveform, "not the big view's");
    }

    #[test]
    fn the_stem_lanes_need_stems_and_sample_decks_need_switching_on() {
        let mut deck = DeckView::new(0);
        let lanes = Entry::BigView(BigView::StemLanes);
        assert!(deck.entry_enabled(lanes));
        deck.show_stems = false;
        assert!(!deck.entry_enabled(lanes));
        assert!(deck.entry_enabled(Entry::BigView(BigView::Waveform)));
        deck.sample_decks = false;
        assert!(
            !deck
                .menu_entries(Item::DeckType)
                .contains(&Entry::DeckType(DeckType::Sample))
        );
    }

    /// One frame of a deck area, `area`, opening the panel on a
    /// right-click the way the deck opens it; returns the panel's
    /// rectangle while it is open.
    fn popup(
        ctx: &egui::Context,
        deck: &mut DeckView,
        area: Area,
        events: Vec<egui::Event>,
    ) -> Option<egui::Rect> {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1200.0, 800.0),
            )),
            events,
            ..egui::RawInput::default()
        };
        let mut rect = None;
        let mut output = ctx.run_ui(input, |ui| {
            let size = egui::vec2(1100.0, 400.0);
            let (_, response) = ui.allocate_exact_size(size, egui::Sense::click());
            rect = deck.layout_popup(&response, area);
        });
        output.textures_delta.clear();
        rect
    }

    /// A click at `at`, pointer moved there first; the panel's rectangle
    /// if it is still open after it.
    fn click(
        ctx: &egui::Context,
        deck: &mut DeckView,
        area: Area,
        at: egui::Pos2,
        button: egui::PointerButton,
    ) -> Option<egui::Rect> {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        popup(ctx, deck, area, vec![egui::Event::PointerMoved(at)]);
        popup(ctx, deck, area, vec![press(true)]);
        popup(ctx, deck, area, vec![press(false)]);
        popup(ctx, deck, area, Vec::new())
    }

    /// The pointer of the right-clicks, and the row of each column's
    /// first button, under its caption.
    const POINTER: egui::Pos2 = egui::pos2(700.0, 50.0);
    const FIRST_ROW: f32 = 21.0;

    #[test]
    fn the_header_s_readouts_open_under_the_pointer_and_keep_it_open() {
        let ctx = egui::Context::default();
        let mut deck = DeckView::new(0);
        let (right, left) = (egui::PointerButton::Secondary, egui::PointerButton::Primary);
        let panel = click(&ctx, &mut deck, Area::Header, POINTER, right).expect("opens");
        assert!(
            panel.width() > 3.0 * MIN_COLUMN && panel.width() > panel.height(),
            "columns side by side, not one list: {panel:?}"
        );
        assert!(panel.min.x < POINTER.x - MIN_COLUMN, "the readouts last");
        // Tempo: the first readout, straight under the pointer.
        let tempo = egui::pos2(POINTER.x, panel.min.y + FIRST_ROW);
        let was = deck.parts.readouts.shows(Readout::Tempo);
        let open = click(&ctx, &mut deck, Area::Header, tempo, left);
        assert_eq!(open, Some(panel), "still open, in the same place");
        assert_eq!(deck.parts.readouts.shows(Readout::Tempo), !was);
        // Micro: the first button of the column on the readouts' left.
        let mut x = tempo.x - 60.0;
        while deck.size != DeckSize::Micro && x > panel.min.x {
            let open = click(&ctx, &mut deck, Area::Header, egui::pos2(x, tempo.y), left);
            assert!(open.is_some() || deck.size == DeckSize::Micro, "at {x}");
            x -= 10.0;
        }
        assert_eq!(deck.size, DeckSize::Micro);
        let closed = popup(&ctx, &mut deck, Area::Header, Vec::new());
        assert!(closed.is_none(), "closed");
    }

    #[test]
    fn the_big_view_opens_the_same_panel_with_its_column_under_the_pointer() {
        let ctx = egui::Context::default();
        let mut deck = DeckView::new(0);
        let right = egui::PointerButton::Secondary;
        let header = click(&ctx, &mut deck, Area::Header, POINTER, right).expect("opens");
        popup(
            &ctx,
            &mut deck,
            Area::Header,
            vec![egui::Event::Key {
                key: egui::Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        let big = click(&ctx, &mut deck, Area::BigView, POINTER, right).expect("opens");
        assert_eq!(big.size(), header.size(), "one layout");
        assert!(big.min.x > header.min.x, "the big view's column first");
        // 3 bands: the big view's first look, under the pointer.
        assert_ne!(deck.parts.big_view, BigView::Waveform);
        let waveform = egui::pos2(POINTER.x, big.min.y + FIRST_ROW);
        let left = egui::PointerButton::Primary;
        assert!(click(&ctx, &mut deck, Area::BigView, waveform, left).is_none());
        assert_eq!(deck.parts.big_view, BigView::Waveform);
    }

    #[test]
    fn a_panel_at_the_window_s_edge_stays_inside_it() {
        let ctx = egui::Context::default();
        let mut deck = DeckView::new(0);
        let right = egui::PointerButton::Secondary;
        // The big view's column is the first: the panel would pass the
        // right edge.
        let edge = egui::pos2(1090.0, 50.0);
        let panel = click(&ctx, &mut deck, Area::BigView, edge, right).expect("opens");
        assert!((panel.max.x - 1200.0).abs() < 1.0, "against it: {panel:?}");
    }
}

//! The deck's right-click panel: every layout choice at once, in columns
//! side by side, one button per choice. It shows or hides the deck's
//! parts and sets the deck layout options of Preferences (Decks Layout),
//! which it shares. The layout is the same on every deck: the app carries
//! a change made here to the others.

use eframe::egui::{Popup, PopupCloseBehavior, Pos2, Rangef, Rect, Response, Ui};

use crate::features::Feature;
use crate::i18n::tr;
use crate::status::DeckType;
use crate::toolkit::{self, Icon};
use crate::waveform::{PaletteChoice, WaveMode, WavePalette, WaveStyle};
use crate::widgets;

use super::parts::{Area, Column, Entry, Item, LayoutEdit, focus_column, offers, panel_anchor};
use super::readouts::Readout;
use super::{BigWave, DeckEvent, DeckSize, DeckView};

/// The text size of the panel's buttons (the cue and mixer menus' too).
pub(crate) const TEXT: f32 = toolkit::button::PANEL_TEXT;
/// The height of the panel's buttons.
pub(crate) const ROW: f32 = toolkit::button::PANEL_ROW;
/// The narrowest column.
pub(crate) const MIN_COLUMN: f32 = 96.0;
/// The room between two buttons of a column.
pub(crate) const ROW_GAP: f32 = 2.0;
/// The room above a group's caption, after the group before it.
pub(crate) const GROUP_GAP: f32 = 6.0;

/// The waveform modes the decks show (the big view's and the track
/// overview's) and their palette.
#[derive(Debug, Clone, Copy)]
struct Looks {
    big: WaveMode,
    overview: WaveMode,
    palette: PaletteChoice,
}

impl DeckView {
    /// The panel on a right-click of `response`, over `area`: opened with
    /// that area's column under the pointer. Returns the panel's rectangle
    /// while it is open.
    pub(super) fn layout_popup(&mut self, response: &Response, area: Area) -> Option<Rect> {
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
        let shown = popup.show(|ui| self.layout_menu(ui, area))?;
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
            palette: PaletteChoice::get(ui.ctx()),
        };
        let focus = focus_column(area);
        let mut span = None;
        ui.horizontal_top(|ui| {
            for (n, column) in Column::ALL.into_iter().enumerate() {
                if n > 0 {
                    ui.separator();
                }
                let items = self.column_items(column);
                let shown = ui.vertical(|ui| self.menu_column(ui, &items, looks));
                if focus == Some(column) {
                    span = Some(shown.response.rect.x_range());
                }
            }
        });
        span
    }

    /// The groups of `column` this deck offers: on the compact hub the
    /// sizes, positions and counts are the screens' own, not a choice.
    fn column_items(&self, column: Column) -> Vec<Item> {
        column
            .items()
            .iter()
            .copied()
            .filter(|item| !(self.touch_hub && matches!(item, Item::Size | Item::DeckCount)))
            .collect()
    }

    fn menu_column(&mut self, ui: &mut Ui, items: &[Item], looks: Looks) {
        ui.spacing_mut().item_spacing.y = ROW_GAP;
        let width = items_width(ui, items);
        ui.set_width(width);
        for (n, &item) in items.iter().enumerate() {
            if n > 0 {
                ui.add_space(GROUP_GAP);
            }
            crate::toolkit::text::caption(ui, tr(item.caption()));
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
                Entry::DeckType(t) => offers(
                    t,
                    current,
                    (
                        self.features.on(Feature::SampleDecks),
                        self.features.on(Feature::Timecode),
                        self.dn2.offered,
                    ),
                ),
                // Only with a track loaded.
                Entry::OpenInLibrary => self.track_id().is_some(),
                // The hub always has the big waveform above the decks.
                Entry::BigWave(wave) => wave.above() || !self.touch_hub,
                _ => true,
            })
            .collect()
    }

    fn menu_button(&mut self, ui: &mut Ui, entry: Entry, width: f32, looks: Looks) {
        let on = self.entry_on(entry, looks);
        let button = match entry {
            Entry::Palette(palette) => {
                let theme = crate::theme::get(ui.ctx());
                let colors = palette.colors(&theme, looks.palette.custom);
                toolkit::Button::swatch_text(colors, tr(entry.label()))
                    .lit(on)
                    .panel_row(width)
            }
            _ => panel_button(entry_icon(entry), tr(entry.label()), on, width),
        };
        let response = ui.add(button);
        if let Some(action) = self.entry_action(entry) {
            crate::learn_mode::tag(ui, response.rect, action);
        }
        let response = with_hint(response, entry, self.entry_shows(entry));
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
            // The hub shows one in the deck as a strip per deck.
            Entry::BigWave(BigWave::Above) if self.touch_hub => {
                matches!(
                    self.parts.with_big_wave_shown().big_wave,
                    BigWave::Above | BigWave::InDeck
                )
            }
            Entry::BigWave(wave) if self.touch_hub => {
                self.parts.with_big_wave_shown().big_wave == wave
            }
            // The decks' choice, lit on every size.
            Entry::BigWave(wave) => self.parts.big_wave == wave,
            Entry::WaveMode(mode) => {
                (self.touch_hub || self.parts.big_wave != BigWave::Off) && looks.big == mode
            }
            Entry::Overview(mode) => looks.overview == mode,
            Entry::Palette(palette) => looks.palette.palette == palette,
            Entry::Size(size) => self.size.picked() == size,
            Entry::DeckType(deck_type) => self.deck_type() == deck_type,
            Entry::DeckCount => self.deck_count == 4,
            Entry::OpenInLibrary => false,
        }
    }

    /// Whether `entry` gives this deck what it names: the In deck position
    /// gives a Micro deck no big view (no room in its card; the User,
    /// 2026-12-21). It stays offered, the position being all the decks'.
    fn entry_shows(&self, entry: Entry) -> bool {
        match entry {
            Entry::BigWave(wave) => wave.shows_in(self.size),
            _ => true,
        }
    }

    /// What a click on `entry` does; `on` is whether it was on.
    fn apply_entry(&mut self, entry: Entry, on: bool) {
        match entry {
            Entry::Readout(readout) => self.parts = self.parts.with_readout(readout, !on),
            // It never changes the size.
            Entry::BigWave(wave) => self.parts = self.parts.with_big_wave(wave),
            // A look shows a hidden big waveform.
            Entry::WaveMode(mode) => {
                self.parts = self.parts.with_big_wave_shown();
                self.layout(LayoutEdit::WaveMode(mode));
            }
            Entry::Overview(mode) => self.layout(LayoutEdit::OverviewMode(mode)),
            Entry::Palette(palette) => self.layout(LayoutEdit::Palette(palette)),
            // A size never moves the big view.
            Entry::Size(size) => self.set_size(self.size.pick(size)),
            Entry::DeckType(deck_type) if deck_type != self.deck_type() => {
                self.layout(LayoutEdit::DeckType {
                    deck: self.index,
                    deck_type,
                });
            }
            Entry::DeckType(_) => {}
            Entry::OpenInLibrary => {
                if let Some(track) = self.track_id() {
                    self.events.push(DeckEvent::ShowInBrowser(track));
                }
            }
            Entry::DeckCount => self.layout(LayoutEdit::DeckCount(if on { 2 } else { 4 })),
        }
    }

    /// The Big View position action: in the deck, or above the decks as last
    /// picked.
    pub(crate) fn toggle_big_view_position(&mut self) {
        self.parts = self.parts.with_position_toggled();
    }

    /// The interleave action: interleaved, or a strip per deck.
    pub(crate) fn toggle_interleaved(&mut self) {
        self.parts = self.parts.with_interleaved_toggled();
    }

    /// A click on the size `size` in the panel.
    #[cfg(test)]
    pub(crate) fn pick_size(&mut self, size: DeckSize) {
        self.apply_entry(Entry::Size(size), false);
    }

    /// A click on the big waveform `wave` in the panel.
    #[cfg(test)]
    pub(crate) fn pick_big_wave(&mut self, wave: BigWave) {
        self.apply_entry(Entry::BigWave(wave), false);
    }

    /// The mapping a deck type's entry learns: the deck type switch, Live
    /// Input, DVS.
    fn entry_action(&self, entry: Entry) -> Option<fades_control::Action> {
        use fades_control::Action;
        let deck = self.index;
        match entry {
            Entry::DeckType(DeckType::Track | DeckType::Sample) => Some(Action::DeckType { deck }),
            Entry::DeckType(DeckType::LiveInput) => Some(Action::LiveInput { deck }),
            Entry::DeckType(DeckType::Timecode) => Some(Action::TimecodeOn { deck }),
            _ => None,
        }
    }

    pub(crate) fn deck_type(&self) -> DeckType {
        if self.dn2.look.is_some() {
            DeckType::Overbridge
        } else if self.live {
            DeckType::LiveInput
        } else if self.dvs.is_some() {
            DeckType::Timecode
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
        .panel_row(width)
}

/// The panel's waveform group, its caption and a button per mode, for
/// another panel (the Track Editor's): the mode clicked.
pub(crate) fn wave_mode_group(ui: &mut Ui, current: WaveMode, width: f32) -> Option<WaveMode> {
    crate::toolkit::text::caption(ui, tr(Item::Waveform.caption()));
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

/// The longer text of a short entry, or why it is off; `shows`: whether
/// it gives this deck what it names (`entry_shows`).
fn with_hint(response: Response, entry: Entry, shows: bool) -> Response {
    match entry {
        Entry::BigWave(BigWave::InDeck) if !shows => response.on_hover_text(tr(
            "In the deck. A Micro deck has no room for the big waveform there and shows none.",
        )),
        Entry::Readout(readout) if readout.label() != entry.label() => {
            response.on_hover_text(tr(readout.label()))
        }
        Entry::BigWave(BigWave::Off) => response.on_hover_text(tr("No big waveform.")),
        Entry::BigWave(BigWave::InDeck) => {
            response.on_hover_text(tr("In each deck; split by stem when the track has stems."))
        }
        Entry::BigWave(BigWave::Above) => response.on_hover_text(tr(
            "A strip per deck above the decks; split by stem when the track has stems. Drag \
             its lower edge for its height.",
        )),
        Entry::BigWave(BigWave::AboveWhole) => response.on_hover_text(tr(
            "A strip per deck above the decks with the whole waveform, not split by stem. \
             Drag its lower edge for its height.",
        )),
        Entry::BigWave(BigWave::Interleaved) => response.on_hover_text(tr(
            "The two decks of a row in one strip above the decks: the first deck's waveform \
             above a line, the second deck's below.",
        )),
        Entry::Palette(WavePalette::Custom) => {
            response.on_hover_text(tr("Your own colours: opens their editor"))
        }
        Entry::DeckType(DeckType::Timecode) => response.on_hover_text(tr(
            "DVS: play the deck from a timecode record on a turntable: the record \
             moves the track. Its setup opens from the deck's DVS button.",
        )),
        _ => response,
    }
}

/// The icon of each entry, one of its own.
fn entry_icon(entry: Entry) -> Icon {
    match entry {
        Entry::Readout(readout) => readout_icon(readout),
        // A palette is drawn with a sample of its colours instead.
        Entry::Palette(_) => Icon::Wave,
        Entry::BigWave(BigWave::Off) => Icon::Off,
        Entry::BigWave(BigWave::InDeck) => Icon::WaveInDeck,
        Entry::BigWave(BigWave::Above) => Icon::WaveAbove,
        Entry::BigWave(BigWave::AboveWhole) => Icon::WholeWaveAbove,
        Entry::BigWave(BigWave::Interleaved) => Icon::LanePairs,
        Entry::WaveMode(mode) | Entry::Overview(mode) => mode_icon(mode),
        Entry::Size(DeckSize::Micro) => Icon::BoxSmall,
        Entry::Size(DeckSize::Essential) => Icon::BoxMedium,
        Entry::Size(_) => Icon::BoxLarge,
        Entry::DeckType(DeckType::Track) => Icon::Record,
        Entry::DeckType(DeckType::Sample) => Icon::Pads,
        Entry::DeckType(DeckType::LiveInput) => Icon::Mic,
        Entry::DeckType(DeckType::Timecode) => Icon::Turntable,
        Entry::DeckType(DeckType::Overbridge) => Icon::Elektron,
        Entry::DeckCount => Icon::FourDecks,
        Entry::OpenInLibrary => Icon::Folder,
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
        Readout::NextCue => Icon::Flag,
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
        palette: PaletteChoice {
            palette: WavePalette::Tricolor,
            custom: [[0; 3]; 3],
        },
    };

    #[test]
    fn every_entry_of_a_group_has_an_icon_of_its_own_and_a_look_the_same_in_both() {
        let entries = all_entries();
        for item in Column::ALL.iter().flat_map(|c| c.items()) {
            if *item == Item::Palette {
                continue; // a sample of its colours each
            }
            let icons: HashSet<Icon> = item.entries().into_iter().map(entry_icon).collect();
            assert_eq!(icons.len(), item.entries().len(), "{item:?}");
        }
        let icons: HashSet<Icon> = entries.iter().map(|&e| entry_icon(e)).collect();
        assert_eq!(
            icons.len(),
            entries.len() - WaveMode::ALL.len() - (WavePalette::ALL.len() - 1),
            "the overview's looks are the big view's, and the palettes show \
             their colours"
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
        let off = Entry::BigWave(BigWave::Off);
        deck.apply_entry(off, false);
        for wave in BigWave::ALL {
            assert_eq!(
                deck.entry_on(Entry::BigWave(wave), LOOKS),
                wave == BigWave::Off
            );
        }
        let above = Entry::BigWave(BigWave::Above);
        deck.apply_entry(above, false);
        assert_eq!(deck.size, DeckSize::Full, "the waveform is not a size");
        assert!(deck.entry_on(above, LOOKS) && !deck.entry_on(off, LOOKS));
        for size in [DeckSize::Full, DeckSize::Micro] {
            deck.apply_entry(Entry::Size(size), false);
            assert_eq!(deck.size, size);
            assert_eq!(deck.parts.big_wave, BigWave::Above, "{size:?} keeps it");
        }
        // The User, 2026-12-21: above the decks Micro has its big waveform;
        // in the deck it has none, and the entry says so.
        assert!(deck.entry_shows(above));
        assert!(!deck.entry_shows(Entry::BigWave(BigWave::InDeck)));
        assert!(deck.entry_on(above, LOOKS), "still lit");
        deck.apply_entry(Entry::Size(DeckSize::Full), false);
        assert!(deck.events.is_empty(), "the deck's own parts");
        deck.apply_entry(Entry::DeckType(DeckType::Track), true);
        assert!(deck.events.is_empty(), "already a track deck");
        deck.apply_entry(Entry::DeckType(DeckType::Sample), false);
        deck.apply_entry(Entry::WaveMode(WaveMode::Mono), false);
        deck.apply_entry(Entry::Overview(WaveMode::Spectrogram), false);
        assert!(deck.entry_on(Entry::Palette(WavePalette::Tricolor), LOOKS));
        deck.apply_entry(Entry::Palette(WavePalette::Custom), false);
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
                LayoutEdit::Palette(WavePalette::Custom),
                LayoutEdit::DeckCount(4),
            ]
        );
    }

    #[test]
    fn a_look_shows_a_hidden_big_waveform_again() {
        let mut deck = DeckView::new(0);
        let bands = Entry::WaveMode(WaveMode::ThreeBand);
        assert!(deck.entry_on(bands, LOOKS));
        deck.apply_entry(Entry::BigWave(BigWave::Off), false);
        assert!(!deck.entry_on(bands, LOOKS), "hidden: no look lit");
        deck.apply_entry(Entry::Overview(WaveMode::Mono), false);
        assert_eq!(deck.parts.big_wave, BigWave::Off, "not the big one's");
        deck.apply_entry(Entry::WaveMode(WaveMode::Mono), false);
        assert_eq!(deck.parts.big_wave, BigWave::Interleaved, "as it was");
    }

    #[test]
    fn the_hub_offers_the_places_above_the_decks_and_lights_what_it_shows() {
        let mut deck = DeckView::new(0);
        deck.touch_hub = true;
        let (above, whole, interleaved) = (
            Entry::BigWave(BigWave::Above),
            Entry::BigWave(BigWave::AboveWhole),
            Entry::BigWave(BigWave::Interleaved),
        );
        let places = [above, whole, interleaved];
        assert_eq!(deck.menu_entries(Item::Position), places);
        for (wave, lit) in [
            (BigWave::Interleaved, interleaved),
            (BigWave::Above, above),
            (BigWave::AboveWhole, whole),
            (BigWave::Off, whole),
            (BigWave::InDeck, above),
        ] {
            deck.parts = deck.parts.with_big_wave(wave);
            for entry in places {
                assert_eq!(deck.entry_on(entry, LOOKS), entry == lit, "{wave:?}");
            }
        }
    }

    #[test]
    fn sample_decks_need_switching_on() {
        let mut deck = DeckView::new(0);
        deck.features = deck.features.with(Feature::SampleDecks, false);
        assert!(
            !deck
                .menu_entries(Item::DeckType)
                .contains(&Entry::DeckType(DeckType::Sample))
        );
    }

    #[test]
    fn the_deck_type_group_offers_dvs_and_a_dvs_deck_lights_it() {
        let mut deck = DeckView::new(1);
        deck.features = deck.features.with(Feature::SampleDecks, false);
        let dvs = Entry::DeckType(DeckType::Timecode);
        assert!(
            deck.menu_entries(Item::DeckType).contains(&dvs),
            "offered while the feature is on"
        );
        assert_eq!(tr(dvs.label()), "DVS");
        assert_eq!(entry_icon(dvs), Icon::Turntable);
        assert_eq!(
            deck.entry_action(dvs),
            Some(fades_control::Action::TimecodeOn { deck: 1 }),
            "learnable"
        );
        assert!(!deck.entry_on(dvs, LOOKS));
        deck.apply_entry(dvs, false);
        assert!(matches!(
            deck.events.as_slice(),
            [DeckEvent::Layout(LayoutEdit::DeckType {
                deck: 1,
                deck_type: DeckType::Timecode
            })]
        ));
        deck.dvs = Some(Box::default());
        assert!(deck.entry_on(dvs, LOOKS), "a DVS deck");
        assert!(!deck.entry_on(Entry::DeckType(DeckType::Track), LOOKS));
        deck.live = true;
        assert_eq!(deck.deck_type(), DeckType::LiveInput);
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
        // 3 bands: the big view's first look, under the pointer; a look
        // leaves the big waveform where it is.
        assert_eq!(deck.parts.big_wave, BigWave::Interleaved);
        let waveform = egui::pos2(POINTER.x, big.min.y + FIRST_ROW);
        let left = egui::PointerButton::Primary;
        assert!(click(&ctx, &mut deck, Area::BigView, waveform, left).is_none());
        assert_eq!(deck.parts.big_wave, BigWave::Interleaved);
        assert!(
            deck.events.iter().any(|e| matches!(
                e,
                DeckEvent::Layout(LayoutEdit::WaveMode(WaveMode::ThreeBand))
            )),
            "the look picked"
        );
    }

    /// The height of `column` drawn alone, the way the panel draws it.
    fn column_height(deck: &mut DeckView, column: Column) -> f32 {
        let ctx = egui::Context::default();
        let mut height = 0.0;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            height = ui
                .vertical(|ui| deck.menu_column(ui, column.items(), LOOKS))
                .response
                .rect
                .height();
        });
        output.textures_delta.clear();
        height
    }

    #[test]
    fn no_column_is_taller_than_the_overview_s() {
        let mut deck = DeckView::new(0);
        assert!(
            deck.features.on(Feature::SampleDecks),
            "every deck type offered: the longest"
        );
        let tallest = column_height(&mut deck, Column::Overview);
        for column in Column::ALL {
            let height = column_height(&mut deck, column);
            assert!(
                height <= tallest + 0.5,
                "{column:?}: {height} over {tallest}"
            );
        }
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

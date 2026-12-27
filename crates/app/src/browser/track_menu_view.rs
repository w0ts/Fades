//! Draws the track list's right-click panel: the columns of
//! `track_menu`, every entry a button with an icon, no submenus. Every
//! entry acts at once and closes the panel.

use eframe::egui::{Ui, vec2};

use crate::i18n::tr;
use crate::toolkit::{self, Icon, Lit};
use crate::{theme, widgets};

use super::files::reveal;
use super::retag::Menu;
use super::table::Pending;
use super::track_menu::{Editor, Effect, Entry, Facts, Flow, List, Part, acting_on, columns};
use super::{Browser, BrowserAction, Source};

/// The text size of the panel's buttons.
const TEXT: f32 = toolkit::button::PANEL_TEXT;
/// The height of the panel's buttons.
pub(super) const ROW: f32 = toolkit::button::PANEL_ROW;
/// The width of a small button: a deck letter, a swatch, a star.
const SMALL: f32 = 22.0;
/// The narrowest a small button gets to keep its row on one line: its icon.
const NARROW: f32 = 2.0 * toolkit::button::ICON_HALF;
/// The narrowest column.
const MIN_COLUMN: f32 = 110.0;
/// The room between two buttons.
const GAP: f32 = 2.0;
/// The room above a group's caption, after the group before it.
const GROUP_GAP: f32 = 6.0;

/// The right-clicked track, as the panel needs it.
pub(super) struct Panel<'a> {
    pub facts: Facts,
    /// The row as listed: a deck loads it (a shared row with a local copy
    /// loads that copy, with the other device's cues when it has none).
    pub shown: i64,
    /// The track's file.
    pub path: &'a str,
    pub rating: u8,
    pub color: u8,
}

/// Where the panel leaves what a click asks for.
pub(super) struct Out<'a> {
    pub pending: &'a mut Vec<Pending>,
    pub actions: &'a mut Vec<BrowserAction>,
}

impl Browser {
    /// The track a right-click on the row `id` acts on: a shared row's
    /// local copy when this library has the same track.
    pub(super) fn menu_track(&self, id: i64) -> i64 {
        acting_on(id, self.read_only(id), self.local_copy(id))
    }

    /// What the panel needs to know about a right-click on track `id`.
    pub(super) fn menu_facts(
        &self,
        id: i64,
        path: &str,
        deck_count: usize,
        playlist: Option<i64>,
    ) -> Facts {
        let id = self.menu_track(id);
        let count = self.selection.len().max(1);
        Facts {
            id,
            count,
            deck_count,
            stem_file: crate::stems::is_stem_file(std::path::Path::new(path))
                || self.generated_stems(id).is_some(),
            can_generate_stems: count == 1 && self.can_generate_stems(id),
            has_own_stems: count == 1 && self.has_own_stems(id),
            editor: if self.shown(super::TreeNode::TrackEditor) {
                Editor::On
            } else {
                Editor::Off
            },
            list: match (playlist, &self.source, self.loops) {
                (_, Source::History(session), _) if self.read_only(id) => {
                    List::GuestPlayed(*session)
                }
                _ if self.read_only(id) => List::Guest,
                (Some(node), _, _) => List::Playlist(node),
                (None, Source::Loops, Some(loops)) => List::Loops(loops),
                (None, Source::Recordings, _) => List::Recordings,
                (None, Source::History(session), _) => List::History(*session),
                _ => List::Other,
            },
        }
    }
}

#[cfg(test)]
impl Browser {
    /// The right-click panel on the shown row `id` alone (tests): selects
    /// it, and gives its facts and entries.
    pub(super) fn menu_on(&mut self, id: i64) -> (Facts, Vec<Entry>) {
        if let Some(row) = self.view.iter().position(|&v| v == id) {
            self.selection.click(row, false, false);
        }
        let path = self.row(id).map_or_default(|t| t.path.clone());
        let facts = self.menu_facts(id, &path, 2, None);
        let entries = columns(facts)
            .into_iter()
            .flatten()
            .flat_map(|Part::Group { entries, .. }| entries)
            .collect();
        (facts, entries)
    }

    /// The labels of the right-click panel on the shown row `id` (tests).
    pub(crate) fn menu_labels(&mut self, id: i64) -> Vec<String> {
        let (facts, entries) = self.menu_on(id);
        entries.iter().map(|e| e.label(facts.count)).collect()
    }

    /// The track the right-click panel on row `id` acts on (tests).
    pub(crate) fn menu_acts_on(&mut self, id: i64) -> i64 {
        self.menu_on(id).0.id
    }

    /// A click on the panel's entry `label` on the shown row `id` (tests):
    /// what it asks of the list is applied; a load or the Track Editor is
    /// given back.
    pub(crate) fn menu_click(&mut self, id: i64, label: &str) -> Option<BrowserAction> {
        let (facts, entries) = self.menu_on(id);
        let entry = entries
            .into_iter()
            .find(|e| e.label(facts.count) == label)?;
        match entry.effect(facts.id) {
            Effect::Pending(pending) => self.apply(pending),
            Effect::Load { deck, .. } => return Some(BrowserAction::Load { deck, track: id }),
            Effect::TrackEditor => return Some(BrowserAction::EditInTrackEditor(facts.id)),
            Effect::Reveal | Effect::Tagging(_) => {}
        }
        None
    }
}

/// The panel, its columns side by side with a line between them.
pub(super) fn show(ui: &mut Ui, panel: &Panel, out: &mut Out) {
    ui.horizontal_top(|ui| {
        for (n, column) in columns(panel.facts).iter().enumerate() {
            if n > 0 {
                ui.separator();
            }
            ui.vertical(|ui| show_column(ui, column, panel, out));
        }
    });
}

/// A column of an add-on page's own entries, in the panel's look; the one
/// clicked, by its place.
pub(super) fn page_column(ui: &mut Ui, caption: &str, entries: &[(Icon, String)]) -> Option<usize> {
    let mut picked = None;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        let width = entries
            .iter()
            .map(|(_, text)| toolkit::button::icon_text_width(ui, text, TEXT))
            .fold(MIN_COLUMN, f32::max);
        ui.set_width(width);
        toolkit::text::caption(ui, caption);
        for (n, (icon, text)) in entries.iter().enumerate() {
            let button = toolkit::Button::icon_text(*icon, text).panel_row(width);
            if ui.add(button).clicked() {
                picked = Some(n);
                ui.close();
            }
        }
    });
    picked
}

fn show_column(ui: &mut Ui, column: &[Part], panel: &Panel, out: &mut Out) {
    ui.spacing_mut().item_spacing = vec2(GAP, GAP);
    let width = column_width(ui, column, panel);
    ui.set_width(width);
    for (n, part) in column.iter().enumerate() {
        if n > 0 {
            ui.add_space(GROUP_GAP);
        }
        let Part::Group {
            caption,
            flow,
            entries,
        } = part;
        crate::toolkit::text::caption(ui, tr(caption));
        match flow {
            Flow::Down => {
                for &entry in entries {
                    entry_button(ui, entry, (Flow::Down, width), panel, out);
                }
            }
            Flow::Across => {
                let small = small_width(width, entries.len());
                ui.horizontal_wrapped(|ui| {
                    for &entry in entries {
                        entry_button(ui, entry, (Flow::Across, small), panel, out);
                    }
                });
            }
        }
    }
}

/// The width of each of `count` small buttons side by side in a column
/// `width` wide: `SMALL`, or narrower down to `NARROW` when that keeps them
/// on one line (the rating's none and five stars); else they wrap at
/// `SMALL` (the swatches).
fn small_width(width: f32, count: usize) -> f32 {
    let gaps = GAP * count.saturating_sub(1) as f32;
    let shared = ((width - gaps) / count.max(1) as f32).floor();
    if shared >= NARROW {
        shared.min(SMALL)
    } else {
        SMALL
    }
}

/// The widest of `column`'s captions and buttons.
fn column_width(ui: &Ui, column: &[Part], panel: &Panel) -> f32 {
    let caption = |text: &str| {
        let job = widgets::hud_job(
            tr(text),
            10.0,
            widgets::LABEL_TRACKING,
            ui.visuals().text_color(),
        );
        ui.painter().layout_job(job).size().x
    };
    let count = panel.facts.count;
    column
        .iter()
        .map(|part| match part {
            Part::Group {
                caption: text,
                flow: Flow::Down,
                entries,
            } => entries
                .iter()
                .map(|e| toolkit::button::icon_text_width(ui, tr(&e.label(count)), TEXT))
                .fold(caption(text), f32::max),
            Part::Group {
                caption: text,
                flow: Flow::Across,
                ..
            } => caption(text),
        })
        .fold(MIN_COLUMN, f32::max)
}

/// A button `width` wide: a row of a column, or one of several side by
/// side.
fn entry_button(
    ui: &mut Ui,
    entry: Entry,
    (flow, width): (Flow, f32),
    panel: &Panel,
    out: &mut Out,
) {
    let count = panel.facts.count;
    let label = entry.label(count);
    let lit = entry.lit(panel.rating, panel.color);
    let button = match (entry, icon(entry)) {
        (Entry::Load { deck, .. }, _) => toolkit::Button::new(tr(&label))
            .lit(true)
            .color(theme::get(ui.ctx()).decks[deck % 4]),
        // A swatch: its colour, full for the track's own.
        (Entry::Color(value), None) => toolkit::Button::new("")
            .state(if lit { Lit::On } else { Lit::Half })
            .color(crate::columns::track_colour(value).unwrap_or(toolkit::palette().lit)),
        (_, Some(icon)) if label.is_empty() => toolkit::Button::icon(icon).lit(lit),
        (_, Some(icon)) => toolkit::Button::icon_text(icon, tr(&label)).lit(lit),
        (_, None) => toolkit::Button::new(tr(&label)).lit(lit),
    };
    let button = match flow {
        Flow::Down => button.panel_row(width),
        Flow::Across => button.text_size(TEXT).size(vec2(width, ROW)),
    };
    let mut response = ui.add(button);
    if let Some(hint) = entry.hint(count) {
        response = response.on_hover_text(tr(&hint));
    }
    if let Entry::Rate(rating) = entry {
        response = response.on_hover_ui(|ui| {
            crate::star_rating::show(ui, rating);
        });
    }
    if response.clicked() {
        match entry.effect(panel.facts.id) {
            Effect::Pending(pending) => out.pending.push(pending),
            Effect::Load { deck, mode } => {
                let track = panel.shown;
                out.actions.push(match mode {
                    Some(mode) => BrowserAction::LoadAs { deck, track, mode },
                    None => BrowserAction::Load { deck, track },
                });
            }
            Effect::Reveal => reveal(panel.path),
            Effect::Tagging(menu) => super::retag::choose(ui.ctx(), menu),
            Effect::TrackEditor => {
                out.actions
                    .push(BrowserAction::EditInTrackEditor(panel.facts.id));
            }
        }
        ui.close();
    }
}

/// The icon of each entry; a swatch and a deck letter have none.
fn icon(entry: Entry) -> Option<Icon> {
    Some(match entry {
        Entry::Load { .. } | Entry::Color(1..) => return None,
        Entry::Color(0) | Entry::Rate(0) => Icon::Off,
        Entry::Rate(_) => Icon::Star,
        Entry::Preview => Icon::Headphones,
        Entry::AddToPlaylist => Icon::Plus,
        Entry::GenerateStems => Icon::Stems,
        Entry::DeleteStems
        | Entry::DeleteRecordings
        | Entry::DeleteFromHistory(_)
        | Entry::DeleteFromCollection => Icon::Trash,
        Entry::RemoveFromPlaylist(_) | Entry::RemoveFromLoops(_) => Icon::Minus,
        Entry::Consolidate(_) => Icon::Order,
        Entry::TrackList => Icon::Clock,
        Entry::ResetPlayed => Icon::Undo,
        Entry::SendTo => Icon::Share,
        Entry::Analyse { special: false } => Icon::Wave,
        Entry::Analyse { special: true } => Icon::Sliders,
        Entry::SectionCues => Icon::Flag,
        Entry::BeatGrid => Icon::Metronome,
        Entry::BeatGridHarder => Icon::BeatGrid,
        Entry::TrackEditor => Icon::Beats,
        Entry::Lock(true) => Icon::Lock,
        Entry::Lock(false) => Icon::Unlock,
        Entry::Tagging(Menu::LookUp) | Entry::SearchInPlaylists => Icon::Magnifier,
        Entry::Tagging(Menu::Fill) => Icon::Wand,
        Entry::Tagging(Menu::Page) => Icon::Tag,
        Entry::Scan | Entry::FullRescan => Icon::Sync,
        Entry::QuickScan => Icon::Bolt,
        Entry::Relocate => Icon::File,
        Entry::ShowInFinder => Icon::Folder,
        Entry::Edit | Entry::Comment => Icon::Pencil,
    })
}

#[cfg(test)]
mod tests {
    use eframe::egui;

    use super::*;

    #[test]
    fn every_button_but_letters_and_swatches_has_an_icon() {
        let facts = Facts {
            id: 1,
            count: 2,
            deck_count: 4,
            list: List::Playlist(3),
            ..Facts::default()
        };
        for Part::Group { entries, .. } in columns(facts).into_iter().flatten() {
            for entry in entries {
                let bare = matches!(entry, Entry::Load { .. } | Entry::Color(1..));
                assert_eq!(icon(entry).is_none(), bare, "{entry:?}");
            }
        }
    }

    #[test]
    fn small_buttons_narrow_only_to_stay_on_one_line() {
        assert_eq!(small_width(200.0, 6), SMALL, "room enough: full size");
        let rating = small_width(MIN_COLUMN, 6);
        assert!((NARROW..SMALL).contains(&rating), "{rating}");
        assert!(6.0 * rating + 5.0 * GAP <= MIN_COLUMN, "one line");
        assert_eq!(small_width(MIN_COLUMN, 8), SMALL, "swatches wrap");
        assert_eq!(small_width(MIN_COLUMN, 0), SMALL);
    }

    /// The button rectangles of the column holding `caption`, in the order
    /// they are drawn, and the column's rectangle.
    fn column_buttons(caption: &str) -> (Vec<egui::Rect>, egui::Rect) {
        let facts = Facts {
            id: 5,
            count: 1,
            deck_count: 4,
            ..Facts::default()
        };
        let column = columns(facts)
            .into_iter()
            .find(|c| c.iter().any(|Part::Group { caption: c, .. }| *c == caption))
            .expect("a column with the caption");
        let panel = Panel {
            facts,
            shown: facts.id,
            path: "/nowhere/track.wav",
            rating: 3 * super::super::track_menu::STAR,
            color: 2,
        };
        let (mut pending, mut actions) = (Vec::new(), Vec::new());
        let mut out = Out {
            pending: &mut pending,
            actions: &mut actions,
        };
        let ctx = egui::Context::default();
        let mut rect = egui::Rect::NOTHING;
        let mut frame = || {
            ctx.run_ui(egui::RawInput::default(), |ui| {
                let shown = egui::Area::new(egui::Id::unique("track column"))
                    .fixed_pos(egui::Pos2::ZERO)
                    .show(ui.ctx(), |ui| {
                        ui.vertical(|ui| show_column(ui, &column, &panel, &mut out));
                    });
                rect = shown.response.rect;
            })
        };
        // The first frame only measures the area; the second draws it.
        frame().textures_delta.clear();
        let mut output = frame();
        output.textures_delta.clear();
        let buttons = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r) if (r.rect.height() - ROW).abs() < 0.5 => Some(r.rect),
                _ => None,
            })
            .collect();
        (buttons, rect)
    }

    #[test]
    fn the_rating_s_six_buttons_fit_on_one_line_of_the_column() {
        let (buttons, column) = column_buttons("Rating");
        let rating = &buttons[buttons.len() - 6..];
        let top = rating[0].top();
        for button in rating {
            assert!((button.top() - top).abs() < 0.5, "one line: {rating:?}");
            assert!(
                button.right() <= column.right() + 0.5,
                "{button:?} in {column:?}"
            );
            assert!(button.width() >= NARROW, "{button:?}");
        }
    }

    /// One frame of the panel at the window's corner, with `events`; its
    /// rectangle and every text drawn with its place.
    fn frame(
        ctx: &egui::Context,
        panel: &Panel,
        out: &mut Out,
        events: Vec<egui::Event>,
    ) -> (egui::Rect, Vec<(String, egui::Rect)>) {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(1400.0, 900.0),
            )),
            events,
            ..egui::RawInput::default()
        };
        let mut rect = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(input, |ui| {
            let shown = egui::Area::new(egui::Id::unique("track panel"))
                .fixed_pos(egui::Pos2::ZERO)
                .show(ui.ctx(), |ui| show(ui, panel, out));
            rect = shown.response.rect;
        });
        output.textures_delta.clear();
        let texts = output
            .shapes
            .into_iter()
            .filter_map(|s| match s.shape {
                egui::Shape::Text(t) => Some((
                    t.galley.text().to_owned(),
                    t.galley.rect.translate(t.pos.to_vec2()),
                )),
                _ => None,
            })
            .collect();
        (rect, texts)
    }

    /// A click at `at`: moved there, pressed, let go.
    fn click(ctx: &egui::Context, panel: &Panel, out: &mut Out, at: egui::Pos2) {
        let press = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(ctx, panel, out, vec![egui::Event::PointerMoved(at)]);
        frame(ctx, panel, out, vec![press(true)]);
        frame(ctx, panel, out, vec![press(false)]);
    }

    fn panel() -> Panel<'static> {
        Panel {
            facts: Facts {
                id: 5,
                count: 1,
                deck_count: 4,
                ..Facts::default()
            },
            shown: 5,
            path: "/nowhere/track.wav",
            rating: 3 * super::super::track_menu::STAR,
            color: 2,
        }
    }

    #[test]
    fn the_panel_lays_out_columns_and_a_deck_letter_loads() {
        let panel = panel();
        let (mut pending, mut actions) = (Vec::new(), Vec::new());
        let mut out = Out {
            pending: &mut pending,
            actions: &mut actions,
        };
        let ctx = egui::Context::default();
        frame(&ctx, &panel, &mut out, Vec::new());
        let (rect, _) = frame(&ctx, &panel, &mut out, Vec::new());
        assert!(
            rect.width() > 3.0 * MIN_COLUMN && rect.width() > rect.height(),
            "four columns side by side: {rect:?}"
        );
        // Deck A: the first button of the first column, under "Load".
        let a = egui::pos2(SMALL / 2.0, GAP + 14.0 + ROW / 2.0);
        click(&ctx, &panel, &mut out, a);
        assert_eq!(pending, []);
        assert!(matches!(
            actions[..],
            [BrowserAction::Load { deck: 0, track: 5 }]
        ));
    }

    #[test]
    fn one_button_in_the_first_column_asks_for_the_playlist() {
        let panel = panel();
        let (mut pending, mut actions) = (Vec::new(), Vec::new());
        let mut out = Out {
            pending: &mut pending,
            actions: &mut actions,
        };
        let ctx = egui::Context::default();
        frame(&ctx, &panel, &mut out, Vec::new());
        let (_, texts) = frame(&ctx, &panel, &mut out, Vec::new());
        let add: Vec<egui::Rect> = texts
            .iter()
            .filter(|(text, _)| text == "Add to playlist…")
            .map(|&(_, rect)| rect)
            .collect();
        assert_eq!(add.len(), 1, "one button: {texts:?}");
        assert!(add[0].left() < MIN_COLUMN, "in the first column: {add:?}");
        click(&ctx, &panel, &mut out, add[0].center());
        assert_eq!(pending, [Pending::PickPlaylist]);
        assert!(actions.is_empty());
    }
}

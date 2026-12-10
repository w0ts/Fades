//! Draws the track list's right-click panel: the columns of
//! `track_menu`, every entry a button with an icon, no submenus. Every
//! entry acts at once and closes the panel.

use eframe::egui::{self, Ui, vec2};

use crate::i18n::tr;
use crate::toolkit::{self, Icon, Lit};
use crate::{theme, widgets};

use super::files::reveal;
use super::retag::Menu;
use super::table::Pending;
use super::track_menu::{Effect, Entry, Facts, Flow, List, Part, SEARCH_FROM, columns, matching};
use super::{Browser, BrowserAction, Source};

/// The text size of the panel's buttons.
const TEXT: f32 = 11.5;
/// The height of the panel's buttons.
const ROW: f32 = 22.0;
/// The width of a small button: a deck letter, a swatch, a star.
const SMALL: f32 = 22.0;
/// The narrowest a small button gets to keep its row on one line: its icon.
const NARROW: f32 = 2.0 * toolkit::button::ICON_HALF;
/// The narrowest column.
const MIN_COLUMN: f32 = 110.0;
/// The widest the playlists' column grows for long names.
const MAX_LIST: f32 = 200.0;
/// The height of the playlists' list before it scrolls.
const LIST_HEIGHT: f32 = 220.0;
/// The room between two buttons.
const GAP: f32 = 2.0;
/// The room above a group's caption, after the group before it.
const GROUP_GAP: f32 = 6.0;

/// The right-clicked track, as the panel needs it.
pub(super) struct Panel<'a> {
    pub facts: Facts,
    /// The track's file.
    pub path: &'a str,
    pub rating: u8,
    pub color: u8,
    /// Every playlist, to add the tracks to.
    pub playlists: &'a [(i64, String)],
}

/// Where the panel leaves what a click asks for.
pub(super) struct Out<'a> {
    pub pending: &'a mut Vec<Pending>,
    pub actions: &'a mut Vec<BrowserAction>,
}

impl Browser {
    /// What the panel needs to know about a right-click on track `id`.
    pub(super) fn menu_facts(
        &self,
        id: i64,
        path: &str,
        deck_count: usize,
        playlist: Option<i64>,
    ) -> Facts {
        let count = self.selection.len().max(1);
        Facts {
            id,
            count,
            deck_count,
            stem_file: crate::stems::is_stem_file(std::path::Path::new(path))
                || self.generated_stems(id).is_some(),
            can_generate_stems: count == 1 && self.can_generate_stems(id),
            has_own_stems: count == 1 && self.has_own_stems(id),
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

fn show_column(ui: &mut Ui, column: &[Part], panel: &Panel, out: &mut Out) {
    ui.spacing_mut().item_spacing = vec2(GAP, GAP);
    let width = column_width(ui, column, panel);
    ui.set_width(width);
    for (n, part) in column.iter().enumerate() {
        if n > 0 {
            ui.add_space(GROUP_GAP);
        }
        match part {
            Part::Group {
                caption,
                flow,
                entries,
            } => {
                crate::toolkit::text::caption(ui, tr(caption));
                match flow {
                    Flow::Down => {
                        for &entry in entries {
                            entry_button(ui, entry, vec2(width, ROW), panel, out);
                        }
                    }
                    Flow::Across => {
                        let small = small_width(width, entries.len());
                        ui.horizontal_wrapped(|ui| {
                            for &entry in entries {
                                entry_button(ui, entry, vec2(small, ROW), panel, out);
                            }
                        });
                    }
                }
            }
            Part::Playlists => playlists(ui, width, panel, out),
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
            Part::Playlists => panel
                .playlists
                .iter()
                .map(|(_, name)| toolkit::button::icon_text_width(ui, name, TEXT))
                .fold(caption(PLAYLISTS), f32::max)
                .min(MAX_LIST),
        })
        .fold(MIN_COLUMN, f32::max)
}

fn entry_button(ui: &mut Ui, entry: Entry, size: egui::Vec2, panel: &Panel, out: &mut Out) {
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
    let mut response = ui.add(button.text_size(TEXT).size(size));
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
                let track = panel.facts.id;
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

const PLAYLISTS: &str = "Add to playlist";

/// The playlists to add the tracks to: a list that scrolls, with a search
/// field when it is long.
fn playlists(ui: &mut Ui, width: f32, panel: &Panel, out: &mut Out) {
    crate::toolkit::text::caption(ui, tr(PLAYLISTS));
    if panel.playlists.is_empty() {
        crate::toolkit::text::caption(ui, tr("No playlists"));
        return;
    }
    let search = egui::Id::unique("track-panel-playlist-search");
    let mut query: String = ui.data(|d| d.get_temp(search)).unwrap_or_default();
    if panel.playlists.len() > SEARCH_FROM {
        let field = egui::TextEdit::singleline(&mut query)
            .hint_text(tr("Search"))
            .desired_width(width);
        if ui.add(field).changed() {
            ui.data_mut(|d| d.insert_temp(search, query.clone()));
        }
    }
    egui::ScrollArea::vertical()
        .id_salt("track-panel-playlists")
        .max_height(LIST_HEIGHT)
        .show(ui, |ui| {
            for (node, name) in matching(panel.playlists, &query) {
                let button = toolkit::Button::icon_text(Icon::Plus, name)
                    .text_size(TEXT)
                    .size(vec2(width, ROW));
                if ui.add(button).clicked() {
                    out.pending.push(Pending::AddTo(*node));
                    ui.data_mut(|d| d.remove::<String>(search));
                    ui.close();
                }
            }
        });
}

/// The icon of each entry; a swatch and a deck letter have none.
fn icon(entry: Entry) -> Option<Icon> {
    Some(match entry {
        Entry::Load { .. } | Entry::Color(1..) => return None,
        Entry::Color(0) | Entry::Rate(0) => Icon::Off,
        Entry::Rate(_) => Icon::Star,
        Entry::Preview => Icon::Headphones,
        Entry::GenerateStems => Icon::Stems,
        Entry::DeleteStems
        | Entry::DeleteRecordings
        | Entry::DeleteFromHistory(_)
        | Entry::DeleteFromCollection
        | Entry::Cover(false) => Icon::Trash,
        Entry::RemoveFromPlaylist(_) | Entry::RemoveFromLoops(_) => Icon::Minus,
        Entry::Consolidate(_) => Icon::Order,
        Entry::ResetPlayed => Icon::Undo,
        Entry::SendTo => Icon::Share,
        Entry::Analyse { special: false } => Icon::Wave,
        Entry::Analyse { special: true } => Icon::Sliders,
        Entry::SectionCues => Icon::Flag,
        Entry::TrackEditor => Icon::Beats,
        Entry::Lock(true) => Icon::Lock,
        Entry::Lock(false) => Icon::Unlock,
        Entry::Tagging(Menu::LookUp) | Entry::SearchInPlaylists => Icon::Magnifier,
        Entry::Tagging(Menu::Fill) => Icon::Wand,
        Entry::Tagging(Menu::Page) => Icon::Tag,
        Entry::Scan | Entry::FullRescan => Icon::Sync,
        Entry::QuickScan => Icon::Bolt,
        Entry::Cover(true) => Icon::Image,
        Entry::Relocate => Icon::File,
        Entry::ShowInFinder => Icon::Folder,
        Entry::Edit | Entry::Comment => Icon::Pencil,
    })
}

#[cfg(test)]
mod tests {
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
        for part in columns(facts).into_iter().flatten() {
            if let Part::Group { entries, .. } = part {
                for entry in entries {
                    let bare = matches!(entry, Entry::Load { .. } | Entry::Color(1..));
                    assert_eq!(icon(entry).is_none(), bare, "{entry:?}");
                }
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
            .find(|c| {
                c.iter()
                    .any(|p| matches!(p, Part::Group { caption: c, .. } if *c == caption))
            })
            .expect("a column with the caption");
        let panel = Panel {
            facts,
            path: "/nowhere/track.wav",
            rating: 3 * super::super::track_menu::STAR,
            color: 2,
            playlists: &[],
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
    /// rectangle.
    fn frame(
        ctx: &egui::Context,
        panel: &Panel,
        out: &mut Out,
        events: Vec<egui::Event>,
    ) -> egui::Rect {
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
        rect
    }

    #[test]
    fn the_panel_lays_out_columns_and_a_deck_letter_loads() {
        let lists: Vec<(i64, String)> = (0..14).map(|n| (n, format!("List {n}"))).collect();
        let panel = Panel {
            facts: Facts {
                id: 5,
                count: 1,
                deck_count: 4,
                ..Facts::default()
            },
            path: "/nowhere/track.wav",
            rating: 3 * super::super::track_menu::STAR,
            color: 2,
            playlists: &lists,
        };
        let (mut pending, mut actions) = (Vec::new(), Vec::new());
        let mut out = Out {
            pending: &mut pending,
            actions: &mut actions,
        };
        let ctx = egui::Context::default();
        frame(&ctx, &panel, &mut out, Vec::new());
        let rect = frame(&ctx, &panel, &mut out, Vec::new());
        assert!(
            rect.width() > 4.0 * MIN_COLUMN && rect.width() > rect.height(),
            "five columns side by side: {rect:?}"
        );
        // Deck A: the first button of the first column, under "Load".
        let a = egui::pos2(SMALL / 2.0, GAP + 14.0 + ROW / 2.0);
        let press = |pressed| egui::Event::PointerButton {
            pos: a,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(&ctx, &panel, &mut out, vec![egui::Event::PointerMoved(a)]);
        frame(&ctx, &panel, &mut out, vec![press(true)]);
        frame(&ctx, &panel, &mut out, vec![press(false)]);
        assert_eq!(pending, []);
        assert!(matches!(
            actions[..],
            [BrowserAction::Load { deck: 0, track: 5 }]
        ));
    }
}

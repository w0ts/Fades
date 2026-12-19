//! The track list's right-click panel: which entries it offers for the
//! tracks clicked, in which columns and groups, and what each one does.
//! The rules, without drawing (`track_menu_view` draws them).

use fades_control::LoadMode;

use super::retag::Menu;
use super::table::Pending;

/// The list shown, when the tracks can be taken out of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum List {
    Playlist(i64),
    Loops(i64),
    Recordings,
    /// A history session.
    History(i64),
    /// A guest drive's: its tracks load and play, and open in the Track
    /// Editor, nothing more.
    Guest,
    /// A guest's track in a history session: it is gone with its drive,
    /// so it only leaves the history.
    GuestPlayed(i64),
    #[default]
    Other,
}

/// What the panel knows about the right-click.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct Facts {
    /// The track right-clicked (negative: a track of another app's
    /// collection).
    pub id: i64,
    /// How many tracks the panel acts on (at least 1).
    pub count: usize,
    pub deck_count: usize,
    /// The track has stems: it loads as a track or as stems.
    pub stem_file: bool,
    pub can_generate_stems: bool,
    pub has_own_stems: bool,
    /// The list the tracks were right-clicked in.
    pub list: List,
    pub editor: Editor,
}

/// Whether the Track Editor is offered (Preferences' tick).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum Editor {
    #[default]
    Off,
    On,
}

impl Facts {
    /// A track of the collection (not of another app's).
    fn saved(self) -> bool {
        self.id >= 0
    }
}

/// A button of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Entry {
    /// Loads the track on `deck`; `mode` for a track with stems.
    Load {
        deck: usize,
        mode: Option<LoadMode>,
    },
    Preview,
    /// Opens the picker of the playlist to add the tracks to.
    AddToPlaylist,
    GenerateStems,
    DeleteStems,
    RemoveFromPlaylist(i64),
    Consolidate(i64),
    /// Opens the comment of the one track, for this playlist only.
    Comment,
    RemoveFromLoops(i64),
    DeleteRecordings,
    /// What played in a recording, and when.
    TrackList,
    DeleteFromHistory(i64),
    ResetPlayed,
    /// Offers the tracks to another person nearby.
    SendTo,
    /// Analyses the tracks; `special` asks what to analyse first.
    Analyse {
        special: bool,
    },
    SectionCues,
    /// Gives the tracks a beat grid from the beat model.
    BeatGrid,
    /// The beat model on the tracks' stems, separated first if needed.
    BeatGridHarder,
    /// Locks the analysis (true) or unlocks it.
    Lock(bool),
    Tagging(Menu),
    /// Reads one track's tags again.
    Scan,
    FullRescan,
    QuickScan,
    Relocate,
    ShowInFinder,
    SearchInPlaylists,
    DeleteFromCollection,
    Edit,
    /// Opens the Track Editor with the track.
    TrackEditor,
    /// A track colour, 0 for none.
    Color(u8),
    /// A rating, 0 to 255 (51 a star).
    Rate(u8),
}

/// How a group lays its buttons out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Flow {
    /// One button under the other, as wide as the column.
    Down,
    /// Small buttons side by side: deck letters, swatches, stars.
    Across,
}

/// A part of a column: buttons under their own caption.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Part {
    Group {
        caption: &'static str,
        flow: Flow,
        entries: Vec<Entry>,
    },
}

fn down(caption: &'static str, entries: Vec<Entry>) -> Part {
    Part::Group {
        caption,
        flow: Flow::Down,
        entries,
    }
}

fn across(caption: &'static str, entries: Vec<Entry>) -> Part {
    Part::Group {
        caption,
        flow: Flow::Across,
        entries,
    }
}

/// The highest track colour.
const COLORS: u8 = 7;
/// A rating's step: one star.
pub(super) const STAR: u8 = 51;

/// The panel's columns, left to right, for the right-click `f`. A group
/// without entries is left out.
pub(super) fn columns(f: Facts) -> Vec<Vec<Part>> {
    match f.list {
        List::Guest => {
            let decks = (0..f.deck_count).map(|deck| Entry::Load { deck, mode: None });
            return vec![vec![
                across("Load", decks.collect()),
                down("Play", vec![Entry::Preview]),
                down("Track", editor(f).into_iter().collect()),
            ]];
        }
        List::GuestPlayed(session) => {
            return vec![vec![down(
                "History",
                vec![Entry::DeleteFromHistory(session)],
            )]];
        }
        _ => {}
    }
    let columns = [
        load_column(f),
        analysis_column(f),
        vec![
            down(
                "Track",
                [
                    Some(Entry::Edit),
                    editor(f),
                    Some(Entry::ResetPlayed),
                    f.saved().then_some(Entry::SendTo),
                ]
                .into_iter()
                .flatten()
                .collect(),
            ),
            across("Color", (0..=COLORS).map(Entry::Color).collect()),
            across("Rating", (0..=5).map(|n| Entry::Rate(n * STAR)).collect()),
        ],
        file_column(f),
    ];
    columns
        .into_iter()
        .map(|column| column.into_iter().filter(|p| !is_empty(p)).collect())
        .collect()
}

/// The track a right-click on row `id` acts on. A read-only row (another
/// device's or a guest's) whose track this library has too (`local`, the
/// same audio) stands for that local track, which gets the full panel;
/// without one the row stays itself and gets the short panel.
pub(super) fn acting_on(id: i64, read_only: bool, local: Option<i64>) -> i64 {
    match (read_only, local) {
        (true, Some(local)) => local,
        _ => id,
    }
}

/// The Track Editor takes one track at a time, while it is offered.
fn editor(f: Facts) -> Option<Entry> {
    (f.count == 1 && f.editor == Editor::On).then_some(Entry::TrackEditor)
}

fn is_empty(part: &Part) -> bool {
    matches!(part, Part::Group { entries, .. } if entries.is_empty())
}

fn load_column(f: Facts) -> Vec<Part> {
    let decks = |mode| (0..f.deck_count).map(move |deck| Entry::Load { deck, mode });
    let mut column = if f.stem_file {
        vec![
            across("Load as track", decks(Some(LoadMode::Track)).collect()),
            across("Load as stems", decks(Some(LoadMode::Stems)).collect()),
        ]
    } else {
        vec![across("Load", decks(None).collect())]
    };
    column.push(down("Play", vec![Entry::Preview]));
    column.push(down("Playlists", vec![Entry::AddToPlaylist]));
    column.push(lists_group(f));
    let one = f.count == 1;
    let stems = [
        (one && f.can_generate_stems).then_some(Entry::GenerateStems),
        (one && f.has_own_stems).then_some(Entry::DeleteStems),
    ];
    column.push(down("Stems", stems.into_iter().flatten().collect()));
    column
}

/// What the tracks can leave: the list shown.
fn lists_group(f: Facts) -> Part {
    match f.list {
        List::Playlist(node) => down(
            "This playlist",
            [
                Some(Entry::RemoveFromPlaylist(node)),
                Some(Entry::Consolidate(node)),
                (f.count == 1).then_some(Entry::Comment),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        List::Loops(list) => down("Loops", vec![Entry::RemoveFromLoops(list)]),
        List::Recordings => {
            let list = (f.count == 1).then_some(Entry::TrackList);
            let entries = list.into_iter().chain([Entry::DeleteRecordings]);
            down("Recordings", entries.collect())
        }
        List::History(session) | List::GuestPlayed(session) => {
            down("History", vec![Entry::DeleteFromHistory(session)])
        }
        List::Guest | List::Other => down("This list", Vec::new()),
    }
}

fn analysis_column(f: Facts) -> Vec<Part> {
    let scan = if f.count == 1 {
        vec![Entry::Scan]
    } else {
        vec![Entry::FullRescan, Entry::QuickScan]
    };
    vec![
        down(
            "Analysis",
            [
                Some(Entry::Analyse { special: false }),
                Some(Entry::Analyse { special: true }),
                Some(Entry::SectionCues),
                Some(Entry::BeatGrid),
                Some(Entry::BeatGridHarder),
                Some(Entry::Lock(true)),
                Some(Entry::Lock(false)),
            ]
            .into_iter()
            .flatten()
            .collect(),
        ),
        down(
            "Tagging",
            [Menu::LookUp, Menu::Fill, Menu::Page]
                .map(Entry::Tagging)
                .to_vec(),
        ),
        down("Scan", scan),
    ]
}

fn file_column(f: Facts) -> Vec<Part> {
    let saved = f.saved();
    let file = [
        Some(Entry::ShowInFinder),
        saved.then_some(Entry::Relocate),
        saved.then_some(Entry::SearchInPlaylists),
        Some(Entry::DeleteFromCollection),
    ];
    vec![down("File", file.into_iter().flatten().collect())]
}

/// What a click on an entry does.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Effect {
    /// A change of the list, applied after the table is drawn.
    Pending(Pending),
    /// Loads the track on a deck.
    Load { deck: usize, mode: Option<LoadMode> },
    /// Shows the file in the file manager.
    Reveal,
    /// A Tagging entry: look up, fill, or the Tagging page.
    Tagging(Menu),
    /// Opens the Track Editor with the track.
    TrackEditor,
}

impl Entry {
    /// What a click does, for the track `id`.
    pub(super) fn effect(self, id: i64) -> Effect {
        let pending = match self {
            Self::Load { deck, mode } => return Effect::Load { deck, mode },
            Self::ShowInFinder => return Effect::Reveal,
            Self::Tagging(menu) => return Effect::Tagging(menu),
            Self::TrackEditor => return Effect::TrackEditor,
            Self::Preview => Pending::Preview(id),
            Self::AddToPlaylist => Pending::PickPlaylist,
            Self::GenerateStems => Pending::GenerateStems(id),
            Self::DeleteStems => Pending::DeleteStems(id),
            Self::RemoveFromPlaylist(list) | Self::RemoveFromLoops(list) => {
                Pending::RemoveFrom(list)
            }
            Self::Consolidate(node) => Pending::Consolidate(node),
            Self::Comment => Pending::EditComment,
            Self::DeleteRecordings => Pending::PurgeRecordings,
            Self::TrackList => Pending::TrackList(id),
            Self::DeleteFromHistory(session) => Pending::RemoveFromHistory(session),
            Self::ResetPlayed => Pending::ResetPlayed,
            Self::SendTo => Pending::SendTracks,
            Self::Analyse { special } => Pending::Analyse(special),
            Self::SectionCues => Pending::SectionCues,
            Self::BeatGrid => Pending::BeatGrid,
            Self::BeatGridHarder => Pending::BeatGridHarder,
            Self::Lock(on) => Pending::Lock(on),
            Self::Scan | Self::FullRescan => Pending::Rescan(false),
            Self::QuickScan => Pending::Rescan(true),
            Self::Relocate => Pending::RelocateOne(id),
            Self::SearchInPlaylists => Pending::SearchInPlaylists(id),
            Self::DeleteFromCollection => Pending::DeleteFromCollection,
            Self::Edit => Pending::Edit,
            Self::Color(value) => Pending::Color(value),
            Self::Rate(rating) => Pending::Rate(rating),
        };
        Effect::Pending(pending)
    }

    /// The button's short text; `count` is how many tracks it acts on.
    pub(super) fn label(self, count: usize) -> String {
        let text = match self {
            Self::Load { deck, .. } => return fades_control::deck_letter(deck).to_string(),
            Self::RemoveFromPlaylist(_) | Self::RemoveFromLoops(_) => {
                return format!("Remove ({count})");
            }
            Self::DeleteRecordings | Self::DeleteFromHistory(_) | Self::DeleteFromCollection => {
                return format!("Delete ({count})");
            }
            Self::Edit => return format!("Edit… ({count})"),
            Self::TrackEditor => "Edit in Track Editor",
            Self::Color(_) | Self::Rate(_) => return String::new(),
            Self::Preview => "Preview",
            Self::AddToPlaylist => "Add to playlist…",
            Self::GenerateStems => "Generate",
            Self::DeleteStems => "Delete stems",
            Self::Consolidate(_) => "Consolidate",
            Self::TrackList => "Track list",
            Self::Comment => "Comment…",
            Self::ResetPlayed => "Reset played",
            Self::SendTo => "Share…",
            Self::Analyse { special: false } => "Analyze",
            Self::Analyse { special: true } => "Special…",
            Self::SectionCues => "Section cues",
            Self::BeatGrid => "Analyse beat grid",
            Self::BeatGridHarder => "Analyse harder",
            Self::Lock(true) => "Lock",
            Self::Lock(false) => "Unlock",
            Self::Tagging(Menu::LookUp) => "Look up",
            Self::Tagging(Menu::Fill) => "Fill tags…",
            Self::Tagging(Menu::Page) => "Tagging page",
            Self::Scan => "Scan",
            Self::FullRescan => "Full rescan",
            Self::QuickScan => "Quick scan",
            Self::Relocate => "Relocate…",
            Self::ShowInFinder => "Show in Finder",
            Self::SearchInPlaylists => "In playlists…",
        };
        text.to_owned()
    }

    /// The text under the pointer: what the entry does, in full.
    pub(super) fn hint(self, count: usize) -> Option<String> {
        let text = match self {
            Self::Load {
                deck,
                mode: Some(mode),
            } => {
                let letter = fades_control::deck_letter(deck);
                let what = if mode == LoadMode::Stems {
                    "Load as Stem"
                } else {
                    "Load as Track"
                };
                return Some(format!("{what}, deck {letter}"));
            }
            Self::Load { deck, mode: None } => {
                return Some(format!("Load to deck {}", fades_control::deck_letter(deck)));
            }
            Self::RemoveFromPlaylist(_) => {
                return Some(format!("Remove from playlist ({count})"));
            }
            Self::RemoveFromLoops(_) => return Some(format!("Remove from Loops ({count})")),
            Self::DeleteFromHistory(_) => {
                return Some(format!("Delete from history ({count})"));
            }
            Self::DeleteFromCollection => {
                return Some(format!("Delete from collection ({count})"));
            }
            Self::Color(value) => {
                let names = fades_library::smart::COLOR_NAMES;
                return names.get(usize::from(value)).map(|&n| n.to_owned());
            }
            Self::Preview => "Preview (headphones)",
            Self::AddToPlaylist => "Pick a playlist to add the tracks to",
            Self::GenerateStems => "Generate Stems",
            Self::DeleteStems => "Delete Associated Stems",
            Self::Consolidate(_) => "Make the order shown the playlist's order",
            Self::Comment => "A comment on this track in this playlist only",
            Self::TrackList => "When each track came in and left",
            Self::ResetPlayed => "Reset Played-State",
            Self::SendTo => "Share the tracks with another person nearby",
            Self::Analyse { special: false } => "Analyze: All",
            Self::Analyse { special: true } => "Analyze: Special…",
            Self::BeatGrid => {
                "A beat grid from the beat model, with tempo changes where the music has them. The grid it had stays in the Track Editor to go back to"
            }
            Self::BeatGridHarder => {
                "The beat grid from the track's drums and bass, separated first if it has no stems. Kept only when it sits clearly tighter; the grid it had stays in the Track Editor to go back to"
            }
            Self::SectionCues => {
                "Hotcues where the track's sections start, each named and coloured like its section. Tracks with hotcues of their own are left alone"
            }
            Self::Lock(true) => "Lock analysis",
            Self::Lock(false) => "Unlock analysis",
            Self::Tagging(menu) => super::retag::hint(menu),
            Self::Scan => "Read the file's tags again",
            Self::FullRescan => "Read every selected file's tags again",
            Self::QuickScan => "Read again only the files modified since",
            Self::Relocate => "Assign the file of this track",
            Self::SearchInPlaylists => "Search in playlists…",
            Self::TrackEditor => {
                "Open the Track Editor with this track: its beatgrid, helpers and cue points"
            }
            // A rating's stars are drawn under the pointer instead.
            Self::Rate(_) | Self::DeleteRecordings | Self::Edit | Self::ShowInFinder => {
                return None;
            }
        };
        Some(text.to_owned())
    }

    /// Whether the entry shows the tracks' current value: their colour,
    /// or their rating up to that star (`rating` and `color` are the
    /// right-clicked track's).
    pub(super) fn lit(self, rating: u8, color: u8) -> bool {
        match self {
            Self::Color(value) => value == color,
            Self::Rate(0) => rating == 0,
            Self::Rate(stars) => stars <= rated(rating),
            _ => false,
        }
    }
}

/// A rating rounded to its star, as the list shows it.
fn rated(rating: u8) -> u8 {
    let stars = (u16::from(rating) + u16::from(STAR) / 2) / u16::from(STAR);
    u8::try_from(stars.min(5)).unwrap_or(5) * STAR
}

/// The playlists whose name holds `query` (any case), in their order.
pub(super) fn matching<'a>(playlists: &'a [(i64, String)], query: &str) -> Vec<&'a (i64, String)> {
    let query = query.trim().to_lowercase();
    playlists
        .iter()
        .filter(|(_, name)| query.is_empty() || name.to_lowercase().contains(&query))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(f: Facts) -> Vec<Entry> {
        columns(f)
            .into_iter()
            .flatten()
            .flat_map(|Part::Group { entries, .. }| entries)
            .collect()
    }

    fn one() -> Facts {
        Facts {
            id: 7,
            count: 1,
            deck_count: 2,
            editor: Editor::On,
            ..Facts::default()
        }
    }

    #[test]
    fn every_action_of_one_track_shows_once() {
        let all = entries(one());
        for entry in [
            Entry::Load {
                deck: 0,
                mode: None,
            },
            Entry::Load {
                deck: 1,
                mode: None,
            },
            Entry::Preview,
            Entry::AddToPlaylist,
            Entry::ResetPlayed,
            Entry::SendTo,
            Entry::Analyse { special: false },
            Entry::Analyse { special: true },
            Entry::SectionCues,
            Entry::BeatGrid,
            Entry::BeatGridHarder,
            Entry::Tagging(Menu::LookUp),
            Entry::Tagging(Menu::Fill),
            Entry::Tagging(Menu::Page),
            Entry::Scan,
            Entry::Lock(true),
            Entry::Lock(false),
            Entry::Relocate,
            Entry::ShowInFinder,
            Entry::DeleteFromCollection,
            Entry::SearchInPlaylists,
            Entry::Edit,
            Entry::TrackEditor,
            Entry::Color(0),
            Entry::Color(7),
            Entry::Rate(0),
            Entry::Rate(5 * STAR),
        ] {
            assert_eq!(all.iter().filter(|&&e| e == entry).count(), 1, "{entry:?}");
        }
        assert_eq!(
            all.iter().filter(|e| matches!(e, Entry::Color(_))).count(),
            8
        );
        assert_eq!(
            all.iter().filter(|e| matches!(e, Entry::Rate(_))).count(),
            6
        );
        assert!(!all.contains(&Entry::GenerateStems));
        assert!(!all.contains(&Entry::FullRescan));
        let parts = columns(one());
        assert_eq!(parts.len(), 4, "four columns, none listing the playlists");
        assert!(parts.iter().all(|column| !column.is_empty()));
        assert!(
            parts[0].contains(&down("Playlists", vec![Entry::AddToPlaylist])),
            "one button to add to a playlist, in the first column"
        );
    }

    #[test]
    fn the_decks_and_load_modes_follow_the_deck_count_and_stems() {
        let loads = |f: Facts| -> Vec<Entry> {
            entries(f)
                .into_iter()
                .filter(|e| matches!(e, Entry::Load { .. }))
                .collect()
        };
        assert_eq!(
            loads(Facts {
                deck_count: 4,
                ..one()
            })
            .len(),
            4
        );
        let stems = loads(Facts {
            stem_file: true,
            ..one()
        });
        assert_eq!(stems.len(), 4, "two decks, two ways");
        assert!(stems.contains(&Entry::Load {
            deck: 1,
            mode: Some(LoadMode::Stems)
        }));
        assert!(
            stems
                .iter()
                .all(|e| !matches!(e, Entry::Load { mode: None, .. }))
        );
    }

    #[test]
    fn several_tracks_get_both_scans_and_no_stem_entries() {
        let f = Facts {
            count: 3,
            can_generate_stems: true,
            has_own_stems: true,
            ..one()
        };
        let all = entries(f);
        assert!(all.contains(&Entry::FullRescan) && all.contains(&Entry::QuickScan));
        assert!(!all.contains(&Entry::Scan));
        assert!(!all.contains(&Entry::GenerateStems) && !all.contains(&Entry::DeleteStems));
        let alone = entries(Facts { count: 1, ..f });
        assert!(alone.contains(&Entry::GenerateStems) && alone.contains(&Entry::DeleteStems));
        assert_eq!(Entry::Edit.label(3), "Edit… (3)");
        assert_eq!(
            Entry::DeleteFromCollection.hint(3).as_deref(),
            Some("Delete from collection (3)")
        );
    }

    #[test]
    fn the_list_shown_offers_its_own_removal() {
        let all = |f| entries(f);
        let playlist = all(Facts {
            list: List::Playlist(4),
            ..one()
        });
        assert!(playlist.contains(&Entry::RemoveFromPlaylist(4)));
        assert!(playlist.contains(&Entry::Consolidate(4)));
        assert!(
            all(Facts {
                list: List::Loops(9),
                ..one()
            })
            .contains(&Entry::RemoveFromLoops(9))
        );
        assert!(
            all(Facts {
                list: List::Recordings,
                ..one()
            })
            .contains(&Entry::DeleteRecordings)
        );
        // A track list is one recording's.
        for (count, offered) in [(1, true), (2, false)] {
            let recordings = all(Facts {
                list: List::Recordings,
                count,
                ..one()
            });
            assert_eq!(recordings.contains(&Entry::TrackList), offered);
        }
        assert!(
            all(Facts {
                list: List::History(2),
                ..one()
            })
            .contains(&Entry::DeleteFromHistory(2))
        );
        let collection = all(one());
        assert!(!collection.iter().any(|e| matches!(
            e,
            Entry::RemoveFromPlaylist(_) | Entry::Consolidate(_) | Entry::DeleteRecordings
        )));
    }

    #[test]
    fn another_app_s_track_cannot_be_relocated_or_searched() {
        let all = entries(Facts { id: -3, ..one() });
        assert!(!all.contains(&Entry::Relocate));
        assert!(!all.contains(&Entry::SearchInPlaylists));
        assert!(all.contains(&Entry::ShowInFinder));
    }

    #[test]
    fn each_entry_does_what_the_menu_did() {
        let id = 7;
        assert_eq!(
            Entry::Load {
                deck: 2,
                mode: None
            }
            .effect(id),
            Effect::Load {
                deck: 2,
                mode: None
            }
        );
        assert_eq!(Entry::ShowInFinder.effect(id), Effect::Reveal);
        assert_eq!(
            Entry::Tagging(Menu::Fill).effect(id),
            Effect::Tagging(Menu::Fill)
        );
        for (entry, pending) in [
            (Entry::Preview, Pending::Preview(id)),
            (Entry::AddToPlaylist, Pending::PickPlaylist),
            (Entry::GenerateStems, Pending::GenerateStems(id)),
            (Entry::DeleteStems, Pending::DeleteStems(id)),
            (Entry::RemoveFromPlaylist(4), Pending::RemoveFrom(4)),
            (Entry::RemoveFromLoops(9), Pending::RemoveFrom(9)),
            (Entry::Consolidate(4), Pending::Consolidate(4)),
            (Entry::DeleteRecordings, Pending::PurgeRecordings),
            (Entry::TrackList, Pending::TrackList(id)),
            (Entry::DeleteFromHistory(2), Pending::RemoveFromHistory(2)),
            (Entry::ResetPlayed, Pending::ResetPlayed),
            (Entry::SendTo, Pending::SendTracks),
            (Entry::Analyse { special: true }, Pending::Analyse(true)),
            (Entry::SectionCues, Pending::SectionCues),
            (Entry::BeatGrid, Pending::BeatGrid),
            (Entry::BeatGridHarder, Pending::BeatGridHarder),
            (Entry::Lock(false), Pending::Lock(false)),
            (Entry::Scan, Pending::Rescan(false)),
            (Entry::FullRescan, Pending::Rescan(false)),
            (Entry::QuickScan, Pending::Rescan(true)),
            (Entry::Relocate, Pending::RelocateOne(id)),
            (Entry::SearchInPlaylists, Pending::SearchInPlaylists(id)),
            (Entry::DeleteFromCollection, Pending::DeleteFromCollection),
            (Entry::Edit, Pending::Edit),
            (Entry::Color(3), Pending::Color(3)),
            (Entry::Rate(2 * STAR), Pending::Rate(2 * STAR)),
        ] {
            assert_eq!(entry.effect(id), Effect::Pending(pending), "{entry:?}");
        }
    }

    #[test]
    fn the_track_s_colour_and_stars_are_lit() {
        assert!(Entry::Color(3).lit(0, 3));
        assert!(!Entry::Color(2).lit(0, 3));
        assert!(Entry::Rate(0).lit(0, 0), "no stars: the clear button");
        assert!(!Entry::Rate(STAR).lit(0, 0));
        assert!(Entry::Rate(2 * STAR).lit(3 * STAR, 0));
        assert!(Entry::Rate(3 * STAR).lit(3 * STAR, 0));
        assert!(!Entry::Rate(4 * STAR).lit(3 * STAR, 0));
        assert!(!Entry::Rate(0).lit(3 * STAR, 0));
        assert!(Entry::Rate(STAR).lit(40, 0), "rounds as the list's stars");
    }

    #[test]
    fn a_guest_track_only_loads_plays_and_opens_in_the_editor() {
        let guest = Facts {
            id: -3,
            list: List::Guest,
            stem_file: true,
            can_generate_stems: true,
            ..one()
        };
        let load = |deck| Entry::Load { deck, mode: None };
        assert_eq!(
            entries(guest),
            [load(0), load(1), Entry::Preview, Entry::TrackEditor]
        );
        let several = Facts { count: 3, ..guest };
        assert!(
            !entries(several).contains(&Entry::TrackEditor),
            "one at a time"
        );
        let off = Facts {
            editor: Editor::Off,
            ..guest
        };
        assert_eq!(entries(off), [load(0), load(1), Entry::Preview]);
        assert!(
            !entries(Facts {
                editor: Editor::Off,
                ..one()
            })
            .contains(&Entry::TrackEditor)
        );
        assert!(!entries(guest).contains(&Entry::AddToPlaylist));
        let played = Facts {
            list: List::GuestPlayed(4),
            ..guest
        };
        assert_eq!(entries(played), [Entry::DeleteFromHistory(4)], "gone");
    }

    #[test]
    fn a_shared_row_acts_on_this_library_s_copy_when_there_is_one() {
        assert_eq!(acting_on(-2, true, Some(9)), 9, "the local copy");
        assert_eq!(acting_on(-2, true, None), -2, "none here: the row itself");
        assert_eq!(acting_on(5, false, None), 5);
        assert_eq!(
            acting_on(-4, false, Some(9)),
            -4,
            "another app's track is not a shared row"
        );
    }

    #[test]
    fn a_search_narrows_the_playlists_by_name() {
        let lists = vec![(1, "Warm Up".to_owned()), (2, "Peak time".to_owned())];
        assert_eq!(matching(&lists, "").len(), 2);
        assert_eq!(matching(&lists, " warm ")[0].0, 1);
        assert_eq!(matching(&lists, "closing"), Vec::<&(i64, String)>::new());
    }
}

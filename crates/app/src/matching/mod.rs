//! Finding the next track: the collection ranked against the track on the
//! chosen deck, shown as the track list itself, best match first, with
//! cards to weigh each dimension.

mod cards;
pub mod cells;
mod map_fit;
pub mod settings;
mod stats_view;
mod tempo_anchor;

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use fades_analysis::measures::words;
use fades_library::matching::rank::STYLE_PREFIX;
use fades_library::matching::sample::{SAMPLE, sample};
use fades_library::matching::sound::Common;
use fades_library::matching::{
    Cell, Filters, Pool, Sources, absolute_axes, meta, rank, rank_absolute,
};
use fades_library::measures::Measures;
use fades_library::{Library, TrackRow};

pub use settings::{KeyMode, MatchSettings};
use tempo_anchor::TempoAnchor;

/// The family of the measures read from the signal.
pub const SIGNAL: &str = "signal";
/// The family of what the similarity model hears.
pub const HEARD: &str = "heard";
/// A deck is on air above this fader level.
const ON_AIR: f32 = 0.1;
/// New measures are read in after this long.
const RELOAD_AFTER: std::time::Duration = std::time::Duration::from_secs(20);

/// Stores what the similarity model hears in `vector` for `track`.
pub fn save_heard(lib: &mut Library, track: i64, vector: &[f32]) -> fades_library::Result<()> {
    let Some(heard) = words::heard(vector) else {
        return Ok(());
    };
    let styles: Vec<(String, f64)> = heard
        .styles
        .iter()
        .map(|(name, p)| (format!("{STYLE_PREFIX}{name}"), *p))
        .collect();
    let mut values: Vec<(&str, f64)> = heard.answers.clone();
    values.extend(styles.iter().map(|(n, p)| (n.as_str(), *p)));
    lib.save_measures(track, HEARD, &values)
}

/// What a deck tells the matching.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct DeckFacts {
    pub track: Option<i64>,
    pub playing: bool,
    pub on_air: bool,
    /// The tempo it plays at.
    pub bpm: Option<f64>,
}

/// The decks' facts from the engine state, with the library tracks loaded.
pub fn deck_facts(state: &fades_engine::EngineState, tracks: [Option<i64>; 4]) -> [DeckFacts; 4] {
    std::array::from_fn(|d| {
        let channel = &state.mixer.channels[d];
        let side = match channel.assign {
            fades_engine::Assign::Thru => true,
            fades_engine::Assign::A => state.mixer.crossfader < 1.0,
            fades_engine::Assign::B => state.mixer.crossfader > 0.0,
        };
        DeckFacts {
            track: tracks[d],
            playing: state.decks[d].playing,
            on_air: channel.fader > ON_AIR && side,
            bpm: state.decks[d].effective_bpm().filter(|b| *b > 0.0),
        }
    })
}

/// The deck to follow: the one deck playing on air, unless the User picked
/// another since the last time it was chosen so.
pub fn auto_pick(
    decks: &[DeckFacts],
    current: Option<usize>,
    auto: Option<usize>,
) -> Option<usize> {
    let active: Vec<usize> = (0..decks.len())
        .filter(|&d| decks[d].playing && decks[d].on_air)
        .collect();
    match active.as_slice() {
        [one] if auto.is_none() || current == auto => Some(*one),
        _ => None,
    }
}

/// What the collection data was built from.
struct Data {
    measures: Measures,
    matched: HashMap<i64, fades_library::retag::fields::Record>,
    streamed: HashMap<i64, String>,
    pool: Pool,
    rows: u64,
    /// What the sounds have in common, and of how many.
    common: (Common, usize),
}

/// What `sounds` have in common, and how many they are.
fn common(sounds: &HashMap<i64, Vec<f32>>) -> (Common, usize) {
    (Common::of(sounds.values().map(Vec::as_slice)), sounds.len())
}

/// What a ranking was made from.
#[derive(Debug, Clone, PartialEq)]
struct Inputs {
    source: Option<i64>,
    tempo: Option<i64>,
    settings: MatchSettings,
    rows: u64,
    sounds: usize,
    searching: bool,
    scope: u64,
    guests: u64,
}

/// What the list shows.
#[derive(Debug, Clone, Default)]
pub struct Shown {
    pub list: Vec<i64>,
    pub cells: HashMap<i64, Cell>,
    /// The track ranked against, with its tempo and key.
    pub source: Option<(i64, Option<f64>, Option<u8>)>,
}

#[derive(Default)]
pub struct Matching {
    pub settings: MatchSettings,
    /// The deck ranked against.
    pub deck: Option<usize>,
    auto: Option<usize>,
    decks: [DeckFacts; 4],
    pub deck_count: usize,
    data: Option<Data>,
    shown: Option<(Inputs, Shown)>,
    /// The tempo the list is ranked at, held through small tempo moves.
    anchor: TempoAnchor,
    seed: u64,
    /// The tracks the random draw may pick from: the active collections'
    /// members that were not played yet, and a number that changes with it.
    scope: Scope,
    pub stats: stats_view::StatsView,
    /// Measures came in since then and are not read yet.
    stale_since: Option<std::time::Instant>,
    /// The guest drives' tracks suggested beside the library's.
    guests: Guests,
}

/// Guest drives' tracks, from their analysis files: their rows (with ids
/// of `guests::next_pool`) and measures, and a number that changes with
/// them.
#[derive(Debug, Default)]
struct Guests {
    rows: Vec<TrackRow>,
    measures: Vec<(i64, Vec<(String, f64)>)>,
    version: u64,
}

/// `rows` with the guests' after them.
fn with_guests<'a>(rows: &'a [TrackRow], guests: &[TrackRow]) -> std::borrow::Cow<'a, [TrackRow]> {
    if guests.is_empty() {
        std::borrow::Cow::Borrowed(rows)
    } else {
        std::borrow::Cow::Owned(rows.iter().chain(guests).cloned().collect())
    }
}

#[derive(Debug, Default)]
struct Scope {
    members: Option<HashSet<i64>>,
    /// The collections' own count of changes to `members`.
    members_version: u64,
    played: HashSet<i64>,
    version: u64,
}

impl Scope {
    fn allows(&self, id: i64) -> bool {
        // A guest's track is in Next only while its drive is ticked.
        let member = crate::guests::next_pool::next_index(id).is_some()
            || self.members.as_ref().is_none_or(|m| m.contains(&id));
        !self.played.contains(&id) && member
    }
}

impl std::fmt::Debug for Matching {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Matching")
            .field("deck", &self.deck)
            .finish_non_exhaustive()
    }
}

fn rows_signature(rows: &[TrackRow]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for r in rows {
        (r.id, r.musical_key, r.rating, &r.genre, &r.label).hash(&mut h);
        (&r.import_date, &r.release_date).hash(&mut h);
        r.bpm.map(f64::to_bits).hash(&mut h);
    }
    h.finish()
}

impl Matching {
    /// Reads the measures again at the next update.
    pub fn forget_measures(&mut self) {
        self.data = None;
    }

    /// New measures came in: read them again soon, not on every track, so
    /// the list does not move under the pointer while tracks are measured.
    pub fn measures_arrived(&mut self) {
        self.stale_since.get_or_insert_with(std::time::Instant::now);
    }

    pub fn set_decks(&mut self, decks: [DeckFacts; 4], deck_count: usize) {
        self.decks = decks;
        self.deck_count = deck_count.clamp(1, 4);
        if let Some(target) = auto_pick(&self.decks[..self.deck_count], self.deck, self.auto) {
            self.auto = Some(target);
            self.deck = Some(target);
        }
    }

    /// Picks `deck` by hand; picking the chosen one again chooses none.
    pub fn pick(&mut self, deck: usize) {
        self.deck = (self.deck != Some(deck)).then_some(deck);
    }

    fn load(&mut self, lib: &mut Library, rows: &[TrackRow], sounds: &HashMap<i64, Vec<f32>>) {
        let heard = lib.measured(HEARD).unwrap_or_default();
        for (id, vector) in sounds.iter().filter(|(id, _)| !heard.contains(id)) {
            if let Err(e) = save_heard(lib, *id, vector) {
                log::warn!("matching: cannot store what track {id} sounds like: {e}");
            }
        }
        let mut measures = lib.measures().unwrap_or_else(|e| {
            log::warn!("matching: cannot read the measures: {e}");
            Measures::new()
        });
        for (id, values) in &self.guests.measures {
            for (name, v) in values {
                measures.entry(name.clone()).or_default().insert(*id, *v);
            }
        }
        let lookups = lib.lookups().unwrap_or_default();
        let matched = fades_library::retag::store::matched_records(&lookups);
        let streamed = lib.catalogue_rows().unwrap_or_default();
        let streamed: HashMap<i64, String> =
            fades_library::retag::store::catalogue_infos(&streamed)
                .into_iter()
                .map(|(id, info)| (id, info.release_date))
                .collect();
        let pool = Pool::build(
            &with_guests(rows, &self.guests.rows),
            &measures,
            Sources {
                matched: Some(&matched),
                streamed: Some(&streamed),
                today: meta::today(),
            },
        );
        self.data = Some(Data {
            measures,
            matched,
            streamed,
            pool,
            rows: rows_signature(rows),
            common: common(sounds),
        });
    }

    /// Ranks again when anything it reads changed; whether it did.
    /// The track the list shown follows, if any.
    pub fn shown_source(&self) -> Option<i64> {
        self.shown.as_ref().and_then(|(inputs, _)| inputs.source)
    }

    pub fn update(
        &mut self,
        lib: &mut Library,
        rows: &[TrackRow],
        sounds: &HashMap<i64, Vec<f32>>,
        searching: bool,
    ) -> bool {
        let source = self
            .deck
            .and_then(|d| self.decks.get(d))
            .and_then(|d| d.track);
        // No deck to follow any more: a new draw of random tracks.
        if source.is_none() && self.shown.as_ref().is_some_and(|(i, _)| i.source.is_some()) {
            self.reseed();
        }
        self.refresh_data(lib, rows, sounds);
        let Some(data) = &self.data else { return false };
        let tempo = self
            .anchor
            .next(source, self.deck.and_then(|d| self.decks[d].bpm));
        let inputs = Inputs {
            source,
            tempo: tempo.map(|t| (t * 100.0).round() as i64),
            settings: self.settings.clone(),
            rows: data.rows,
            sounds: sounds.len(),
            searching,
            scope: self.scope.version,
            guests: self.guests.version,
        };
        if self.shown.as_ref().is_some_and(|(i, _)| *i == inputs) {
            return false;
        }
        let shown = self.ranked(data, source, tempo, sounds, searching);
        self.shown = Some((inputs, shown));
        true
    }

    /// The tracks the random draw may pick from (so the 200 it shows are all
    /// in the list, not drawn from everything and then cut down). A new
    /// scope makes a new draw.
    /// `members_version` changes whenever `members` does (the played tracks
    /// only ever grow, so their count tells a change).
    pub fn set_scope(
        &mut self,
        members: Option<&HashSet<i64>>,
        members_version: u64,
        played: &HashSet<i64>,
    ) {
        let same = self.scope.played.len() == played.len()
            && self.scope.members_version == members_version
            && self.scope.members.is_some() == members.is_some();
        if same {
            return;
        }
        self.scope = Scope {
            members: members.cloned(),
            members_version,
            played: played.clone(),
            version: self.scope.version + 1,
        };
    }

    /// The guest drives' tracks to suggest beside the library's: their rows
    /// and their measures (and styles) by id. Read again at the next
    /// update, with a new draw.
    pub fn set_guests(&mut self, rows: Vec<TrackRow>, measures: Vec<(i64, Vec<(String, f64)>)>) {
        self.guests = Guests {
            rows,
            measures,
            version: self.guests.version + 1,
        };
        self.data = None;
        self.scope.version += 1;
    }

    /// A new draw of the random tracks shown while no deck is followed (the
    /// next update makes it).
    pub fn reseed(&mut self) {
        self.seed = 0;
        self.shown = None;
    }

    /// The tracks that follow `track` best (at `tempo`), best first, ranked
    /// with the cards as they are, whatever the list shows.
    pub fn ranking_after(
        &mut self,
        lib: &mut Library,
        rows: &[TrackRow],
        sounds: &HashMap<i64, Vec<f32>>,
        (track, tempo): (i64, Option<f64>),
    ) -> Vec<i64> {
        self.refresh_data(lib, rows, sounds);
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let shown = self.ranked(data, Some(track), tempo, sounds, false);
        if shown.source.is_none() {
            return Vec::new();
        }
        shown.list
    }

    /// Reads the collection data when there is none, when new measures
    /// came in a while ago, or when the tracks changed.
    fn refresh_data(
        &mut self,
        lib: &mut Library,
        rows: &[TrackRow],
        sounds: &HashMap<i64, Vec<f32>>,
    ) {
        if self.seed == 0 {
            self.seed = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(1, |d| d.as_nanos() as u64 | 1);
        }
        let stale = self
            .stale_since
            .is_some_and(|t| t.elapsed() >= RELOAD_AFTER);
        if stale {
            self.stale_since = None;
            self.data = None;
        }
        let signature = rows_signature(rows);
        match &mut self.data {
            None => self.load(lib, rows, sounds),
            Some(d) if d.rows != signature => {
                d.pool = Pool::build(
                    &with_guests(rows, &self.guests.rows),
                    &d.measures,
                    Sources {
                        matched: Some(&d.matched),
                        streamed: Some(&d.streamed),
                        today: meta::today(),
                    },
                );
                d.rows = signature;
            }
            Some(_) => {}
        }
        if let Some(d) = self.data.as_mut().filter(|d| d.common.1 != sounds.len()) {
            d.common = common(sounds);
        }
    }

    fn ranked(
        &self,
        data: &Data,
        source: Option<i64>,
        tempo: Option<f64>,
        sounds: &HashMap<i64, Vec<f32>>,
        searching: bool,
    ) -> Shown {
        let pool = &data.pool;
        let at = source.and_then(|id| pool.ids.iter().position(|i| *i == id));
        let axes = self
            .settings
            .axes(|dim| at.and_then(|i| pool.value(dim, i)));
        let ids = |order: &[usize]| order.iter().map(|&i| pool.ids[i]).collect::<Vec<i64>>();
        if let Some(i) = at {
            let filters = if searching {
                Filters::default()
            } else {
                Filters {
                    tempo_window: self.settings.tempo_window(),
                    harmonic_only: self.settings.harmonic_only,
                }
            };
            let r = rank(pool, i, tempo, &axes, filters, sounds, &data.common.0);
            let src_tempo = tempo.or_else(|| Some(pool.bpm[i]).filter(|b| *b > 0.0));
            return Shown {
                list: ids(&r.order),
                cells: pool.ids.iter().copied().zip(r.cells).collect(),
                source: Some((pool.ids[i], src_tempo, pool.key[i])),
            };
        }
        let absolute = absolute_axes(&axes);
        let (list, cells, ranked) = if absolute.is_empty() {
            (browse_order(pool), HashMap::new(), false)
        } else {
            let r = rank_absolute(pool, &absolute);
            (
                ids(&r.order),
                pool.ids.iter().copied().zip(r.cells).collect(),
                true,
            )
        };
        // Only what the list may show is drawn from.
        let list: Vec<i64> = list
            .into_iter()
            .filter(|&id| self.scope.allows(id))
            .collect();
        Shown {
            list: if searching {
                list
            } else {
                sample(&list, ranked, SAMPLE, self.seed)
            },
            cells,
            source: None,
        }
    }

    /// The tracks to list, in order.
    pub fn list(&self) -> Vec<i64> {
        self.shown
            .as_ref()
            .map_or_else(Vec::new, |(_, s)| s.list.clone())
    }

    pub fn shown(&self) -> Option<&Shown> {
        self.shown.as_ref().map(|(_, s)| s)
    }

    /// The list shown, to set its scores (pictures of the list).
    #[cfg(test)]
    pub fn shown_mut(&mut self) -> Option<&mut Shown> {
        self.shown.as_mut().map(|(_, s)| s)
    }

    /// The key shift a load of `track` from the list sets, in Key-T.
    pub fn shift_for(&self, track: i64) -> Option<i32> {
        let shown = self.shown()?;
        shown.source?;
        let cell = shown.cells.get(&track)?;
        Some(if self.settings.key_mode == KeyMode::Shift {
            cell.shift
        } else {
            0
        })
    }
}

/// With nothing to rank on: best rated first, then the latest additions.
fn browse_order(pool: &Pool) -> Vec<i64> {
    let stars = pool.raw("rating").unwrap_or(&[]);
    let days = pool.raw("imported").unwrap_or(&[]);
    let mut order: Vec<usize> = (0..pool.len()).collect();
    let get = |c: &[Option<f64>], i: usize| c.get(i).copied().flatten().unwrap_or(-1.0);
    order.sort_by(|&a, &b| {
        get(stars, b)
            .total_cmp(&get(stars, a))
            .then(get(days, b).total_cmp(&get(days, a)))
    });
    order.into_iter().map(|i| pool.ids[i]).collect()
}

/// The title of a track for the bar.
fn title(row: &TrackRow) -> String {
    if row.artist.is_empty() {
        row.title.clone()
    } else {
        format!("{} - {}", row.artist, row.title)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn deck(playing: bool, on_air: bool) -> DeckFacts {
        DeckFacts {
            track: Some(1),
            playing,
            on_air,
            bpm: None,
        }
    }

    #[test]
    fn the_one_deck_playing_on_air_is_followed_until_the_user_picks() {
        let decks = [
            deck(true, true),
            deck(true, false),
            deck(false, true),
            deck(false, false),
        ];
        assert_eq!(auto_pick(&decks, None, None), Some(0));
        assert_eq!(auto_pick(&decks, Some(0), Some(0)), Some(0));
        assert_eq!(auto_pick(&decks, Some(2), Some(0)), None, "picked by hand");
        assert_eq!(
            auto_pick(&decks, None, Some(0)),
            None,
            "none picked by hand"
        );
        let two = [deck(true, true), deck(true, true)];
        assert_eq!(auto_pick(&two, None, None), None);
    }

    #[test]
    fn picking_the_chosen_deck_again_chooses_none() {
        let mut m = Matching::default();
        m.pick(1);
        assert_eq!(m.deck, Some(1));
        m.pick(1);
        assert_eq!(m.deck, None);
    }

    #[test]
    fn heard_measures_are_stored_by_name() {
        let mut lib = Library::open_in_memory().unwrap();
        let id = lib
            .add_read_files(vec![(
                "/m/a.mp3".into(),
                fades_library::FileFacts::default(),
            )])
            .unwrap()[0]
            .unwrap();
        let mut v = vec![0.0f32; 512];
        v[0] = 1.0;
        save_heard(&mut lib, id, &v).unwrap();
        let m = lib.measures().unwrap();
        assert!(m["mood_party"].contains_key(&id) && m["valence"].contains_key(&id));
        assert_eq!(m.keys().filter(|k| k.starts_with(STYLE_PREFIX)).count(), 3);
        assert_eq!(lib.measured(HEARD).unwrap().len(), 1);
    }

    /// Deck 1 plays the first of `rows` at `bpm`; whether Next ranked
    /// again.
    fn ranked_at(m: &mut Matching, lib: &mut Library, rows: &[TrackRow], bpm: f64) -> bool {
        let mut decks = [DeckFacts::default(); 4];
        decks[0] = DeckFacts {
            track: Some(rows[0].id),
            playing: true,
            on_air: true,
            bpm: Some(bpm),
        };
        m.set_decks(decks, 2);
        m.update(lib, rows, &HashMap::new(), false)
    }

    #[test]
    fn next_ranks_again_only_when_the_tempo_moves_beyond_the_band() {
        let mut lib = Library::open_in_memory().unwrap();
        let files = ["/m/a.mp3", "/m/b.mp3", "/m/c.mp3", "/m/d.mp3"]
            .map(|p| (p.into(), fades_library::FileFacts::default()));
        lib.add_read_files(files.to_vec()).unwrap();
        let mut rows = lib.tracks().unwrap();
        for (row, bpm) in rows.iter_mut().zip([120.0, 118.0, 123.5, 140.0]) {
            row.bpm = Some(bpm);
        }
        let mut m = Matching::default();
        assert!(ranked_at(&mut m, &mut lib, &rows, 120.0));
        let list = m.list();
        let tempo = |m: &Matching| m.shown().and_then(|s| s.source).and_then(|s| s.1);
        assert_eq!(tempo(&m), Some(120.0));

        assert!(
            !ranked_at(&mut m, &mut lib, &rows, 121.5),
            "a 1.5 BPM nudge"
        );
        assert_eq!(m.list(), list, "the list stays put");
        assert_eq!(tempo(&m), Some(120.0), "ranked at the tempo held");
        assert!(!ranked_at(&mut m, &mut lib, &rows, 122.0), "2 BPM exactly");

        assert!(ranked_at(&mut m, &mut lib, &rows, 123.0), "a 3 BPM change");
        assert_eq!(tempo(&m), Some(123.0));
        assert!(!ranked_at(&mut m, &mut lib, &rows, 121.5), "near 123 now");
    }

    #[test]
    fn the_random_draw_is_made_from_the_tracks_the_list_may_show() {
        let mut lib = Library::open_in_memory().unwrap();
        let files: Vec<_> = (0..400)
            .map(|n| {
                (
                    format!("/m/{n}.mp3").into(),
                    fades_library::FileFacts::default(),
                )
            })
            .collect();
        lib.add_read_files(files).unwrap();
        let rows = lib.tracks().unwrap();
        let members: HashSet<i64> = rows[..250].iter().map(|r| r.id).collect();
        let mut m = Matching::default();
        m.set_scope(Some(&members), 1, &HashSet::new());
        m.update(&mut lib, &rows, &HashMap::new(), false);
        let list = m.list();
        assert_eq!(
            list.len(),
            SAMPLE,
            "200 of the 250 in scope, not 200 of 400 cut down"
        );
        assert!(list.iter().all(|id| members.contains(id)));
        // Other collections of the same size: a new draw, from them only.
        let others: HashSet<i64> = rows[150..400].iter().map(|r| r.id).collect();
        m.set_scope(Some(&others), 2, &HashSet::new());
        m.update(&mut lib, &rows, &HashMap::new(), false);
        assert!(m.list().iter().all(|id| others.contains(id)));
    }
}

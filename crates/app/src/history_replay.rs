//! History replay: where did the track actually played next rank, had
//! these suggestions been on screen?
//!
//! A sanity check, not a verdict. The history was made by someone
//! browsing, with these suggestions open or their own crates, so it
//! rewards whatever resembles how those choices were made. Use it to catch
//! a change that makes things clearly worse, comparing setups on the same
//! history. `before` limits it to sets played before a date.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};

use fades_library::suggest::{
    Criteria, EnergyRule, KeyRule, Reference, Sounds, suggest_with_sound,
};
use fades_library::{HistoryEntry, TrackRow, energy};

/// A track played for less than this was an audition or a false start: it
/// neither ends nor starts a transition.
pub const MIN_PLAYED_S: f64 = 60.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transition {
    pub played: i64,
    pub next: i64,
}

/// A session's tracks that played long enough, in play order.
pub fn played_tracks(entries: &[HistoryEntry]) -> Vec<i64> {
    let mut plays: Vec<(u32, u32, i64, i64)> = entries
        .iter()
        .filter(|e| e.duration >= MIN_PLAYED_S)
        .filter_map(|e| Some((e.start_date, e.start_time, e.position, e.track_id?)))
        .collect();
    plays.sort_unstable();
    plays.into_iter().map(|(.., id)| id).collect()
}

/// Every pair of long-enough plays one after the other, both in `library`,
/// from the sessions started before `before` (a packed date) if given.
pub fn transitions(
    sessions: &[Vec<HistoryEntry>],
    library: &HashSet<i64>,
    before: Option<u32>,
) -> Vec<Transition> {
    let mut out = Vec::new();
    for entries in sessions {
        let started = entries
            .iter()
            .map(|e| e.start_date)
            .filter(|&d| d > 0)
            .min();
        if let Some(limit) = before
            && started.is_none_or(|d| d >= limit)
        {
            continue;
        }
        let plays = played_tracks(entries);
        for pair in plays.windows(2) {
            let (a, b) = (pair[0], pair[1]);
            if a != b && library.contains(&a) && library.contains(&b) {
                out.push(Transition { played: a, next: b });
            }
        }
    }
    out
}

/// Where the next-played tracks landed under one setup (0-based ranks;
/// `None`: not in the list).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Outcome {
    pub name: String,
    pub ranks: Vec<Option<usize>>,
}

impl Outcome {
    pub fn recall(&self, k: usize) -> f64 {
        if self.ranks.is_empty() {
            return 0.0;
        }
        let hits = self
            .ranks
            .iter()
            .filter(|r| r.is_some_and(|r| r < k))
            .count();
        hits as f64 / self.ranks.len() as f64
    }

    pub fn mrr(&self) -> f64 {
        if self.ranks.is_empty() {
            return 0.0;
        }
        let sum: f64 = self
            .ranks
            .iter()
            .flatten()
            .map(|&r| 1.0 / (r + 1) as f64)
            .sum();
        sum / self.ranks.len() as f64
    }

    pub fn median_rank(&self) -> Option<f64> {
        let mut found: Vec<usize> = self.ranks.iter().flatten().map(|r| r + 1).collect();
        if found.is_empty() {
            return None;
        }
        found.sort_unstable();
        let mid = found.len() / 2;
        Some(if found.len().is_multiple_of(2) {
            (found[mid - 1] + found[mid]) as f64 / 2.0
        } else {
            found[mid] as f64
        })
    }
}

/// A day typed as "YYYY-MM-DD", packed as history entries store dates.
pub fn packed_day(text: &str) -> Option<u32> {
    let mut parts = text.trim().split('-').map(|p| p.trim().parse::<u32>().ok());
    let (y, m, d) = (parts.next()??, parts.next()??, parts.next()??);
    let valid = (1..=12).contains(&m) && (1..=31).contains(&d) && parts.next().is_none();
    valid.then_some((y << 16) | (m << 8) | d)
}

/// What to compare: the current setup, then each criterion taken out of it
/// or put into it, one at a time.
pub fn configurations(current: &Criteria) -> Vec<(String, Criteria)> {
    let mut out = vec![("Your setup".to_string(), *current)];
    let mut flip = |name: &str, on: bool, change: &dyn Fn(&mut Criteria)| {
        let mut c = *current;
        change(&mut c);
        let sign = if on { "−" } else { "+" };
        out.push((format!("{sign} {name}"), c));
    };
    let key_on = current.key != KeyRule::Any;
    flip("Key", key_on, &|c| {
        c.key = if key_on {
            KeyRule::Any
        } else {
            KeyRule::Compatible
        };
    });
    let energy_on = current.energy != EnergyRule::Any;
    flip("Energy", energy_on, &|c| {
        c.energy = if energy_on {
            EnergyRule::Any
        } else {
            EnergyRule::Similar
        };
    });
    flip("Same genre", current.same_genre, &|c| {
        c.same_genre = !c.same_genre;
    });
    let sound_on = current.sound > 0.0;
    flip("Sounds like", sound_on, &|c| {
        c.sound = if sound_on { 0.0 } else { 1.0 };
    });
    out
}

/// The reference a track sets for its suggestions at `bpm` (the deck's).
pub fn reference(row: &TrackRow, bpm: Option<f64>, criteria: &Criteria) -> Reference {
    Reference {
        track_id: Some(row.id),
        bpm: criteria.tempo.pick(bpm, row.bpm),
        key: row.musical_key,
        energy: energy::estimate(row),
        genre: row.genre.clone(),
    }
}

/// The library as the replay ranks it.
#[derive(Debug, Clone, Default)]
pub struct Snapshot {
    pub rows: Vec<TrackRow>,
    pub sounds: HashMap<i64, Vec<f32>>,
}

impl Snapshot {
    /// The library ranked after `track` with `criteria`, best first.
    pub fn rank(&self, track: &TrackRow, criteria: &Criteria, played: &HashSet<i64>) -> Vec<i64> {
        let reference = reference(track, None, criteria);
        let sounds = self.sounds.get(&track.id).map(|v| Sounds {
            reference: v,
            tracks: &self.sounds,
        });
        suggest_with_sound(&reference, &self.rows, played, criteria, sounds)
            .into_iter()
            .map(|s| s.track_id)
            .collect()
    }
}

/// Ranks the library against each transition's first track with
/// `criteria`; records where the second landed.
pub fn replay(snap: &Snapshot, played: &[Transition], name: &str, criteria: &Criteria) -> Outcome {
    let criteria = Criteria {
        count: snap.rows.len(),
        skip_played: false,
        ..*criteria
    };
    let index: HashMap<i64, usize> = snap
        .rows
        .iter()
        .enumerate()
        .map(|(i, r)| (r.id, i))
        .collect();
    let none = HashSet::new();
    let ranks = played
        .iter()
        .filter_map(|t| {
            let row = &snap.rows[*index.get(&t.played)?];
            index.get(&t.next)?;
            let ranked = snap.rank(row, &criteria, &none);
            Some(ranked.iter().position(|&id| id == t.next))
        })
        .collect();
    Outcome {
        name: name.to_string(),
        ranks,
    }
}

/// A replay of every configuration, on a thread of its own.
#[derive(Default)]
pub struct ReplayRun {
    pub results: Vec<Outcome>,
    pub configurations: usize,
    pub transitions: usize,
    rx: Option<Receiver<Outcome>>,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for ReplayRun {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReplayRun")
            .field("results", &self.results.len())
            .finish_non_exhaustive()
    }
}

impl ReplayRun {
    pub fn running(&self) -> bool {
        self.rx.is_some()
    }

    pub fn start(
        &mut self,
        snap: Snapshot,
        played: Vec<Transition>,
        criteria: &Criteria,
        wake: &eframe::egui::Context,
    ) {
        self.stop();
        let configs = configurations(criteria);
        self.results.clear();
        self.configurations = configs.len();
        self.transitions = played.len();
        self.stop = Arc::new(AtomicBool::new(false));
        let (tx, rx) = mpsc::channel();
        let (stop, wake) = (Arc::clone(&self.stop), wake.clone());
        let spawned = std::thread::Builder::new()
            .name("history replay".into())
            .spawn(move || {
                for (name, c) in configs {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    if tx.send(replay(&snap, &played, &name, &c)).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            });
        match spawned {
            Ok(_) => self.rx = Some(rx),
            Err(e) => log::warn!("history replay: cannot start a worker: {e}"),
        }
    }

    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn poll(&mut self) {
        let Some(rx) = &self.rx else { return };
        loop {
            match rx.try_recv() {
                Ok(outcome) => self.results.push(outcome),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.rx = None;
                    break;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(position: i64, track: i64, time: u32, duration: f64) -> HistoryEntry {
        HistoryEntry {
            position,
            track_id: Some(track),
            guest: None,
            deck: 0,
            start_date: 20_260_101,
            start_time: time,
            duration,
            played_public: true,
        }
    }

    #[test]
    fn short_plays_neither_end_nor_start_a_transition() {
        let session = vec![
            entry(0, 1, 100, 300.0),
            entry(1, 9, 200, 20.0),
            entry(3, 3, 400, 200.0),
            entry(2, 2, 300, 250.0),
        ];
        assert_eq!(played_tracks(&session), [1, 2, 3]);
        let library: HashSet<i64> = [1, 2].into();
        let t = transitions(std::slice::from_ref(&session), &library, None);
        assert_eq!(t, [Transition { played: 1, next: 2 }]);
        assert_eq!(
            transitions(std::slice::from_ref(&session), &library, Some(20_260_101)),
            []
        );
        assert_eq!(transitions(&[session], &library, Some(20_260_102)).len(), 1);
    }

    #[test]
    fn a_typed_day_packs_like_the_history() {
        let day = fades_library::clock::LocalTime::from_unix(1_780_000_000);
        let typed = format!("{}-{}-{}", day.year, day.month, day.day);
        assert_eq!(packed_day(&typed), Some(day.packed_date()));
        assert_eq!(packed_day("2026-13-01"), None);
        assert_eq!(packed_day("yesterday"), None);
    }

    #[test]
    fn the_scores_count_hits_and_reciprocal_ranks() {
        let o = Outcome {
            name: "x".into(),
            ranks: vec![Some(0), Some(9), Some(49), None],
        };
        assert!((o.recall(10) - 0.5).abs() < 1e-12);
        assert!((o.recall(50) - 0.75).abs() < 1e-12);
        assert!((o.mrr() - (1.0 + 0.1 + 0.02) / 4.0).abs() < 1e-12);
        assert_eq!(o.median_rank(), Some(10.0));
        assert_eq!(Outcome::default().median_rank(), None);
    }

    #[test]
    fn each_criterion_is_taken_out_or_put_in() {
        let names: Vec<String> = configurations(&Criteria::default())
            .into_iter()
            .map(|(n, _)| n)
            .collect();
        assert_eq!(
            names,
            [
                "Your setup",
                "− Key",
                "− Energy",
                "+ Same genre",
                "− Sounds like"
            ]
        );
    }

    #[test]
    fn the_next_track_is_found_in_the_ranking() {
        let row = |id: i64, bpm: f64| TrackRow {
            id,
            bpm: Some(bpm),
            ..TrackRow::default()
        };
        let snap = Snapshot {
            rows: vec![row(1, 124.0), row(2, 124.5), row(3, 90.0)],
            sounds: HashMap::new(),
        };
        let criteria = Criteria {
            key: KeyRule::Any,
            energy: EnergyRule::Any,
            ..Criteria::default()
        };
        let played = [
            Transition { played: 1, next: 2 },
            Transition { played: 1, next: 3 },
        ];
        let o = replay(&snap, &played, "Your setup", &criteria);
        assert_eq!(o.ranks, [Some(0), None]);
    }
}

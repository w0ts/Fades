//! Section cues: hotcues set where a track's drops and breaks start.
//!
//! The rules ([`plan`]) are pure: a track with hotcues of the user's own is
//! left alone, earlier section cues are replaced, new ones fill the free
//! slots in order, and one within a beat of a cue that stays is dropped.
//! The automatic filling ([`fill`], after an analysis and on load) puts
//! them in the empty slots beside the user's hotcues, and never again in a
//! slot the user took back.
//! The positions come from the track's automatic cues when they were found
//! on its grid as it is now (`crate::automatic_cues`); otherwise the
//! detection runs on a worker thread ([`SectionJobs`]) and keeps what it
//! finds as the track's automatic cues.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};

use fades_analysis::sections::{self, Candidate, Section, SectionKind};
use fades_engine::HOTCUES;
use fades_formats::tempo::TempoMap;
use fades_library::CuePoint;
pub use fades_library::automatic_cues::FilledSlot;

/// Every section cue's name starts with this, so a later run can tell them
/// from the user's own.
pub const PREFIX: &str = fades_library::automatic_cues::SECTION_PREFIX;

/// A section's word in its cue's name and the cue's type
/// (`fades_library::automatic_cues::SECTION_WORDS`).
fn word_and_type(kind: SectionKind) -> (&'static str, i32) {
    use fades_library::automatic_cues::SECTION_WORDS;
    match kind {
        SectionKind::Drop => SECTION_WORDS[0],
        SectionKind::Break => SECTION_WORDS[1],
    }
}

/// The type a section cue gets: a drop or a break.
pub fn kind(kind: SectionKind) -> i32 {
    word_and_type(kind).1
}

/// The stored name of a section cue.
pub fn name(kind: SectionKind) -> String {
    format!("{PREFIX}{}", word_and_type(kind).0)
}

/// Whether `cue` is an auto hotcue: on a pad, with the name the detection
/// gave it ("auto: Drop"). Renamed by the user it is theirs, as is a cue
/// taken off its pad.
pub fn is_auto(cue: &CuePoint) -> bool {
    cue.hotcue.is_some() && cue.name.starts_with(PREFIX)
}

fn is_users_hotcue(cue: &CuePoint) -> bool {
    cue.hotcue.is_some() && !is_auto(cue)
}

/// Whether the track has hotcues the user set: section cues leave it alone.
pub fn has_own_hotcues(existing: &[CuePoint]) -> bool {
    existing.iter().any(is_users_hotcue)
}

/// The track's cues with `found` set as section cues, or `None` when the
/// track has hotcues of the user's own (they are never touched) or nothing
/// would change.
#[cfg(test)]
pub fn plan(existing: &[CuePoint], found: &[Section], bpm: f64) -> Option<Vec<CuePoint>> {
    plan_with(existing, found, bpm, false)
}

/// As [`plan`]; `force` (reprocess) also fills the free slots of a track
/// with hotcues of the user's own, which stay as they are.
pub fn plan_with(
    existing: &[CuePoint],
    found: &[Section],
    bpm: f64,
    force: bool,
) -> Option<Vec<CuePoint>> {
    if !force && has_own_hotcues(existing) {
        return None;
    }
    place(existing, found, bpm, &[])
}

/// The slots holding a cue `which` accepts.
fn slots(cues: &[CuePoint], which: impl Fn(&CuePoint) -> bool) -> Vec<u8> {
    cues.iter()
        .filter(|c| which(c))
        .filter_map(|c| c.hotcue)
        .collect()
}

/// The slots the user has taken back from the automatic filling, with the
/// section cue each held: the ones remembered, the ones filled last time
/// that hold no section cue now (the user cleared them or set a cue of
/// their own), and the ones holding a cue of the user's own.
pub fn taken_back(existing: &[CuePoint], memory: &[FilledSlot]) -> Vec<FilledSlot> {
    let ours = slots(existing, is_auto);
    let mut taken: Vec<FilledSlot> = memory
        .iter()
        .filter(|m| !ours.contains(&m.slot))
        .map(|m| FilledSlot {
            taken_back: true,
            ..*m
        })
        .collect();
    for slot in slots(existing, is_users_hotcue) {
        if !taken.iter().any(|t| t.slot == slot) {
            taken.push(FilledSlot {
                slot,
                start_s: None,
                taken_back: true,
            });
        }
    }
    taken.sort_by_key(|t| t.slot);
    taken
}

/// Whether filling the track could change anything: a section cue to move
/// or an empty slot the user has not taken back.
pub fn worth_filling(existing: &[CuePoint], memory: &[FilledSlot]) -> bool {
    let held = slots(existing, |_| true);
    let taken = taken_back(existing, memory);
    let open = (0..HOTCUES as u8).any(|s| !held.contains(&s) && !taken.iter().any(|t| t.slot == s));
    open || existing.iter().any(is_auto)
}

/// The automatic filling: the track's empty hotcue slots get `found` as
/// section cues and earlier section cues move to where `found` puts them.
/// The user's hotcues stay as they are; a slot they took back stays theirs
/// and the section cue they removed does not come back. Returns the new
/// cues (`None` when nothing changes) and what to remember.
pub fn fill(
    existing: &[CuePoint],
    found: &[Section],
    bpm: f64,
    memory: &[FilledSlot],
) -> (Option<Vec<CuePoint>>, Vec<FilledSlot>) {
    let taken = taken_back(existing, memory);
    let beat_s = beat_s(bpm);
    let wanted: Vec<Section> = found
        .iter()
        .filter(|s| {
            taken
                .iter()
                .filter_map(|t| t.start_s)
                .all(|gone| (gone - s.time_s).abs() > beat_s)
        })
        .copied()
        .collect();
    let blocked: Vec<u8> = taken.iter().map(|t| t.slot).collect();
    let cues = place(existing, &wanted, bpm, &blocked);
    let remembered = taken
        .into_iter()
        .chain(filled(cues.as_deref().unwrap_or(existing)))
        .collect();
    (cues, remembered)
}

/// The section cues of `cues` as filled slots.
fn filled(cues: &[CuePoint]) -> impl Iterator<Item = FilledSlot> + '_ {
    cues.iter().filter(|c| is_auto(c)).filter_map(|c| {
        Some(FilledSlot {
            slot: c.hotcue?,
            start_s: Some(c.start_s),
            taken_back: false,
        })
    })
}

/// What to remember after the user asked for section cues themselves
/// (track menu, collection tool): what they took back is given back.
pub fn asked_for(cues: &[CuePoint]) -> Vec<FilledSlot> {
    filled(cues).collect()
}

fn beat_s(bpm: f64) -> f64 {
    if bpm > 0.0 { 60.0 / bpm } else { 0.0 }
}

/// Earlier section cues out, `found` in the slots neither taken nor
/// `blocked`, in slot order.
fn place(
    existing: &[CuePoint],
    found: &[Section],
    bpm: f64,
    blocked: &[u8],
) -> Option<Vec<CuePoint>> {
    let kept: Vec<CuePoint> = existing.iter().filter(|c| !is_auto(c)).cloned().collect();
    let taken: Vec<u8> = kept.iter().filter_map(|c| c.hotcue).collect();
    let free = (0..HOTCUES as u8).filter(|s| !taken.contains(s) && !blocked.contains(s));
    let beat_s = beat_s(bpm);
    let clear = |s: &&Section| {
        kept.iter()
            .filter(|c| !c.is_beatgrid())
            .all(|c| (c.start_s - s.time_s).abs() > beat_s)
    };
    let added: Vec<CuePoint> = free
        .zip(found.iter().filter(clear))
        .map(|(slot, s)| CuePoint {
            kind: kind(s.kind),
            name: name(s.kind),
            start_s: s.time_s,
            len_s: 0.0,
            hotcue: Some(slot),
            display_order: i32::from(slot),
            repeats: -1,
            color: None,
        })
        .collect();
    let cues: Vec<CuePoint> = kept.into_iter().chain(added).collect();
    (cues.as_slice() != existing).then_some(cues)
}

/// The track's cues without the section cues: `None` when it has none.
/// Returns the cues kept and how many went.
pub fn without_ours(existing: &[CuePoint]) -> Option<(Vec<CuePoint>, usize)> {
    let kept: Vec<CuePoint> = existing.iter().filter(|c| !is_auto(c)).cloned().collect();
    let removed = existing.len() - kept.len();
    (removed > 0).then_some((kept, removed))
}

/// Why a track of the collection is left out of a detection run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Skip {
    NoBpm,
    NoGrid,
    HasHotcues,
    FileMissing,
}

impl Skip {
    pub fn label(self) -> &'static str {
        match self {
            Self::NoBpm => "no BPM",
            Self::NoGrid => "no beat grid",
            Self::HasHotcues => "already has hotcues",
            Self::FileMissing => "file missing",
        }
    }
}

/// What the run needs to know of a track to decide whether to look at it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Look {
    pub bpm: Option<f64>,
    pub grid_anchor_s: Option<f64>,
    pub hotcues: usize,
    pub file_exists: bool,
}

/// Whether a collection run looks at a track: it needs a BPM and a beat
/// grid, and, unless `include_existing`, no hotcues at all yet (section
/// cues of an earlier run included: re-running them is what
/// `include_existing` is for).
pub fn eligible(track: Look, include_existing: bool) -> Result<(), Skip> {
    if track.bpm.is_none_or(|b| b <= 0.0) {
        return Err(Skip::NoBpm);
    }
    if track.grid_anchor_s.is_none() {
        return Err(Skip::NoGrid);
    }
    if !include_existing && track.hotcues > 0 {
        return Err(Skip::HasHotcues);
    }
    if !track.file_exists {
        return Err(Skip::FileMissing);
    }
    Ok(())
}

/// The skip reasons counted, for the run's summary.
pub fn count_skips(skips: impl IntoIterator<Item = Skip>) -> BTreeMap<Skip, usize> {
    let mut out = BTreeMap::new();
    for s in skips {
        *out.entry(s).or_insert(0) += 1;
    }
    out
}

/// A track's new section cues for the user: "slot m:ss Name", slots from 1.
pub fn describe(cues: &[CuePoint]) -> String {
    let text: Vec<String> = cues
        .iter()
        .filter(|c| is_auto(c))
        .map(|c| {
            let s = c.start_s.max(0.0) as u64;
            let slot = c.hotcue.map_or(0, |h| u32::from(h) + 1);
            let name = c.name.strip_prefix(PREFIX).unwrap_or(&c.name);
            format!("{slot} {}:{:02} {name}", s / 60, s % 60)
        })
        .collect();
    text.join(", ")
}

/// Why a track gave no sections, coarse so tracks share a reason.
pub fn no_sections_reason(duration_s: f64) -> &'static str {
    if duration_s < 20.0 {
        "decoded under 20 s"
    } else {
        "no drop or break found"
    }
}

/// One track to look at: its id, file and stored grid.
pub type Job = (i64, PathBuf, TempoMap);

/// What a detection is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Purpose {
    /// Set section cues; `force` (reprocess) also fills the free slots of
    /// tracks with hotcues of their own.
    Hotcues { force: bool },
    /// Only keep the track's automatic cues.
    Store,
    /// Keep them and fill the track's empty hotcue slots ([`fill`]).
    Fill,
}

/// What the detection found in one track.
pub struct Found {
    pub track: i64,
    /// The grid the changes were found on.
    pub grid: TempoMap,
    /// Every change found, scored: more than the hotcue slots hold.
    pub sections: Result<Vec<Candidate>, String>,
    /// Why there are none, when there are none.
    pub why: &'static str,
    pub purpose: Purpose,
    /// Read from the library's automatic cues instead of the audio.
    pub from_store: bool,
}

/// Runs the detection for a batch of tracks, one after the other, on a
/// thread of its own.
#[derive(Default)]
pub struct SectionJobs {
    done: Vec<Receiver<Found>>,
    /// Results already known (the library's automatic cues), for the next
    /// [`Self::poll`].
    ready: Vec<Found>,
    stop: Arc<AtomicBool>,
}

impl std::fmt::Debug for SectionJobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SectionJobs")
            .field("batches", &self.done.len())
            .finish_non_exhaustive()
    }
}

impl SectionJobs {
    /// Whether a batch is still running.
    pub fn busy(&self) -> bool {
        !self.done.is_empty() || !self.ready.is_empty()
    }

    /// A result known without looking at the audio, given back by the next
    /// [`Self::poll`].
    pub fn ready(&mut self, found: Found) {
        self.ready.push(found);
    }

    /// Asks every running batch to stop after its current track.
    pub fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    pub fn add(&mut self, jobs: Vec<Job>, purpose: Purpose, wake: &eframe::egui::Context) {
        let (tx, rx) = mpsc::channel();
        let wake = wake.clone();
        if self.done.is_empty() {
            self.stop = Arc::new(AtomicBool::new(false));
        }
        let stop = Arc::clone(&self.stop);
        let spawned = std::thread::Builder::new()
            .name("section cues".into())
            .spawn(move || {
                for (track, path, grid) in jobs {
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let (sections, why) = match fades_decode::decode_file(&path) {
                        Ok(t) => {
                            let found = sections::find_all(&t, &grid);
                            (Ok(found), no_sections_reason(t.duration_s()))
                        }
                        Err(e) => (Err(e.to_string()), ""),
                    };
                    let found = Found {
                        track,
                        grid,
                        sections,
                        why,
                        purpose,
                        from_store: false,
                    };
                    if tx.send(found).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            });
        match spawned {
            Ok(_) => self.done.push(rx),
            Err(e) => log::warn!("section cues: cannot start a worker: {e}"),
        }
    }

    /// The tracks finished since the last call.
    pub fn poll(&mut self) -> Vec<Found> {
        let mut found = std::mem::take(&mut self.ready);
        self.done.retain(|rx| {
            loop {
                match rx.try_recv() {
                    Ok(f) => found.push(f),
                    Err(mpsc::TryRecvError::Empty) => break true,
                    Err(mpsc::TryRecvError::Disconnected) => break false,
                }
            }
        });
        found
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(name: &str, start_s: f64, hotcue: Option<u8>) -> CuePoint {
        CuePoint {
            kind: CuePoint::CUE,
            name: name.into(),
            start_s,
            len_s: 0.0,
            hotcue,
            display_order: 0,
            repeats: -1,
            color: None,
        }
    }

    fn drop_at(time_s: f64) -> Section {
        Section {
            time_s,
            kind: SectionKind::Drop,
        }
    }

    fn break_at(time_s: f64) -> Section {
        Section {
            time_s,
            kind: SectionKind::Break,
        }
    }

    #[test]
    fn a_track_with_its_own_hotcues_is_left_alone() {
        let existing = [cue("Intro", 1.0, Some(0))];
        assert_eq!(plan(&existing, &[drop_at(30.0)], 120.0), None);
        assert!(has_own_hotcues(&existing));
        assert!(!has_own_hotcues(&[cue("auto: Drop", 1.0, Some(0))]));
    }

    #[test]
    fn a_hotcue_is_auto_while_it_keeps_the_detection_s_name() {
        let drop = name(SectionKind::Drop);
        assert!(is_auto(&cue(&drop, 1.0, Some(0))));
        assert!(is_auto(&cue(&name(SectionKind::Break), 1.0, Some(7))));
        assert!(is_auto(&cue("auto: Riser", 1.0, Some(2))), "a later kind");
        assert!(!is_auto(&cue("Drop", 1.0, Some(0))), "renamed by the user");
        assert!(!is_auto(&cue("", 1.0, Some(0))), "set by hand");
        assert!(!is_auto(&cue("Auto: Drop", 1.0, Some(0))));
        assert!(!is_auto(&cue(&drop, 1.0, None)), "taken off its pad");
        let mut moved = cue(&drop, 1.0, Some(0));
        moved.start_s = 9.0;
        assert!(is_auto(&moved), "moved, it keeps its name");
    }

    #[test]
    fn sections_fill_the_free_slots_in_time_order() {
        let found = [break_at(32.0), drop_at(64.0)];
        let cues = plan(&[], &found, 120.0).unwrap();
        let got: Vec<(Option<u8>, &str, f64)> = cues
            .iter()
            .map(|c| (c.hotcue, c.name.as_str(), c.start_s))
            .collect();
        assert_eq!(
            got,
            [
                (Some(0), "auto: Break", 32.0),
                (Some(1), "auto: Drop", 64.0)
            ]
        );
        let kinds: Vec<i32> = cues.iter().map(|c| c.kind).collect();
        assert_eq!(kinds, [CuePoint::BREAK, CuePoint::DROP], "typed as found");
    }

    #[test]
    fn earlier_section_cues_are_replaced_and_plain_cues_stay() {
        let existing = [cue("auto: Drop", 10.0, Some(0)), cue("memory", 50.0, None)];
        let cues = plan(&existing, &[drop_at(20.0)], 120.0).unwrap();
        assert_eq!(cues.len(), 2);
        assert_eq!(cues[0].name, "memory");
        assert_eq!((cues[1].start_s, cues[1].hotcue), (20.0, Some(0)));
    }

    #[test]
    fn a_section_within_a_beat_of_a_kept_cue_is_dropped() {
        let existing = [cue("memory", 64.2, None)];
        // At 120 BPM a beat is half a second.
        let cues = plan(&existing, &[drop_at(64.0), break_at(96.0)], 120.0).unwrap();
        let starts: Vec<f64> = cues.iter().map(|c| c.start_s).collect();
        assert_eq!(starts, [64.2, 96.0]);
    }

    #[test]
    fn the_same_cues_again_change_nothing() {
        let first = plan(&[], &[drop_at(64.0)], 120.0).unwrap();
        assert_eq!(plan(&first, &[drop_at(64.0)], 120.0), None);
    }

    #[test]
    fn reprocess_fills_the_free_slots_beside_the_users_hotcues() {
        let existing = [cue("Intro", 1.0, Some(0)), cue("auto: Drop", 10.0, Some(1))];
        let cues = plan_with(&existing, &[drop_at(64.0)], 120.0, true).unwrap();
        let got: Vec<(Option<u8>, &str)> =
            cues.iter().map(|c| (c.hotcue, c.name.as_str())).collect();
        assert_eq!(got, [(Some(0), "Intro"), (Some(1), "auto: Drop")]);
        assert!((cues[1].start_s - 64.0).abs() < 1e-9);
    }

    #[test]
    fn cleanup_removes_only_section_cues() {
        let existing = [
            cue("Intro", 1.0, Some(0)),
            cue("auto: Drop", 10.0, Some(1)),
            cue("auto: Break", 20.0, Some(2)),
        ];
        let (kept, removed) = without_ours(&existing).unwrap();
        assert_eq!((kept.len(), removed), (1, 2));
        assert_eq!(without_ours(&kept), None);
    }

    #[test]
    fn the_collection_run_needs_a_grid_and_no_hotcues() {
        let ok = Look {
            bpm: Some(124.0),
            grid_anchor_s: Some(0.1),
            hotcues: 0,
            file_exists: true,
        };
        assert_eq!(eligible(ok, false), Ok(()));
        let no_bpm = Look { bpm: None, ..ok };
        assert_eq!(eligible(no_bpm, true), Err(Skip::NoBpm));
        let no_grid = Look {
            grid_anchor_s: None,
            ..ok
        };
        assert_eq!(eligible(no_grid, false), Err(Skip::NoGrid));
        let cued = Look { hotcues: 2, ..ok };
        assert_eq!(eligible(cued, false), Err(Skip::HasHotcues));
        assert_eq!(eligible(cued, true), Ok(()));
        let gone = Look {
            file_exists: false,
            ..ok
        };
        assert_eq!(eligible(gone, false), Err(Skip::FileMissing));
        let counted = count_skips([Skip::NoBpm, Skip::NoGrid, Skip::NoBpm]);
        assert_eq!(counted.get(&Skip::NoBpm), Some(&2));
    }

    #[test]
    fn new_cues_are_described_by_slot_and_time() {
        let cues = plan(&[], &[break_at(95.0), drop_at(130.0)], 120.0).unwrap();
        assert_eq!(describe(&cues), "1 1:35 Break, 2 2:10 Drop");
        assert_eq!(no_sections_reason(12.0), "decoded under 20 s");
    }

    fn hotcues(cues: &[CuePoint]) -> Vec<(Option<u8>, &str, f64)> {
        cues.iter()
            .filter(|c| c.hotcue.is_some())
            .map(|c| (c.hotcue, c.name.as_str(), c.start_s))
            .collect()
    }

    fn slot(slot: u8, start_s: Option<f64>, taken_back: bool) -> FilledSlot {
        FilledSlot {
            slot,
            start_s,
            taken_back,
        }
    }

    #[test]
    fn filling_takes_only_the_empty_slots_and_keeps_the_users() {
        let existing = [cue("Mine", 10.0, Some(1))];
        let found = [break_at(32.0), drop_at(64.0), break_at(96.0)];
        let (cues, memory) = fill(&existing, &found, 120.0, &[]);
        let cues = cues.unwrap();
        assert_eq!(
            hotcues(&cues),
            [
                (Some(1), "Mine", 10.0),
                (Some(0), "auto: Break", 32.0),
                (Some(2), "auto: Drop", 64.0),
                (Some(3), "auto: Break", 96.0),
            ]
        );
        assert_eq!(
            memory,
            [
                slot(1, None, true),
                slot(0, Some(32.0), false),
                slot(2, Some(64.0), false),
                slot(3, Some(96.0), false),
            ]
        );
        assert_eq!(fill(&cues, &found, 120.0, &memory), (None, memory));
    }

    #[test]
    fn a_section_cue_the_user_cleared_stays_gone_and_its_slot_empty() {
        let found = [break_at(32.0), drop_at(64.0), break_at(96.0)];
        let (cues, memory) = fill(&[], &found, 120.0, &[]);
        // The user clears the drop in slot 2.
        let cleared: Vec<CuePoint> = cues
            .unwrap()
            .into_iter()
            .filter(|c| c.hotcue != Some(1))
            .collect();
        assert!(worth_filling(&cleared, &memory), "slots 4 to 8 are open");
        let (again, after) = fill(&cleared, &found, 120.0, &memory);
        assert_eq!(again, None, "the drop does not come back elsewhere");
        assert!(after.contains(&slot(1, Some(64.0), true)));
        // On a grid moved by less than a beat it stays gone too.
        let moved = [break_at(32.1), drop_at(64.1), break_at(96.1)];
        let (cues, _) = fill(&cleared, &moved, 120.0, &after);
        assert_eq!(
            hotcues(&cues.unwrap()),
            [
                (Some(0), "auto: Break", 32.1),
                (Some(2), "auto: Break", 96.1)
            ]
        );
    }

    #[test]
    fn a_slot_the_user_set_or_cleared_stays_theirs() {
        let found = [break_at(32.0), drop_at(64.0)];
        let (first, memory) = fill(&[], &found, 120.0, &[]);
        // The user sets a cue of their own over the break in slot 1.
        let mut edited = first.unwrap();
        edited[0] = cue("Mine", 5.0, Some(0));
        assert_eq!(taken_back(&edited, &memory), [slot(0, Some(32.0), true)]);
        let (none, after) = fill(&edited, &found, 120.0, &memory);
        assert_eq!(none, None, "the break does not come back elsewhere");
        // Their cue goes too: the slot stays empty.
        let (none, later) = fill(&edited[1..], &found, 120.0, &after);
        assert_eq!(none, None);
        assert_eq!(later, after);
    }

    #[test]
    fn filling_moves_section_cues_when_the_grid_moves() {
        let (cues, memory) = fill(&[], &[drop_at(64.0)], 120.0, &[]);
        let (again, _) = fill(&cues.unwrap(), &[drop_at(66.0)], 120.0, &memory);
        assert_eq!(hotcues(&again.unwrap()), [(Some(0), "auto: Drop", 66.0)]);
    }

    #[test]
    fn nothing_to_fill_when_every_slot_is_the_users() {
        let full: Vec<CuePoint> = (0..HOTCUES as u8)
            .map(|s| cue("Mine", f64::from(s), Some(s)))
            .collect();
        assert!(!worth_filling(&full, &[]));
        assert!(worth_filling(&full[1..], &[]));
        let cleared = [slot(0, None, true)];
        assert!(!worth_filling(&full[1..], &cleared));
        assert!(worth_filling(&[cue("auto: Drop", 1.0, Some(0))], &cleared));
    }

    #[test]
    fn asking_for_section_cues_gives_back_what_was_taken() {
        let cues = plan(&[], &[drop_at(64.0)], 120.0).unwrap();
        assert_eq!(asked_for(&cues), [slot(0, Some(64.0), false)]);
    }

    #[test]
    fn no_more_cues_than_slots() {
        let found: Vec<Section> = (0..12).map(|i| drop_at(f64::from(i) * 30.0)).collect();
        assert_eq!(plan(&[], &found, 120.0).unwrap().len(), HOTCUES);
    }
}

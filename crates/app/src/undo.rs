//! The user's edits to tracks that can be taken back: each step keeps what
//! the tracks it changed held before and after, so undo writes the one and
//! redo the other. The history lives in memory for the session only.

use std::collections::VecDeque;

use fades_formats::tempo::TempoMap;
use fades_library::{CuePoint, TextField};

use crate::track_edit::Edit;

/// The most steps kept: the oldest goes first.
pub const MAX_STEPS: usize = 100;
/// Controller turns (a jog moving the grid or a cue) closer together than
/// this make one step.
pub const TURN_GAP_S: f64 = 1.0;
const SAME: f64 = 1e-9;

/// One track's value before and after an edit.
#[derive(Debug, Clone, PartialEq)]
pub struct Change<T> {
    pub track: i64,
    pub before: T,
    pub after: T,
}

impl<T> Change<T> {
    /// The value undo (`Direction::Undo`) or redo writes back.
    pub fn value(&self, direction: Direction) -> &T {
        match direction {
            Direction::Undo => &self.before,
            Direction::Redo => &self.after,
        }
    }
}

/// A track's stored beatgrid: its tempo map.
pub type GridValue = TempoMap;

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// Attributes (title, artist, key, rating, colour…) of one or more tracks.
    Fields {
        label: &'static str,
        changes: Vec<Change<Vec<Edit>>>,
    },
    /// The user's cue points (hotcues, loops, grid markers), the beatgrid's
    /// own marker apart.
    Cues(Vec<Change<Vec<CuePoint>>>),
    Grid(Vec<Change<GridValue>>),
}

impl Step {
    /// The attribute edits that change something; `label` names them in the
    /// menu, or the edits do. `None` when nothing changes.
    pub fn fields(label: Option<&'static str>, changes: Vec<Change<Vec<Edit>>>) -> Option<Self> {
        let changes = changed(changes);
        let label = label.unwrap_or_else(|| fields_label(changes.iter().flat_map(|c| &c.after)));
        Some(Self::Fields { label, changes }).filter(|s| !s.is_empty())
    }

    pub fn cues(changes: Vec<Change<Vec<CuePoint>>>) -> Option<Self> {
        Some(Self::Cues(changed(changes))).filter(|s| !s.is_empty())
    }

    pub fn grid(changes: Vec<Change<GridValue>>) -> Option<Self> {
        Some(Self::Grid(changed(changes))).filter(|s| !s.is_empty())
    }

    /// What the step did, for "Undo …" and "Redo …".
    pub fn label(&self) -> &'static str {
        match self {
            Self::Fields { label, .. } => label,
            Self::Cues(changes) => match changes.as_slice() {
                [one] => cue_label(&one.before, &one.after),
                _ => "Edit Cues",
            },
            Self::Grid(changes) => grid_label(changes),
        }
    }

    pub fn tracks(&self) -> Vec<i64> {
        match self {
            Self::Fields { changes, .. } => changes.iter().map(|c| c.track).collect(),
            Self::Cues(changes) => changes.iter().map(|c| c.track).collect(),
            Self::Grid(changes) => changes.iter().map(|c| c.track).collect(),
        }
    }

    fn is_empty(&self) -> bool {
        match self {
            Self::Fields { changes, .. } => changes.is_empty(),
            Self::Cues(changes) => changes.is_empty(),
            Self::Grid(changes) => changes.is_empty(),
        }
    }

    /// Cue and grid steps of the same tracks can grow while a drag or a
    /// turn goes on; attribute edits are each their own step.
    fn merges_with(&self, later: &Self) -> bool {
        let same_kind = matches!(
            (self, later),
            (Self::Cues(_), Self::Cues(_)) | (Self::Grid(_), Self::Grid(_))
        );
        same_kind && self.tracks() == later.tracks()
    }

    /// Takes `later`'s results, keeping this step's starting values.
    fn absorb(&mut self, later: Self) {
        match (self, later) {
            (Self::Cues(ours), Self::Cues(theirs)) => absorb(ours, theirs),
            (Self::Grid(ours), Self::Grid(theirs)) => absorb(ours, theirs),
            _ => {}
        }
    }

    fn forget(&mut self, tracks: &[i64]) {
        match self {
            Self::Fields { changes, .. } => changes.retain(|c| !tracks.contains(&c.track)),
            Self::Cues(changes) => changes.retain(|c| !tracks.contains(&c.track)),
            Self::Grid(changes) => changes.retain(|c| !tracks.contains(&c.track)),
        }
    }
}

fn changed<T: PartialEq>(changes: Vec<Change<T>>) -> Vec<Change<T>> {
    changes
        .into_iter()
        .filter(|c| c.before != c.after)
        .collect()
}

fn absorb<T: PartialEq>(ours: &mut Vec<Change<T>>, theirs: Vec<Change<T>>) {
    for later in theirs {
        if let Some(c) = ours.iter_mut().find(|c| c.track == later.track) {
            c.after = later.after;
        }
    }
    ours.retain(|c| c.before != c.after);
}

fn edit_label(edit: &Edit) -> &'static str {
    match edit {
        Edit::Text(TextField::Title, _) => "Rename",
        Edit::Text(..) => "Edit Tags",
        Edit::Key(_) => "Set Key",
        Edit::Rating(_) => "Rate",
        Edit::TrackNumber(_) => "Set Track Number",
        Edit::PlayCount(_) => "Set Play Count",
        Edit::Color(_) => "Set Colour",
    }
}

/// One edit's own name when every edit is of that kind; "Edit Tags"
/// otherwise.
fn fields_label<'a>(edits: impl IntoIterator<Item = &'a Edit>) -> &'static str {
    let mut labels = edits.into_iter().map(edit_label);
    let Some(first) = labels.next() else {
        return "Edit Tags";
    };
    if labels.all(|l| l == first) {
        first
    } else {
        "Edit Tags"
    }
}

fn differs(a: f64, b: f64) -> bool {
    (a - b).abs() > SAME
}

fn cue_label(before: &[CuePoint], after: &[CuePoint]) -> &'static str {
    match after.len().cmp(&before.len()) {
        std::cmp::Ordering::Greater => "Add Cue",
        std::cmp::Ordering::Less => "Delete Cue",
        std::cmp::Ordering::Equal => {
            let any = |f: fn(&CuePoint, &CuePoint) -> bool| {
                before.iter().zip(after).any(|(b, a)| f(b, a))
            };
            if any(|b, a| b.kind != a.kind) {
                "Change Cue Type"
            } else if any(|b, a| differs(b.start_s, a.start_s) || differs(b.len_s, a.len_s)) {
                "Move Cue"
            } else if any(|b, a| b.name != a.name) {
                "Rename Cue"
            } else if any(|b, a| b.hotcue != a.hotcue) {
                "Change Pad"
            } else if any(|b, a| b.color != a.color) {
                "Change Cue Colour"
            } else {
                "Edit Cue"
            }
        }
    }
}

/// A tempo change: a tempo, or which beats the pins hold. A move: the
/// pins' times.
fn grid_label(changes: &[Change<GridValue>]) -> &'static str {
    let beats = |m: &TempoMap| m.anchors().iter().map(|a| a.beat).collect::<Vec<_>>();
    let times = |m: &TempoMap| m.anchors().iter().map(|a| a.time_s).collect::<Vec<_>>();
    let tempo = changes
        .iter()
        .any(|c| differs(c.before.bpm(), c.after.bpm()) || beats(&c.before) != beats(&c.after));
    let moved = changes.iter().any(|c| {
        let (before, after) = (times(&c.before), times(&c.after));
        before.len() != after.len() || before.iter().zip(&after).any(|(a, b)| differs(*a, *b))
    });
    match (tempo, moved) {
        (true, false) => "Change Tempo",
        (false, true) => "Move Grid",
        (false, false)
            if changes
                .iter()
                .any(|c| c.before.helpers() != c.after.helpers()) =>
        {
            "Change Helpers"
        }
        _ => "Change Grid",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    Undo,
    Redo,
}

/// What an edit belonged to: edits of one gesture on the same tracks make
/// one step.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Gesture {
    /// One press of the pointer, from press to release (a drag).
    Press(u64),
    /// One frame without the pointer held.
    Frame(u64),
    /// A controller turn at this time (seconds).
    Turn(f64),
}

impl Gesture {
    fn continues(self, earlier: Self) -> bool {
        match (earlier, self) {
            (Self::Press(a), Self::Press(b)) | (Self::Frame(a), Self::Frame(b)) => a == b,
            (Self::Turn(a), Self::Turn(b)) => (0.0..=TURN_GAP_S).contains(&(b - a)),
            _ => false,
        }
    }
}

/// What the browser reports for the history.
#[derive(Debug, Clone, PartialEq)]
pub enum Note {
    Edit(Step),
    /// These tracks left the collection: their steps go.
    Removed(Vec<i64>),
    /// The collection was emptied.
    Cleared,
}

#[derive(Debug)]
struct Entry {
    step: Step,
    gesture: Gesture,
}

#[derive(Debug, Default)]
pub struct History {
    undo: VecDeque<Entry>,
    redo: Vec<Step>,
    /// After an undo or a redo the next edit starts a step of its own.
    sealed: bool,
}

impl History {
    /// Keeps `step`; a new edit drops what could be redone.
    pub fn record(&mut self, step: Step, gesture: Gesture) {
        self.redo.clear();
        if !self.sealed
            && let Some(last) = self.undo.back_mut()
            && gesture.continues(last.gesture)
            && last.step.merges_with(&step)
        {
            last.step.absorb(step);
            last.gesture = gesture;
            if last.step.is_empty() {
                self.undo.pop_back();
            }
            return;
        }
        self.sealed = false;
        self.undo.push_back(Entry { step, gesture });
        while self.undo.len() > MAX_STEPS {
            self.undo.pop_front();
        }
    }

    /// The step to take back; its `before` values are to be written.
    pub fn undo(&mut self) -> Option<Step> {
        let entry = self.undo.pop_back()?;
        self.redo.push(entry.step.clone());
        self.sealed = true;
        Some(entry.step)
    }

    /// The step to do again; its `after` values are to be written.
    pub fn redo(&mut self) -> Option<Step> {
        let step = self.redo.pop()?;
        self.undo.push_back(Entry {
            step: step.clone(),
            gesture: Gesture::Frame(u64::MAX),
        });
        self.sealed = true;
        Some(step)
    }

    pub fn undo_label(&self) -> Option<&'static str> {
        self.undo.back().map(|e| e.step.label())
    }

    pub fn redo_label(&self) -> Option<&'static str> {
        self.redo.last().map(Step::label)
    }

    /// Drops what concerns tracks that left the collection.
    pub fn forget(&mut self, tracks: &[i64]) {
        for entry in &mut self.undo {
            entry.step.forget(tracks);
        }
        self.undo.retain(|e| !e.step.is_empty());
        for step in &mut self.redo {
            step.forget(tracks);
        }
        self.redo.retain(|s| !s.is_empty());
    }

    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

/// The menu entry: "Undo Rename", or plain "Undo" (disabled) when empty.
pub fn menu_text(verb: &str, label: Option<&str>) -> String {
    let verb = crate::i18n::tr(verb);
    label.map_or_else(
        || verb.to_owned(),
        |label| format!("{verb} {}", crate::i18n::tr(label)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rename(track: i64, from: &str, to: &str) -> Change<Vec<Edit>> {
        Change {
            track,
            before: vec![Edit::Text(TextField::Title, from.into())],
            after: vec![Edit::Text(TextField::Title, to.into())],
        }
    }

    fn renamed(track: i64, n: u32) -> Step {
        Step::fields(None, vec![rename(track, "old", &format!("new {n}"))]).unwrap()
    }

    fn grid(track: i64, from: f64, to: f64) -> Step {
        Step::grid(vec![Change {
            track,
            before: TempoMap::constant(from, 0.1).unwrap(),
            after: TempoMap::constant(to, 0.1).unwrap(),
        }])
        .unwrap()
    }

    fn cue(start_s: f64, name: &str) -> CuePoint {
        CuePoint {
            kind: CuePoint::CUE,
            name: name.into(),
            start_s,
            len_s: 0.0,
            hotcue: Some(0),
            display_order: 0,
            repeats: -1,
            color: None,
        }
    }

    #[test]
    fn undo_gives_the_last_step_and_redo_gives_it_back() {
        let mut h = History::default();
        assert_eq!((h.undo_label(), h.redo_label()), (None, None));
        h.record(renamed(1, 1), Gesture::Frame(1));
        h.record(grid(1, 120.0, 121.0), Gesture::Frame(2));
        assert_eq!(h.undo_label(), Some("Change Tempo"));
        assert_eq!(h.undo(), Some(grid(1, 120.0, 121.0)));
        assert_eq!(h.undo_label(), Some("Rename"));
        assert_eq!(h.redo_label(), Some("Change Tempo"));
        assert_eq!(h.undo(), Some(renamed(1, 1)));
        assert_eq!(h.undo(), None);
        assert_eq!(h.redo(), Some(renamed(1, 1)));
        assert_eq!(h.redo(), Some(grid(1, 120.0, 121.0)));
        assert_eq!(h.redo(), None);
        assert_eq!(h.undo_label(), Some("Change Tempo"));
    }

    #[test]
    fn a_new_edit_clears_what_could_be_redone() {
        let mut h = History::default();
        h.record(renamed(1, 1), Gesture::Frame(1));
        h.record(renamed(1, 2), Gesture::Frame(2));
        h.undo();
        assert_eq!(h.redo_label(), Some("Rename"));
        h.record(renamed(2, 3), Gesture::Frame(3));
        assert_eq!(h.redo_label(), None);
        assert_eq!(h.redo(), None);
        assert_eq!(h.undo(), Some(renamed(2, 3)));
        assert_eq!(h.undo(), Some(renamed(1, 1)));
    }

    #[test]
    fn only_the_last_hundred_steps_are_kept() {
        let mut h = History::default();
        for n in 0..150 {
            h.record(renamed(1, n), Gesture::Frame(u64::from(n)));
        }
        let mut count = 0;
        let mut last = None;
        while let Some(step) = h.undo() {
            count += 1;
            last = Some(step);
        }
        assert_eq!(count, MAX_STEPS);
        assert_eq!(last, Some(renamed(1, 50)), "the oldest went first");
    }

    #[test]
    fn an_edit_of_several_tracks_is_one_step() {
        let step = Step::fields(None, vec![rename(1, "a", "x"), rename(2, "b", "x")]).unwrap();
        let mut h = History::default();
        h.record(step.clone(), Gesture::Frame(1));
        let undone = h.undo().unwrap();
        assert_eq!(undone.tracks(), [1, 2]);
        let Step::Fields { changes, .. } = &undone else {
            panic!("an attribute step");
        };
        let before: Vec<&Vec<Edit>> = changes.iter().map(|c| c.value(Direction::Undo)).collect();
        assert_eq!(
            before,
            [
                &vec![Edit::Text(TextField::Title, "a".into())],
                &vec![Edit::Text(TextField::Title, "b".into())]
            ]
        );
        assert_eq!(h.undo(), None, "one step for both tracks");
    }

    #[test]
    fn edits_that_change_nothing_make_no_step() {
        assert_eq!(Step::fields(None, vec![rename(1, "a", "a")]), None);
        assert_eq!(Step::grid(Vec::new()), None);
        let same = Step::fields(None, vec![rename(1, "a", "a"), rename(2, "a", "b")]).unwrap();
        assert_eq!(same.tracks(), [2], "the unchanged track is left out");
    }

    #[test]
    fn a_drag_or_a_turn_is_one_step() {
        let mut h = History::default();
        h.record(grid(1, 120.0, 121.0), Gesture::Press(4));
        h.record(grid(1, 121.0, 122.0), Gesture::Press(4));
        h.record(grid(1, 122.0, 123.0), Gesture::Press(4));
        assert_eq!(h.undo(), Some(grid(1, 120.0, 123.0)));

        let mut h = History::default();
        h.record(grid(1, 120.0, 121.0), Gesture::Turn(10.0));
        h.record(grid(1, 121.0, 122.0), Gesture::Turn(10.5));
        h.record(grid(1, 122.0, 123.0), Gesture::Turn(13.0));
        assert_eq!(h.undo(), Some(grid(1, 122.0, 123.0)), "a later turn");
        assert_eq!(h.undo(), Some(grid(1, 120.0, 122.0)));

        let mut h = History::default();
        h.record(grid(1, 120.0, 121.0), Gesture::Press(4));
        h.record(grid(1, 121.0, 122.0), Gesture::Press(5));
        h.record(grid(2, 121.0, 122.0), Gesture::Press(5));
        h.record(renamed(2, 1), Gesture::Press(5));
        h.record(renamed(2, 2), Gesture::Press(5));
        let mut count = 0;
        while h.undo().is_some() {
            count += 1;
        }
        assert_eq!(count, 5, "other presses, tracks and renames stay apart");
    }

    #[test]
    fn a_drag_back_to_where_it_started_leaves_no_step() {
        let mut h = History::default();
        h.record(grid(1, 120.0, 121.0), Gesture::Press(1));
        h.record(grid(1, 121.0, 120.0), Gesture::Press(1));
        assert_eq!(h.undo(), None);
    }

    #[test]
    fn after_an_undo_the_next_edit_is_a_step_of_its_own() {
        let mut h = History::default();
        h.record(grid(1, 120.0, 121.0), Gesture::Frame(1));
        h.record(grid(1, 121.0, 122.0), Gesture::Frame(2));
        h.undo();
        h.record(grid(1, 121.0, 125.0), Gesture::Frame(1));
        assert_eq!(h.undo(), Some(grid(1, 121.0, 125.0)));
        assert_eq!(h.undo(), Some(grid(1, 120.0, 121.0)));
    }

    #[test]
    fn steps_of_removed_tracks_go() {
        let mut h = History::default();
        h.record(renamed(1, 1), Gesture::Frame(1));
        h.record(
            Step::fields(None, vec![rename(1, "a", "b"), rename(2, "a", "b")]).unwrap(),
            Gesture::Frame(2),
        );
        h.record(renamed(2, 3), Gesture::Frame(3));
        h.undo();
        h.forget(&[2]);
        assert_eq!(h.redo(), None);
        assert_eq!(h.undo().map(|s| s.tracks()), Some(vec![1]));
        assert_eq!(h.undo().map(|s| s.tracks()), Some(vec![1]));
        assert_eq!(h.undo(), None);
        h.record(renamed(1, 1), Gesture::Frame(1));
        h.clear();
        assert_eq!(h.undo_label(), None);
    }

    #[test]
    fn labels_say_what_the_step_did() {
        let edits = |after: Vec<Edit>| {
            Step::fields(
                None,
                vec![Change {
                    track: 1,
                    before: Vec::new(),
                    after,
                }],
            )
            .unwrap()
            .label()
        };
        assert_eq!(
            edits(vec![Edit::Text(TextField::Title, "x".into())]),
            "Rename"
        );
        assert_eq!(
            edits(vec![Edit::Text(TextField::Artist, "x".into())]),
            "Edit Tags"
        );
        assert_eq!(edits(vec![Edit::Rating(51)]), "Rate");
        assert_eq!(edits(vec![Edit::Color(2)]), "Set Colour");
        assert_eq!(
            edits(vec![
                Edit::Text(TextField::Title, "x".into()),
                Edit::Rating(51)
            ]),
            "Edit Tags"
        );
        let named = Step::fields(Some("Fill Tags"), vec![rename(1, "a", "b")]).unwrap();
        assert_eq!(named.label(), "Fill Tags");

        let cues = |before: Vec<CuePoint>, after: Vec<CuePoint>| {
            Step::cues(vec![Change {
                track: 1,
                before,
                after,
            }])
            .unwrap()
            .label()
        };
        assert_eq!(cues(vec![], vec![cue(1.0, "")]), "Add Cue");
        assert_eq!(cues(vec![cue(1.0, "")], vec![]), "Delete Cue");
        assert_eq!(cues(vec![cue(1.0, "")], vec![cue(2.0, "")]), "Move Cue");
        assert_eq!(
            cues(vec![cue(1.0, "")], vec![cue(1.0, "Drop")]),
            "Rename Cue"
        );
        let looped = CuePoint {
            kind: CuePoint::LOOP,
            len_s: 4.0,
            ..cue(1.0, "")
        };
        assert_eq!(cues(vec![cue(1.0, "")], vec![looped]), "Change Cue Type");
        let coloured = CuePoint {
            color: Some("#ff0000".into()),
            ..cue(1.0, "")
        };
        assert_eq!(
            cues(vec![cue(1.0, "")], vec![coloured]),
            "Change Cue Colour"
        );
        let on_pad = CuePoint {
            hotcue: Some(2),
            ..cue(1.0, "")
        };
        assert_eq!(cues(vec![cue(1.0, "")], vec![on_pad]), "Change Pad");

        let moved = Step::grid(vec![Change {
            track: 1,
            before: TempoMap::constant(120.0, 0.1).unwrap(),
            after: TempoMap::constant(120.0, 0.2).unwrap(),
        }])
        .unwrap();
        assert_eq!(moved.label(), "Move Grid");
        assert_eq!(grid(1, 120.0, 60.0).label(), "Change Tempo");
        let plain = TempoMap::constant(120.0, 0.1).unwrap();
        let helped = plain
            .clone()
            .with_helpers(vec![fades_formats::tempo::Helper {
                time_s: 4.0,
                kind: fades_formats::tempo::HelperKind::Downbeat,
            }]);
        let helper = Step::grid(vec![Change {
            track: 1,
            before: plain,
            after: helped,
        }])
        .unwrap();
        assert_eq!(helper.label(), "Change Helpers");
    }

    #[test]
    fn the_menu_names_the_step_or_stays_plain() {
        assert_eq!(menu_text("Undo", Some("Rename")), "Undo Rename");
        assert_eq!(menu_text("Redo", Some("Delete Cue")), "Redo Delete Cue");
        assert_eq!(menu_text("Undo", None), "Undo");
    }
}

//! Features the user can switch off. A feature switched off leaves the
//! main window and Preferences, and the controller actions mapped to it do
//! nothing; its settings and mappings are kept, so switching it back on
//! restores everything.

use fades_control::{Action, SampleSlotPart};
use serde::{Deserialize, Deserializer, Serialize};

use crate::browser::TreeNode;
use crate::prefs::Section;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Feature {
    SampleDecks,
    DrumMachine,
    LoopRecorder,
    MixRecorder,
    Stems,
    ExternalSync,
    ControllerScreens,
    /// The key of what plays, followed live, in the app's bar.
    LiveKey,
    /// Decks played from a timecode record on a turntable.
    Timecode,
    /// SET: the set's moves recorded, to play back on the decks.
    SetRecorder,
}

impl Feature {
    pub const ALL: [Self; 10] = [
        Self::SampleDecks,
        Self::DrumMachine,
        Self::LoopRecorder,
        Self::MixRecorder,
        Self::Stems,
        Self::ExternalSync,
        Self::ControllerScreens,
        Self::LiveKey,
        Self::Timecode,
        Self::SetRecorder,
    ];

    /// Whether this build has the feature at all: a phone's or tablet's has
    /// no sample decks, loop recorder, drum machine or live key readout,
    /// whatever was saved.
    pub fn built_in(self) -> bool {
        !(cfg!(target_os = "ios")
            && matches!(
                self,
                Self::SampleDecks | Self::DrumMachine | Self::LoopRecorder | Self::LiveKey
            ))
            && (self != Self::Timecode || fades_engine::TIMECODE)
    }

    /// Whether the General page offers its switch; the others are always on
    /// (controller screens, the mix and set recorders), whatever was saved.
    pub fn switchable(self) -> bool {
        !matches!(
            self,
            Self::ControllerScreens | Self::MixRecorder | Self::SetRecorder
        )
    }

    /// The feature's name, as its switch shows it (through `tr`).
    pub fn label(self) -> &'static str {
        match self {
            Self::SampleDecks => "Sample Decks",
            Self::DrumMachine => "Drum Machine",
            Self::LoopRecorder => "Loop Recorder",
            Self::MixRecorder => "Mix Recorder",
            Self::Stems => "Stems",
            Self::ExternalSync => "External Sync (MIDI Clock, Link)",
            Self::ControllerScreens => "Controller Screens",
            Self::LiveKey => "Live Key of the Main Output",
            Self::Timecode => "DVS",
            Self::SetRecorder => "Set Recorder",
        }
    }

    /// More words Preferences' search finds the feature by, and its
    /// settings (the timecode rows add theirs to these).
    pub fn keywords(self) -> &'static str {
        match self {
            Self::Timecode => {
                "DVS timecode control for turntables and records digital vinyl turntable timecode record needle scope phono polarity rpm \
                 absolute relative internal input"
            }
            _ => "",
        }
    }

    /// Where the feature is set up, for its switch on the General page.
    pub fn hint(self) -> Option<&'static str> {
        match self {
            Self::Timecode => Some(
                "A deck turns DVS from its right-click menu (Deck type: DVS). \
                 Its settings are under the deck's DVS button and on the DVS page.",
            ),
            _ => None,
        }
    }

    /// The Preferences pages that belong to this feature alone.
    fn pages(self) -> &'static [Section] {
        match self {
            Self::SampleDecks => &[Section::SampleDecks],
            Self::DrumMachine => &[Section::DrumMachine],
            Self::LoopRecorder => &[Section::LoopRecorder],
            Self::MixRecorder => &[Section::MixRecorder],
            Self::ExternalSync => &[Section::ExternalSync],
            Self::Timecode => &[Section::Dvs],
            Self::Stems | Self::ControllerScreens | Self::LiveKey | Self::SetRecorder => &[],
        }
    }

    /// The feature a controller action belongs to, if it belongs to one.
    fn of(action: &Action) -> Option<Self> {
        Some(match action {
            Action::SampleSlot { .. }
            | Action::SampleDeck { .. }
            | Action::SampleCell { .. }
            | Action::SampleCellStopLoad { .. }
            | Action::DeckType { .. } => Self::SampleDecks,
            Action::PatternStep { .. }
            | Action::PatternReset { .. }
            | Action::PatternClear { .. }
            | Action::PatternRoll { .. }
            | Action::PatternKit { .. } => Self::DrumMachine,
            Action::LoopRecorder { .. } => Self::LoopRecorder,
            Action::RecordStop
            | Action::RecordCut
            | Action::RecordGain
            | Action::LoadLastRecording { .. } => Self::MixRecorder,
            Action::Stem { .. } | Action::StemKnobs { .. } => Self::Stems,
            Action::ClockSend
            | Action::ClockResync
            | Action::ClockExternal
            | Action::ClockLink
            | Action::LinkDownbeat => Self::ExternalSync,
            Action::TimecodeOn { .. } | Action::TimecodeMode { .. } => Self::Timecode,
            _ => return None,
        })
    }
}

/// Where a deck's loop can go, by the features that are on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DeckLoop {
    pub to_cell: bool,
    pub to_loops: bool,
}

impl DeckLoop {
    /// What the loop's handle says it does; nothing with nowhere to go.
    pub fn hint(self) -> Option<&'static str> {
        match (self.to_cell, self.to_loops) {
            (true, true) => {
                Some("Drag the loop onto a sample deck cell or onto Loops; right-click to save it")
            }
            (true, false) => Some("Drag the loop onto a sample deck cell"),
            (false, true) => Some("Drag the loop onto Loops; right-click to save it"),
            (false, false) => None,
        }
    }
}

/// Which features are on. Stored as the list of those switched off. A
/// settings file without it, or written before a feature existed, has every
/// feature on; a name this version does not know is skipped.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct Features {
    off: Vec<Feature>,
}

impl<'de> Deserialize<'de> for Features {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let names = Vec::<serde_json::Value>::deserialize(d)?;
        let off = names
            .into_iter()
            .filter_map(|n| serde_json::from_value::<Feature>(n).ok())
            .collect();
        Ok(Self { off })
    }
}

impl Features {
    pub fn on(&self, feature: Feature) -> bool {
        feature.built_in() && (!feature.switchable() || !self.off.contains(&feature))
    }

    /// A copy with `feature` switched on or off.
    #[must_use]
    pub fn with(&self, feature: Feature, on: bool) -> Self {
        let mut off: Vec<Feature> = self.off.iter().copied().filter(|&f| f != feature).collect();
        if !on {
            off.push(feature);
        }
        off.sort_by_key(|f| Feature::ALL.iter().position(|a| a == f));
        Self { off }
    }

    /// Whether Preferences shows `section`.
    pub fn shows(&self, section: Section) -> bool {
        Feature::ALL
            .iter()
            .all(|&f| self.on(f) || !f.pages().contains(&section))
    }

    /// The browser tree's hidden nodes: the user's, and those of switched-off
    /// features.
    pub fn tree_nodes(&self, hidden: &[TreeNode]) -> Vec<TreeNode> {
        let mut nodes = hidden.to_vec();
        for (feature, node) in [
            (Feature::SampleDecks, TreeNode::SampleSets),
            (Feature::LoopRecorder, TreeNode::Loops),
            (Feature::MixRecorder, TreeNode::Recordings),
        ] {
            if !self.on(feature) && !nodes.contains(&node) {
                nodes.push(node);
            }
        }
        nodes
    }

    /// What a deck's loop can be taken to: a sample deck's cell, and the
    /// Loops list.
    pub fn deck_loop(&self) -> DeckLoop {
        DeckLoop {
            to_cell: self.on(Feature::SampleDecks),
            to_loops: self.on(Feature::LoopRecorder),
        }
    }

    /// Whether a controller action does anything.
    pub fn allows(&self, action: &Action) -> bool {
        let from_loop_recorder = matches!(
            action,
            Action::SampleSlot {
                part: SampleSlotPart::CaptureLoopRecorder,
                ..
            }
        );
        Feature::of(action).is_none_or(|f| self.on(f))
            && (!from_loop_recorder || self.on(Feature::LoopRecorder))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_mix_recorder_stays_on_whatever_was_saved() {
        let saved: super::Features = serde_json::from_str(r#"["MixRecorder"]"#).unwrap();
        assert!(saved.on(super::Feature::MixRecorder));
        assert!(saved.shows(Section::MixRecorder));
        assert!(!super::Feature::MixRecorder.switchable());
    }

    #[test]
    fn the_set_recorder_is_on_whatever_was_saved() {
        // Earlier settings files name it when it had been switched on.
        for saved in ["[]", r#"["SetRecorder"]"#, r#"["SetRecorder","Stems"]"#] {
            let saved: super::Features = serde_json::from_str(saved).unwrap();
            assert!(saved.on(super::Feature::SetRecorder));
            assert!(!saved.tree_nodes(&[]).contains(&TreeNode::Sets));
            assert_eq!(saved.tree_nodes(&[TreeNode::Sets]), [TreeNode::Sets]);
        }
        assert!(!super::Feature::SetRecorder.switchable());
    }

    #[test]
    fn controller_screens_stay_on_whatever_was_saved() {
        let off = super::Features::default().with(super::Feature::ControllerScreens, false);
        assert!(off.on(super::Feature::ControllerScreens));
        assert!(!super::Feature::ControllerScreens.switchable());
    }

    use super::*;

    #[test]
    fn every_feature_is_on_by_default_and_in_an_old_settings_file() {
        let f = Features::default();
        assert!(Feature::ALL.iter().all(|&x| f.on(x)));
        let read: Features = serde_json::from_str("[]").unwrap();
        assert_eq!(read, f);
        let later: Features =
            serde_json::from_str(r#"["Stems", "Holograms", "Teleport"]"#).unwrap();
        assert_eq!(
            later,
            f.with(Feature::Stems, false),
            "an unknown name is skipped"
        );
    }

    #[test]
    fn switching_returns_a_copy_and_round_trips() {
        let f = Features::default();
        let off = f
            .with(Feature::Stems, false)
            .with(Feature::LoopRecorder, false);
        assert!(f.on(Feature::Stems), "the original is unchanged");
        assert!(!off.on(Feature::Stems) && !off.on(Feature::LoopRecorder));
        assert_eq!(off.with(Feature::Stems, false), off, "switching off twice");
        let text = serde_json::to_string(&off).unwrap();
        assert_eq!(text, r#"["LoopRecorder","Stems"]"#);
        assert_eq!(serde_json::from_str::<Features>(&text).unwrap(), off);
        assert_eq!(
            off.with(Feature::Stems, true)
                .with(Feature::LoopRecorder, true),
            f
        );
    }

    #[test]
    fn a_saved_list_with_the_former_beat_grid_switch_still_loads() {
        let f: Features = serde_json::from_str(r#"["BeatGrids","Stems"]"#).unwrap();
        assert_eq!(f, Features::default().with(Feature::Stems, false));
    }

    #[test]
    fn a_saved_list_with_the_removed_streaming_feature_still_loads() {
        let f: Features = serde_json::from_str(r#"["Broadcasting","Stems"]"#).unwrap();
        assert_eq!(f, Features::default().with(Feature::Stems, false));
    }

    #[test]
    fn a_switched_off_feature_hides_its_pages_only() {
        let f = Features::default().with(Feature::LoopRecorder, false);
        assert!(!f.shows(Section::LoopRecorder));
        assert!(f.shows(Section::MixRecorder));
        assert!(f.shows(Section::AudioSetup));
    }

    #[test]
    fn switched_off_features_hide_their_tree_nodes() {
        let f = Features::default();
        assert_eq!(f.tree_nodes(&[TreeNode::Music]), [TreeNode::Music]);
        let off = f.with(Feature::SampleDecks, false);
        assert_eq!(
            off.tree_nodes(&[TreeNode::SampleSets]),
            [TreeNode::SampleSets],
            "no duplicate"
        );
        assert_eq!(off.tree_nodes(&[]), [TreeNode::SampleSets]);
    }

    #[test]
    fn loops_leave_the_tree_with_the_loop_recorder() {
        let on = Features::default();
        assert!(!on.tree_nodes(&[]).contains(&TreeNode::Loops));
        let off = on.with(Feature::LoopRecorder, false);
        assert_eq!(off.tree_nodes(&[]), [TreeNode::Loops]);
    }

    #[test]
    fn a_decks_loop_goes_where_the_features_on_take_it() {
        let f = Features::default();
        let hints = [(true, true), (true, false), (false, true), (false, false)].map(
            |(samples, recorder)| {
                let f = f
                    .with(Feature::SampleDecks, samples)
                    .with(Feature::LoopRecorder, recorder);
                let goes = f.deck_loop();
                assert_eq!((goes.to_cell, goes.to_loops), (samples, recorder));
                let hint = goes.hint().unwrap_or_default();
                (hint.contains("sample deck"), hint.contains("save"))
            },
        );
        assert_eq!(
            hints,
            [(true, true), (true, false), (false, true), (false, false)]
        );
    }

    #[test]
    fn the_sample_loop_and_pattern_actions_follow_their_features() {
        let slot = |part| Action::SampleSlot {
            deck: 0,
            slot: 0,
            part,
        };
        let from_recorder = slot(SampleSlotPart::CaptureLoopRecorder);
        let load = slot(SampleSlotPart::LoadFromList);
        let recorder = Action::LoopRecorder {
            part: fades_control::LoopRecorderPart::Record,
        };
        let pattern = Action::PatternKit { unit: 0 };
        let deck_type = Action::DeckType { deck: 0 };
        let all = [from_recorder, load, recorder, pattern, deck_type];
        let allowed = |f: &Features| all.map(|a| f.allows(&a));
        let f = Features::default();
        assert_eq!(allowed(&f), [true; 5]);
        assert_eq!(
            allowed(&f.with(Feature::LoopRecorder, false)),
            [false, true, false, true, true]
        );
        assert_eq!(
            allowed(&f.with(Feature::SampleDecks, false)),
            [false, false, true, true, false]
        );
        assert_eq!(
            allowed(&f.with(Feature::DrumMachine, false)),
            [true, true, true, false, true]
        );
    }

    #[test]
    fn a_switched_off_feature_ignores_its_actions() {
        let f = Features::default().with(Feature::DrumMachine, false);
        assert!(!f.allows(&Action::PatternReset { unit: 0 }));
        assert!(f.allows(&Action::RecordStop));
        assert!(f.allows(&Action::PlayPause { deck: 0 }));
        let f = f.with(Feature::MixRecorder, false);
        assert!(f.allows(&Action::RecordStop), "the recorder is always on");
        let f = f.with(Feature::Timecode, false);
        assert!(!f.allows(&Action::TimecodeMode { deck: 0 }));
        assert!(
            !f.allows(&Action::TimecodeOn { deck: 0 }),
            "no DVS deck while the feature is off"
        );
    }
}

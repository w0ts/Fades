//! Features the user can switch off. A feature switched off leaves the main
//! window and Preferences, and the controller actions mapped to it do
//! nothing; its settings and mappings are kept, so switching it back on
//! restores everything.

use fades_control::Action;
use serde::{Deserialize, Deserializer, Serialize};

use crate::browser::TreeNode;
use crate::prefs::Section;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Feature {
    SampleDecks,
    DrumMachine,
    LoopRecorder,
    MixRecorder,
    Broadcasting,
    Stems,
    ExternalSync,
    ControllerScreens,
    /// The key of what plays, followed live, in the app's bar.
    LiveKey,
}

impl Feature {
    pub const ALL: [Self; 9] = [
        Self::SampleDecks,
        Self::DrumMachine,
        Self::LoopRecorder,
        Self::MixRecorder,
        Self::Broadcasting,
        Self::Stems,
        Self::ExternalSync,
        Self::ControllerScreens,
        Self::LiveKey,
    ];

    /// Whether the Features page offers it; the others are always on
    /// (controller screens), whatever was saved.
    pub fn switchable(self) -> bool {
        self != Self::ControllerScreens
    }

    /// The feature's name, as the Features page shows it (through `tr`).
    pub fn label(self) -> &'static str {
        match self {
            Self::SampleDecks => "Sample Decks",
            Self::DrumMachine => "Drum Machine",
            Self::LoopRecorder => "Loop Recorder",
            Self::MixRecorder => "Mix Recorder",
            Self::Broadcasting => "Streaming and Broadcasting",
            Self::Stems => "Stems",
            Self::ExternalSync => "External Sync (MIDI Clock, Link)",
            Self::ControllerScreens => "Controller Screens",
            Self::LiveKey => "Live Key of the Main Output",
        }
    }

    /// The Preferences pages that belong to this feature alone.
    fn pages(self) -> &'static [Section] {
        match self {
            Self::SampleDecks => &[Section::SampleDecks],
            Self::DrumMachine => &[Section::DrumMachine],
            Self::LoopRecorder => &[Section::LoopRecorder],
            Self::MixRecorder => &[Section::MixRecorder],
            Self::Broadcasting => &[Section::Streaming, Section::Broadcasting],
            Self::ExternalSync => &[Section::ExternalSync],
            Self::Stems | Self::ControllerScreens | Self::LiveKey => &[],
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
            Action::Stem { .. } => Self::Stems,
            Action::ClockSend
            | Action::ClockResync
            | Action::ClockExternal
            | Action::ClockLink
            | Action::LinkDownbeat => Self::ExternalSync,
            _ => return None,
        })
    }
}

/// Which features are on. Stored as the list of those switched off, so a
/// settings file without it, or written before a feature existed, has
/// everything on; a name this version does not know is skipped.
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
        !feature.switchable() || !self.off.contains(&feature)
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
            (Feature::MixRecorder, TreeNode::Recordings),
        ] {
            if !self.on(feature) && !nodes.contains(&node) {
                nodes.push(node);
            }
        }
        nodes
    }

    /// Whether a controller action does anything.
    pub fn allows(&self, action: &Action) -> bool {
        Feature::of(action).is_none_or(|f| self.on(f))
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn controller_screens_stay_on_whatever_was_saved() {
        let off = super::Features::default().with(super::Feature::ControllerScreens, false);
        assert!(off.on(super::Feature::ControllerScreens));
        assert!(!super::Feature::ControllerScreens.switchable());
    }

    use super::*;

    #[test]
    fn everything_is_on_by_default_and_in_an_old_settings_file() {
        let f = Features::default();
        assert!(Feature::ALL.iter().all(|&x| f.on(x)));
        let read: Features = serde_json::from_str("[]").unwrap();
        assert_eq!(read, f);
        let later: Features =
            serde_json::from_str(r#"["Stems", "Holograms", "Timecode"]"#).unwrap();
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
    fn a_switched_off_feature_hides_its_pages_only() {
        let f = Features::default().with(Feature::Broadcasting, false);
        assert!(!f.shows(Section::Streaming));
        assert!(!f.shows(Section::Broadcasting));
        assert!(f.shows(Section::MixRecorder));
        assert!(f.shows(Section::AudioSetup));
    }

    #[test]
    fn switched_off_features_hide_their_tree_nodes() {
        let f = Features::default();
        assert_eq!(f.tree_nodes(&[TreeNode::Music]), [TreeNode::Music]);
        let off = f.with(Feature::MixRecorder, false);
        assert_eq!(
            off.tree_nodes(&[TreeNode::Recordings]),
            [TreeNode::Recordings],
            "no duplicate"
        );
        assert_eq!(off.tree_nodes(&[]), [TreeNode::Recordings]);
    }

    #[test]
    fn a_switched_off_feature_ignores_its_actions() {
        let f = Features::default().with(Feature::DrumMachine, false);
        assert!(!f.allows(&Action::PatternReset { unit: 0 }));
        assert!(f.allows(&Action::RecordStop));
        assert!(f.allows(&Action::PlayPause { deck: 0 }));
        let f = f.with(Feature::MixRecorder, false);
        assert!(!f.allows(&Action::RecordStop));
    }
}

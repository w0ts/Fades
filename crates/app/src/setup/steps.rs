//! Which steps the setup shows to whom, and what the settings remember of
//! it. Pure.

use std::collections::BTreeSet;

use serde::{Deserialize, Deserializer, Serialize};

/// The setup's version: higher when a step is added, so that a person who
/// went through an earlier one is shown the new step alone.
pub(crate) const VERSION: u32 = 1;

/// One question of the setup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Step {
    /// Where Fades keeps its files.
    Root,
    /// The models to download.
    Models,
    /// The performance test.
    Test,
}

impl Step {
    pub const ALL: [Self; 3] = [Self::Root, Self::Models, Self::Test];

    /// The setup's version this step came with.
    const fn since(self) -> u32 {
        match self {
            Self::Root | Self::Models | Self::Test => 1,
        }
    }
}

/// What the settings keep of the setup.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SetupState {
    /// The version gone through (0: never).
    pub seen: u32,
    /// The steps answered; a skipped one is not in it. A step a later
    /// version wrote is passed over.
    #[serde(deserialize_with = "known_steps")]
    pub done: BTreeSet<Step>,
}

fn known_steps<'de, D: Deserializer<'de>>(d: D) -> Result<BTreeSet<Step>, D::Error> {
    let read = Vec::<serde_json::Value>::deserialize(d)?;
    Ok(read
        .into_iter()
        .filter_map(|v| serde_json::from_value(v).ok())
        .collect())
}

/// Who the setup opens for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Who {
    /// Fades' first start on this device.
    New,
    /// Fades was used here before: what there is already.
    Existing { models: bool, tested: bool },
    /// "Run setup again".
    Again,
}

/// The steps to show, in order; none when there is nothing new for `who`.
pub(crate) fn steps(who: Who, seen: u32) -> Vec<Step> {
    let wanted = |step: &Step| match who {
        Who::Again => true,
        Who::New => step.since() > seen,
        Who::Existing { models, tested } => {
            let there = match step {
                Step::Root => false,
                Step::Models => models,
                Step::Test => tested,
            };
            step.since() > seen && !there
        }
    };
    Step::ALL.into_iter().filter(wanted).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_user_sees_every_step_once() {
        assert_eq!(steps(Who::New, 0), Step::ALL);
        assert_eq!(steps(Who::New, VERSION), []);
    }

    #[test]
    fn an_existing_user_sees_only_what_is_new() {
        let existing = |models, tested| steps(Who::Existing { models, tested }, 0);
        assert_eq!(existing(true, true), [Step::Root]);
        assert_eq!(existing(true, false), [Step::Root, Step::Test]);
        assert_eq!(existing(false, true), [Step::Root, Step::Models]);
        assert_eq!(existing(false, false), Step::ALL);
        let who = Who::Existing {
            models: false,
            tested: false,
        };
        assert_eq!(steps(who, VERSION), [], "once");
    }

    #[test]
    fn run_again_shows_everything() {
        assert_eq!(steps(Who::Again, VERSION), Step::ALL);
    }

    #[test]
    fn the_version_covers_every_step() {
        let newest = Step::ALL.into_iter().map(Step::since).max();
        assert_eq!(newest, Some(VERSION));
    }

    #[test]
    fn a_step_of_a_later_version_is_passed_over() {
        let text = r#"{"seen":3,"done":["Root","Lights",7,"Test"]}"#;
        let state: SetupState = serde_json::from_str(text).expect("read");
        assert_eq!(state.seen, 3);
        assert_eq!(state.done, BTreeSet::from([Step::Root, Step::Test]));
    }
}

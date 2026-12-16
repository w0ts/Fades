//! What an answer to the one question about received music changes: the
//! collection someone else's music goes into. Nothing is asked about the
//! own devices' music. Pure: the popup asks, this decides.

use super::sweep::Need;
use crate::collections::Collections;
use crate::sync_host::settings::SyncSettings;

/// The person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    /// A collection here.
    Collection(String),
}

/// The settings after `answer` to `need`; `None` when the answer names a
/// collection that is gone.
pub(crate) fn answered(
    collections: &Collections,
    sync: &SyncSettings,
    need: &Need,
    answer: &Answer,
) -> Option<SyncSettings> {
    match (need, answer) {
        (Need::Person { id, .. }, Answer::Collection(ours)) => {
            collections.index_of(ours)?;
            Some(sync.with_guest_collection(id, ours))
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn a_persons_music_goes_into_the_picked_collection_while_it_exists() {
        let c = Collections::from_folders(vec![PathBuf::from("/m")]);
        let need = Need::Person {
            id: "SAM".to_owned(),
            name: "Sam".to_owned(),
        };
        let ours = c.list()[0].name.clone();
        assert!(
            answered(
                &c,
                &SyncSettings::default(),
                &need,
                &Answer::Collection(ours)
            )
            .is_some()
        );
        assert!(
            answered(
                &c,
                &SyncSettings::default(),
                &need,
                &Answer::Collection("Gone".to_owned())
            )
            .is_none()
        );
    }
}

//! What an answer to a question about received music changes: the
//! collections (a folder marked for receiving, a new collection) and the
//! Fades Sync settings (a pairing, a person's collection, a rename
//! followed). Pure: the popups ask, this decides.

use std::path::PathBuf;

use super::sweep::Need;
use crate::collections::Collections;
use crate::sync_host::settings::SyncSettings;

/// The person's answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Answer {
    /// The folder a collection receives into.
    Folder(PathBuf),
    /// A collection here.
    Collection(String),
    /// A new collection here, with this name (an existing one of that name
    /// is taken as it is).
    NewCollection(String),
    /// The other device renamed its collection: rename the paired one here
    /// too.
    RenameHere,
    /// The same, keeping the name here.
    KeepName,
}

/// The collections and settings after `answer` to `need`; `None` when the
/// answer does not fit the question (or names what is gone).
pub(crate) fn answered(
    collections: &Collections,
    sync: &SyncSettings,
    need: &Need,
    answer: &Answer,
) -> Option<(Collections, SyncSettings)> {
    match (need, answer) {
        (
            Need::Destination {
                collection: name, ..
            },
            Answer::Folder(folder),
        ) => {
            let index = collections.index_of(name)?;
            Some((
                collections.with_receive(index, Some(folder.clone()))?,
                sync.clone(),
            ))
        }
        (Need::Pairing { device, theirs, .. }, Answer::Collection(ours)) => {
            collections.index_of(ours)?;
            Some((collections.clone(), sync.with_paired(device, theirs, ours)))
        }
        (Need::Pairing { device, theirs, .. }, Answer::NewCollection(name)) => {
            let next = match collections.index_of(name) {
                Some(_) => collections.clone(),
                None => collections.created(name).ok()?,
            };
            let ours = next.list()[next.index_of(name)?].name.clone();
            Some((next, sync.with_paired(device, theirs, &ours)))
        }
        (Need::Person { id, .. }, Answer::Collection(ours)) => {
            collections.index_of(ours)?;
            Some((collections.clone(), sync.with_guest_collection(id, ours)))
        }
        (
            Need::Rename {
                device, old, new, ..
            },
            Answer::RenameHere,
        ) => {
            let ours = sync.paired_with(device, old)?;
            let index = collections.index_of(&ours)?;
            let followed = sync.with_pair_renamed(device, old, new);
            // A name taken here: the pairing follows, the name stays.
            Some(match collections.renamed(index, new) {
                Ok(next) => (next, followed.with_collection_renamed(&ours, new)),
                Err(_) => (collections.clone(), followed),
            })
        }
        (
            Need::Rename {
                device, old, new, ..
            },
            Answer::KeepName,
        ) => Some((
            collections.clone(),
            sync.with_pair_renamed(device, old, new),
        )),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_host::settings::SyncDevice;

    fn sync() -> SyncSettings {
        SyncSettings {
            devices: vec![SyncDevice {
                id: "MAC".to_owned(),
                ..SyncDevice::default()
            }],
            ..SyncSettings::default()
        }
    }

    fn two() -> Collections {
        Collections::from_folders(vec![PathBuf::from("/m/a"), PathBuf::from("/m/b")])
    }

    #[test]
    fn a_folder_answer_marks_the_collection() {
        let name = two().list()[0].name.clone();
        let need = Need::Destination {
            collection: name.clone(),
            own: true,
        };
        let folder = PathBuf::from("/m/b/Synced");
        let (next, _) =
            answered(&two(), &sync(), &need, &Answer::Folder(folder.clone())).expect("fits");
        assert_eq!(next.list()[0].receive.as_ref(), Some(&folder));
        assert!(
            answered(&two(), &sync(), &need, &Answer::KeepName).is_none(),
            "an answer to another question changes nothing"
        );
    }

    #[test]
    fn a_pairing_answer_pairs_with_a_collection_here_or_a_new_one() {
        let need = Need::Pairing {
            device: "MAC".to_owned(),
            name: "Mac".to_owned(),
            theirs: "Techno".to_owned(),
        };
        let ours = two().list()[0].name.clone();
        let (_, s) =
            answered(&two(), &sync(), &need, &Answer::Collection(ours.clone())).expect("fits");
        assert_eq!(s.paired_with("MAC", "techno"), Some(ours));
        let (c, s) = answered(
            &two(),
            &sync(),
            &need,
            &Answer::NewCollection("Techno".to_owned()),
        )
        .expect("fits");
        assert!(c.index_of("Techno").is_some());
        assert_eq!(s.paired_with("MAC", "Techno").as_deref(), Some("Techno"));
        assert!(
            answered(
                &two(),
                &sync(),
                &need,
                &Answer::Collection("Gone".to_owned())
            )
            .is_none()
        );
    }

    #[test]
    fn a_rename_is_followed_here_or_only_by_the_pairing() {
        let ours = two().list()[0].name.clone();
        let paired = sync().with_paired("MAC", "Techno", &ours);
        let need = Need::Rename {
            device: "MAC".to_owned(),
            name: "Mac".to_owned(),
            old: "Techno".to_owned(),
            new: "Techno 2024".to_owned(),
        };
        let (c, s) = answered(&two(), &paired, &need, &Answer::RenameHere).expect("fits");
        assert!(c.index_of("Techno 2024").is_some());
        assert_eq!(
            s.paired_with("MAC", "Techno 2024").as_deref(),
            Some("Techno 2024")
        );
        assert_eq!(s.paired_with("MAC", "Techno"), None);
        let (c, s) = answered(&two(), &paired, &need, &Answer::KeepName).expect("fits");
        assert_eq!(c, two());
        assert_eq!(s.paired_with("MAC", "Techno 2024"), Some(ours));
    }
}

//! Guest drives: any external drive or removable media mounted (a USB key,
//! an external SSD or disk, an SD card; never a partition of the
//! computer's own disk, a disk image or a network share, see
//! `drive_watch::DriveKind`) that is not one the collection or the music
//! folders live on shows its music in the browser as a guest library. It is read where it is, played without joining the collection,
//! and nothing of it stays once it is unplugged (only the history notes
//! what was played). The rules, without drawing or threads.

pub mod files;
pub mod loader;
pub mod next_pool;
#[cfg(test)]
mod real_key;
pub mod same_song;
pub mod stems;

use std::collections::BTreeSet;

/// A drive that opens as a guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Where it is mounted.
    pub root: String,
    /// Its volume name, as the user sees it.
    pub name: String,
}

/// The volume name of the drive mounted at `root`: its folder's name, or
/// the letter (`E:`) for a drive letter.
pub fn volume_name(root: &str) -> String {
    let trimmed = root.trim_end_matches(['/', '\\']);
    trimmed
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())
        .unwrap_or(trimmed)
        .to_owned()
}

/// The drives that open as guests: every drive mounted (`mounted`, the
/// system's own and those not external already left out) but the drives the collection and the
/// music folders live on (`own`) and those switched "Not a guest drive"
/// (`not_guest`, by volume name).
pub fn candidates(
    mounted: &BTreeSet<String>,
    own: &BTreeSet<String>,
    not_guest: &[String],
) -> Vec<Candidate> {
    mounted
        .iter()
        .filter(|root| !own.contains(*root))
        .map(|root| Candidate {
            root: root.clone(),
            name: volume_name(root),
        })
        .filter(|c| !not_guest.contains(&c.name))
        .collect()
}

/// `not_guest` with the drive `name` switched to a guest drive (`guest`)
/// or not.
pub fn switched(not_guest: &[String], name: &str, guest: bool) -> Vec<String> {
    let others = not_guest.iter().filter(|n| *n != name).cloned();
    if guest {
        others.collect()
    } else {
        others.chain(std::iter::once(name.to_owned())).collect()
    }
}

/// Where a track outside the library came from (its stems' scratch folder
/// goes with it).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whose {
    /// A guest drive, by its number.
    Drive(u64),
    /// A file dropped on a deck, by its number (`session_files`).
    Dropped(u64),
}

/// A guest's track on a deck: one of a guest drive, or a dropped file.
#[derive(Debug, Clone, PartialEq)]
pub struct GuestTrack {
    pub guest: Whose,
    /// What the history notes of it (nothing of a dropped file).
    pub play: fades_library::GuestPlay,
}

impl GuestTrack {
    /// Whether it is a file dropped on a deck.
    pub fn dropped(&self) -> bool {
        matches!(self.guest, Whose::Dropped(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(items: &[&str]) -> BTreeSet<String> {
        items.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn volume_names_come_from_the_mount() {
        assert_eq!(volume_name("/Volumes/DJ KEY"), "DJ KEY");
        assert_eq!(volume_name("/media/me/USB/"), "USB");
        assert_eq!(volume_name("E:\\"), "E:");
    }

    #[test]
    fn every_drive_but_the_users_own_and_those_switched_off_is_a_guest() {
        let mounted = set(&["/Volumes/Music", "/Volumes/KEY", "/Volumes/Backup"]);
        let own = set(&["/Volumes/Music"]);
        let not_guest = vec!["Backup".to_owned()];
        assert_eq!(
            candidates(&mounted, &own, &not_guest),
            [Candidate {
                root: "/Volumes/KEY".into(),
                name: "KEY".into()
            }]
        );
        assert_eq!(candidates(&mounted, &mounted, &[]), []);
    }

    #[test]
    fn the_switch_is_remembered_by_name() {
        let off = switched(&[], "KEY", false);
        assert_eq!(off, ["KEY"]);
        assert_eq!(switched(&off, "KEY", false), ["KEY"], "once");
        assert_eq!(switched(&off, "KEY", true), Vec::<String>::new());
    }
}

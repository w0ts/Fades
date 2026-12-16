//! The folders Fades writes to now: those of the music folder the person
//! chose, or, while none is chosen, the ones the settings always had.

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use super::layout::Layout;
use super::root::{MoveState, RootKind};
use crate::collections::{Collection, Collections};
use crate::drive_watch::Mounts;
use crate::folder_choices::IOS;
use crate::i18n::tr;
use crate::music_folders::{FolderState, state_now};
use crate::prefs::Settings;

/// The music folder chosen, with its folders.
pub(crate) fn chosen(settings: &Settings) -> Option<Layout> {
    settings.storage_root.clone().map(Layout::new)
}

/// `inside` of the folder chosen, or `before`.
fn place(
    settings: &Settings,
    inside: impl Fn(&Layout) -> PathBuf,
    before: impl FnOnce() -> PathBuf,
) -> PathBuf {
    chosen(settings).map_or_else(before, |l| inside(&l))
}

pub(crate) fn recordings(s: &Settings) -> PathBuf {
    place(s, Layout::recordings, || {
        if IOS {
            crate::dirs::recordings()
        } else {
            s.recordings_dir.clone()
        }
    })
}

/// The recorded sets.
pub(crate) fn sets(s: &Settings) -> PathBuf {
    place(s, Layout::sets, || {
        recordings(s).join(crate::set_file::FOLDER)
    })
}

pub(crate) fn samples(s: &Settings) -> PathBuf {
    place(s, Layout::samples, || s.samples_dir.clone())
}

pub(crate) fn sample_sets(s: &Settings) -> PathBuf {
    place(s, Layout::sample_sets, || s.sets_dir.clone())
}

pub(crate) fn stems(s: &Settings) -> PathBuf {
    place(s, Layout::stems, || s.stems_dir.clone())
}

/// `now`, then the other places files of its kind were written to: those of
/// the folders chosen before, and the one from before any was. What is
/// there may have stayed, so it is still looked for.
fn with_earlier(
    settings: &Settings,
    now: PathBuf,
    inside: impl Fn(&Layout) -> PathBuf,
    before: PathBuf,
) -> Vec<PathBuf> {
    let roots = settings.storage_before.iter().rev();
    let earlier = roots.map(|(root, _)| inside(&Layout::new(root.clone())));
    let mut out = vec![now];
    for folder in earlier.chain([before]) {
        if !out.contains(&folder) {
            out.push(folder);
        }
    }
    out
}

/// Every folder that may hold recorded sets, the one written to first.
pub(crate) fn all_sets(s: &Settings) -> Vec<PathBuf> {
    let before = Settings {
        storage_root: None,
        ..s.clone()
    };
    with_earlier(s, sets(s), Layout::sets, sets(&before))
}

/// The folders that may hold stems beside the one written to.
pub(crate) fn earlier_stems(s: &Settings) -> Vec<PathBuf> {
    with_earlier(s, stems(s), Layout::stems, s.stems_dir.clone()).split_off(1)
}

/// The music folder chosen, with what kind of place it is, for who writes
/// to it without the settings at hand.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Chosen(Option<(PathBuf, RootKind)>);

impl Chosen {
    pub fn of(s: &Settings) -> Self {
        Self(s.storage_root.clone().map(|r| (r, s.storage_root_kind)))
    }

    /// None while none is chosen.
    pub fn root(&self) -> Option<&Path> {
        self.0.as_ref().map(|(root, _)| root.as_path())
    }

    /// The copies of the folders brought in on a touch device.
    pub fn imports(&self) -> PathBuf {
        let layout = self.root().map(|r| Layout::new(r.to_path_buf()));
        layout.map_or_else(super::imports_dir, |l| l.imported())
    }

    /// Nothing while the folder Fades is to write to is there; else what to
    /// tell the person, and nothing is written anywhere. Fades' own place is
    /// made again: it is on the device itself.
    pub fn ready(&self) -> Result<(), String> {
        let Some((root, kind)) = &self.0 else {
            return Ok(());
        };
        if is_there(root) || (*kind == RootKind::InFades && prepare(root).is_ok()) {
            return Ok(());
        }
        Err(away_text(root))
    }
}

/// Whether the music folder can be written to now. Reads the disk.
pub(crate) fn is_there(root: &Path) -> bool {
    state_now(root, &Mounts::system()) == FolderState::Present
}

/// Whether the folders above can be written to now ([`Chosen::ready`]).
pub(crate) fn ready(settings: &Settings) -> Result<(), String> {
    Chosen::of(settings).ready()
}

/// `collections`, each with a folder name in the music folder `root` that no
/// other has, nor a folder there that is not theirs. `None`: they had one.
/// Reads the disk only for those without.
pub(crate) fn homed(collections: &Collections, root: &Path) -> Option<Collections> {
    if collections.list().iter().all(|c| c.home.is_some()) {
        return None;
    }
    let layout = Layout::new(root.to_path_buf());
    collections.with_homes(|c, taken| {
        layout.home(c, &|name| taken(name) || is_anothers(c, &root.join(name)))
    })
}

/// [`homed`], for a music folder that is chosen now: a name given before
/// goes when another's folder has it there.
pub(crate) fn homed_anew(collections: &Collections, root: &Path) -> Collections {
    let kept = collections.without_homes_where(|c, home| is_anothers(c, &root.join(home)));
    homed(&kept, root).unwrap_or(kept)
}

/// The settings with the music folder `root`. The one before is kept in
/// mind: files may still be in it, and an undo goes back to it.
pub(crate) fn with_root(settings: &Settings, root: &Path, kind: RootKind) -> Settings {
    let mut next = settings.clone();
    next.storage_root_kind = kind;
    if next.storage_root.as_deref() == Some(root) {
        return next;
    }
    if let Some(before) = next.storage_root.replace(root.to_path_buf()) {
        next.storage_before
            .push((before, settings.storage_root_kind));
    }
    next.collections = homed_anew(&settings.collections, root);
    next.storage_move = MoveState::Never;
    next
}

/// The settings with the music folder chosen before this one, or none.
pub(crate) fn root_before(settings: &Settings) -> Settings {
    let mut next = settings.clone();
    let before = next.storage_before.pop();
    next.storage_root_kind = before.as_ref().map_or_else(RootKind::default, |b| b.1);
    next.storage_root = before.map(|b| b.0);
    next.storage_move = MoveState::Never;
    next
}

/// The log of a move that can be undone now: for a week, while its music
/// folder is the one chosen. A move under way is not.
pub(crate) fn undoable(settings: &Settings) -> Option<&Path> {
    let state = &settings.storage_move;
    if !crate::setup::READY_FOR_PEOPLE || state.under_way() || settings.storage_root.is_none() {
        return None;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    state
        .log()
        .filter(|log| super::move_log::can_undo(log, now))
}

/// Whether `folder` holds something and is not one of the folders of `c`.
pub(crate) fn is_anothers(c: &Collection, folder: &Path) -> bool {
    !c.folders.iter().any(|f| f.starts_with(folder))
        && std::fs::read_dir(folder).is_ok_and(|entries| {
            entries
                .flatten()
                .any(|e| !e.file_name().to_string_lossy().starts_with('.'))
        })
}

/// What is said while the music folder cannot be reached.
pub(crate) fn away_text(root: &Path) -> String {
    let name = root
        .file_name()
        .map_or_else(|| root.to_string_lossy(), std::ffi::OsStr::to_string_lossy);
    tr("The music folder {folder} is not there. Connect its drive or choose another folder.")
        .replace("{folder}", &name)
}

/// Makes a folder chosen ready: it is never empty from then on, which tells
/// it from the empty place a drive leaves behind.
pub(crate) fn prepare(root: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(Layout::new(root.to_path_buf()).recordings())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every(s: &Settings) -> [PathBuf; 6] {
        [
            recordings(s),
            sets(s),
            samples(s),
            sample_sets(s),
            stems(s),
            Chosen::of(s).imports(),
        ]
    }

    #[test]
    fn with_no_folder_chosen_every_place_is_the_one_of_before() {
        let s = Settings {
            recordings_dir: "/a/Takes".into(),
            samples_dir: "/b/Samples".into(),
            sets_dir: "/c/Kits".into(),
            stems_dir: "/d/Stems".into(),
            ..Settings::default()
        };
        assert_eq!(
            every(&s),
            [
                PathBuf::from("/a/Takes"),
                PathBuf::from("/a/Takes").join("Sets"),
                PathBuf::from("/b/Samples"),
                PathBuf::from("/c/Kits"),
                PathBuf::from("/d/Stems"),
                super::super::imports_dir(),
            ]
        );
        assert_eq!(ready(&s), Ok(()), "no disk is asked");
    }

    #[test]
    fn what_stayed_in_the_folders_of_before_is_still_looked_for() {
        let none = Settings {
            recordings_dir: "/a/Takes".into(),
            stems_dir: "/d/Stems".into(),
            ..Settings::default()
        };
        assert_eq!(all_sets(&none), [sets(&none)], "no folder was chosen");
        assert_eq!(earlier_stems(&none), Vec::<PathBuf>::new());
        let s = Settings {
            storage_root: Some("/usb/Fades".into()),
            storage_before: vec![("/one".into(), RootKind::Custom)],
            ..none.clone()
        };
        let places = ["/usb/Fades/Sets", "/one/Sets"].map(PathBuf::from);
        assert_eq!(all_sets(&s), [&places[..], &[sets(&none)]].concat());
        assert_eq!(
            earlier_stems(&s),
            ["/one/Stems", "/d/Stems"].map(PathBuf::from)
        );
    }

    #[test]
    fn a_folder_chosen_holds_them_all() {
        let s = Settings {
            storage_root: Some("/usb/Fades".into()),
            ..Settings::default()
        };
        let names = [
            "Recordings",
            "Sets",
            "Samples",
            "Sample Sets",
            "Stems",
            "Imported",
        ];
        assert_eq!(every(&s), names.map(|n| Path::new("/usb/Fades").join(n)));
    }

    #[test]
    fn a_chosen_folder_that_is_gone_is_said_and_never_made() {
        let dir = tempfile::tempdir().expect("a folder");
        let root = dir.path().join("Drive").join("Fades");
        let s = |kind| Settings {
            storage_root: Some(root.clone()),
            storage_root_kind: kind,
            ..Settings::default()
        };
        for kind in [RootKind::Custom, RootKind::DeviceMusic] {
            let why = ready(&s(kind)).expect_err("gone");
            assert!(
                why.contains("The music folder Fades is not there."),
                "{why}"
            );
            assert!(!dir.path().join("Drive").exists(), "nothing made");
        }
        assert_eq!(ready(&s(RootKind::InFades)), Ok(()), "Fades' own place");
        assert!(root.is_dir());
        assert_eq!(ready(&s(RootKind::Custom)), Ok(()), "it is back");
    }

    /// Two names that make the same folder name, also in another case, and
    /// one like a folder of Fades' own: each has a folder of its own, the
    /// same at every start, whatever the collections are called later.
    #[test]
    fn collections_never_share_a_folder_and_keep_theirs() {
        let dir = tempfile::tempdir().expect("a folder");
        let root = dir.path();
        // Somebody's folder is there already.
        std::fs::create_dir_all(root.join("Ambient")).expect("made");
        std::fs::write(root.join("Ambient/x.mp3"), "x").expect("written");
        let names = [
            "Techno/House",
            "Techno:House",
            "techno house",
            "Sets",
            "Ambient",
        ];
        let all = names
            .iter()
            .fold(Collections::from_folders(Vec::new()), |all, n| {
                all.created(n).expect("a new name")
            });
        let given = homed(&all, root).expect("homes");
        let layout = Layout::new(root.to_path_buf());
        let folders = |all: &Collections| -> Vec<PathBuf> {
            all.list().iter().map(|c| layout.collection(c)).collect()
        };
        let keys: std::collections::BTreeSet<String> = folders(&given)
            .iter()
            .map(|f| crate::storage::layout::path_key(f))
            .collect();
        assert_eq!(keys.len(), given.list().len(), "{:?}", folders(&given));
        assert_eq!(folders(&given)[5], root.join("Ambient (2)"));
        assert_eq!(folders(&given)[4], root.join("Sets (2)"));
        // The next start reads them back, and a new name moves nothing.
        let text = serde_json::to_string(&given).expect("written");
        let read: Collections = serde_json::from_str(&text).expect("read");
        assert_eq!(homed(&read, root), None);
        assert_eq!(folders(&read), folders(&given));
        let renamed = read.renamed(1, "Something else").expect("renamed");
        assert_eq!(homed(&renamed, root), None);
        assert_eq!(folders(&renamed), folders(&given));
    }

    #[test]
    fn a_folder_chosen_after_another_goes_back_to_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let (a, b) = (dir.path().join("A"), dir.path().join("B"));
        let none = Settings::default();
        let first = with_root(&none, &a, RootKind::InFades);
        assert_eq!(first.storage_before, []);
        let second = with_root(&first, &b, RootKind::Custom);
        assert_eq!(second.storage_before, [(a.clone(), RootKind::InFades)]);
        assert_eq!(with_root(&second, &b, RootKind::Custom), second);
        let back = root_before(&second);
        assert_eq!(back.storage_root, Some(a));
        assert_eq!(back.storage_root_kind, RootKind::InFades);
        assert_eq!(root_before(&back).storage_root, None);
    }
}

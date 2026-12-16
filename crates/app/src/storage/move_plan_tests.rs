use super::*;

use fades_bep::DeviceId;

use crate::sync_host::SyncSettings;
use crate::sync_host::guests::Guest;
use crate::sync_host::settings::SyncDevice;

const HOME: &str = "/me/Music/Fades";

/// What a test says about the world: files, the tracks among them, what is
/// loaded, which files hold the same bytes as another.
#[derive(Default)]
struct Case {
    settings: Settings,
    brought: Vec<String>,
    places: Places,
    found: Vec<Found>,
    rows: BTreeMap<PathBuf, Row>,
    loaded: BTreeSet<PathBuf>,
    on_disk: BTreeSet<String>,
    twins: bool,
    other_disk: bool,
}

impl Case {
    fn new() -> Self {
        let at = |name: &str| Path::new(HOME).join(name);
        Self {
            settings: Settings {
                recordings_dir: at("Recordings"),
                samples_dir: at("Samples"),
                sets_dir: at("Sample Sets"),
                stems_dir: at("Stems"),
                ..Settings::default()
            },
            places: Places {
                homes: vec![PathBuf::from(HOME), PathBuf::from("/me/Music/Old")],
                imports: PathBuf::from("/me/Documents/Imported"),
                ..Places::default()
            },
            ..Self::default()
        }
    }

    /// With a collection that has `folders`.
    fn collection(mut self, name: &str, folders: &[&str]) -> Self {
        let first = PathBuf::from(folders[0]);
        let mut all = self
            .settings
            .collections
            .adopted(name, name, 1, first)
            .expect("a new collection");
        for folder in &folders[1..] {
            let index = all.index_of(name).expect("there");
            all = all
                .with_folder(index, PathBuf::from(folder))
                .expect("a new folder");
        }
        self.settings.collections = all;
        self
    }

    /// With a file that is not in the library.
    fn file(mut self, path: &str, bytes: u64) -> Self {
        self.on_disk.insert(path_key(Path::new(path)));
        self.found.push(Found {
            path: PathBuf::from(path),
            bytes,
        });
        self
    }

    fn track(self, path: &str, artist: &str, title: &str) -> Self {
        let mut case = self.file(path, 10);
        let row = Row {
            path: path.to_owned(),
            ..row(artist, title)
        };
        case.rows.insert(PathBuf::from(path), row);
        case
    }

    fn sources(&self) -> Sources {
        sources(&self.places, &self.settings, &self.brought)
    }

    fn plan(&self, root: &str) -> Plan {
        plan(
            &self.sources(),
            &self.settings.collections,
            &Layout::new(PathBuf::from(root)),
            &World {
                found: &self.found,
                rows: &self.rows,
                loaded: &self.loaded,
                exists: &|p| self.on_disk.contains(&path_key(p)),
                same: &|_, _| self.twins,
                elsewhere: &|_| self.other_disk,
            },
        )
    }
}

fn row(artist: &str, title: &str) -> Row {
    Row {
        tags: TrackTags {
            title: title.to_owned(),
            artist: artist.to_owned(),
            file_stem: "name".to_owned(),
            ..TrackTags::default()
        },
        ..Row::default()
    }
}

/// Where the plan moves each file, its parts separated by `/` on every
/// system.
fn targets(plan: &Plan) -> Vec<String> {
    plan.moves
        .iter()
        .map(|m| m.to.to_str().expect("text"))
        .map(|to| to.replace(std::path::MAIN_SEPARATOR, "/"))
        .collect()
}

#[test]
fn what_fades_wrote_goes_to_the_folders_of_the_root() {
    let plan = Case::new()
        .file("/me/Music/Fades/Recordings/2026/a.wav", 100)
        .file("/me/Music/Fades/Recordings/Sets/a.fset", 1)
        .file("/me/Music/Fades/Samples/kick.wav", 2)
        .file("/me/Music/Fades/Sample Sets/kit.json", 3)
        .file("/me/Music/Fades/Stems/ab.fstem", 4)
        .file("/me/Music/Old/Samples/hat.wav", 5)
        .plan("/usb/Fades");
    assert_eq!(
        targets(&plan),
        [
            "/usb/Fades/Recordings/2026/a.wav",
            "/usb/Fades/Sets/a.fset",
            "/usb/Fades/Samples/kick.wav",
            "/usb/Fades/Sample Sets/kit.json",
            "/usb/Fades/Stems/ab.fstem",
            "/usb/Fades/Samples/hat.wav",
        ]
    );
    let groups = plan.groups();
    assert_eq!(
        groups[&Group::Samples],
        Count {
            files: 3,
            bytes: 10
        }
    );
    assert_eq!(
        plan.total(),
        Count {
            files: 6,
            bytes: 115
        }
    );
}

#[test]
fn a_persons_own_folders_stay() {
    let case = Case {
        settings: Settings {
            recordings_dir: PathBuf::from("/me/Gigs"),
            ..Case::new().settings
        },
        // A folder of this name on a computer can be anybody's.
        brought: vec!["Holiday".to_owned()],
        ..Case::new()
    }
    .collection("House", &["/me/Music/House", "/me/Music/Fades/Other"])
    .track("/me/Music/House/a.mp3", "Ada", "Dawn")
    .track("/me/Music/Fades/Other/b.mp3", "Ada", "Dusk")
    .file("/me/Gigs/a.wav", 1)
    .file("/me/Documents/Imported/Holiday/c.mp3", 1);
    let plan = case.plan("/usb/Fades");
    assert_eq!(targets(&plan), Vec::<&str>::new());
    assert_eq!(
        plan.stays,
        ["/me/Gigs", "/me/Music/House", "/me/Music/Fades/Other"].map(PathBuf::from)
    );
}

#[test]
fn on_a_computer_nothing_is_fades_to_move() {
    let mut case = Case::new();
    case.places.stay = true;
    case.brought = vec!["Fades Sync".to_owned(), "Received from Eve".to_owned()];
    let case = case
        .collection("House", &["/me/Music/House", "/me/Music/Fades/House"])
        .track("/me/Music/House/a.mp3", "Ada", "Dawn")
        .track("/me/Music/Fades/House/b.mp3", "Ada", "Dusk")
        .file("/me/Music/Fades/Recordings/Sets/night.fset", 1)
        .file("/me/Music/Fades/Stems/023/a.fstem", 1)
        .file("/me/Documents/Imported/Received from Eve/c.mp3", 1);
    assert_eq!(case.sources(), Sources::default());
    assert_eq!(targets(&case.plan("/usb/Fades")), Vec::<&str>::new());
}

/// Also one added inside a folder of Fades' own.
#[test]
fn a_folder_added_inside_a_collections_own_stays() {
    let mine = "/me/Music/Fades/House/Mine";
    let case = Case::new()
        .collection("House", &["/me/Music/Fades/House", mine])
        .track("/me/Music/Fades/House/a.mp3", "Ada", "Dawn")
        .track("/me/Music/Fades/House/Mine/b.mp3", "Ada", "Dusk");
    let plan = case.plan("/r");
    assert_eq!(targets(&plan), ["/r/House/Ada/Singles/Dawn.mp3"]);
    assert_eq!(plan.stays, [PathBuf::from(mine)]);
}

#[test]
fn a_collections_tracks_are_named_by_their_tags() {
    let plan = Case::new()
        .collection("House", &["/me/Music/Fades/House"])
        .track("/me/Music/Fades/House/Grace/x/raw.mp3", "Ada", "Dawn")
        .file("/me/Music/Fades/House/Grace/raw.fstem", 1)
        .file("/me/Music/Fades/House/Grace/x/raw.fstem", 1)
        .file("/me/Music/Fades/House/Grace/x/raw.FADES", 1)
        .file("/me/Music/Fades/House/Grace/x/notes.txt", 1)
        .plan("/usb/Fades");
    assert_eq!(
        targets(&plan),
        [
            "/usb/Fades/House/Ada/Singles/Dawn.mp3",
            "/usb/Fades/House/Ada/Singles/Dawn.fstem",
            "/usb/Fades/House/Ada/Singles/Dawn.FADES",
            "/usb/Fades/House/Grace/raw.fstem",
            "/usb/Fades/House/Grace/x/notes.txt",
        ],
        "stems beside a track follow it; files the library does not know keep their place"
    );
}

#[test]
fn music_received_before_goes_to_its_collection_or_its_sender() {
    let mut case = Case::new().collection(
        "House",
        &[
            "/me/Music/House",
            "/me/Documents/Imported/Received from Bob",
        ],
    );
    case.brought = ["Fades Sync", "Received from Bob", "Received from Eve"]
        .map(str::to_owned)
        .to_vec();
    let base = "/me/Documents/Imported";
    let mut case = case
        .track(&format!("{base}/Received from Bob/a.mp3"), "Ada", "Dawn")
        .track(&format!("{base}/Received from Eve/a.mp3"), "Ada", "Dusk")
        .track(&format!("{base}/Fades Sync/d1/u1/a.mp3"), "Ada", "Noon")
        .file(&format!("{base}/Fades Sync/d1/u2/b.mp3"), 1);
    // The codes of the folders are names again: a device's and a person's.
    let (mac, sam) = (DeviceId::from_bytes([2; 32]), DeviceId::from_bytes([3; 32]));
    case.settings.fades_sync = SyncSettings {
        devices: vec![SyncDevice {
            id: mac.to_string(),
            name: "Studio Mac".to_owned(),
            ..SyncDevice::default()
        }],
        guests: vec![Guest {
            id: sam.to_string(),
            name: "Sam".to_owned(),
            ..Guest::default()
        }],
        ..SyncSettings::default()
    };
    let (mac, sam) = (mac.short_text(), sam.short_text());
    let mut case = case
        .track(&format!("{base}/Fades Sync/{mac}/u3/c.mp3"), "Ada", "Rain")
        .track(
            &format!("{base}/Fades Sync/share-{sam}/u4/d.mp3"),
            "Ada",
            "Snow",
        );
    let sent = PathBuf::from(format!("{base}/Fades Sync/d1/u1/a.mp3"));
    case.rows.get_mut(&sent).expect("there").sender = Some("Grace".to_owned());
    assert_eq!(
        targets(&case.plan("/r")),
        [
            // The folder picked for what this collection receives.
            "/me/Music/House/Ada/Singles/Dawn.mp3",
            "/r/Received/Eve/Ada/Singles/Dusk.mp3",
            "/r/Received/Grace/Ada/Singles/Noon.mp3",
            "/r/Received/Earlier devices/d1/u2/b.mp3",
            "/r/Received/Studio Mac/Ada/Singles/Rain.mp3",
            "/r/Received/Sam/Ada/Singles/Snow.mp3",
        ]
    );
}

#[test]
fn copies_brought_in_on_a_touch_device_keep_their_tree() {
    let mut case = Case::new().track("/me/Documents/Imported/Trip/a/b.mp3", "Ada", "Dawn");
    case.brought = vec!["Trip".to_owned()];
    case.places.imports_are_copies = true;
    assert_eq!(targets(&case.plan("/r")), ["/r/Imported/Trip/a/b.mp3"]);
}

#[test]
fn a_taken_name_gets_a_number_and_the_same_file_does_not_move() {
    let case = Case::new()
        .collection("House", &["/me/Music/Fades/House"])
        .track("/me/Music/Fades/House/1.mp3", "Ada", "Dawn")
        .track("/me/Music/Fades/House/2.mp3", "ADA", "dawn");
    let plan = case.plan("/r");
    assert_eq!(
        targets(&plan),
        [
            "/r/House/Ada/Singles/Dawn.mp3",
            "/r/House/ADA/Singles/dawn (2).mp3"
        ]
    );
    assert_eq!(plan.numbered, 1);
    let same = Case {
        twins: true,
        ..case
    }
    .plan("/r");
    assert_eq!(targets(&same), ["/r/House/Ada/Singles/Dawn.mp3"]);
    assert_eq!(
        same.already,
        [(
            PathBuf::from("/me/Music/Fades/House/2.mp3"),
            PathBuf::from("/r/House/ADA/Singles/dawn.mp3")
        )]
    );
}

#[test]
fn a_plan_made_again_after_the_move_has_nothing_to_do() {
    let case = Case::new()
        .collection("House", &["/me/Music/Fades/House"])
        .track(
            "/me/Music/Fades/House/Ada/Singles/Dawn (2).mp3",
            "Ada",
            "Dawn",
        )
        .track("/me/Music/Fades/House/Ada/Singles/Dawn.mp3", "Ada", "Dawn")
        .file("/me/Music/Fades/Recordings/a.wav", 1);
    let plan = case.plan(HOME);
    assert_eq!(targets(&plan), Vec::<&str>::new());
    assert_eq!((plan.numbered, plan.already.len()), (0, 0));
}

#[test]
fn loaded_and_missing_files_are_left_and_named() {
    let mut case = Case::new()
        .collection("House", &["/me/Music/Fades/House"])
        .track("/me/Music/Fades/House/on.mp3", "Ada", "On")
        .file("/me/Music/Fades/House/on.fstem", 1);
    let loaded = PathBuf::from("/me/Music/Fades/House/on.mp3");
    let gone = PathBuf::from("/me/Music/Fades/House/gone.mp3");
    case.loaded.insert(loaded.clone());
    case.rows.insert(gone.clone(), row("Ada", "Gone"));
    let plan = case.plan("/r");
    assert_eq!(targets(&plan), Vec::<&str>::new(), "nor what is beside it");
    assert_eq!(plan.loaded, [loaded]);
    let later: Vec<_> = plan.later.iter().map(|m| m.to.clone()).collect();
    let on = Path::new("/r/House/Ada/Singles/On.mp3");
    assert_eq!(later, [on.to_path_buf(), on.with_extension("fstem")]);
    assert_eq!(plan.missing, [gone]);
}

#[test]
fn only_what_goes_to_another_disk_needs_room() {
    let case = Case::new().file("/me/Music/Fades/Recordings/a.wav", 100);
    assert_eq!(case.plan("/r").short_of(Some(1)), None);
    let case = Case {
        other_disk: true,
        ..case
    };
    let plan = case.plan("/usb");
    assert_eq!(plan.copied, 100);
    assert_eq!(plan.short_of(Some(60)), Some(40));
    assert_eq!(plan.short_of(Some(100)), None);
    assert_eq!(plan.short_of(None), None, "not known: tried anyway");
}

#[test]
fn a_root_chosen_before_is_one_of_fades_own_folders() {
    let mut case = Case::new().track("/usb/Received/Eve/Ada/Singles/a.mp3", "Ada", "Dawn");
    case.settings.storage_root = Some(PathBuf::from("/usb"));
    assert_eq!(
        targets(&case.plan("/r")),
        ["/r/Received/Eve/Ada/Singles/Dawn.mp3"]
    );
}

use std::fs;

use tempfile::TempDir;

use super::*;
use crate::trash::{Own, Put, Trash, delete_for_good, gone_already};

/// Kits in a folder of the test, and Fades' own trash beside them.
struct Place {
    dir: TempDir,
    kits: KitLibrary,
    own: Own,
}

impl Place {
    /// With a kit "House" of `sounds`.
    fn new(sounds: &[&str]) -> (Self, String) {
        let dir = tempfile::tempdir().unwrap();
        let mut kits = KitLibrary::open(dir.path().join("Kits"));
        let id = kits.create("House").unwrap();
        for name in sounds {
            let track = fades_decode::Track::from_stereo(44_100, vec![0.1; 800]);
            let file = crate::sample_capture::write_wav(&dir.path().join("in"), name, &track);
            kits.add_sound(&id, &file.unwrap()).unwrap();
        }
        let own = Own::new(dir.path().join(".trash"));
        (Self { dir, kits, own }, id)
    }

    fn folder(&self, id: &str) -> PathBuf {
        self.dir.path().join("Kits").join(id)
    }

    /// Puts it in the trash and tells the kits, as the app does.
    fn trash(&mut self, (file, what): (PathBuf, What)) -> Result<(), String> {
        let put = Put {
            file: file.clone(),
            what,
            ..Put::default()
        };
        Trash::Own(self.own.clone()).put(&put)?;
        self.kits.take_change(Change::Gone(file)).unwrap();
        Ok(())
    }

    fn trash_kit(&mut self, id: &str) -> Result<(), String> {
        let kit = self.kits.kit_to_trash(id).unwrap();
        self.trash(kit)
    }

    fn trash_sound(&mut self, id: &str, index: usize) {
        let sound = self.kits.sound_to_trash(id, index).unwrap();
        self.trash(sound.unwrap()).unwrap();
    }

    fn put_back(&mut self, name: &str) -> PathBuf {
        let items = self.own.list().items;
        let item = items.iter().find(|i| i.name == name).unwrap();
        let back = self.own.put_back(&item.id).unwrap();
        let change = Change::Back(back.path.clone(), back.what);
        self.kits.take_change(change).unwrap();
        self.own.forget(&back.id);
        back.path
    }

    fn names(&self) -> Vec<String> {
        let items = self.own.list().items;
        items.into_iter().map(|i| i.name).collect()
    }

    fn sound_names(&self, id: &str) -> Vec<&str> {
        let kit = &self.kits.find(id).unwrap().kit;
        kit.sounds.iter().map(|s| s.name.as_str()).collect()
    }
}

#[test]
fn a_deleted_kit_comes_back_as_it_was() {
    let (mut p, id) = Place::new(&["kick", "hat"]);
    let mut kit = p.kits.find(&id).unwrap().kit.clone();
    kit.sounds[0].patterns[2].set(3, true);
    p.kits.save(&id, &kit).unwrap();
    p.trash_kit(&id).unwrap();
    assert!(!p.folder(&id).exists());
    assert_eq!(p.kits.kits(), []);
    assert_eq!(p.names(), ["House (drum kit)"]);

    assert_eq!(p.put_back("House (drum kit)"), p.folder(&id));
    assert_eq!(p.kits.find(&id).unwrap().kit, kit);
    assert_eq!(p.kits.sounds(&id).len(), 2, "its sounds play");
    assert_eq!(p.names(), Vec::<String>::new());
    assert!(
        fs::read_dir(p.dir.path().join(".trash"))
            .unwrap()
            .next()
            .is_none(),
        "nothing left behind"
    );
}

#[test]
fn a_kit_never_takes_another_kits_place() {
    let (mut p, id) = Place::new(&["kick"]);
    p.trash_kit(&id).unwrap();
    assert_eq!(p.kits.create("House").unwrap(), id);
    let back = p.put_back("House (drum kit)");
    assert_eq!(back, p.folder("house (2)"));
    assert!(super::super::sync::valid_id("house (2)"));
    assert_eq!(p.sound_names(&id), Vec::<&str>::new(), "left as it is");
    assert_eq!(p.sound_names("house (2)"), ["kick"]);
}

#[test]
fn a_removed_sound_comes_back_into_its_kit() {
    let (mut p, id) = Place::new(&["kick", "hat"]);
    let mut kit = p.kits.find(&id).unwrap().kit.clone();
    kit.sounds[0].level_db = -3.0;
    kit.sounds[0].patterns[1].set(0, true);
    p.kits.save(&id, &kit).unwrap();
    let kick = kit.sounds[0].clone();
    p.trash_sound(&id, 0);
    assert_eq!(p.sound_names(&id), ["hat"]);
    assert!(!p.folder(&id).join(&kick.file).exists());
    assert_eq!(p.names(), ["kick (House)"]);
    // Another kick came meanwhile.
    fs::copy(
        p.folder(&id).join("hat.wav"),
        p.folder(&id).join(&kick.file),
    )
    .unwrap();

    p.put_back("kick (House)");
    assert_eq!(p.sound_names(&id), ["hat", "kick"]);
    let back = p.kits.find(&id).unwrap().kit.sounds[1].clone();
    assert_eq!(back.file, "kick (2).wav");
    assert_eq!(
        KitSound {
            file: kick.file.clone(),
            ..back
        },
        kick,
        "its level and its patterns"
    );
    assert_eq!(p.kits.sounds(&id).len(), 2);
}

#[test]
fn a_sound_whose_kit_is_gone_makes_one_of_its_name() {
    let (mut p, id) = Place::new(&["kick"]);
    p.trash_sound(&id, 0);
    p.trash_kit(&id).unwrap();
    p.put_back("kick (House)");
    assert_eq!(p.kits.find(&id).unwrap().kit.name, "House");
    assert_eq!(p.sound_names(&id), ["kick"]);
    // The kit itself still comes back, beside it.
    p.put_back("House (drum kit)");
    assert_eq!(p.kits.kits().len(), 2);
}

#[test]
fn a_file_two_sounds_play_stays_until_the_last_is_removed() {
    let (mut p, id) = Place::new(&["kick"]);
    let mut kit = p.kits.find(&id).unwrap().kit.clone();
    kit.sounds.push(KitSound {
        name: "low kick".into(),
        ..kit.sounds[0].clone()
    });
    p.kits.save(&id, &kit).unwrap();
    assert_eq!(p.kits.sound_to_trash(&id, 0).unwrap(), None);
    assert_eq!(p.sound_names(&id), ["low kick"]);
    assert!(p.folder(&id).join("kick.wav").is_file());
    assert!(p.kits.sound_to_trash(&id, 5).is_err());
    p.trash_sound(&id, 0);
    assert_eq!(p.sound_names(&id), Vec::<&str>::new());
}

#[test]
fn a_kit_with_a_folder_in_it_is_not_taken() {
    let (mut p, id) = Place::new(&["kick"]);
    fs::create_dir(p.folder(&id).join("more")).unwrap();
    assert!(p.trash_kit(&id).is_err());
    assert!(p.folder(&id).join("kick.wav").is_file());
    assert!(p.kits.find(&id).is_some());
    let root = p.dir.path().join(".trash");
    assert!(!root.exists() || fs::read_dir(root).unwrap().next().is_none());
}

#[test]
fn a_purged_kit_loses_only_the_files_its_record_names() {
    let (mut p, id) = Place::new(&["kick"]);
    p.trash_kit(&id).unwrap();
    let item = p.own.list().items[0].id.clone();
    let files = p.dir.path().join(".trash").join(&item).join("files");
    fs::write(files.join("later.wav"), b"x").unwrap();
    let emptied = p.own.delete(std::slice::from_ref(&item));
    assert_eq!(emptied.files, 0);
    assert_eq!(emptied.problems.len(), 1, "{emptied:?}");
    assert!(files.join("later.wav").is_file());
    assert!(!files.join("kick.wav").exists());
}

#[cfg(unix)]
#[test]
fn links_in_a_kit_or_in_its_place_are_never_followed() {
    use std::os::unix::fs::symlink;
    let (mut p, id) = Place::new(&["kick"]);
    let outside = p.dir.path().join("in/kick.wav");
    symlink(&outside, p.folder(&id).join("link.wav")).unwrap();
    p.trash_kit(&id).unwrap();
    let ids: Vec<String> = p.own.list().items.into_iter().map(|i| i.id).collect();
    assert_eq!(p.own.delete(&ids).files, 1);
    assert!(outside.is_file(), "the link went, not what it names");

    // A link where the kit's folder would be.
    let link = p.folder("linked");
    symlink(p.dir.path().join("in"), &link).unwrap();
    let kit = What::Kit {
        name: "Linked".into(),
    };
    assert!(p.trash((link.clone(), kit.clone())).is_err());
    assert!(gone_already(&link, &kit).is_some());
    delete_for_good(&link, &kit).unwrap();
    assert!(outside.is_file() && !link.exists());
}

#[test]
fn a_kit_is_deleted_for_good_whole() {
    let (mut p, id) = Place::new(&["kick"]);
    let (folder, what) = p.kits.kit_to_trash(&id).unwrap();
    assert_eq!(gone_already(&folder, &what), None);
    assert!(
        gone_already(&folder, &What::File).is_some(),
        "a folder is never taken for a file"
    );
    assert!(delete_for_good(&folder, &What::File).is_err());
    delete_for_good(&folder, &what).unwrap();
    p.kits.take_change(Change::Gone(folder.clone())).unwrap();
    assert!(!folder.exists() && p.kits.kits().is_empty());
}

/// A later version may delete something this one does not know.
#[test]
fn an_item_of_an_unknown_kind_is_left_alone() {
    let (mut p, id) = Place::new(&["kick"]);
    p.trash_kit(&id).unwrap();
    let item = p.own.list().items[0].id.clone();
    let record = p.dir.path().join(".trash").join(&item).join("record.json");
    let text = fs::read_to_string(&record).unwrap();
    fs::write(&record, text.replace("\"Kit\"", "\"Cupboard\"")).unwrap();
    assert!(p.own.put_back(&item).is_err());
    assert_eq!(p.own.delete(std::slice::from_ref(&item)).files, 0);
    assert_eq!(p.own.list().unreadable, 1);
}

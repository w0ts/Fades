use std::path::PathBuf;

use super::*;
use crate::kits::bundle;

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fades-kit-sync-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// A library with the factory kits (real synthesised sounds).
fn library(dir: &Path) -> KitLibrary {
    let mut lib = KitLibrary::open(dir.join("Kits"));
    assert!(lib.install_factory(false) > 0);
    lib
}

#[test]
fn two_libraries_holding_the_same_kit_give_the_same_bytes() {
    let dir = temp_dir("same");
    let (a, b) = (library(&dir.join("a")), library(&dir.join("b")));
    let ids = ids_in(a.folder_path());
    assert!(ids.len() >= 3, "{ids:?}");
    assert_eq!(ids, ids_in(b.folder_path()));
    for id in &ids {
        let (x, y) = (
            bundle_in(a.folder_path(), id).unwrap(),
            bundle_in(b.folder_path(), id).unwrap(),
        );
        assert_eq!(x, y, "{id}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_kit_that_arrived_replaces_the_one_of_that_name_and_reads_back_whole() {
    let dir = temp_dir("replace");
    let (a, mut b) = (library(&dir.join("a")), library(&dir.join("b")));
    let id = ids_in(a.folder_path()).remove(0);
    // B changes its copy: a new name and one sound taken away.
    let mut changed = b.find(&id).unwrap().kit.clone();
    changed.name = "Changed on B".into();
    changed.sounds.pop();
    b.save(&id, &changed).unwrap();
    let theirs = bundle_in(a.folder_path(), &id).unwrap();
    let ours_before = bundle_in(b.folder_path(), &id).unwrap();
    assert_ne!(theirs, ours_before, "a different kit is seen as different");

    b.sync_replace(&id, &theirs).unwrap();
    assert_eq!(bundle_in(b.folder_path(), &id).unwrap(), theirs);
    assert_eq!(b.find(&id).unwrap().kit, a.find(&id).unwrap().kit);
    assert!(!b.sounds(&id).is_empty());
    // The old bundle (kept as the backup) installs back.
    b.sync_replace(&id, &ours_before).unwrap();
    assert_eq!(b.find(&id).unwrap().kit.name, "Changed on B");
    // No half-written folders are left behind.
    let leftovers: Vec<String> = std::fs::read_dir(b.folder_path())
        .unwrap()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| is_leftover(n))
        .collect();
    assert_eq!(leftovers, Vec::<String>::new());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_kit_that_does_not_exist_here_is_added_and_can_be_taken_away() {
    let dir = temp_dir("add");
    let a = library(&dir.join("a"));
    let mut b = KitLibrary::open(dir.join("b").join("Kits"));
    let id = ids_in(a.folder_path()).remove(0);
    b.sync_replace(&id, &bundle_in(a.folder_path(), &id).unwrap())
        .unwrap();
    assert_eq!(b.kits().len(), 1);
    b.sync_remove(&id).unwrap();
    assert_eq!(b.kits().len(), 0);
    assert!(b.sync_remove("../evil").is_err());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_damaged_or_hostile_bundle_changes_nothing() {
    let dir = temp_dir("hostile");
    let mut lib = library(&dir.join("a"));
    let id = ids_in(lib.folder_path()).remove(0);
    let before = bundle_in(lib.folder_path(), &id).unwrap();
    let good = before.clone();
    let kit = lib.find(&id).unwrap().kit.clone();
    let json = serde_json::to_string(&kit).unwrap();

    // Cut short, not a kit, a sound that is missing, a path as a file name.
    assert!(lib.sync_replace(&id, &good[..good.len() - 1]).is_err());
    assert!(lib.sync_replace(&id, b"RIFF....").is_err());
    let lacking = bundle::pack(&json, &[]);
    assert!(lib.sync_replace(&id, &lacking).is_err());
    let evil = bundle::pack(&json, &[("../evil.wav".to_owned(), vec![1, 2, 3])]);
    assert!(lib.sync_replace(&id, &evil).is_err());
    let mut traversal = kit.clone();
    traversal.sounds[0].file = "../evil.wav".into();
    let named = bundle::pack(
        &serde_json::to_string(&traversal).unwrap(),
        &[("kick.wav".to_owned(), vec![1])],
    );
    assert!(lib.sync_replace(&id, &named).is_err());
    // A name that leaves the Kits folder is refused as the kit's folder.
    for bad in ["../evil", "a/b", "", ".hidden", "x.new", "x.old"] {
        assert!(lib.sync_replace(bad, &good).is_err(), "{bad:?}");
    }
    assert_eq!(bundle_in(lib.folder_path(), &id).unwrap(), before);
    assert!(!dir.join("a").join("evil.wav").exists());
    assert!(!dir.join("a").join("Kits").join("evil.wav").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn leftover_folders_are_not_listed_as_kits() {
    let dir = temp_dir("list");
    let lib = library(&dir.join("a"));
    let id = ids_in(lib.folder_path()).remove(0);
    let from = lib.folder_path().join(&id);
    let half = lib.folder_path().join(format!("{id}.new"));
    std::fs::create_dir_all(&half).unwrap();
    std::fs::copy(from.join(KIT_FILE), half.join(KIT_FILE)).unwrap();
    assert!(!ids_in(lib.folder_path()).iter().any(|k| is_leftover(k)));
    let _ = std::fs::remove_dir_all(&dir);
}

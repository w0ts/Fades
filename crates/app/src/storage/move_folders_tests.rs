use super::*;
use crate::storage::move_log::Step;

fn planned(from: &str, to: &str, (source, base): (&str, &str)) -> Planned {
    Planned {
        step: Step {
            file: Pair {
                from: PathBuf::from(from),
                to: PathBuf::from(to),
                ..Pair::default()
            },
            source: PathBuf::from(source),
            base: PathBuf::from(base),
            ..Step::default()
        },
        as_is: false,
    }
}

/// House has Fades' own folder and one of the person's; Techno a folder in
/// the music folder already.
fn collections() -> Collections {
    Collections::from_folders(Vec::new())
        .adopted("h", "House", 1, PathBuf::from("/old/House"))
        .and_then(|c| c.with_folder(1, PathBuf::from("/mine/House")))
        .and_then(|c| c.adopted("t", "Techno", 1, PathBuf::from("/new/Techno")))
        .expect("three collections")
}

fn at(path: &str) -> PathBuf {
    PathBuf::from(path)
}

#[test]
fn while_files_move_both_folders_belong_to_the_collection() {
    let all = collections();
    let one = planned(
        "/old/House/a.mp3",
        "/new/House/x/a.mp3",
        ("/old/House", "/new/House"),
    );
    let (steps, shifts, stay) = kept_apart(&all, vec![one], &[at("/old/House/a.mp3")]);
    assert_eq!((steps.len(), stay.len()), (1, 0));
    assert_eq!(
        shifts,
        [Shift {
            old: at("/old/House"),
            new: at("/new/House"),
            added: true
        }]
    );
    let during = both(&all, &shifts);
    for path in [
        "/old/House/a.mp3",
        "/new/House/x/a.mp3",
        "/mine/House/b.mp3",
    ] {
        assert_eq!(
            during.holders(&at(path)).0,
            all.holders(&at("/old/House/a.mp3")).0,
            "{path}"
        );
    }
    let own = BTreeSet::from([Path::new("/old/House")]);
    assert_eq!(over(&shifts, &own, |_| true), [at("/old/House")]);
    assert_eq!(
        over(&shifts, &own, |_| false),
        Vec::<PathBuf>::new(),
        "something is left"
    );
    let none = BTreeSet::new();
    assert_eq!(
        over(&shifts, &none, |_| true),
        Vec::<PathBuf>::new(),
        "not Fades' own"
    );
}

#[test]
fn a_track_that_would_change_its_collection_stays() {
    let all = collections();
    let wrong = planned(
        "/old/House/a.mp3",
        "/new/Techno/a.mp3",
        ("/old/House", "/new/Techno"),
    );
    let right = planned(
        "/old/House/b.mp3",
        "/new/House/b.mp3",
        ("/old/House", "/new/House"),
    );
    let files = ["/old/House/a.mp3", "/old/House/b.mp3"].map(at);
    let (steps, shifts, stay) = kept_apart(&all, vec![wrong, right.clone()], &files);
    assert_eq!(steps, [right]);
    assert_eq!(stay, [at("/old/House/a.mp3")]);
    let after = both(&all, &shifts);
    assert_eq!(
        after.holders(&at("/new/Techno/c.mp3")),
        all.holders(&at("/new/Techno/c.mp3"))
    );
}

#[test]
fn a_collections_mark_in_a_folder_of_fades_own_goes() {
    let all = collections().with_marks(|c| c.folders.first().cloned());
    let sources = Sources {
        own: vec![crate::storage::move_plan::Source {
            folder: at("/old/House"),
            own: crate::storage::move_plan::Own::Collection(1),
        }],
        stays: Vec::new(),
    };
    let marks = own_marks(&all, &sources);
    assert_eq!(marks, BTreeMap::from([("h".to_owned(), at("/old/House"))]));
}

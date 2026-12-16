use super::*;

const PATHS: [&str; 4] = ["/m/a.mp3", "/m/b.mp3", "/m/c.mp3", "/m/d.mp3"];

fn dates() -> Vec<TrackDates> {
    vec![
        TrackDates::parse("2026/8/2", "2020/1/1"),
        TrackDates::parse("2026/7/1", ""),
        TrackDates::parse("2026/2/14", "2026/3/3"),
        TrackDates::parse("", "1899/1/1"),
    ]
}

fn names(lists: &Playlists) -> Vec<String> {
    lists
        .iter()
        .map(|(k, _)| format!("{}/{}", k.folders.join("/"), k.name))
        .collect()
}

#[test]
fn one_list_per_window_newest_first_tracks_newest_first() {
    let lists = plan(&PATHS, &dates(), &DateLists::default());
    assert_eq!(
        names(&lists),
        [
            "Dates/Imported/imported-2026-07 to 09",
            "Dates/Imported/imported-2026-01 to 03",
        ],
        "Released is off by default"
    );
    assert_eq!(lists[0].1, [0, 1]);
    assert_eq!(lists[1].1, [2]);
}

#[test]
fn undated_and_pre_1900_tracks_are_left_out() {
    let choices = DateLists {
        imported_months: 0,
        released_months: 12,
        released_prefix: String::new(),
        ..DateLists::default()
    };
    let lists = plan(&PATHS, &dates(), &choices);
    assert_eq!(
        names(&lists),
        ["Dates/Released/2026", "Dates/Released/2020"]
    );
    assert_eq!((lists[0].1.clone(), lists[1].1.clone()), (vec![2], vec![0]));
}

#[test]
fn the_same_day_goes_by_path_newest_first() {
    let same = [TrackDates::parse("2026/1/5", ""); 2];
    let lists = plan(&["/m/a.mp3", "/m/b.mp3"], &same, &DateLists::default());
    assert_eq!(lists[0].1, [1, 0]);
}

#[test]
fn the_users_own_playlist_of_the_same_place_wins() {
    let mine = PlaylistKey {
        folders: vec!["Dates".into(), "Imported".into()],
        name: "imported-2026-07 to 09".into(),
    };
    let ticked: Playlists = vec![(mine.clone(), vec![3])];
    let all = with_date_playlists(&ticked, &PATHS, &dates(), &DateLists::default());
    assert_eq!(all.len(), 2);
    assert_eq!(all[0], (mine, vec![3]));
    assert_eq!(all[1].0.name, "imported-2026-01 to 03");
}

#[test]
fn choices_read_field_by_field_and_round_trip() {
    let old: serde_json::Value =
        serde_json::from_str(r#"{"released_months": 12, "imported_prefix": 5}"#).expect("json");
    let read = DateLists::read(&old);
    assert_eq!(read.months(DateKind::Released), Some(12));
    assert_eq!(read.months(DateKind::Imported), Some(3));
    assert_eq!(read.imported_prefix, "imported-");
    assert_eq!(DateLists::read(&read.to_json()), read);
    let odd = DateLists {
        imported_months: 5,
        ..DateLists::default()
    };
    assert_eq!(
        odd.months(DateKind::Imported),
        None,
        "an unknown size is off"
    );
    assert_eq!(months_label(0), "Off");
    assert_eq!(months_label(12), "Years");
}

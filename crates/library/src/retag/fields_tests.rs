use super::*;

fn record() -> Record {
    Record {
        release_id: 1,
        genres: vec!["Electronic".into(), "Pop".into()],
        styles: vec!["Deep House".into(), "Minimal".into()],
        label: "Planet Rhythm Records".into(),
        catno: "PRRUK 108".into(),
        country: "UK".into(),
        released: "2024-11-15".into(),
        year: Some(2024),
        original_year: Some(2024),
        origin: Vec::new(),
    }
}

fn with_year(released: &str, year: i64, original: i64) -> Record {
    Record {
        release_id: 1,
        released: released.into(),
        year: Some(year),
        original_year: Some(original),
        ..Record::default()
    }
}

fn current(pairs: &[(Field, &str)]) -> impl Fn(Field) -> String {
    let pairs: Vec<(Field, String)> = pairs.iter().map(|(f, v)| (*f, (*v).to_owned())).collect();
    move |field| {
        pairs
            .iter()
            .find(|(f, _)| *f == field)
            .map_or_default(|(_, v)| v.clone())
    }
}

fn no_changes() -> Vec<Change> {
    Vec::new()
}

fn only(field: Field, source: Source) -> Mapping {
    Mapping::none().with(field, Some(source))
}

#[test]
fn database_dates_become_library_dates() {
    let cases = [
        ("2024-11-15", None, "2024/11/15"),
        ("1987-07-00", None, "1987/7/1"),
        ("1998-00-00", None, "1998/1/1"),
        ("1998", None, "1998/1/1"),
        ("", Some(2001), "2001/1/1"),
        ("", None, ""),
        ("garbage", None, ""),
        ("2019-02-31", None, "2019/2/1"),
    ];
    for (released, year, want) in cases {
        assert_eq!(release_date(released, year), want, "{released}");
    }
}

#[test]
fn the_original_year_wins_over_a_reissue() {
    assert_eq!(
        original_date(&with_year("2016-03-04", 2016, 1994)),
        "1994/1/1"
    );
    assert_eq!(
        original_date(&with_year("1994-05-02", 1994, 1994)),
        "1994/5/2"
    );
}

#[test]
fn placeholder_dates() {
    assert!(is_placeholder_date("2024/1/1"));
    assert!(!is_placeholder_date("2024/1/22"));
    assert!(!is_placeholder_date(""));
}

#[test]
fn only_empty_fields_are_filled() {
    let now = current(&[(Field::Genre, "Techno")]);
    let got: Vec<(Field, String)> = planned_changes(&record(), now, &Mapping::default(), false)
        .into_iter()
        .map(|c| (c.field, c.new))
        .collect();
    assert_eq!(
        got,
        [
            (Field::Label, "Planet Rhythm Records".to_owned()),
            (Field::CatalogNo, "PRRUK 108".to_owned()),
            (Field::ReleaseDate, "2024/11/15".to_owned()),
        ]
    );
}

#[test]
fn unmapped_fields_are_left_alone() {
    let mapping = Mapping::default()
        .with(Field::Label, None)
        .with(Field::CatalogNo, None)
        .with(Field::ReleaseDate, None);
    let changes = planned_changes(&record(), current(&[]), &mapping, false);
    assert_eq!(changes.len(), 1);
    assert_eq!(
        (changes[0].field, changes[0].new.as_str()),
        (Field::Genre, "Deep House")
    );
}

#[test]
fn styles_can_go_into_comment_2() {
    let changes = planned_changes(
        &record(),
        current(&[]),
        &only(Field::Comment2, Source::Styles),
        false,
    );
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].new, "Deep House, Minimal");
}

#[test]
fn a_placeholder_date_is_replaced_only_when_asked() {
    let mapping = only(Field::ReleaseDate, Source::ReleaseDate);
    let now = || current(&[(Field::ReleaseDate, "2024/1/1")]);
    assert_eq!(
        planned_changes(&record(), now(), &mapping, false),
        no_changes()
    );
    let changes = planned_changes(&record(), now(), &mapping, true);
    assert_eq!(
        (changes[0].old.as_str(), changes[0].new.as_str()),
        ("2024/1/1", "2024/11/15")
    );
}

#[test]
fn a_real_date_is_never_replaced() {
    let mapping = only(Field::ReleaseDate, Source::ReleaseDate);
    let now = current(&[(Field::ReleaseDate, "2023/6/2")]);
    assert_eq!(
        planned_changes(&record(), now, &mapping, true),
        no_changes()
    );
}

#[test]
fn a_placeholder_is_not_replaced_by_another_guess() {
    let reissue = with_year("2016", 2016, 1994);
    let mapping = only(Field::ReleaseDate, Source::OriginalDate);
    let now = current(&[(Field::ReleaseDate, "2016/1/1")]);
    assert_eq!(planned_changes(&reissue, now, &mapping, true), no_changes());
}

#[test]
fn a_date_source_never_fills_a_text_field() {
    let mapping = only(Field::Genre, Source::ReleaseDate);
    assert_eq!(
        planned_changes(&record(), current(&[]), &mapping, false),
        no_changes()
    );
    assert!(sources_for(Field::ReleaseDate).all(Source::is_date));
    assert!(!sources_for(Field::Genre).any(Source::is_date));
}

#[test]
fn mapping_falls_back_to_defaults_and_drops_unknown_sources() {
    let mapping = Mapping::read(|key| match key {
        "genre" => Some("nonsense".into()),
        "comment" => Some("styles".into()),
        _ => None,
    });
    assert_eq!(mapping.get(Field::Genre), None);
    assert_eq!(mapping.get(Field::Comment), Some(Source::Styles));
    assert_eq!(mapping.get(Field::Label), Field::Label.default_source());
}

#[test]
fn a_library_track_is_read_field_by_field() {
    let row = crate::TrackRow {
        genre: "Techno".into(),
        ..crate::TrackRow::default()
    };
    let changes = planned_for_row(&record(), &row, &Mapping::default(), false);
    assert!(changes.iter().all(|c| c.field != Field::Genre));
    assert_eq!(changes.len(), 3);
}

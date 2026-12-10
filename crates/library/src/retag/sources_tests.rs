use std::collections::HashMap;

use super::*;
use crate::retag::fields::{Field, Mapping, planned_changes};

fn discogs() -> Record {
    Record {
        release_id: 1,
        genres: vec!["Electronic".into()],
        styles: vec!["Techno".into()],
        label: "Planet Rhythm".into(),
        catno: "PRR 1".into(),
        country: "UK".into(),
        released: "2019-04-12".into(),
        year: Some(2019),
        original_year: Some(2019),
        origin: Vec::new(),
    }
}

fn catalogue(genres: &[&str]) -> CatalogueInfo {
    CatalogueInfo {
        album: "Album".into(),
        release_date: "2021-06-01".into(),
        label: "Ninja Tune".into(),
        genres: genres.iter().map(|g| (*g).to_owned()).collect(),
    }
}

#[test]
fn the_database_first_the_catalogue_where_it_has_nothing() {
    let no_label = Record {
        label: String::new(),
        released: "2019".into(),
        ..discogs()
    };
    let r = merge(
        Some(&no_label),
        Some(&catalogue(&["big beat"])),
        GenreOrder::default(),
    )
    .unwrap();
    assert_eq!(
        (r.label.as_str(), r.source_of(Attr::Label)),
        ("Ninja Tune", Provider::Catalogue)
    );
    assert_eq!(
        (r.year, r.source_of(Attr::Year)),
        (Some(2019), Provider::Discogs)
    );
    assert_eq!(r.styles, ["Techno"]);
    assert_eq!(r.source_of(Attr::Styles), Provider::Discogs);
}

#[test]
fn the_catalogue_alone_fills_date_and_label() {
    let r = merge(None, Some(&catalogue(&[])), GenreOrder::default()).unwrap();
    assert_eq!((r.released.as_str(), r.year), ("2021-06-01", Some(2021)));
    let changes = planned_changes(&r, |_| String::new(), &Mapping::default(), false);
    let date = changes
        .iter()
        .find(|c| c.field == Field::ReleaseDate)
        .unwrap();
    assert_eq!(
        (date.new.as_str(), date.provider),
        ("2021/6/1", Provider::Catalogue)
    );
    let label = changes.iter().find(|c| c.field == Field::Label).unwrap();
    assert_eq!(label.provider, Provider::Catalogue);
    assert!(changes.iter().all(|c| c.field != Field::Genre));
}

#[test]
fn genre_sources_in_the_users_order() {
    let cases = [
        (
            GenreOrder::DiscogsThenCatalogue,
            vec!["Techno"],
            vec!["Electronic"],
        ),
        (GenreOrder::CatalogueThenDiscogs, vec![], vec!["big beat"]),
        (GenreOrder::DiscogsOnly, vec!["Techno"], vec!["Electronic"]),
        (GenreOrder::CatalogueOnly, vec![], vec!["big beat"]),
    ];
    for (order, styles, genres) in cases {
        let r = merge(Some(&discogs()), Some(&catalogue(&["big beat"])), order).unwrap();
        assert_eq!(
            (r.styles, r.genres),
            (
                styles.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>(),
                genres.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>()
            ),
            "{order:?}"
        );
    }
}

#[test]
fn catalogue_only_genres_fill_nothing_when_it_has_none() {
    let r = merge(
        Some(&discogs()),
        Some(&catalogue(&[])),
        GenreOrder::CatalogueOnly,
    )
    .unwrap();
    assert!(r.styles.is_empty() && r.genres.is_empty());
}

#[test]
fn merged_records_cover_either_source() {
    let d = HashMap::from([("/a", discogs())]);
    let s = HashMap::from([("/b", catalogue(&[]))]);
    let got = merged(&d, &s, GenreOrder::default());
    let mut keys: Vec<_> = got.keys().copied().collect();
    keys.sort_unstable();
    assert_eq!(keys, ["/a", "/b"]);
}

#[test]
fn only_a_sure_search_fills_and_a_distributor_is_no_label() {
    let details = TrackDetails {
        label: "Believe".into(),
        release_date: "2020".into(),
        sure: true,
        ..TrackDetails::default()
    };
    let info = CatalogueInfo::from_details(&details).unwrap();
    assert_eq!(info.label, "");
    assert!(info.settles());
    let unsure = TrackDetails {
        sure: false,
        ..details
    };
    assert_eq!(CatalogueInfo::from_details(&unsure), None);
    assert!(!CatalogueInfo::default().settles());
}

#[test]
fn stored_order_names_round_trip() {
    for order in GenreOrder::ALL {
        assert_eq!(GenreOrder::from_key(order.key()), order);
    }
    assert_eq!(GenreOrder::from_key("x"), GenreOrder::DiscogsThenCatalogue);
    for (earlier, order) in [
        ("discogs,spotify", GenreOrder::DiscogsThenCatalogue),
        ("spotify,discogs", GenreOrder::CatalogueThenDiscogs),
        ("spotify", GenreOrder::CatalogueOnly),
    ] {
        assert_eq!(GenreOrder::from_key(earlier), order, "{earlier}");
    }
}

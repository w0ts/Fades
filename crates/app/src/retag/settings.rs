//! How lookups fill the library: one source per field, and the lookup's options.
//! Kept in the settings file; the keys are in [`super::secrets`].

use std::collections::BTreeMap;

use fades_library::retag::fields::{Field, Mapping, Source};
use fades_library::retag::regions::Region;
use fades_library::retag::sources::GenreOrder;
use serde::{Deserialize, Serialize};

use crate::i18n::tr;

/// The key file an earlier version may have left in the data folder: a
/// secret still, which a backup must not take.
pub(crate) const EARLIER_KEY_FILE: &str = "spotify.json";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RetagSettings {
    /// A source key per field key; "" leaves the field alone; a field not here
    /// takes its default source.
    pub mapping: BTreeMap<String, String>,
    /// A January 1st release date is a placeholder a real date replaces.
    pub replace_placeholder_dates: bool,
    /// Fetch every release for its exact date (one more request per track).
    pub exact_dates: bool,
    /// The preferred region among a record's releases.
    pub region: String,
    /// The sources tried for genre and style, in order.
    pub genre_sources: String,
}

impl Default for RetagSettings {
    fn default() -> Self {
        Self {
            mapping: BTreeMap::new(),
            replace_placeholder_dates: false,
            exact_dates: false,
            region: Region::Europe.key().to_owned(),
            genre_sources: GenreOrder::default().key().to_owned(),
        }
    }
}

impl RetagSettings {
    pub fn mapping(&self) -> Mapping {
        Mapping::read(|key| self.mapping.get(key).cloned())
    }

    pub fn set_source(&mut self, field: Field, source: Option<Source>) {
        self.mapping.insert(
            field.key().to_owned(),
            source.map_or("", Source::key).to_owned(),
        );
    }

    pub fn region(&self) -> Region {
        Region::from_key(&self.region)
    }

    pub fn genre_order(&self) -> GenreOrder {
        GenreOrder::from_key(&self.genre_sources)
    }
}

/// A field as the settings name it.
pub fn field_name(field: Field) -> &'static str {
    match field {
        Field::Genre => "Genre",
        Field::Comment => "Comment",
        Field::Comment2 => "Comment 2",
        Field::Label => "Label",
        Field::CatalogNo => "Catalog No.",
        Field::ReleaseDate => "Release Date",
    }
}

pub fn source_name(source: Source) -> &'static str {
    match source {
        Source::Style => "First style (Deep House)",
        Source::Styles => "All styles (Deep House, Minimal)",
        Source::Genre => "First genre (Electronic)",
        Source::Genres => "All genres (Electronic, Pop)",
        Source::GenreStyle => "Genre / style (Electronic / Deep House)",
        Source::Label => "Label",
        Source::Catno => "Catalog number",
        Source::Country => "Country",
        Source::OriginalDate => "Original release (earliest pressing)",
        Source::ReleaseDate => "This release's date",
    }
}

pub fn region_name(region: Region) -> &'static str {
    match region {
        Region::Any => "Any",
        Region::Europe => "Europe",
        Region::Uk => "UK",
        Region::NorthAmerica => "North America",
        Region::Japan => "Japan",
        Region::Asia => "Asia",
        Region::LatinAmerica => "Latin America",
        Region::Oceania => "Oceania",
    }
}

/// `order` as the settings name it, `catalogue` the add-on's catalogue's name.
pub fn genre_order_name(order: GenreOrder, catalogue: &str) -> String {
    let (first, then) = match order {
        GenreOrder::DiscogsThenCatalogue => ("Discogs", Some(catalogue)),
        GenreOrder::CatalogueThenDiscogs => (catalogue, Some("Discogs")),
        GenreOrder::DiscogsOnly => ("Discogs", None),
        GenreOrder::CatalogueOnly => (catalogue, None),
    };
    match then {
        Some(then) => format!("{first}{}{then}", tr(", then ")),
        None => format!("{first}{}", tr(" only")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn out_of_the_box_the_usual_fields_are_filled_from_europe() {
        let s = RetagSettings::default();
        assert_eq!(s.mapping(), Mapping::default());
        assert_eq!(s.region(), Region::Europe);
        assert_eq!(s.genre_order(), GenreOrder::DiscogsThenCatalogue);
    }

    #[test]
    fn genre_orders_kept_by_earlier_versions_still_read() {
        for (kept, order) in [
            ("discogs,spotify", GenreOrder::DiscogsThenCatalogue),
            ("spotify,discogs", GenreOrder::CatalogueThenDiscogs),
            ("spotify", GenreOrder::CatalogueOnly),
            ("discogs", GenreOrder::DiscogsOnly),
            ("someone-else", GenreOrder::DiscogsThenCatalogue),
        ] {
            let s: RetagSettings =
                serde_json::from_str(&format!(r#"{{"genre_sources": "{kept}"}}"#)).unwrap();
            assert_eq!(s.genre_order(), order, "{kept}");
        }
        assert_eq!(
            genre_order_name(GenreOrder::CatalogueThenDiscogs, "Elsewhere"),
            "Elsewhere, then Discogs"
        );
    }

    #[test]
    fn a_field_left_alone_stays_alone_after_a_round_trip() {
        let mut s = RetagSettings::default();
        s.set_source(Field::Genre, None);
        s.set_source(Field::Comment, Some(Source::Country));
        let back: RetagSettings =
            serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
        assert_eq!(back.mapping().get(Field::Genre), None);
        assert_eq!(back.mapping().get(Field::Comment), Some(Source::Country));
        assert_eq!(back.mapping().get(Field::Label), Some(Source::Label));
    }

    #[test]
    fn missing_or_unknown_values_read_as_the_defaults() {
        let s: RetagSettings = serde_json::from_str(r#"{"region": "mars"}"#).unwrap();
        assert_eq!(s.region(), Region::Any);
        assert!(!s.exact_dates);
        assert_eq!(s.genre_order(), GenreOrder::DiscogsThenCatalogue);
    }
}

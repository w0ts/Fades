//! Which pressing of a record to prefer when several fit equally: the format a DJ
//! most likely bought, then the preferred region, then worldwide.

use serde_json::Value;

use super::json;
use super::text::casefold;

/// A preferred region for records released per country.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Region {
    Any,
    #[default]
    Europe,
    Uk,
    NorthAmerica,
    Japan,
    Asia,
    LatinAmerica,
    Oceania,
}

impl Region {
    pub const ALL: [Self; 8] = [
        Self::Any,
        Self::Europe,
        Self::Uk,
        Self::NorthAmerica,
        Self::Japan,
        Self::Asia,
        Self::LatinAmerica,
        Self::Oceania,
    ];

    /// The stored name; "" is any region.
    pub fn key(self) -> &'static str {
        match self {
            Self::Any => "",
            Self::Europe => "europe",
            Self::Uk => "uk",
            Self::NorthAmerica => "north_america",
            Self::Japan => "japan",
            Self::Asia => "asia",
            Self::LatinAmerica => "latin_america",
            Self::Oceania => "oceania",
        }
    }

    /// A stored name back; an unknown one means any region.
    pub fn from_key(key: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|r| r.key() == key)
            .unwrap_or(Self::Any)
    }

    /// The database's country names in this region, lower case.
    pub fn countries(self) -> &'static [&'static str] {
        match self {
            Self::Any => &[],
            Self::Europe => &[
                "europe",
                "uk & europe",
                "uk",
                "uk & ireland",
                "ireland",
                "germany",
                "france",
                "netherlands",
                "belgium",
                "benelux",
                "italy",
                "spain",
                "portugal",
                "sweden",
                "denmark",
                "norway",
                "finland",
                "scandinavia",
                "switzerland",
                "austria",
                "germany, austria, & switzerland",
                "poland",
                "czech republic",
                "greece",
                "hungary",
                "romania",
                "croatia",
                "slovenia",
                "slovakia",
                "estonia",
                "latvia",
                "lithuania",
                "iceland",
                "luxembourg",
                "bulgaria",
                "serbia",
                "ukraine",
                "russia",
            ],
            Self::Uk => &["uk", "uk & europe", "uk & ireland", "uk & us"],
            Self::NorthAmerica => &[
                "us",
                "usa & canada",
                "canada",
                "uk & us",
                "usa, canada & europe",
            ],
            Self::Japan => &["japan"],
            Self::Asia => &[
                "japan",
                "south korea",
                "korea",
                "china",
                "taiwan",
                "hong kong",
                "singapore",
                "malaysia",
                "thailand",
                "indonesia",
                "philippines",
                "india",
                "vietnam",
                "asia",
            ],
            Self::LatinAmerica => &[
                "brazil",
                "argentina",
                "mexico",
                "chile",
                "colombia",
                "peru",
                "venezuela",
            ],
            Self::Oceania => &[
                "australia",
                "new zealand",
                "australia & new zealand",
                "australasia",
            ],
        }
    }
}

/// 0 for a digital release, 1 CD, 2 vinyl, 3 anything else (a search result).
pub fn format_rank(result: &Value) -> u8 {
    json::strings(result, "format")
        .iter()
        .map(|f| match casefold(f).as_str() {
            "file" => 0,
            "cd" | "cdr" => 1,
            "vinyl" => 2,
            _ => 3,
        })
        .min()
        .unwrap_or(3)
}

/// 0 in the preferred region, 1 worldwide, 2 elsewhere; always 0 for any region.
pub fn region_rank(result: &Value, region: Region) -> u8 {
    let countries = region.countries();
    if countries.is_empty() {
        return 0;
    }
    let country = casefold(&json::text(result, "country"));
    if countries.contains(&country.as_str()) {
        0
    } else if country == "worldwide" {
        1
    } else {
        2
    }
}

/// Among equally good releases: format first, then region.
pub fn release_preference(result: &Value, region: Region) -> (u8, u8) {
    (format_rank(result), region_rank(result, region))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn formats_rank_digital_then_cd_then_vinyl() {
        assert_eq!(format_rank(&json!({"format": ["File", "WAV", "EP"]})), 0);
        assert_eq!(format_rank(&json!({"format": ["CD", "Album"]})), 1);
        assert_eq!(format_rank(&json!({"format": ["Vinyl", "12\""]})), 2);
        assert_eq!(format_rank(&json!({"format": ["Cassette"]})), 3);
        assert_eq!(format_rank(&json!({})), 3);
    }

    #[test]
    fn regions_round_trip_and_unknown_is_any() {
        for region in Region::ALL {
            assert_eq!(Region::from_key(region.key()), region);
        }
        assert_eq!(Region::from_key("mars"), Region::Any);
        assert_eq!(Region::default(), Region::Europe);
    }

    #[test]
    fn worldwide_comes_after_the_region() {
        let at = |c: &str| region_rank(&json!({ "country": c }), Region::Europe);
        assert_eq!((at("Germany"), at("Worldwide"), at("US")), (0, 1, 2));
        assert_eq!(region_rank(&json!({"country": "US"}), Region::Any), 0);
    }
}

//! A library track's analysis, as a drive's file keeps it: what Next reads
//! of it, taken from the same sources (`matching::rank::Pool::build`).

use std::collections::HashMap;

use super::{Sound, TrackAnalysis};
use crate::matching::dims::{DIMS, Kind};
use crate::matching::meta;
use crate::matching::rank::STYLE_PREFIX;
use crate::measures::Measures;
use crate::retag::fields::Record;
use crate::{Library, TrackRow};

/// What the drive's file keeps of the scalar `key` of `row`.
fn scalar(
    key: &str,
    measure: &str,
    row: &TrackRow,
    (measures, matched, streamed): (&Measures, Option<&Record>, Option<&str>),
) -> Option<f64> {
    match key {
        "rating" => Some(meta::stars(row)),
        "year" => meta::year(row, matched, streamed).map(|y| y as f64),
        "imported" => meta::import_day(row).map(|d| d as f64),
        _ => measures.get(measure)?.get(&row.id).copied(),
    }
}

/// The analysis of `row`, from what the library holds of it.
pub fn of_row(
    row: &TrackRow,
    measures: &Measures,
    matched: Option<&Record>,
    streamed: Option<&str>,
    sound: Option<Sound>,
) -> TrackAnalysis {
    let values = DIMS
        .iter()
        .filter(|d| d.kind == Kind::Scalar)
        .filter_map(|d| {
            let v = scalar(d.key, d.measure, row, (measures, matched, streamed))?;
            Some((d.measure.to_owned(), v))
        })
        .collect();
    let styles = measures
        .iter()
        .filter_map(|(name, by_track)| {
            let style = name.strip_prefix(STYLE_PREFIX)?;
            let p = *by_track.get(&row.id)?;
            (p > 0.0).then(|| (style.trim().to_lowercase(), p))
        })
        .collect();
    TrackAnalysis {
        bpm: row.bpm.filter(|b| *b > 0.0),
        key: row.musical_key.filter(|k| *k < 24),
        genre: meta::genre(row, matched),
        label: meta::label(row, matched),
        styles,
        measures: values,
        sound,
    }
}

/// The analysis of the library's tracks `ids`, by track; `model` names the
/// similarity model whose vectors go with them. Tracks it cannot read are
/// left out.
pub fn from_library(lib: &Library, ids: &[i64], model: &str) -> HashMap<i64, TrackAnalysis> {
    let measures = lib.measures().unwrap_or_default();
    let lookups = lib.lookups().unwrap_or_default();
    let matched = crate::retag::store::matched_records(&lookups);
    let catalogue = lib.catalogue_rows().unwrap_or_default();
    let streamed: HashMap<i64, String> = crate::retag::store::catalogue_infos(&catalogue)
        .into_iter()
        .map(|(id, info)| (id, info.release_date))
        .collect();
    let mut sounds = lib.sounds(model).unwrap_or_default();
    ids.iter()
        .filter_map(|&id| {
            let row = lib.track(id).ok().flatten()?;
            let sound = sounds.remove(&id).map(|vector| Sound {
                model: model.to_owned(),
                vector,
            });
            let analysis = of_row(
                &row,
                &measures,
                matched.get(&id),
                streamed.get(&id).map(String::as_str),
                sound,
            );
            Some((id, analysis))
        })
        .collect()
}

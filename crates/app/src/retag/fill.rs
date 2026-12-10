//! Filling the library from the lookups: every change a fill would make, per track
//! and field, and at the end only the fields that still hold what the plan saw.

use std::collections::{HashMap, HashSet};
use std::hash::BuildHasher;

use fades_library::retag::fields::{Change, Field, Mapping, Record, planned_for_row};
use fades_library::{TextField, TrackRow};

/// One track's changes, ticked to be written.
#[derive(Debug, Clone, PartialEq)]
pub struct TrackFill {
    pub track_id: i64,
    /// "Artist — Title".
    pub name: String,
    pub changes: Vec<Change>,
    pub ticked: bool,
    /// The release the values come from, on discogs.com.
    pub release_id: i64,
}

pub fn text_field(field: Field) -> TextField {
    match field {
        Field::Genre => TextField::Genre,
        Field::Comment => TextField::Comment,
        Field::Comment2 => TextField::Comment2,
        Field::Label => TextField::Label,
        Field::CatalogNo => TextField::CatalogNo,
        Field::ReleaseDate => TextField::ReleaseDate,
    }
}

/// The changes the merged records would make to `tracks` (all ticked), in artist
/// and title order; tracks with nothing to change are left out.
pub fn plan<S: BuildHasher>(
    tracks: &[TrackRow],
    records: &HashMap<i64, Record, S>,
    mapping: Mapping,
    replace_placeholder_dates: bool,
) -> Vec<TrackFill> {
    let mut plan: Vec<(&TrackRow, Vec<Change>, i64)> = tracks
        .iter()
        .filter_map(|t| {
            let record = records.get(&t.id)?;
            let changes = planned_for_row(record, t, &mapping, replace_placeholder_dates);
            (!changes.is_empty()).then_some((t, changes, record.release_id))
        })
        .collect();
    plan.sort_by_cached_key(|(t, ..)| (t.artist.to_lowercase(), t.title.to_lowercase()));
    plan.into_iter()
        .map(|(t, changes, release_id)| TrackFill {
            track_id: t.id,
            name: format!("{} — {}", t.artist, t.title),
            changes,
            ticked: true,
            release_id,
        })
        .collect()
}

/// What to write for one ticked track now: a field the user changed since the
/// plan was made is left as it is.
pub fn edits(fill: &TrackFill, now: &TrackRow) -> Vec<(TextField, String)> {
    if !fill.ticked {
        return Vec::new();
    }
    fill.changes
        .iter()
        .filter(|c| c.field.of(now).trim() == c.old)
        .map(|c| (text_field(c.field), c.new.clone()))
        .collect()
}

/// The tracks a fill covers: `only` when given, else every track.
pub fn covered<'a, S: BuildHasher>(
    tracks: &'a [TrackRow],
    only: Option<&'a HashSet<i64, S>>,
) -> impl Iterator<Item = &'a TrackRow> {
    tracks
        .iter()
        .filter(move |t| only.is_none_or(|ids| ids.contains(&t.id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(id: i64, artist: &str, label: &str) -> TrackRow {
        TrackRow {
            id,
            artist: artist.into(),
            title: "Song".into(),
            label: label.into(),
            ..TrackRow::default()
        }
    }

    fn record() -> Record {
        Record {
            label: "Warp".into(),
            catno: "WAP 1".into(),
            release_id: 42,
            styles: vec!["Techno".into()],
            ..Record::default()
        }
    }

    #[test]
    fn only_empty_fields_are_planned_in_artist_order() {
        let tracks = [track(1, "b", ""), track(2, "A", "Mine"), track(3, "c", "")];
        let records: HashMap<i64, Record> = [(1, record()), (2, record())].into();
        let plan = plan(&tracks, &records, Mapping::default(), false);
        assert_eq!(plan.iter().map(|f| f.track_id).collect::<Vec<_>>(), [2, 1]);
        let fields: Vec<Field> = plan[0].changes.iter().map(|c| c.field).collect();
        assert_eq!(
            fields,
            [Field::Genre, Field::CatalogNo],
            "the label is the user's"
        );
        assert!(plan.iter().all(|f| f.ticked));
        assert!(
            plan.iter().all(|f| f.release_id == 42),
            "each track links to its release"
        );
    }

    #[test]
    fn a_field_changed_since_the_plan_is_left_alone() {
        let tracks = [track(1, "a", "")];
        let records: HashMap<i64, Record> = [(1, record())].into();
        let mut fill = plan(&tracks, &records, Mapping::default(), false).remove(0);
        let mut now = tracks[0].clone();
        now.label = "Typed meanwhile".into();
        let written = edits(&fill, &now);
        assert!(written.iter().all(|(f, _)| *f != TextField::Label));
        assert!(written.contains(&(TextField::CatalogNo, "WAP 1".into())));
        fill.ticked = false;
        assert_eq!(edits(&fill, &now), []);
    }

    #[test]
    fn a_fill_can_cover_only_some_tracks() {
        let tracks = [track(1, "a", ""), track(2, "b", "")];
        let only: HashSet<i64> = [2].into();
        let ids: Vec<i64> = covered(&tracks, Some(&only)).map(|t| t.id).collect();
        assert_eq!(ids, [2]);
        assert_eq!(covered::<std::hash::RandomState>(&tracks, None).count(), 2);
    }
}

use fades_analysis::Analysis;
use fades_engine::{HOTCUES, HotcuePoint};
use fades_formats::nml::MusicalKey;
use fades_formats::tempo::TempoMap;
use fades_library::external::ExternalTrack;
use fades_library::{AnalysisUpdate, CuePoint, TrackRow};

use crate::deck_view::{LoadRequest, Names};

pub fn load_request(track: &TrackRow, cues: &[CuePoint], cue_to_marker: bool) -> LoadRequest {
    let path = fades_library::drives::file_part(&track.path);
    let mut request = LoadRequest::file(path.into());
    if !track.title.is_empty() {
        request.name = if track.artist.is_empty() {
            track.title.clone()
        } else {
            format!("{} - {}", track.artist, track.title)
        };
        request.title.clone_from(&track.title);
    }
    request.artist.clone_from(&track.artist);
    request.comment.clone_from(&track.comment);
    request.track_id = Some(track.id);
    request.tempo = fades_library::grid::track_map(track, cues);
    request.grid_stored = track.grid_map.is_some();
    request.cue_s = load_cue(cues).filter(|_| cue_to_marker);
    request.cues = cues.to_vec();
    request.key_text = (!track.key_text.is_empty()).then(|| track.key_text.clone());
    request.lufs = track.lufs;
    request.locked = track.locked;
    request.cover = crate::covers::source(track, &crate::covers::store_dir());
    request
}

/// Where a track loads: at its load point, on a pad or not, and without
/// one at its first memory cue.
pub fn load_cue(cues: &[CuePoint]) -> Option<f64> {
    let first = |wanted: fn(&CuePoint) -> bool| cues.iter().find(|c| wanted(c));
    first(|c| c.kind == CuePoint::LOAD)
        .or_else(|| first(|c| c.hotcue.is_none() && c.kind == CuePoint::CUE))
        .map(|c| c.start_s)
}

/// The twin of `load_request` for a guest's track: it loads the same way,
/// with no library track behind it (`track_id` stays `None`: nothing of it
/// is stored).
pub fn guest_request(track: &ExternalTrack, cue_to_marker: bool) -> LoadRequest {
    let row = TrackRow {
        path: track.path.clone(),
        title: track.title.clone(),
        artist: track.artist.clone(),
        comment: track.comment.clone(),
        key_text: track.key_text.clone(),
        bpm: track.grid.as_ref().map(|g| g.bpm),
        grid_anchor_s: track.grid.as_ref().map(|g| g.anchor_s),
        ..TrackRow::default()
    };
    let markers = track.grid.iter().flat_map(|g| &g.markers_s);
    let cues: Vec<CuePoint> = track
        .cues
        .iter()
        .cloned()
        .chain(markers.map(|&start_s| CuePoint {
            kind: CuePoint::GRID,
            name: String::new(),
            start_s,
            len_s: 0.0,
            hotcue: None,
            display_order: 0,
            repeats: -1,
            color: None,
        }))
        .collect();
    let mut request = load_request(&row, &cues, cue_to_marker);
    request.track_id = None;
    request
}

/// `request` of a file outside the library with what its tags say (`tags`),
/// as a library track shows it.
pub fn with_tags(request: LoadRequest, tags: &ExternalTrack) -> LoadRequest {
    let tagged = guest_request(tags, false);
    LoadRequest {
        name: tagged.name,
        title: tagged.title,
        artist: tagged.artist,
        comment: tagged.comment,
        key_text: tagged.key_text,
        names: Names::Given,
        ..request
    }
}

/// The grid an analysis gives a deck that holds `old`: the tempo map it
/// stored for a track whose tempo changes, else its tempo, and its anchor
/// or else the old one; the old markers stay (`TempoMap::retimed`).
pub fn analysed_grid(g: &crate::browser::AnalysedGrid, old: Option<&TempoMap>) -> Option<TempoMap> {
    if let Some(map) = &g.map {
        return Some(map.clone());
    }
    let bpm = g.bpm?;
    match old {
        Some(old) => old.retimed(bpm, g.anchor_s.unwrap_or(old.anchors()[0].time_s)),
        None => TempoMap::constant(bpm, g.anchor_s?),
    }
}

pub fn analysis_update(analysis: &Analysis, keep_grid: bool, known_key: bool) -> AnalysisUpdate {
    let grid = analysis.beatgrid.filter(|_| !keep_grid);
    let key = analysis.key.filter(|_| !known_key);
    AnalysisUpdate {
        bpm: grid.map(|g| g.bpm),
        grid_anchor_s: grid.map(|g| g.anchor_s),
        musical_key: key.map(fades_analysis::Key::nml_value),
        key_text: key
            .and_then(|k| MusicalKey::from_value(k.nml_value()))
            .map(MusicalKey::open_key),
        lufs: analysis
            .loudness
            .map(|l| l.integrated_lufs)
            .filter(|l| l.is_finite()),
        duration_s: None,
        replace_locked: false,
    }
}

pub fn batch_update(analysis: &Analysis, parts: &crate::analysis_queue::Parts) -> AnalysisUpdate {
    let full = analysis_update(analysis, false, false);
    AnalysisUpdate {
        bpm: full.bpm.filter(|_| parts.bpm || parts.grid),
        grid_anchor_s: full.grid_anchor_s.filter(|_| parts.grid),
        musical_key: full.musical_key.filter(|_| parts.key),
        key_text: full.key_text.filter(|_| parts.key),
        lufs: full.lufs.filter(|_| parts.gain),
        duration_s: None,
        replace_locked: parts.replace_locked,
    }
}

pub type HotcueSet = [Option<HotcuePoint>; HOTCUES];

/// What the hotcue watch follows on a deck with a guest's track: no
/// library track has this id.
pub const GUEST_TRACK: i64 = -1;

pub struct Watch {
    track_id: i64,
    after_generation: u64,
    last: Option<HotcueSet>,
}

impl Watch {
    pub fn new(track_id: i64, generation: u64) -> Self {
        Self {
            track_id,
            after_generation: generation,
            last: None,
        }
    }

    pub fn observe(
        &mut self,
        track_id: i64,
        generation: u64,
        loaded: bool,
        hotcues: HotcueSet,
    ) -> Option<HotcueSet> {
        if self.track_id != track_id {
            *self = Self::new(track_id, generation);
        }
        if generation <= self.after_generation || !loaded || self.last == Some(hotcues) {
            return None;
        }
        let baseline = self.last.is_none();
        self.last = Some(hotcues);
        (!baseline).then_some(hotcues)
    }
}

/// The key and loudness a deck holding `track` takes when the library's
/// values changed (an analysis, a rescan): `None` for one the library does
/// not have, which the deck then keeps as it is.
pub fn loaded_facts(track: &TrackRow) -> (Option<String>, Option<f64>) {
    let key = (!track.key_text.is_empty()).then(|| track.key_text.clone());
    (key, track.lufs.filter(|l| l.is_finite()))
}

pub fn duplicate_source(
    target: usize,
    decks: impl Iterator<Item = (Option<i64>, bool)>,
    track: i64,
) -> Option<usize> {
    let mut found = None;
    for (d, (id, playing)) in decks.enumerate() {
        if d == target || id != Some(track) {
            continue;
        }
        if playing {
            return Some(d);
        }
        found = found.or(Some(d));
    }
    found
}

#[cfg(test)]
mod tests {
    use fades_engine::CueKind;

    use super::*;

    #[test]
    fn a_loaded_deck_takes_the_stored_key_and_loudness_it_has() {
        let row = TrackRow {
            key_text: "8A".into(),
            lufs: Some(-9.5),
            ..TrackRow::default()
        };
        assert_eq!(loaded_facts(&row), (Some("8A".into()), Some(-9.5)));
        let none = TrackRow {
            lufs: Some(f64::NAN),
            ..TrackRow::default()
        };
        assert_eq!(loaded_facts(&none), (None, None), "nothing to give");
    }

    #[test]
    fn duplicates_the_deck_with_the_same_track_preferring_a_playing_one() {
        let decks = [
            (Some(7), false),
            (None, false),
            (Some(7), true),
            (Some(9), true),
        ];
        assert_eq!(duplicate_source(1, decks.into_iter(), 7), Some(2));
        assert_eq!(duplicate_source(2, decks.into_iter(), 7), Some(0));
        assert_eq!(duplicate_source(0, decks.into_iter(), 9), Some(3));
        assert_eq!(duplicate_source(3, decks.into_iter(), 9), None);
        assert_eq!(duplicate_source(1, decks.into_iter(), 5), None);
    }

    #[test]
    fn hotcues_are_saved_only_for_user_changes_of_the_loaded_track() {
        let none: HotcueSet = [None; HOTCUES];
        let cue = |start_s| {
            Some(HotcuePoint {
                start_s,
                kind: CueKind::Cue,
                loop_s: None,
            })
        };
        let mut old = none;
        old[0] = cue(10.0);
        let mut restored = none;
        restored[2] = cue(5.0);
        let mut edited = restored;
        edited[3] = cue(8.0);

        let mut w = Watch::new(7, 4);
        assert_eq!(
            w.observe(7, 4, true, old),
            None,
            "old track's points never stored"
        );
        assert_eq!(
            w.observe(7, 5, true, restored),
            None,
            "baseline from the library"
        );
        assert_eq!(w.observe(7, 5, true, restored), None);
        assert_eq!(w.observe(7, 5, true, edited), Some(edited));
        assert_eq!(w.observe(8, 5, true, edited), None);
        assert_eq!(w.observe(8, 6, true, none), None);
    }

    fn cue(kind: i32, start_s: f64, len_s: f64, hotcue: Option<u8>) -> CuePoint {
        CuePoint {
            kind,
            name: String::new(),
            start_s,
            len_s,
            hotcue,
            display_order: 0,
            repeats: -1,
            color: None,
        }
    }

    #[test]
    fn a_library_track_loads_with_its_names_grid_hotcues_and_cue() {
        let track = TrackRow {
            id: 4,
            path: "/m/a.mp3#2".into(),
            title: "Track".into(),
            artist: "Artist".into(),
            bpm: Some(128.0),
            grid_anchor_s: Some(0.1),
            key_text: "6m".into(),
            ..TrackRow::default()
        };
        let cues = [
            cue(CuePoint::CUE, 1.0, 0.0, Some(0)),
            cue(CuePoint::LOOP, 2.0, 4.0, Some(1)),
            cue(CuePoint::LOAD, 3.0, 0.0, None),
            cue(CuePoint::CUE, 5.0, 0.0, None),
            cue(CuePoint::CUE, 6.0, 0.0, Some(20)),
            cue(CuePoint::FADE_IN, 7.0, 0.0, Some(2)),
        ];
        let r = load_request(&track, &cues, true);
        assert_eq!(r.path, std::path::PathBuf::from("/m/a.mp3"));
        assert_eq!(r.name, "Artist - Track");
        assert_eq!(r.track_id, Some(4));
        assert_eq!(r.tempo, TempoMap::constant(128.0, 0.1));
        assert!(!r.grid_stored);
        assert_eq!(r.cues, cues);
        assert_eq!(r.cue_s, Some(3.0), "the load point");
        assert_eq!(r.key_text.as_deref(), Some("6m"));
        assert_eq!(load_request(&track, &cues, false).cue_s, None);
    }

    #[test]
    fn a_track_loads_at_its_load_point_even_on_a_pad_or_else_its_first_memory_cue() {
        let on_pad = [
            cue(CuePoint::CUE, 1.0, 0.0, None),
            cue(CuePoint::LOAD, 4.0, 0.0, Some(3)),
        ];
        assert_eq!(load_cue(&on_pad), Some(4.0), "the load point wins");
        let none = [
            cue(CuePoint::CUE, 1.0, 0.0, Some(0)),
            cue(CuePoint::FADE_IN, 2.0, 0.0, None),
            cue(CuePoint::CUE, 3.0, 0.0, None),
        ];
        assert_eq!(load_cue(&none), Some(3.0), "the first memory cue");
        assert_eq!(load_cue(&none[..2]), None, "a hotcue is not a load cue");
    }

    #[test]
    fn a_guest_track_loads_like_a_library_one_without_its_id() {
        let track = ExternalTrack {
            path: "/Volumes/KEY/a.mp3".into(),
            title: "Track".into(),
            artist: "Guest".into(),
            key_text: "8A".into(),
            grid: Some(fades_library::external::Grid {
                bpm: 126.0,
                anchor_s: 0.2,
                markers_s: vec![60.0],
            }),
            cues: vec![cue(CuePoint::CUE, 1.0, 0.0, Some(0))],
            ..ExternalTrack::default()
        };
        let r = guest_request(&track, true);
        assert_eq!(r.track_id, None);
        assert_eq!(r.name, "Guest - Track");
        assert_eq!(
            r.tempo,
            TempoMap::constant(126.0, 0.2),
            "markers off the pads are not read"
        );
        assert_eq!(r.key_text.as_deref(), Some("8A"));
        assert_eq!(r.cues.len(), 2);
        assert_eq!((r.cues[1].kind, r.cues[1].start_s), (CuePoint::GRID, 60.0));
        assert_eq!(
            r.cover,
            crate::covers::Source::File("/Volumes/KEY/a.mp3".into()),
            "read from the file, kept in memory"
        );
        let plain = guest_request(&ExternalTrack::default(), true);
        assert_eq!((plain.tempo, plain.key_text), (None, None));
    }

    #[test]
    fn analysed_tempo_keeps_the_old_marker_unless_the_grid_was_set() {
        let old = TempoMap::constant(120.0, 0.3).unwrap();
        let marked = TempoMap::from_legacy(120.0, 0.3, &[60.2]).unwrap();
        let g = |bpm, anchor_s| crate::browser::AnalysedGrid {
            track: 1,
            bpm,
            anchor_s,
            map: None,
            unasked: false,
        };
        let tempo = analysed_grid(&g(Some(126.0), None), Some(&old)).unwrap();
        assert_eq!(tempo, TempoMap::constant(126.0, 0.3).unwrap());
        let grid = analysed_grid(&g(Some(126.0), Some(0.1)), Some(&old)).unwrap();
        assert_eq!(grid, TempoMap::constant(126.0, 0.1).unwrap());
        assert_eq!(analysed_grid(&g(Some(126.0), None), None), None);
        assert_eq!(analysed_grid(&g(None, Some(0.1)), Some(&old)), None);
        let kept = analysed_grid(&g(Some(126.0), Some(0.1)), Some(&marked)).unwrap();
        assert_eq!(
            kept,
            TempoMap::from_legacy(126.0, 0.1, &[60.2]).unwrap(),
            "the marker stays"
        );
        let changing = TempoMap::from_legacy(124.0, 0.2, &[61.0]).unwrap();
        let found = crate::browser::AnalysedGrid {
            map: Some(changing.clone()),
            ..g(Some(124.0), Some(0.2))
        };
        assert_eq!(analysed_grid(&found, Some(&marked)), Some(changing));
    }

    #[test]
    fn a_track_loads_with_its_markers_or_its_stored_map() {
        let track = TrackRow {
            bpm: Some(128.0),
            grid_anchor_s: Some(0.1),
            ..TrackRow::default()
        };
        let cues = [
            cue(CuePoint::GRID, 0.1, 0.0, None),
            cue(CuePoint::GRID, 61.3, 0.0, Some(4)),
        ];
        let r = load_request(&track, &cues, true);
        assert_eq!(r.tempo, TempoMap::from_legacy(128.0, 0.1, &[61.3]));
        let map = TempoMap::constant(126.0, 0.4).unwrap();
        let stored = TrackRow {
            grid_map: Some(map.clone()),
            ..track
        };
        let r = load_request(&stored, &cues, true);
        assert_eq!(r.tempo, Some(map));
        assert!(r.grid_stored);
    }

    #[test]
    fn untitled_tracks_keep_the_file_name_and_zero_bpm_means_no_grid() {
        let track = TrackRow {
            path: "/m/Some File.flac".into(),
            bpm: Some(0.0),
            grid_anchor_s: Some(0.0),
            ..TrackRow::default()
        };
        let r = load_request(&track, &[], true);
        assert_eq!(r.name, "Some File");
        assert_eq!(r.tempo, None);
    }

    #[test]
    fn analysis_keeps_a_locked_grid_and_a_known_key() {
        let analysis = Analysis {
            beatgrid: Some(fades_analysis::Beatgrid {
                bpm: 124.0,
                anchor_s: 0.5,
            }),
            tempo_map: None,
            key: Some(fades_analysis::Key::from_nml_value(21).unwrap()),
            loudness: None,
        };
        let all = analysis_update(&analysis, false, false);
        assert_eq!((all.bpm, all.grid_anchor_s), (Some(124.0), Some(0.5)));
        assert_eq!(all.musical_key, Some(21));
        assert!(all.key_text.is_some());
        let kept = analysis_update(&analysis, true, true);
        assert_eq!(
            (kept.bpm, kept.musical_key, kept.key_text),
            (None, None, None)
        );
    }
}

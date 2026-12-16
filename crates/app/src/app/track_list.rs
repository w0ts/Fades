//! Track lists in the app: what the decks put on the master while an audio
//! recording runs, handed to its recorder.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use fades_engine::{DECKS, EngineState};

use crate::App;
use crate::deck_view::DeckView;
use crate::set_file::TrackEntry;
use crate::timecode::counts_as_playing;
use crate::track_list::ListedTrack;
use crate::track_list::heard::{Clock, Span, on_master};

/// Which track a deck plays.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum TrackKey {
    /// The library's, by its id.
    Library(i64),
    /// A guest's, or a file outside the library.
    Elsewhere(PathBuf),
}

impl TrackKey {
    /// The track loaded on `deck`.
    pub(super) fn on(deck: &DeckView) -> Option<Self> {
        match deck.track_id() {
            Some(id) => Some(Self::Library(id)),
            None => Some(Self::Elsewhere(deck.loaded_names()?.2.to_path_buf())),
        }
    }
}

/// What the loaded track `deck` plays is called, without an identity: for
/// one the library does not hold.
pub(super) fn named_entry(deck: &DeckView) -> TrackEntry {
    let Some((title, artist, _)) = deck.loaded_names() else {
        return TrackEntry::default();
    };
    TrackEntry {
        title: title.to_owned(),
        artist: artist.to_owned(),
        length_s: deck.loaded_length_s().unwrap_or(0.0),
        ..TrackEntry::default()
    }
}

/// A library track and the identity read for it.
type Identity = (i64, String);

/// The tracks in the master out of the audio recording that runs.
#[derive(Debug)]
pub(crate) struct RecordedTracks {
    clock: Clock<TrackKey>,
    entries: HashMap<TrackKey, TrackEntry>,
    /// What the recorder was last given.
    given: Vec<Span<TrackKey>>,
    /// Library tracks whose identity was never worked out, being read.
    identified: (Sender<Identity>, Receiver<Identity>),
}

impl Default for RecordedTracks {
    fn default() -> Self {
        Self {
            clock: Clock::default(),
            entries: HashMap::new(),
            given: Vec::new(),
            identified: mpsc::channel(),
        }
    }
}

/// Reads the identity of track `id` from its file off the interface's
/// thread: it can mean reading the whole file.
fn identify(id: i64, path: PathBuf, done: Sender<Identity>) {
    let spawned = std::thread::Builder::new()
        .name("identify-track".into())
        .spawn(move || {
            crate::background_pace::lowest_priority();
            let uid = fades_library::tag_uid_of(&path).or_else(|| {
                let hash = fades_library::audio_hash(&path).ok()?;
                Some(fades_library::storage::hash_text(hash))
            });
            if let Some(uid) = uid {
                drop(done.send((id, uid)));
            }
        });
    if let Err(e) = spawned {
        log::warn!("track list: cannot identify a track: {e}");
    }
}

impl App {
    /// A recording starts: its list starts with what plays now.
    pub(super) fn start_track_list(&mut self) {
        self.recorded_tracks = RecordedTracks::default();
        let state = self.engine_state();
        self.list_recorded_tracks(&state);
    }

    /// Each frame while an audio recording runs: what is in the master out
    /// now, at the recorder's own time; the recorder is told when the list
    /// changed.
    pub(crate) fn list_recorded_tracks(&mut self, state: &EngineState) {
        if !self.recorder.recording() {
            return;
        }
        let heard: [Option<TrackKey>; DECKS] = std::array::from_fn(|d| {
            let deck = &self.decks[d];
            let plays = counts_as_playing(state.decks[d].playing, state.timecode[d].as_ref())
                && deck.sample_deck.is_none()
                && !deck.live;
            TrackKey::on(deck).filter(|_| plays && on_master(&state.mixer, d))
        });
        for (d, key) in heard.iter().enumerate() {
            if let Some(key) = key
                && !self.recorded_tracks.entries.contains_key(key)
            {
                let entry = self.recorded_entry(d, key);
                self.recorded_tracks.entries.insert(key.clone(), entry);
            }
        }
        self.recorded_tracks
            .clock
            .tick(self.recorder.seconds(), heard);
        let identified = self.take_identified();
        let recorded = &mut self.recorded_tracks;
        let spans = recorded.clock.spans();
        if spans == recorded.given && !identified {
            return;
        }
        let tracks = spans.iter().filter_map(|span| {
            let entry = recorded.entries.get(&span.track)?;
            Some(ListedTrack::new(span, entry))
        });
        self.recorder.set_tracks(tracks.collect());
        recorded.given = spans;
    }

    /// The entry of the track `key` that deck `deck` plays.
    fn recorded_entry(&mut self, deck: usize, key: &TrackKey) -> TrackEntry {
        let TrackKey::Library(id) = *key else {
            return named_entry(&self.decks[deck]);
        };
        let Some(row) = self.browser.library_track(id) else {
            return named_entry(&self.decks[deck]);
        };
        let uid = self
            .browser
            .library()
            .and_then(|lib| lib.known_uid(id).ok().flatten());
        if uid.is_none() {
            let path = Path::new(fades_library::drives::file_part(&row.path));
            let done = self.recorded_tracks.identified.0.clone();
            identify(id, path.to_path_buf(), done);
        }
        TrackEntry {
            uid,
            title: row.title,
            artist: row.artist,
            length_s: row.duration_s.unwrap_or(0.0),
            stems: None,
        }
    }

    /// Gives the tracks identified meanwhile their identity, in the list
    /// and in the library; whether there were any.
    fn take_identified(&mut self) -> bool {
        let identified: Vec<Identity> = self.recorded_tracks.identified.1.try_iter().collect();
        for (id, uid) in &identified {
            if let Some(lib) = self.browser.library()
                && let Err(e) = lib.set_track_uid(*id, uid)
            {
                log::warn!("track list: cannot store a track's identity: {e}");
            }
            if let Some(entry) = self
                .recorded_tracks
                .entries
                .get_mut(&TrackKey::Library(*id))
            {
                entry.uid = Some(uid.clone());
            }
        }
        !identified.is_empty()
    }
}

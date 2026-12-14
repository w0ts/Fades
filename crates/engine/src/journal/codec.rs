//! A set's stream of records on disk (pure): each record is
//! `varint tag | varint length | payload`, so a reader skips a tag it does
//! not know by its length. A move's payload is
//! `varint frame delta | origin | varint note | event`, the event in its own
//! encoding (`wire`); an event of a kind this version does not know is
//! skipped and counted, its frame still taken.

use super::wire::{Reader, Wire, put_varint, wire_struct};
use super::{Checkpoint, DeckMark, Origin, SetEvent, Stamped};

/// A recorded move.
pub const MOVE: u64 = 1;
/// A checkpoint (`Checkpoint`).
pub const CHECKPOINT: u64 = 2;
/// The app's description of a track the set loads (its own encoding).
pub const TRACK: u64 = 3;
/// The app's header of the set (its own encoding).
pub const HEADER: u64 = 4;
/// A move from outside the commands (a record's drive, an outside clock):
/// the same encoding as `MOVE`, its frames counted on their own.
pub const OUTSIDE: u64 = 5;

wire_struct!(DeckMark {
    generation: u64,
    loaded: bool,
    position_s: f64,
    tempo: f64,
    playing: bool,
});
wire_struct!(Checkpoint {
    frame: u64,
    decks: [DeckMark; crate::DECKS],
    clock_bpm: f64,
    clock_beat: f64,
    stagger_clock: u64,
});

/// Appends one record.
pub fn put_record(w: &mut Vec<u8>, tag: u64, payload: &[u8]) {
    put_varint(w, tag);
    put_varint(w, payload.len() as u64);
    w.extend_from_slice(payload);
}

/// The records of a stream, in order. A record cut short (the end of a
/// file written until a crash) ends the stream.
pub fn records(bytes: &[u8]) -> impl Iterator<Item = (u64, &[u8])> {
    let mut r = Reader::new(bytes);
    std::iter::from_fn(move || {
        if r.done() {
            return None;
        }
        let tag = r.varint();
        let len = usize::try_from(r.varint()).ok()?;
        if len > r.rest().len() {
            return None;
        }
        Some((tag, r.take(len)))
    })
}

fn origin_byte(origin: Origin) -> u8 {
    match origin {
        Origin::Gesture => 0,
        Origin::App => 1,
        Origin::Snapshot => 2,
    }
}

fn origin_of(byte: u8) -> Origin {
    match byte {
        0 => Origin::Gesture,
        2 => Origin::Snapshot,
        _ => Origin::App,
    }
}

/// Writes moves as records, each frame as the step from the one before.
#[derive(Debug, Default)]
pub struct MoveWriter {
    last_frame: u64,
    payload: Vec<u8>,
}

impl MoveWriter {
    pub fn put(&mut self, w: &mut Vec<u8>, m: &Stamped) {
        self.put_as(w, MOVE, m);
    }

    /// Writes `m` as a record of `tag` (`MOVE` or `OUTSIDE`).
    pub fn put_as(&mut self, w: &mut Vec<u8>, tag: u64, m: &Stamped) {
        self.payload.clear();
        put_varint(&mut self.payload, m.frame.saturating_sub(self.last_frame));
        self.last_frame = self.last_frame.max(m.frame);
        self.payload.push(origin_byte(m.origin));
        put_varint(&mut self.payload, m.note);
        m.event.put(&mut self.payload);
        put_record(w, tag, &self.payload);
    }
}

/// Reads move records back.
#[derive(Debug, Default)]
pub struct MoveReader {
    frame: u64,
    count: u64,
    /// Moves of a kind this version does not know, skipped.
    pub unknown: usize,
}

impl MoveReader {
    /// The move in `payload`; `None` (counted) for a kind not known here.
    pub fn read(&mut self, payload: &[u8]) -> Option<Stamped> {
        let mut r = Reader::new(payload);
        self.frame = self.frame.saturating_add(r.varint());
        let origin = origin_of(r.byte());
        let note = r.varint();
        self.count += 1;
        let Some(event) = SetEvent::get(&mut r) else {
            self.unknown += 1;
            return None;
        };
        Some(Stamped {
            frame: self.frame,
            seq: self.count,
            origin,
            event,
            note,
        })
    }
}

pub fn put_checkpoint(w: &mut Vec<u8>, checkpoint: &Checkpoint) {
    let mut payload = Vec::new();
    checkpoint.put(&mut payload);
    put_record(w, CHECKPOINT, &payload);
}

pub fn read_checkpoint(payload: &[u8]) -> Option<Checkpoint> {
    Checkpoint::get(&mut Reader::new(payload))
}

/// What a stream holds, read whole.
#[derive(Debug, Default)]
pub struct Stream {
    pub header: Option<Vec<u8>>,
    pub moves: Vec<Stamped>,
    /// The records' drives and the outside clock, in their order.
    pub outside: Vec<Stamped>,
    pub checkpoints: Vec<Checkpoint>,
    pub tracks: Vec<Vec<u8>>,
    /// Moves of a kind this version does not know, skipped.
    pub unknown: usize,
}

/// Reads every record of `bytes`; tags not known here are passed over.
pub fn read_stream(bytes: &[u8]) -> Stream {
    let mut out = Stream::default();
    let mut moves = MoveReader::default();
    let mut outside = MoveReader::default();
    for (tag, payload) in records(bytes) {
        match tag {
            MOVE => out.moves.extend(moves.read(payload)),
            OUTSIDE => out.outside.extend(outside.read(payload)),
            CHECKPOINT => out.checkpoints.extend(read_checkpoint(payload)),
            TRACK => out.tracks.push(payload.to_vec()),
            HEADER => out.header = Some(payload.to_vec()),
            _ => {}
        }
    }
    out.unknown = moves.unknown + outside.unknown;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{DeckCommand, MixerCommand};

    fn stamped(frame: u64, event: SetEvent) -> Stamped {
        Stamped {
            frame,
            seq: 0,
            origin: Origin::Gesture,
            event,
            note: 0,
        }
    }

    #[test]
    fn moves_and_checkpoints_come_back_with_their_frames() {
        let mut w = Vec::new();
        let mut moves = MoveWriter::default();
        moves.put(
            &mut w,
            &stamped(0, SetEvent::Mixer(MixerCommand::Fader(1, 0.25))),
        );
        let mark = Checkpoint {
            frame: 512,
            clock_bpm: 124.0,
            ..Checkpoint::default()
        };
        put_checkpoint(&mut w, &mark);
        let mut load = stamped(
            44_100,
            SetEvent::Material(2, super::super::MaterialKind::Load),
        );
        load.note = 3;
        load.origin = Origin::App;
        moves.put(&mut w, &load);
        moves.put(
            &mut w,
            &stamped(
                44_356,
                SetEvent::Deck(0, DeckCommand::Seek { seconds: 1.5 }),
            ),
        );
        put_record(&mut w, TRACK, b"track");
        let s = read_stream(&w);
        let got: Vec<_> = s
            .moves
            .iter()
            .map(|m| (m.frame, m.origin, m.note, format!("{:?}", m.event)))
            .collect();
        assert_eq!(
            got,
            [
                (0, Origin::Gesture, 0, "Mixer(Fader(1, 0.25))".to_owned()),
                (44_100, Origin::App, 3, "Material(2, Load)".to_owned()),
                (
                    44_356,
                    Origin::Gesture,
                    0,
                    "Deck(0, Seek { seconds: 1.5 })".to_owned()
                ),
            ]
        );
        assert_eq!(s.checkpoints, [mark]);
        assert_eq!(s.tracks, [b"track".to_vec()]);
        assert_eq!(s.unknown, 0);
    }

    #[test]
    fn an_unknown_kind_is_skipped_and_counted_and_its_frame_kept() {
        let mut w = Vec::new();
        // A move of kind 999 at frame 100, as a later version might write.
        let mut payload = Vec::new();
        put_varint(&mut payload, 100);
        payload.push(0);
        put_varint(&mut payload, 0);
        put_varint(&mut payload, 999);
        payload.extend_from_slice(&[1, 2, 3]);
        put_record(&mut w, MOVE, &payload);
        // A record of a tag nobody knows.
        put_record(&mut w, 77, b"later");
        let mut moves = MoveWriter {
            last_frame: 100,
            ..MoveWriter::default()
        };
        moves.put(
            &mut w,
            &stamped(150, SetEvent::Mixer(MixerCommand::Crossfader(0.5))),
        );
        let s = read_stream(&w);
        assert_eq!(s.unknown, 1);
        assert_eq!(s.moves.len(), 1);
        assert_eq!(s.moves[0].frame, 150);
    }

    #[test]
    fn a_stream_cut_short_keeps_the_whole_records_before_the_cut() {
        let mut w = Vec::new();
        let mut moves = MoveWriter::default();
        for frame in [0, 256, 512] {
            moves.put(
                &mut w,
                &stamped(frame, SetEvent::Mixer(MixerCommand::Crossfader(0.5))),
            );
        }
        let cut = &w[..w.len() - 2];
        assert_eq!(read_stream(cut).moves.len(), 2);
    }
}

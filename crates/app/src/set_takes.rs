//! A set's takes: what the User played over a playback, kept apart from
//! the base and merged with it when the set plays (pure). A take holds,
//! for each control it took, the frames it held it (`KeyRange`), and the
//! moves it made there. At a frame a control is played by the newest take
//! that holds it, else by what lies below. A control given back gets the
//! set's value again at once (`resend`), as the playback sent it then.

use std::collections::{BTreeMap, HashMap};

use fades_engine::journal::codec;
use fades_engine::journal::wire::{Reader, Wire};
use fades_engine::journal::{FxEvent, Origin, SetEvent, Stamped, StemEvent};
use fades_engine::takeover::{Key, key_of_event};
use fades_engine::{DECKS, MixerCommand, SyncCommand};

use crate::set_play::{Step, Timed};

/// A take's record of one control's range (in its events file).
pub const RANGE: u64 = 6;

/// The frames `[from, to)` a take held `key`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyRange {
    pub key: Key,
    pub from: u64,
    pub to: u64,
    /// It ended by a give back (or the playback's stop): the set's value
    /// came back at `to`. A deck's range ends at the set's next load.
    pub given_back: bool,
}

/// One take.
#[derive(Debug, Clone, Default)]
pub struct Take {
    pub id: u32,
    pub made: String,
    pub muted: bool,
    pub ranges: Vec<KeyRange>,
    pub moves: Vec<Stamped>,
    pub outside: Vec<Stamped>,
}

impl Take {
    /// Whether the take holds `key` at `frame`.
    pub fn holds(&self, key: Key, frame: u64) -> bool {
        self.ranges
            .iter()
            .any(|r| r.key == key && r.from <= frame && frame < r.to)
    }

    /// The first and the last frame it holds anything.
    pub fn span(&self) -> (u64, u64) {
        let from = self.ranges.iter().map(|r| r.from).min().unwrap_or(0);
        let to = self.ranges.iter().map(|r| r.to).max().unwrap_or(0);
        (from, to)
    }

    /// The controls it took, each once, in order.
    pub fn keys(&self) -> Vec<Key> {
        let mut keys: Vec<Key> = self.ranges.iter().map(|r| r.key).collect();
        keys.sort_unstable();
        keys.dedup();
        keys
    }

    /// Its events file: the ranges, then its moves and its outside moves.
    pub fn encode(&self) -> Vec<u8> {
        let mut w = Vec::new();
        for r in &self.ranges {
            let mut payload = Vec::new();
            r.key.put(&mut payload);
            r.from.put(&mut payload);
            r.to.put(&mut payload);
            r.given_back.put(&mut payload);
            codec::put_record(&mut w, RANGE, &payload);
        }
        let (mut moves, mut outside) = (codec::MoveWriter::default(), codec::MoveWriter::default());
        for m in &self.moves {
            moves.put(&mut w, m);
        }
        for m in &self.outside {
            outside.put_as(&mut w, codec::OUTSIDE, m);
        }
        w
    }

    /// A take from its events file; a range of a kind not known here is
    /// left out.
    pub fn decode(id: u32, bytes: &[u8]) -> Self {
        let ranges = codec::records(bytes)
            .filter(|(tag, _)| *tag == RANGE)
            .filter_map(|(_, payload)| {
                let mut r = Reader::new(payload);
                Some(KeyRange {
                    key: Key::get(&mut r)?,
                    from: u64::get(&mut r)?,
                    to: u64::get(&mut r)?,
                    given_back: bool::get(&mut r)?,
                })
            })
            .collect();
        let stream = codec::read_stream(bytes);
        Self {
            id,
            ranges,
            moves: stream.moves,
            outside: stream.outside,
            ..Self::default()
        }
    }
}

/// Which part of its control an event sets, so that the last of each part
/// gives the control's value (an FX unit has many parts, the crossfader
/// its position and its curve).
fn part(event: &SetEvent) -> Part {
    match event {
        SetEvent::Mixer(c) => (0, Some(std::mem::discriminant(c))),
        _ => (part_number(event), None),
    }
}

type Part = (u32, Option<std::mem::Discriminant<MixerCommand>>);

fn part_number(event: &SetEvent) -> u32 {
    match event {
        SetEvent::Fx(e) => match *e {
            FxEvent::SetMode(..) => 1,
            FxEvent::SetRouting(..) => 2,
            FxEvent::SetOn(..) => 3,
            FxEvent::SetDryWet(..) => 4,
            FxEvent::SetEffect { slot, .. } => 100 + slot as u32,
            FxEvent::SetAmount(_, s, _) => 200 + s as u32,
            FxEvent::SetSlotOn(_, s, _) => 300 + s as u32,
            FxEvent::SetParam(_, i, _) => 400 + i as u32,
            FxEvent::SetButton(_, i, _) => 500 + i as u32,
            FxEvent::Assign { channel, .. } => 600 + channel as u32,
            FxEvent::PatternKnob(_, k, _) => 700 + k as u32,
            FxEvent::PatternDuck(..) => 5,
            FxEvent::PatternSound(..) => 6,
            FxEvent::MixerFxSelect(..) => 7,
            FxEvent::MixerFxOn(..) => 8,
            FxEvent::MixerFxKnob(..) => 9,
            _ => 0,
        },
        SetEvent::Stem(_, StemEvent::Controls(i, _)) => *i as u32,
        SetEvent::Sync(c) => match c {
            SyncCommand::SetMaster(_) | SyncCommand::SetAutoMaster(_) => 1,
            SyncCommand::SetExternal(_) => 2,
            SyncCommand::SetLink(_) => 3,
            _ => 4,
        },
        SetEvent::Clock(_) => 5,
        _ => 0,
    }
}

/// Whether a control gets the set's value back when given back: a deck
/// goes back at the set's next load instead, and a sample deck's state
/// cannot be set in one move.
fn resent(key: Key) -> bool {
    !matches!(key, Key::Deck(_) | Key::SampleDeck(_))
}

/// The moves that give `key` the value `stream` has for it just before
/// `frame`, stamped at `frame`: what a give back sends.
pub fn resend(stream: &[Stamped], key: Key, frame: u64) -> Vec<Stamped> {
    if !resent(key) {
        return Vec::new();
    }
    let mut last: HashMap<Part, usize> = HashMap::new();
    for (i, m) in stream
        .iter()
        .enumerate()
        .take_while(|(_, m)| m.frame < frame)
    {
        if key_of_event(&m.event) == Some(key) {
            last.insert(part(&m.event), i);
        }
    }
    // In the order they were played: an effect before its amount.
    let mut at: Vec<usize> = last.into_values().collect();
    at.sort_unstable();
    at.into_iter()
        .map(|i| Stamped {
            frame,
            origin: Origin::App,
            ..stream[i].clone()
        })
        .collect()
}

/// `stream` with `take` over it: what the take holds comes from the take
/// (before the stream's own moves of the same frame, as the User's moves
/// went in before the playback's), the rest from the stream, and each
/// control given back gets the stream's value again.
pub fn overlay(stream: &[Stamped], take: &Take, own: &[Stamped]) -> Vec<Stamped> {
    let held = |m: &Stamped| key_of_event(&m.event).is_some_and(|k| take.holds(k, m.frame));
    let mut over: Vec<Stamped> = own.iter().filter(|m| held(m)).cloned().collect();
    for r in take.ranges.iter().filter(|r| r.given_back) {
        over.extend(resend(stream, r.key, r.to));
    }
    over.sort_by_key(|m| m.frame);
    let under = stream.iter().filter(|m| !held(m));
    let mut out = Vec::with_capacity(stream.len() + over.len());
    let mut over = over.into_iter().peekable();
    for m in under {
        while over.peek().is_some_and(|o| o.frame <= m.frame) {
            out.extend(over.next());
        }
        out.push(m.clone());
    }
    out.extend(over);
    out
}

/// The set as it plays: the base with every take not muted over it, the
/// oldest first (the newest wins). Returns the moves and the outside moves.
pub fn merge(
    base: &[Stamped],
    outside: &[Stamped],
    takes: &[Take],
) -> (Vec<Stamped>, Vec<Stamped>) {
    let (mut moves, mut out) = (base.to_vec(), outside.to_vec());
    for take in takes.iter().filter(|t| !t.muted) {
        moves = overlay(&moves, take, &take.moves);
        out = overlay(&out, take, &take.outside);
    }
    (moves, out)
}

/// The frame of the set's first load on `deck` at or after `frame`: where
/// a deck's take ends.
pub fn next_load(steps: &[Timed], deck: usize, frame: u64) -> Option<u64> {
    steps
        .iter()
        .filter(|t| t.frame >= frame)
        .find(|t| matches!(t.step, Step::Load { deck: d, .. } | Step::Unload(d) if d == deck))
        .map(|t| t.frame)
}

/// What an overdub recorded, as a take: `moves` and `outside` on the
/// recorder's frames (`offset` before the set's), `steps` the set as it
/// played, `end` the set's frame the playback stopped at. A control is
/// held from its take (`Take`, or a record's first drive of a deck taken
/// in step) to its give back, its deck's next load, or the stop. `None`
/// when nothing was taken.
pub fn take_from(
    moves: &[Stamped],
    outside: &[Stamped],
    offset: u64,
    steps: &[Timed],
    end: u64,
) -> Option<Take> {
    let shift = |m: &Stamped| Stamped {
        frame: m.frame + offset,
        ..m.clone()
    };
    let (moves, outside): (Vec<_>, Vec<_>) = (
        moves.iter().map(shift).collect(),
        outside.iter().map(shift).collect(),
    );
    let mut ranges = ranges_of(&moves, &outside, steps, end);
    if ranges.is_empty() {
        return None;
    }
    ranges.sort_by_key(|r| (r.from, r.key));
    let holder = Take {
        ranges,
        ..Take::default()
    };
    let kept = |m: &&Stamped| {
        !matches!(m.event, SetEvent::Take(_) | SetEvent::GiveBack(_))
            && key_of_event(&m.event).is_some_and(|k| holder.holds(k, m.frame))
    };
    let kept_moves: Vec<Stamped> = moves.iter().filter(kept).cloned().collect();
    let mut kept_outside: Vec<Stamped> = outside.iter().filter(kept).cloned().collect();
    let mut take = Take {
        moves: kept_moves,
        ..holder
    };
    // The clock's reading when it was taken: the overdub wrote it only
    // when it changed.
    for r in take.ranges.iter().filter(|r| r.key == Key::Clock) {
        if let Some(last) = outside
            .iter()
            .rfind(|m| m.frame <= r.from && matches!(m.event, SetEvent::Clock(_)))
            .filter(|m| m.frame < r.from)
        {
            kept_outside.push(Stamped {
                frame: r.from,
                ..last.clone()
            });
        }
    }
    kept_outside.sort_by_key(|m| m.frame);
    take.outside = kept_outside;
    Some(take)
}

/// The frames each control was held, from the overdub's take, give back
/// and record moves (see [`take_from`]).
fn ranges_of(moves: &[Stamped], outside: &[Stamped], steps: &[Timed], end: u64) -> Vec<KeyRange> {
    let mut open: BTreeMap<Key, u64> = BTreeMap::new();
    let mut ranges = Vec::new();
    let close = |ranges: &mut Vec<KeyRange>, key: Key, from: u64, at: u64, given_back: bool| {
        let to = match key {
            Key::Deck(d) => next_load(steps, d, from).map_or(at, |l| l.min(at)),
            _ => at,
        };
        if to > from {
            ranges.push(KeyRange {
                key,
                from,
                to,
                given_back: given_back && !matches!(key, Key::Deck(_)),
            });
        }
    };
    let mut marks: Vec<(u64, SetEvent)> = moves
        .iter()
        .chain(outside.iter())
        .filter(|m| {
            matches!(
                m.event,
                SetEvent::Take(_) | SetEvent::GiveBack(_) | SetEvent::Drive(..)
            )
        })
        .map(|m| (m.frame, m.event.clone()))
        .collect();
    marks.sort_by_key(|(f, _)| *f);
    for (frame, event) in marks {
        match event {
            SetEvent::Take(key) => {
                open.entry(key).or_insert(frame);
            }
            SetEvent::Drive(d, _) if d < DECKS => {
                // A record's drive is only written once its deck is taken.
                let deck_open = open.contains_key(&Key::Deck(d));
                let ended = ranges
                    .iter()
                    .any(|r: &KeyRange| r.key == Key::Deck(d) && r.from <= frame && frame < r.to);
                if !deck_open && !ended {
                    open.insert(Key::Deck(d), frame);
                }
            }
            SetEvent::GiveBack(key) => {
                if let Some(from) = open.remove(&key) {
                    close(&mut ranges, key, from, frame, true);
                }
            }
            _ => {}
        }
        // A deck's range closes by itself at its next load.
        let loaded: Vec<(Key, u64)> = open
            .iter()
            .filter_map(|(&k, &from)| match k {
                Key::Deck(d) => next_load(steps, d, from)
                    .filter(|&l| l <= frame)
                    .map(|_| (k, from)),
                _ => None,
            })
            .collect();
        for (key, from) in loaded {
            open.remove(&key);
            close(&mut ranges, key, from, frame, false);
        }
    }
    for (key, from) in open {
        close(&mut ranges, key, from, end, true);
    }
    ranges
}

#[cfg(test)]
mod tests;

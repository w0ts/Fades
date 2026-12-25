//! A deck's side of the prepared starts (`prepare`).
//!
//! With a preparer serving it (`prepare_starts`), a deck with keylock does
//! not start its stretchers in its render when it can help it:
//! - stopped, it asks for a set started where it stands (`Want::Here`) and
//!   takes it as soon as it comes: play then has nothing to start;
//! - a jump of a deck that plays (or is about to: a synced play's
//!   alignment) lands `lead` blocks after it was asked (`take_request`).
//!   The deck plays on meanwhile (one still silent moves on silently), and
//!   lands, as it always does, at "the target plus what the deck played
//!   meanwhile", on a set started there. A stopped deck jumping into play
//!   (a hot cue) waits where it is and lands on the target;
//! - a deck about to play with nothing started where it stands waits,
//!   silent, for its set;
//! - layers coming back beside layers that play on (a stem raised from
//!   silence, a growing deck's mix or stems: `parking`) stay silent until
//!   their set lands `lead` blocks later, started in step with the others
//!   where the deck has got to;
//! - an engine switch while the deck is heard is a restart on the other
//!   engine: the deck plays on the old one until the set lands, then
//!   cross-fades.
//!
//! A set that does not come in time (`LONGEST_WAIT`) or no longer serves
//! the start (the tempo moved, the deck jumped again) is given back. A deck
//! being heard then plays straight from there and asks again
//! (`start_heard`), so a scratch or a moving tempo never brings the start
//! into its render. Only a silent deck, an engine switch, or a preparer
//! that answers no more (`MOST_LATE`) starts in place, as without a
//! preparer: a fallback, counted (`prepare::fallbacks`) and shown in the
//! deck's state for the Diagnose recorder (`prepare_state`).

use std::sync::atomic::{AtomicU64, Ordering};

use crate::prepare::{self, Prepared, Request, StartKey};
use crate::{Deck, KeylockEngine, MAX_LAYERS, Material, Pending, SUB_BLOCK, Transport, start};

/// Blocks a start waits for its set to be asked for and come, before it is
/// made in place (the one spare set is out for another deck's start, or
/// the preparer is late).
const LONGEST_WAIT: u64 = 12;
/// The last plan's number, for every deck of the process: a set started
/// for one deck's plan never matches another deck's (a sample deck replaced
/// while its player's set was on its way gets a new player).
static LAST_PLAN: AtomicU64 = AtomicU64::new(0);

/// Times an engine switch heard asks again for a set that came late before
/// it switches in place.
const ASK_AGAIN: u8 = 4;

/// Sets in a row that did not come at all before a deck playing straight
/// starts in place: the preparer is gone.
const MOST_LATE: u8 = 8;

/// Sets in a row that came and no longer served (the tempo drifts and
/// drifts) before it starts in place: about a second.
const MOST_MISSED: u8 = 32;

/// The handover's part of a deck's state for one block
/// (`Deck::prepare_state`): a start waits for its set,
pub const AWAITING: u8 = 1;
/// a prepared set was taken,
pub const HANDED_OVER: u8 = 1 << 1;
/// a start was made in place (a fallback).
pub const IN_PLACE: u8 = 1 << 2;

/// The start a deck wants prepared.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// Its stretchers started where it stands (stopped, or about to play
    /// from there).
    Here,
    /// The landing of the jump to `to` asked with the playhead at
    /// `issued_at`.
    Jump { to: f64, issued_at: f64 },
    /// `layers` (bit n: layer n) started beside the layers playing, where
    /// the deck will be.
    Layers { layers: u8 },
}

#[derive(Debug, Clone, Copy)]
struct Plan {
    id: u64,
    want: Want,
    /// The block it was wanted in.
    asked: u64,
    /// Once asked of the preparer: the block it lands in and what the set
    /// is started for.
    sent: Option<(u64, StartKey)>,
}

/// The deck's prepared starts: what it wants, the set waiting for its
/// landing, the sets to give back.
#[derive(Debug, Default)]
pub(crate) struct Handover {
    pub(crate) on: bool,
    plan: Option<Plan>,
    ready: Option<Box<Prepared>>,
    back: [Option<Box<Prepared>>; 2],
    /// `process` calls made, and the frames of the last.
    blocks: u64,
    frames: usize,
    /// A jump waits for its set in the chunk being rendered.
    deferring: bool,
    /// The pending "jump" that only starts the keylock again where the
    /// deck plays (`restart_prepared`): not counted as a jump.
    restart: Option<Pending>,
    /// Times an engine switch's restart was asked again, its set late.
    asked_again: u8,
    /// Sets in a row that did not come for a deck being heard.
    late: u8,
    /// Sets in a row that came for it and did not serve.
    missed: u8,
    /// This block's state bits, and the last block's.
    bits: u8,
    last_bits: u8,
    /// Prepared starts this deck took, and starts it made in place.
    taken: u64,
    in_place: u64,
}

impl Handover {
    fn want(&mut self, want: Want) {
        if self.plan.is_some_and(|p| p.want == want) {
            return;
        }
        self.forget();
        self.plan = Some(Plan {
            id: LAST_PLAN.fetch_add(1, Ordering::Relaxed) + 1,
            want,
            asked: self.blocks,
            sent: None,
        });
    }

    fn give_back(&mut self, mut set: Box<Prepared>) {
        // Nobody hears its stretchers now: their stagger points go back.
        set.release_stagger();
        // One set goes round per engine, so a slot is always free; the
        // second is a margin.
        if let Some(slot) = self.back.iter_mut().find(|b| b.is_none()) {
            *slot = Some(set);
        }
    }

    /// Forgets what was wanted; a set waiting goes back.
    fn forget(&mut self) {
        self.plan = None;
        if let Some(set) = self.ready.take() {
            self.give_back(set);
        }
    }

    /// Whether the plan for `want` still waits in this block: until its
    /// landing once asked; at most `LONGEST_WAIT` blocks for its asking.
    fn waits(&self, want: Want) -> bool {
        match self.plan {
            Some(plan) if plan.want == want => match plan.sent {
                Some((landing, _)) => self.blocks < landing,
                None => self.blocks < plan.asked + LONGEST_WAIT,
            },
            _ => false,
        }
    }
}

impl Deck {
    /// Lets a preparer serve this deck's keylock starts (`take_request`,
    /// `offer`, `take_given_back`, called between blocks), or stops it: the
    /// deck then starts in place again, and gives back every set it holds.
    pub fn prepare_starts(&mut self, on: bool) {
        self.handover.on = on;
        if !on {
            self.handover.forget();
        }
    }

    /// The start this deck wants prepared, once: called between blocks. A
    /// jump lands `lead(engine, layers)` blocks (at least one) after the
    /// block just rendered.
    pub fn take_request(
        &mut self,
        lead: impl Fn(KeylockEngine, usize) -> usize,
    ) -> Option<Request> {
        let plan = self.handover.plan.filter(|p| p.sent.is_none())?;
        let material = self.track.clone()?;
        let (layers, partial) = match plan.want {
            Want::Layers { layers } => (layers, true),
            _ => (self.start_layers(&material), false),
        };
        let blocks = self.handover.blocks;
        let k = lead(
            self.next_engine.unwrap_or(self.engine),
            layers.count_ones() as usize,
        )
        .max(1);
        let landing = blocks + k as u64 - 1;
        let playhead = self.position + self.advance_over(landing - blocks);
        let position = match plan.want {
            Want::Here => self.position,
            Want::Jump { to, issued_at } => self.landing_place(to, issued_at, playhead),
            Want::Layers { .. } => self.played_ahead(landing - blocks, 0.0).0,
        };
        let landing = if plan.want == Want::Here {
            blocks
        } else {
            landing
        };
        let key = self.start_key(&material, position, layers, partial)?;
        let light_from = (partial && key.engine == KeylockEngine::Light)
            .then(|| self.light_return_from(&material, landing - blocks, layers));
        if let Some(p) = &mut self.handover.plan {
            p.sent = Some((landing, key));
        }
        let stagger = self.keylock_group.clone().map(|group| {
            let frames = self.handover.frames as u64;
            let clock = self.stretchers[0].stagger_clock().unwrap_or(0);
            // Layers coming back play beside the others; a whole start
            // replaces every stretcher.
            let beside = if partial {
                self.stagger_beside(layers)
            } else {
                0
            };
            (group, clock + (landing + 1 - blocks) * frames, beside)
        });
        Some(Request {
            id: plan.id,
            key,
            material,
            step: self.rate_ratio(),
            stagger,
            light_from,
            switching: key.engine != self.engine,
        })
    }

    /// Light: where layers coming back (`layers`, parked now) are primed to
    /// play in step with the layers playing `blocks` blocks on
    /// (`start::light_return_place`).
    fn light_return_from(&self, material: &Material, blocks: u64, layers: u8) -> f64 {
        let count = material.layers().len().min(MAX_LAYERS);
        let playing = (0..count).find(|&i| layers & (1 << i) == 0 && !self.parked[i]);
        let (position, read) = self.played_ahead(blocks, playing.map_or(0.0, |i| self.reads[i]));
        let read = playing.map(|_| read);
        let s = &self.stretchers[0];
        start::light_return_place(
            position,
            read,
            (s.input_latency(), s.output_latency()),
            self.tempo,
            self.rate_ratio(),
        )
    }

    /// A set the preparer started for this deck: kept for its landing,
    /// taken at once by a deck that stands still, or given back
    /// (`take_given_back`) when it no longer serves.
    pub fn offer(&mut self, set: Box<Prepared>) {
        let plan = self
            .handover
            .plan
            .filter(|p| p.id == set.id && p.sent.is_some());
        match plan.map(|p| p.want) {
            Some(Want::Jump { .. } | Want::Layers { .. }) => {
                if let Some(old) = self.handover.ready.replace(set) {
                    self.handover.give_back(old);
                }
            }
            Some(Want::Here) if self.gain == 0.0 && self.serves_here(&set) => {
                self.handover.plan = None;
                self.install(set);
            }
            _ => {
                if plan.is_some() {
                    self.handover.plan = None;
                }
                self.handover.give_back(set);
            }
        }
    }

    /// A set to give back to the preparer, if any: called after `offer`
    /// and between blocks, until it gives none.
    pub fn take_given_back(&mut self) -> Option<Box<Prepared>> {
        self.handover.back.iter_mut().find_map(Option::take)
    }

    /// Whether the deck's keylock runs on Fine, or is about to: its
    /// prepared starts need Fine engines.
    pub fn wants_fine(&self) -> bool {
        self.next_engine.unwrap_or(self.engine) == KeylockEngine::Fine
    }

    /// The handover's state in the last block (`AWAITING`, `HANDED_OVER`,
    /// `IN_PLACE`), for the Diagnose recorder.
    pub fn prepare_state(&self) -> u8 {
        self.handover.last_bits
    }

    /// Prepared starts this deck took so far, and starts it made in place
    /// while a preparer served it (`prepare::taken` / `fallbacks` count
    /// every deck of the process).
    pub fn prepare_counts(&self) -> (u64, u64) {
        (self.handover.taken, self.handover.in_place)
    }

    fn note_taken(&mut self) {
        prepare::note_taken();
        self.handover.taken += 1;
        self.handover.bits |= HANDED_OVER;
    }

    fn note_fallback(&mut self) {
        prepare::note_fallback();
        self.handover.in_place += 1;
        self.handover.bits |= IN_PLACE;
    }

    /// Counts a block rendered of `frames` frames.
    pub(crate) fn close_block(&mut self, frames: usize) {
        self.last_tempo = self.tempo;
        let h = &mut self.handover;
        h.blocks += 1;
        h.frames = frames;
        h.last_bits = h.bits | if h.plan.is_some() { AWAITING } else { 0 };
        h.bits = 0;
    }

    /// The layers a start starts: those not parked; every layer of a
    /// growing material (a jump brings them all back, `snap_share`).
    fn start_layers(&self, material: &Material) -> u8 {
        let layers = material.layers().len().min(MAX_LAYERS);
        let growing = matches!(material, Material::Growing(_));
        (0..layers)
            .filter(|&l| growing || !self.parked[l])
            .fold(0, |bits, l| bits | (1 << l))
    }

    /// What starting `layers` at `position` now is (`partial`: beside the
    /// layers playing), on the engine the deck switches to if it does:
    /// `None` without keylock there.
    fn start_key(
        &self,
        material: &Material,
        position: f64,
        layers: u8,
        partial: bool,
    ) -> Option<StartKey> {
        let transpose = if partial {
            // In step with the layers playing, on their key.
            self.transpose
        } else {
            self.keylock_transpose(SUB_BLOCK)?
        };
        Some(StartKey {
            material: self.material_id(material),
            generation: self.generation,
            position,
            tempo: self.tempo,
            transpose,
            engine: self.next_engine.unwrap_or(self.engine),
            looping: self.looping,
            layers,
            partial,
        })
    }

    /// Where a deck playing steadily with keylock is `blocks` blocks like the
    /// last on: its playhead, and (Light) where a layer reading from `read`
    /// then reads. Worked out as the render moves them, chunk by chunk and
    /// frame by frame, so a layer started there is in step to the bit while
    /// the tempo holds.
    fn played_ahead(&self, blocks: u64, read: f64) -> (f64, f64) {
        let looping = self.looping.unwrap_or_default();
        let step = self.rate_ratio();
        let (mut playhead, mut read, mut carry) = (self.position, read, self.carry);
        for _ in 0..blocks {
            let mut left = self.handover.frames;
            while left > 0 {
                let n = left.min(SUB_BLOCK);
                let advanced = playhead + n as f64 * self.tempo * step;
                playhead = looping.wrap(playhead, advanced);
                let wanted = n as f64 * self.tempo + carry;
                let n_in = wanted.floor();
                carry = wanted - n_in;
                for _ in 0..n_in as usize {
                    read = looping.wrap(read, read + step);
                }
                left -= n;
            }
        }
        (playhead, read)
    }

    /// How far the playhead moves over `blocks` blocks like the last.
    fn advance_over(&self, blocks: u64) -> f64 {
        if self.transport == Transport::Stopped {
            return 0.0;
        }
        blocks as f64 * self.handover.frames as f64 * self.tempo * self.rate_ratio()
    }

    /// Where a jump to `to` asked at `issued_at` lands with the playhead at
    /// `playhead`: as far on as the deck played meanwhile (less than a
    /// second), round an active loop.
    pub(crate) fn landing_place(&self, to: f64, issued_at: f64, playhead: f64) -> f64 {
        let elapsed = playhead - issued_at;
        if (0.0..self.source_rate()).contains(&elapsed) {
            let moved = self.clamp(to + elapsed);
            self.looping.map_or(moved, |l| l.wrap(to, moved))
        } else {
            to
        }
    }

    /// Whether `pending` is a jump that lands on a prepared start: a jump
    /// of a deck with keylock that plays, or is about to.
    fn prepares_jump(&self, pending: Pending) -> bool {
        self.handover.on
            && self.keylock
            && !self.reverse
            && self.scratch.is_none()
            && pending.keylock.is_none()
            && pending.then != Transport::Stopped
            && pending.jump_to.is_some()
            && self.track.is_some()
            && self.keylock_transpose(SUB_BLOCK).is_some()
    }

    /// Whether the jump `pending` waits for its set now: until its landing
    /// block (asking for it the first time).
    pub(crate) fn jump_waits(&mut self, pending: Pending) -> bool {
        let (true, Some(to)) = (self.prepares_jump(pending), pending.jump_to) else {
            return false;
        };
        let want = Want::Jump {
            to,
            issued_at: pending.issued_at,
        };
        self.handover.want(want);
        if self.handover.waits(want) {
            return true;
        }
        if self.switch_set_late(pending) {
            // The deck plays on its old engine meanwhile: nothing presses,
            // so it asks again rather than switch in place.
            self.handover.asked_again += 1;
            self.handover.forget();
            self.handover.want(want);
            return true;
        }
        false
    }

    /// Whether `pending` restarts the deck for an engine switch and its set
    /// has not come in time (the preparer's first engines of the other kind
    /// take a while to build), still within `ASK_AGAIN` asks and a second of
    /// the place it was asked at.
    fn switch_set_late(&self, pending: Pending) -> bool {
        let landed = self.handover.plan.is_some_and(|p| p.sent.is_some());
        landed
            && self.handover.ready.is_none()
            && self.next_engine.is_some()
            && self.handover.restart == Some(pending)
            && self.handover.asked_again < ASK_AGAIN
            && (0.0..0.5 * self.source_rate()).contains(&(self.position - pending.issued_at))
    }

    /// Takes a jump that waits for its set out of the way for this chunk
    /// (the deck plays on), as `defer_jump` does; `restore_jump` puts it
    /// back.
    pub(crate) fn defer_prepared(&mut self) -> Option<Pending> {
        let pending = self.pending?;
        if !self.jump_waits(pending) {
            return None;
        }
        self.handover.deferring = true;
        self.pending.take()
    }

    /// Starts the keylock again where the deck plays (a jog let go, reverse
    /// off, keylock on), on a prepared set: a jump to where the deck is,
    /// landing `lead` blocks on as far as it played meanwhile. Until then
    /// the deck plays straight (`plays_straight`), and the landing
    /// cross-fades into the stretched sound. A silent deck waits for its
    /// set instead (`starts_later`). Nothing without a preparer.
    pub(crate) fn restart_prepared(&mut self) {
        if !self.handover.on
            || !self.keylock
            || self.reverse
            || self.scratch.is_some()
            || self.pending.is_some()
            || self.gain == 0.0
            || self.track.is_none()
        {
            return;
        }
        let restart = Pending {
            jump_to: Some(self.position),
            then: self.transport,
            keylock: None,
            issued_at: self.position,
        };
        self.pending = Some(restart);
        self.handover.restart = Some(restart);
        self.handover.asked_again = 0;
    }

    /// Whether a jump (or a restart) waits for its set.
    pub(crate) fn awaits_jump(&self) -> bool {
        matches!(
            self.handover.plan,
            Some(Plan {
                want: Want::Jump { .. },
                ..
            })
        )
    }

    /// Forgets the start on its way (it was asked for something that
    /// changed: the engine); a jump or restart pending asks again.
    pub(crate) fn forget_plan(&mut self) {
        self.handover.forget();
    }

    /// Drops a restart still pending (the engine switch it was for was
    /// asked back).
    pub(crate) fn cancel_restart(&mut self) {
        if let (Some(restart), Some(pending)) = (self.handover.restart, self.pending)
            && restart == pending
        {
            self.pending = None;
            self.handover.restart = None;
            self.handover.forget();
        }
    }

    /// Forgets a plan for layers coming back once none of them waits to
    /// come back any more (`waiting`: parked and heard; bit n, layer n):
    /// they came back another way, or nobody hears them again (a growing
    /// deck's stems that ran out before their set landed). Its set goes
    /// back, so the one set that goes round is not held for nothing.
    pub(crate) fn drop_stale_return(&mut self, waiting: u8) {
        if let Some(Plan {
            want: Want::Layers { layers },
            ..
        }) = self.handover.plan
            && layers & waiting == 0
        {
            self.handover.forget();
        }
    }

    /// Whether the jump `pending` landing now was a restart (not a jump).
    pub(crate) fn was_restart(&mut self, pending: Pending) -> bool {
        self.handover.restart.take() == Some(pending)
    }

    /// Whether the deck plays straight in this chunk though keylock is on:
    /// it is not stretching yet and its prepared start is on its way, or it
    /// only fades out (a stopped deck let go of).
    pub(crate) fn plays_straight(&self) -> bool {
        let fades_out = self.handover.on && self.transport == Transport::Stopped;
        (self.handover.deferring || fades_out) && !self.stretching
    }

    /// The tail of a deck not stretching yet plays straight too.
    pub(crate) fn straight_tail(&mut self, on: bool) -> bool {
        let was = self.handover.deferring;
        if self.handover.on && !self.stretching {
            self.handover.deferring = on;
        }
        was
    }

    /// The chunk is over: a deferred jump is back in `pending`.
    pub(crate) fn end_deferral(&mut self) {
        self.handover.deferring = false;
    }

    /// The playhead others see (sync lines decks up by it): while a jump
    /// waits for its set, the place it will land.
    pub(crate) fn shown_position(&self) -> f64 {
        match self.pending {
            Some(p) if self.prepares_jump(p) => {
                let to = p.jump_to.unwrap_or(self.position);
                self.landing_place(to, p.issued_at, self.position)
            }
            _ => self.position,
        }
    }

    /// A deck with keylock and nothing pending: its stretchers started
    /// where it stands, or a set asked for.
    pub(crate) fn want_here(&mut self) {
        if !self.handover.on
            || !self.keylock
            || self.reverse
            || self.scratch.is_some()
            || self.pending.is_some()
            || self.handover.deferring
            || self.track.is_none()
            || self.primed == Some(self.prime_key())
            || self.keylock_transpose(SUB_BLOCK).is_none()
        {
            return;
        }
        self.handover.want(Want::Here);
    }

    /// Whether the silent deck waits for its set in this chunk rather than
    /// start in place: a jump deferred, or a start from where it stands
    /// (at most `LONGEST_WAIT` blocks).
    pub(crate) fn starts_later(&mut self) -> bool {
        if self.gain > 0.0 || self.transport == Transport::Stopped {
            return false;
        }
        if self.handover.deferring {
            return true;
        }
        self.want_here();
        self.handover.waits(Want::Here)
    }

    fn serves_here(&self, set: &Prepared) -> bool {
        let Some(material) = &self.track else {
            return false;
        };
        let wanted = self.start_key(material, self.position, self.start_layers(material), false);
        match (set.key, wanted) {
            (Some(made), Some(wanted)) => {
                made.position.to_bits() == wanted.position.to_bits()
                    && made.serves(&wanted, self.source_rate())
            }
            _ => false,
        }
    }

    /// Where a planned jump lands: the place its set was started for, when
    /// the deck's own landing `target` is within reach of it (the deck's
    /// tempo summed over the blocks meanwhile lands a hair away). With or
    /// without the set, so a fallback lands where the set would have.
    pub(crate) fn planned_landing(&self, target: f64) -> f64 {
        let (Some(plan), Some(material)) = (self.handover.plan, &self.track) else {
            return target;
        };
        let (Want::Jump { .. }, Some((_, made))) = (plan.want, plan.sent) else {
            return target;
        };
        let wanted = self.start_key(material, target, self.start_layers(material), false);
        match wanted {
            Some(wanted) if made.serves(&wanted, self.source_rate()) => made.position,
            _ => target,
        }
    }

    /// Starts the keylock at `target`: on the set prepared for it when one
    /// waits and serves, in place otherwise (counted as a fallback when a
    /// preparer serves the deck).
    pub(crate) fn start_keylock(&mut self, target: f64) {
        if self.handover.on {
            if self.take_prepared(target) {
                return;
            }
            self.note_fallback();
            self.handover.forget();
        }
        self.prime_keylock(target);
    }

    /// Starts the keylock at `target` for a landing: as `start_keylock`,
    /// but a deck being heard whose set is not there or does not serve
    /// plays straight from `target` and asks for another, rather than do
    /// the work in its render.
    pub(crate) fn start_heard(&mut self, target: f64) {
        if !self.handover.on || self.next_engine.is_some() {
            self.start_keylock(target);
            return;
        }
        if self.keylock_transpose(SUB_BLOCK).is_none() {
            // Out of keylock's range: nothing to start until it is back
            // (`puts_start_off`).
            self.handover.forget();
            self.stretching = false;
            self.primed = None;
            return;
        }
        if self.gain == 0.0 {
            self.start_keylock(target);
            return;
        }
        let came = self.handover.ready.is_some();
        let h = &mut self.handover;
        (h.late, h.missed) = if came {
            (0, h.missed + 1)
        } else {
            (h.late + 1, h.missed)
        };
        let enough = h.late > MOST_LATE || h.missed > MOST_MISSED;
        if self.take_prepared(target) {
            (self.handover.late, self.handover.missed) = (0, 0);
        } else if enough {
            (self.handover.late, self.handover.missed) = (0, 0);
            self.start_keylock(target);
        } else {
            self.play_straight();
        }
    }

    /// The deck plays straight from here, and asks for a keylock start at
    /// the next block (`restart_prepared`).
    fn play_straight(&mut self) {
        self.stretching = false;
        self.primed = None;
        self.bridge.stop();
        self.prime_due = true;
    }

    /// Whether the tempo moved so much since the last block that a start
    /// asked for now would not serve when it lands.
    pub(crate) fn tempo_swings(&self) -> bool {
        (self.tempo - self.last_tempo).abs() > prepare::TEMPO_SHARE * self.tempo.abs()
    }

    /// Whether a deck about to stretch, not stretching yet and with nothing
    /// started where it is, plays straight in this chunk instead: it is
    /// heard, so its start is prepared.
    pub(crate) fn puts_start_off(&mut self) -> bool {
        if !self.handover.on
            || self.gain == 0.0
            || self.stretching
            || self.next_engine.is_some()
            || self.primed == Some(self.prime_key())
        {
            return false;
        }
        self.play_straight();
        true
    }

    fn take_prepared(&mut self, target: f64) -> bool {
        let Some(material) = self.track.clone() else {
            return false;
        };
        let set = self.handover.ready.take();
        self.handover.plan = None;
        let wanted = self.start_key(&material, target, self.start_layers(&material), false);
        let serves = |set: &Prepared| match (set.key, wanted) {
            (Some(made), Some(wanted)) => {
                made.position.to_bits() == target.to_bits()
                    && made.serves(&wanted, self.source_rate())
            }
            _ => false,
        };
        match set {
            Some(set) if serves(&set) => {
                self.install(set);
                true
            }
            Some(set) => {
                self.handover.give_back(set);
                false
            }
            None => false,
        }
    }

    /// Swaps the set's started stretchers in, as `prime_keylock` would have
    /// left them, and gives the set back with the old ones.
    fn install(&mut self, mut set: Box<Prepared>) {
        let Some(key) = set.key else {
            self.handover.give_back(set);
            return;
        };
        if key.engine != self.engine {
            self.switch_to_prepared(&mut set, key.engine);
        }
        for l in (0..self.capacity().min(MAX_LAYERS)).filter(|&l| key.has(l)) {
            std::mem::swap(&mut self.stretchers[l], &mut set.stretchers[l]);
            self.reads[l] = set.reads[l];
            self.read_seams[l] = set.seams[l];
            self.entry_gain[l] = 1.0;
        }
        self.transpose = key.transpose;
        self.carry = 0.0;
        self.position = key.position;
        self.primed = Some(self.prime_key());
        if self.engine == KeylockEngine::Light {
            // Light started afresh plays nothing for its latency: the
            // playhead plays straight meanwhile (`bridge`).
            self.bridge.start(self.stretchers[0].output_latency());
        }
        self.note_taken();
        self.handover.give_back(set);
    }

    /// The deck takes the engine of a set started on the other one: its
    /// holder of Fine engines changes places with the set's (switching to
    /// Fine its full one goes, an empty one comes; to Light the empty one
    /// goes), so the preparer gets the engines the deck no longer needs.
    fn switch_to_prepared(&mut self, set: &mut Prepared, engine: KeylockEngine) {
        std::mem::swap(&mut self.fine, &mut set.fine);
        if engine == KeylockEngine::Fine && self.fine.is_none() {
            // Not handed an empty holder (cannot happen: the preparer brings
            // one): keep the full one, for a switch back in place.
            std::mem::swap(&mut self.fine, &mut set.fine);
        }
        self.engine = engine;
        self.next_engine = None;
        self.stretching = false;
    }

    /// Layers coming back (`back`, parked: `parking`) beside the layers
    /// playing: those of them that start now. They wait, parked, for a set
    /// started for them, asked once no other start is on its way, and are
    /// swapped in when it lands (fading in). A layer in `urgent` (needed
    /// now) whose set has not landed starts in place, and so does one whose
    /// set came late or no longer serves, except on a growing deck: there
    /// nothing waits for a layer that is not urgent (the mix plays while
    /// the stems come back, the stems while the mix does), so it asks
    /// again. Those starting in place are returned (counted as fallbacks).
    /// Without a preparer every layer starts in place at once.
    pub(crate) fn layers_back(&mut self, back: u8, urgent: u8) -> u8 {
        if !self.handover.on {
            return back;
        }
        let plan = match self.handover.plan {
            None => {
                self.handover.want(Want::Layers { layers: back });
                self.handover.plan
            }
            plan => plan,
        };
        let Some(Plan {
            want: Want::Layers { layers },
            ..
        }) = plan
        else {
            // Another start is on its way: they wait for it to land.
            return self.layers_fall_back(back & urgent);
        };
        let wanted = Want::Layers { layers };
        if self.handover.waits(wanted) {
            let now = back & urgent;
            if now & layers != 0 {
                // Needed before their set: they start in place, now.
                self.handover.forget();
            }
            return self.layers_fall_back(now);
        }
        self.handover.plan = None;
        let set = self.handover.ready.take();
        let landed = layers & back;
        match set {
            Some(set) if self.serves_layers(&set, landed) => {
                self.install_layers(set, landed);
                self.layers_fall_back(back & urgent & !landed)
            }
            other => {
                if let Some(set) = other {
                    self.handover.give_back(set);
                }
                let later = back & !urgent;
                if self.is_growing() && later != 0 {
                    self.handover.want(Want::Layers { layers: later });
                    return self.layers_fall_back(back & urgent);
                }
                self.layers_fall_back(landed | (back & urgent))
            }
        }
    }

    /// Counts `layers` started in place (a fallback), if any.
    fn layers_fall_back(&mut self, layers: u8) -> u8 {
        if layers != 0 {
            self.note_fallback();
        }
        layers
    }

    fn serves_layers(&self, set: &Prepared, layers: u8) -> bool {
        let Some(material) = &self.track else {
            return false;
        };
        let wanted = self.start_key(material, self.position, layers, true);
        match (set.key, wanted) {
            (Some(made), Some(wanted)) => {
                self.next_engine.is_none() && made.serves(&wanted, self.source_rate())
            }
            _ => false,
        }
    }

    /// Swaps the set's stretchers in for `layers`, which fade in, and gives
    /// the set back with the old ones.
    fn install_layers(&mut self, mut set: Box<Prepared>, layers: u8) {
        for l in (0..self.capacity().min(MAX_LAYERS)).filter(|&l| layers & (1 << l) != 0) {
            std::mem::swap(&mut self.stretchers[l], &mut set.stretchers[l]);
            self.reads[l] = set.reads[l];
            self.read_seams[l] = set.seams[l];
            self.parked[l] = false;
            self.entry_gain[l] = 0.0;
        }
        self.note_taken();
        self.handover.give_back(set);
    }

    /// Forgets the starts asked for (a new track, an unload).
    pub(crate) fn forget_starts(&mut self) {
        self.handover.forget();
    }

    /// A deck that waits for its set plays nothing from `from` on: the
    /// playhead stays, or (a jump of a deck already playing) moves on
    /// silently, so the jump lands in time.
    pub(crate) fn wait_silently(&mut self, out: &mut [Box<[[f32; 2]]>], from: usize, n: usize) {
        if self.handover.deferring {
            let looping = self.looping.unwrap_or_default();
            let advanced = self.position + (n - from) as f64 * self.tempo * self.rate_ratio();
            self.position = looping.wrap(self.position, self.clamp(advanced));
        }
        self.handover.bits |= AWAITING;
        for o in out.iter_mut() {
            o[from..n].fill([0.0; 2]);
        }
    }
}

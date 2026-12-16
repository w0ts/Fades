//! When a track is in the master out (pure): what is heard there, and the
//! entries made of it.
//!
//! A track is in while its deck plays and its channel is open to the master
//! ([`on_master`]). What a DJ does with a playing track would cut it into
//! pieces (a transform, a cut on the crossfader, a stop and go), so an entry
//! only ends once the track has been gone for [`GAP_S`], and one that was
//! never heard for [`HEARD_S`] in all is not an entry.

use fades_engine::{DECKS, MixerState, fader_gain};

use crate::played::AUDIBLE_FADER;

/// A track gone for longer than this is out, and back later it is a new
/// entry; gone for less, its entry goes on. Longer than four bars at 100
/// BPM (9.6 s), the longest a track is usually cut for effect.
pub const GAP_S: f64 = 10.0;
/// A track heard for less than this in all is not listed: a fader knocked,
/// a wrong deck started.
pub const HEARD_S: f64 = 3.0;
/// The first sound of an entry must last this long, or the track comes in
/// later: the one frame between a load and the deck's stop is not a start.
pub const FLASH_S: f64 = 0.1;

/// Whether channel `channel` is heard on the master: its fader and its side
/// of the crossfader together let through more than a fader at
/// `AUDIBLE_FADER` alone (the level the play history counts from), it is
/// not muted, and the master is not turned all the way down. The headphone
/// cue plays no part in it.
pub fn on_master(mixer: &MixerState, channel: usize) -> bool {
    mixer.master_volume > 0.0 && mixer.channel_level(channel) > fader_gain(AUDIBLE_FADER)
}

/// A track's time in the master out, in seconds from the start.
#[derive(Debug, Clone, PartialEq)]
pub struct Span<T> {
    pub deck: usize,
    pub track: T,
    pub in_s: f64,
    /// Infinite while it is still heard.
    pub out_s: f64,
}

#[derive(Debug, Clone)]
struct Open<T> {
    track: T,
    in_s: f64,
    /// When it was last heard.
    last_s: f64,
    /// How long it was heard in all.
    heard_s: f64,
    on: bool,
}

impl<T: Clone> Open<T> {
    fn span(&self, deck: usize) -> Option<Span<T>> {
        (self.heard_s >= HEARD_S).then(|| Span {
            deck,
            track: self.track.clone(),
            in_s: self.in_s,
            out_s: if self.on { f64::INFINITY } else { self.last_s },
        })
    }
}

/// Follows what each deck puts on the master and makes the entries.
#[derive(Debug, Clone)]
pub struct Clock<T> {
    now_s: f64,
    open: [Option<Open<T>>; DECKS],
    done: Vec<Span<T>>,
}

impl<T> Default for Clock<T> {
    fn default() -> Self {
        Self {
            now_s: 0.0,
            open: std::array::from_fn(|_| None),
            done: Vec::new(),
        }
    }
}

impl<T: Clone + PartialEq> Clock<T> {
    /// From `now_s` on, each deck puts `heard` on the master (`None`:
    /// nothing). What it put there before lasted until `now_s`, however
    /// long ago the last call was.
    pub fn tick(&mut self, now_s: f64, heard: [Option<T>; DECKS]) {
        let now_s = now_s.max(self.now_s);
        let passed = now_s - self.now_s;
        self.now_s = now_s;
        for (deck, (open, heard)) in self.open.iter_mut().zip(heard).enumerate() {
            if let Some(o) = open.as_mut().filter(|o| o.on) {
                o.heard_s += passed;
                o.last_s = now_s;
            }
            let Some(track) = heard else {
                if let Some(o) = open {
                    o.on = false;
                    if o.heard_s < FLASH_S {
                        *open = None;
                    }
                }
                continue;
            };
            match open {
                Some(o) if o.track == track && now_s - o.last_s <= GAP_S => o.on = true,
                _ => {
                    if let Some(mut o) = open.take() {
                        o.on = false;
                        self.done.extend(o.span(deck));
                    }
                    *open = Some(Open {
                        track,
                        in_s: now_s,
                        last_s: now_s,
                        heard_s: 0.0,
                        on: true,
                    });
                }
            }
        }
    }

    /// The entries so far, in the order the tracks came in.
    pub fn spans(&self) -> Vec<Span<T>> {
        let open = self.open.iter().enumerate();
        let open = open.filter_map(|(deck, o)| o.as_ref()?.span(deck));
        let mut spans: Vec<Span<T>> = self.done.iter().cloned().chain(open).collect();
        spans.sort_by(|a, b| a.in_s.total_cmp(&b.in_s).then(a.deck.cmp(&b.deck)));
        spans
    }
}

#[cfg(test)]
mod tests {
    use fades_engine::Assign;

    use super::*;

    const A: char = 'a';
    const B: char = 'b';

    /// What decks 0 and 1 put on the master from each time on; the entries
    /// at the end as (deck, track, in, out).
    fn run(steps: &[(f64, Option<char>, Option<char>)]) -> Vec<(usize, char, f64, f64)> {
        let mut clock = Clock::default();
        for &(at, a, b) in steps {
            clock.tick(at, [a, b, None, None]);
        }
        let spans = clock.spans().into_iter();
        spans.map(|s| (s.deck, s.track, s.in_s, s.out_s)).collect()
    }

    #[test]
    fn two_tracks_mixed_overlap() {
        let listed = run(&[
            (0.0, Some(A), None),
            (60.0, Some(A), Some(B)),
            (90.0, None, Some(B)),
            (200.0, None, None),
        ]);
        assert_eq!(listed, [(0, A, 0.0, 90.0), (1, B, 60.0, 200.0)]);
    }

    #[test]
    fn a_track_still_heard_has_no_end_yet() {
        let listed = run(&[(0.0, Some(A), None), (30.0, Some(A), None)]);
        assert_eq!(listed, [(0, A, 0.0, f64::INFINITY)]);
    }

    #[test]
    fn a_transform_and_a_short_stop_do_not_split_an_entry() {
        let mut steps = vec![(0.0, Some(A), None)];
        // Cut on and off eight times a second for 4 s, then stopped for 8 s.
        for i in 0..32 {
            let at = 20.0 + f64::from(i) * 0.125;
            steps.push((at, (i % 2 == 1).then_some(A), None));
        }
        steps.extend([(24.0, None, None), (32.0, Some(A), None)]);
        steps.push((60.0, None, None));
        assert_eq!(run(&steps), [(0, A, 0.0, 60.0)]);
    }

    #[test]
    fn a_track_brought_in_by_a_transform_is_in_from_its_first_cut() {
        let mut steps = Vec::new();
        for i in 0..16 {
            let at = 5.0 + f64::from(i) * 0.25;
            steps.push((at, (i % 2 == 0).then_some(A), None));
        }
        steps.extend([(9.0, Some(A), None), (40.0, None, None)]);
        assert_eq!(run(&steps), [(0, A, 5.0, 40.0)]);
    }

    #[test]
    fn a_track_back_after_being_gone_is_a_new_entry() {
        let gone = GAP_S + 0.1;
        let listed = run(&[
            (0.0, Some(A), None),
            (30.0, None, None),
            (30.0 + gone, Some(A), None),
            (80.0, None, None),
        ]);
        assert_eq!(listed, [(0, A, 0.0, 30.0), (0, A, 30.0 + gone, 80.0)]);
    }

    #[test]
    fn a_short_touch_is_not_listed() {
        let listed = run(&[(5.0, Some(A), None), (5.0 + HEARD_S - 0.5, None, None)]);
        assert_eq!(listed, []);
        // Nor does it move the start of the real entry, long after.
        let listed = run(&[
            (5.0, Some(A), None),
            (6.0, None, None),
            (50.0, Some(A), None),
            (90.0, None, None),
        ]);
        assert_eq!(listed, [(0, A, 50.0, 90.0)]);
    }

    #[test]
    fn the_frame_between_a_load_and_the_stop_is_no_start() {
        let listed = run(&[
            (0.0, Some(A), None),
            // B takes A's place and stands still, then starts 6 s later.
            (30.0, Some(B), None),
            (30.02, None, None),
            (36.0, Some(B), None),
            (70.0, None, None),
        ]);
        assert_eq!(listed, [(0, A, 0.0, 30.0), (0, B, 36.0, 70.0)]);
    }

    #[test]
    fn another_track_on_the_same_deck_ends_the_first() {
        let listed = run(&[
            (0.0, Some(A), None),
            (30.0, Some(B), None),
            (70.0, None, None),
        ]);
        assert_eq!(listed, [(0, A, 0.0, 30.0), (0, B, 30.0, 70.0)]);
        // The same track loaded again at once goes on.
        let listed = run(&[
            (0.0, Some(A), None),
            (30.0, None, None),
            (32.0, Some(A), None),
            (70.0, None, None),
        ]);
        assert_eq!(listed, [(0, A, 0.0, 70.0)]);
    }

    fn mixer(fader: f32, assign: Assign, crossfader: f32) -> MixerState {
        let mut mixer = MixerState {
            crossfader,
            ..MixerState::default()
        };
        mixer.channels[0].fader = fader;
        mixer.channels[0].assign = assign;
        mixer
    }

    #[test]
    fn the_fader_the_crossfader_and_mute_decide_what_the_master_gets() {
        for (fader, assign, crossfader, heard) in [
            (1.0, Assign::Thru, 0.0, true),
            (AUDIBLE_FADER, Assign::Thru, 0.0, false),
            (0.1, Assign::Thru, 0.0, true),
            (1.0, Assign::A, 0.0, true),
            (1.0, Assign::A, 0.5, true),
            (1.0, Assign::A, 1.0, false),
            (1.0, Assign::B, 0.0, false),
            (1.0, Assign::B, 1.0, true),
            // Each lets a little through; together nothing is heard.
            (0.1, Assign::A, 0.9, false),
        ] {
            let on = on_master(&mixer(fader, assign, crossfader), 0);
            assert_eq!(on, heard, "{fader} {assign:?} {crossfader}");
        }
        let mut muted = mixer(1.0, Assign::Thru, 0.5);
        muted.channels[0].mute = true;
        assert!(!on_master(&muted, 0));
        let mut cued = mixer(0.0, Assign::Thru, 0.5);
        cued.channels[0].cue = true;
        assert!(!on_master(&cued, 0), "the headphones alone");
        let mut shut = mixer(1.0, Assign::Thru, 0.5);
        shut.master_volume = 0.0;
        assert!(!on_master(&shut, 0));
    }
}

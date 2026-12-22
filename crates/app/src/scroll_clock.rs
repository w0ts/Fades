//! The playhead the scrolling waveforms are drawn at. The engine reports a
//! deck's position once per audio block (11.6 ms at 512 frames and
//! 44.1 kHz), and the frames see those reports in uneven steps: none, one
//! or two blocks from one frame to the next. Drawn as reported, the
//! waveform jerks on whatever the frame rate. Here the playhead moves on
//! by the time between frames at the playback speed, and leans gently onto
//! the reports, so the waveform glides at an even speed and stays with the
//! audio. Jumps (cues, seeks, loops going round, a new track) show at once;
//! a still, scratched or frozen deck shows the engine's own position.

use std::time::Instant;

use fades_engine::DeckState;

/// How quickly the drawn playhead leans onto the reports (seconds): long
/// next to a block, so the reports' steps smooth out; short next to what
/// the eye follows, so a change of speed the speed does not tell (a sync
/// correction, a jog nudge) catches up at once.
const TAU_S: f64 = 0.15;
/// A report this far (seconds of track at normal speed) from where the
/// playhead would be is a jump: it shows at once.
const SNAP_S: f64 = 0.1;
/// The drawn playhead goes at most this far (seconds of play) past the
/// last report, should the reports stop (the end of the track, a quantized
/// start still waiting).
const MAX_LEAD_S: f64 = 0.05;
/// A longer wait between frames (the window hidden, a stall) starts over
/// from the report.
const MAX_FRAME_S: f64 = 0.25;

/// The track seconds a deck moves per second: 0 when the reported
/// position is the one to draw (stopped, scratched, a frozen slice).
pub(crate) fn speed(state: &DeckState) -> f64 {
    let held = state.freeze.is_some_and(|f| f.current.is_some());
    if !state.loaded || !state.playing || state.scratching || held {
        return 0.0;
    }
    if state.reverse {
        -state.tempo
    } else {
        state.tempo
    }
}

/// Where to draw the playhead now: `shown_s` was drawn `dt_s` ago, the
/// engine reports `reported_s`, and the deck moves at `speed` track
/// seconds per second.
pub(crate) fn next_position(shown_s: f64, reported_s: f64, speed: f64, dt_s: f64) -> f64 {
    leaning(shown_s, reported_s, (speed, dt_s), TAU_S)
}

/// `next_position`, leaning onto the report in `tau_s` seconds.
fn leaning(shown_s: f64, reported_s: f64, (speed, dt_s): (f64, f64), tau_s: f64) -> f64 {
    if speed == 0.0 || !(0.0..=MAX_FRAME_S).contains(&dt_s) || !shown_s.is_finite() {
        return reported_s;
    }
    let predicted = shown_s + speed * dt_s;
    let error = reported_s - predicted;
    if error.abs() > SNAP_S * speed.abs().max(1.0) {
        return reported_s;
    }
    let gain = 1.0 - (-dt_s / tau_s).exp();
    let next = predicted + error * gain;
    let lead = reported_s + speed * MAX_LEAD_S;
    // Never back against the play, never far past the engine.
    if speed > 0.0 {
        next.max(shown_s).min(lead)
    } else {
        next.min(shown_s).max(lead)
    }
}

/// What tells a jump that may be short: a new track, a seek, a cue.
fn jump_key(state: &DeckState) -> (u64, u64, u64) {
    (state.generation, state.jumps, state.seeks)
}

/// One deck's drawn playhead, moved on once per frame.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct ScrollClock {
    last: Option<Drawn>,
}

#[derive(Debug, Clone, Copy)]
struct Drawn {
    at: Instant,
    /// The report the frame drew from, and where it drew the playhead.
    reported_s: f64,
    shown_s: f64,
    key: (u64, u64, u64),
}

impl ScrollClock {
    /// The frame at `now` draws the deck in `state`.
    pub(crate) fn follow(&mut self, state: &DeckState, now: Instant) {
        let key = jump_key(state);
        let shown_s = match self.last {
            Some(last) if last.key == key => next_position(
                last.shown_s,
                state.position_s,
                speed(state),
                now.saturating_duration_since(last.at).as_secs_f64(),
            ),
            _ => state.position_s,
        };
        let shown_s = if state.duration_s > 0.0 {
            shown_s.min(state.duration_s)
        } else {
            shown_s
        };
        self.last = Some(Drawn {
            at: now,
            reported_s: state.position_s,
            shown_s,
            key,
        });
    }

    /// When the last frame followed the deck.
    pub(crate) fn at(&self) -> Option<Instant> {
        self.last.map(|d| d.at)
    }

    /// Where to draw the playhead of `state`: the engine's own position
    /// unless this frame's `follow` saw that same report.
    pub(crate) fn position(&self, state: &DeckState) -> f64 {
        self.last
            .filter(|d| d.reported_s.to_bits() == state.position_s.to_bits())
            .filter(|d| d.key == jump_key(state))
            .map_or(state.position_s, |d| d.shown_s)
    }
}

/// The playhead of a recording made as it plays (a live input's, an
/// Overbridge deck's), moved on once per frame. The sound comes in pieces
/// (the audio blocks a frame finds): drawn at its newest, the waveform
/// jerks by one, two or three of them from frame to frame. Its newest
/// sound is what the engine mixes now, as a track deck's report is where
/// it plays now: here the playhead follows the sound received exactly as a
/// track deck's follows its reports (the same lean, no lag), so what
/// plays now is at the playhead on every deck, in phase. When the sound is
/// a little late the trace ends just short of the playhead; it is never
/// moved back.
#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct RecordingClock {
    /// When the last frame drew, and where.
    last: Option<(Instant, f64)>,
}

impl RecordingClock {
    /// The frame at `now` draws a recording whose sound received ends at
    /// `received_s`. A recording started again (an earlier end) shows at
    /// once.
    pub(crate) fn follow(&mut self, received_s: f64, now: Instant) {
        let shown_s = self.last.map_or(received_s, |(at, shown_s)| {
            let dt_s = now.saturating_duration_since(at).as_secs_f64();
            next_position(shown_s, received_s, 1.0, dt_s)
        });
        self.last = Some((now, shown_s));
    }

    /// Where to draw the playhead of a recording received up to
    /// `received_s`: where the last frame moved it, or the newest sound
    /// before any frame did.
    pub(crate) fn position(&self, received_s: f64) -> f64 {
        self.last.map_or(received_s, |(_, shown_s)| shown_s)
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    const BLOCK_S: f64 = 512.0 / 44_100.0;

    fn playing(position_s: f64) -> DeckState {
        DeckState {
            loaded: true,
            playing: true,
            tempo: 1.0,
            position_s,
            duration_s: 300.0,
            ..DeckState::default()
        }
    }

    /// The engine's report at `t` (seconds) for a deck playing from 10 s
    /// at `tempo`: the end of the last whole block.
    fn report(t: f64, tempo: f64) -> f64 {
        10.0 + (t / BLOCK_S).floor() * BLOCK_S * tempo
    }

    /// The playhead's moves from frame to frame at `hz` for a second, drawn
    /// as reported and as the clock draws it.
    fn steps(hz: f64, tempo: f64) -> (Vec<f64>, Vec<f64>) {
        let start = Instant::now();
        let mut clock = ScrollClock::default();
        let (mut raw, mut smooth) = (Vec::new(), Vec::new());
        let mut last: Option<(f64, f64)> = None;
        // Half a second to settle, then a second measured.
        for frame in 0..(1.5 * hz) as usize {
            let t = 0.003 + frame as f64 / hz;
            let state = DeckState {
                tempo,
                ..playing(report(t, tempo))
            };
            clock.follow(&state, start + Duration::from_secs_f64(t));
            let shown = clock.position(&state);
            if let Some((r, s)) = last
                && t > 0.5
            {
                raw.push(state.position_s - r);
                smooth.push(shown - s);
            }
            last = Some((state.position_s, shown));
        }
        (raw, smooth)
    }

    fn spread(moves: &[f64]) -> f64 {
        let max = moves.iter().copied().fold(f64::MIN, f64::max);
        let min = moves.iter().copied().fold(f64::MAX, f64::min);
        max - min
    }

    #[test]
    fn the_playhead_moves_evenly_between_uneven_reports() {
        for hz in [60.0, 120.0] {
            for tempo in [1.0, 1.08, 0.92] {
                let (raw, smooth) = steps(hz, tempo);
                let even = tempo / hz;
                // As reported: steps of none, one or two blocks.
                assert!(spread(&raw) > 0.9 * BLOCK_S, "{hz} Hz: {raw:?}");
                // Drawn: within a fifteenth of a frame's move of even.
                assert!(
                    smooth.iter().all(|m| (m - even).abs() < even / 15.0),
                    "{hz} Hz at {tempo}: {smooth:?}"
                );
            }
        }
    }

    #[test]
    fn the_drawn_playhead_stays_with_the_reports() {
        let start = Instant::now();
        let mut clock = ScrollClock::default();
        for frame in 0..240 {
            let t = f64::from(frame) / 120.0;
            let state = playing(report(t, 1.0));
            clock.follow(&state, start + Duration::from_secs_f64(t));
            let behind = state.position_s - clock.position(&state);
            assert!(behind.abs() < BLOCK_S, "frame {frame}: {behind}");
        }
    }

    #[test]
    fn jumps_loops_and_still_decks_show_the_report_at_once() {
        // A loop going round, a jump back or forward.
        assert_eq!(next_position(20.0, 19.0, 1.0, 0.008), 19.0);
        assert_eq!(next_position(20.0, 25.0, 1.0, 0.008), 25.0);
        // A short loop going round: back to it, not on past it.
        let looped = next_position(20.0, 19.97, 1.0, 0.008);
        assert!(looped <= 19.97 + MAX_LEAD_S, "{looped}");
        // Stopped, or a long gap between frames.
        assert_eq!(next_position(20.0, 20.5, 0.0, 0.008), 20.5);
        assert_eq!(next_position(20.0, 20.004, 1.0, 1.0), 20.004);
        // A cue jump a little ahead still lands at once.
        let start = Instant::now();
        let mut clock = ScrollClock::default();
        let mut state = playing(10.0);
        clock.follow(&state, start);
        state.position_s = 10.03;
        state.jumps += 1;
        clock.follow(&state, start + Duration::from_millis(8));
        assert_eq!(clock.position(&state), 10.03);
    }

    #[test]
    fn the_playhead_never_runs_back_nor_far_past_the_engine() {
        // Reports stop (end of the track): it stops just past the last.
        let mut shown = 20.0;
        for _ in 0..100 {
            let next = next_position(shown, 20.0, 1.0, 1.0 / 120.0);
            assert!(next >= shown);
            shown = next;
        }
        assert!(shown <= 20.0 + MAX_LEAD_S + 1e-12, "{shown}");
        // Backwards (reverse) mirrors it.
        let back = next_position(20.0, 19.99, -1.0, 1.0 / 120.0);
        assert!((19.99 - MAX_LEAD_S..20.0).contains(&back), "{back}");
    }

    #[test]
    fn scratching_reverse_and_frozen_decks_have_their_speed() {
        let mut state = playing(10.0);
        state.tempo = 1.1;
        assert!((speed(&state) - 1.1).abs() < 1e-12);
        state.reverse = true;
        assert!((speed(&state) + 1.1).abs() < 1e-12);
        state.scratching = true;
        assert_eq!(speed(&state), 0.0);
        state.scratching = false;
        state.playing = false;
        assert_eq!(speed(&state), 0.0);
    }

    #[test]
    fn another_report_than_the_one_followed_draws_as_reported() {
        let start = Instant::now();
        let mut clock = ScrollClock::default();
        let state = playing(10.0);
        assert_eq!(clock.position(&state), 10.0);
        clock.follow(&state, start);
        let later = playing(10.0116);
        assert_eq!(clock.position(&later), 10.0116);
    }

    /// Audio blocks of 320 frames at 44.1 kHz, each block's arrival (s)
    /// over `seconds`: `paired`, two at once every other block (a wireless
    /// output's way); otherwise each one up to half a block early or late.
    fn arrivals(seconds: f64, paired: bool) -> Vec<f64> {
        let block = UNEVEN_BLOCK as f64 / 44_100.0;
        let mut seed = 0x2545_f491_4f6c_dd1d_u64;
        let mut jitter = move || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 11) as f64 / (1u64 << 53) as f64 - 0.5
        };
        (0..(seconds / block) as usize)
            .map(|k| {
                if paired {
                    (k | 1) as f64 * block
                } else {
                    (k as f64 + 0.5 + jitter()) * block
                }
            })
            .collect()
    }

    const UNEVEN_BLOCK: usize = 320;

    /// Each 60 Hz frame's move (after half a second to settle), as a share
    /// of an even move, for a recording drawn at its newest sound
    /// (`newest`), the same drawn by its clock (`drawn`) and a track deck
    /// drawn by its own (`track`), the blocks arriving at `blocks`.
    fn uneven_moves(blocks: &[f64]) -> [Vec<f64>; 3] {
        let rate = 44_100;
        let hz = 60.0;
        let start = Instant::now();
        let block = vec![0.25f32; 2 * UNEVEN_BLOCK];
        let mut live = crate::waveform::live::LivePeaks::new(rate);
        let (mut recorded, mut track) = (RecordingClock::default(), ScrollClock::default());
        let mut came = 0;
        let mut last: Option<[f64; 3]> = None;
        let mut moves: [Vec<f64>; 3] = Default::default();
        for frame in 0..(2.5 * hz) as usize {
            let t = frame as f64 / hz;
            while blocks.get(came).is_some_and(|&at| at <= t) {
                live.feed(&block);
                came += 1;
            }
            let now = start + Duration::from_secs_f64(t);
            let end = live.received_s();
            recorded.follow(end, now);
            let drawn = recorded.position(end);
            let state = playing(10.0 + (came * UNEVEN_BLOCK) as f64 / f64::from(rate));
            track.follow(&state, now);
            // The same sound received as the track's report: drawn at the
            // same place, to the bit of a nanosecond, whatever the blocks.
            let off = drawn - (track.position(&state) - 10.0);
            assert!(off.abs() < 1e-9, "{t}: recording {off} s off the track");
            assert!(drawn <= end + MAX_LEAD_S, "{t}: {drawn} past {end}");
            let at = [end, drawn, track.position(&state)];
            if let Some(before) = last
                && t > 0.5
            {
                for k in 0..3 {
                    moves[k].push((at[k] - before[k]) * hz);
                }
            }
            last = Some(at);
        }
        moves
    }

    fn worst(moves: &[f64]) -> f64 {
        moves.iter().map(|m| (m - 1.0).abs()).fold(0.0, f64::max)
    }

    /// Measured (the User, 2026-12-22: "very not smooth"): drawn at its
    /// newest sound, a recording moves by one to four bins a frame; drawn
    /// by its clock, evenly, as a track deck under the same blocks, and at
    /// the very place the track deck's is (no lag: "fix the phase").
    #[test]
    fn a_recording_scrolls_evenly_whatever_the_blocks_it_comes_in() {
        for paired in [false, true] {
            let [newest, drawn, track] = uneven_moves(&arrivals(3.0, paired));
            eprintln!(
                "paired {paired}: per-frame move off even, worst: newest {:.0} %, drawn {:.1} %, track {:.1} %",
                100.0 * worst(&newest),
                100.0 * worst(&drawn),
                100.0 * worst(&track),
            );
            assert!(worst(&newest) > 0.3, "the steps it had");
            assert!(worst(&drawn) < 1.0 / 15.0, "{drawn:?}");
            // A track deck's leans quicker (to catch a sync correction):
            // within a fifteenth, as between even blocks.
            assert!(worst(&track) < 1.0 / 15.0, "{track:?}");
        }
    }

    #[test]
    fn a_recording_started_again_shows_its_new_end_at_once() {
        let start = Instant::now();
        let mut clock = RecordingClock::default();
        // No lag: before any frame, the newest sound is at the playhead.
        assert_eq!(clock.position(1.0), 1.0);
        clock.follow(5.0, start);
        clock.follow(5.01, start + Duration::from_millis(10));
        let fresh = 0.02;
        clock.follow(fresh, start + Duration::from_millis(20));
        assert_eq!(clock.position(fresh), fresh);
    }
}

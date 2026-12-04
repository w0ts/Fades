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
    if speed == 0.0 || !(0.0..=MAX_FRAME_S).contains(&dt_s) || !shown_s.is_finite() {
        return reported_s;
    }
    let predicted = shown_s + speed * dt_s;
    let error = reported_s - predicted;
    if error.abs() > SNAP_S * speed.abs().max(1.0) {
        return reported_s;
    }
    let gain = 1.0 - (-dt_s / TAU_S).exp();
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

    /// Where to draw the playhead of `state`: the engine's own position
    /// unless this frame's `follow` saw that same report.
    pub(crate) fn position(&self, state: &DeckState) -> f64 {
        self.last
            .filter(|d| d.reported_s.to_bits() == state.position_s.to_bits())
            .filter(|d| d.key == jump_key(state))
            .map_or(state.position_s, |d| d.shown_s)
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
}

//! How often the screen draws on its own (input draws a frame at once
//! either way). While a realtime separation runs, the model shares the
//! graphics processor with the screen, and every frame drawn slows it down
//! (on a Mac, a 30-a-second load of 8 ms made it 23 % slower): the screen
//! then draws less often. The sound does not change.
//!
//! A frame asks for the next one counting from its own start, not from
//! whenever it asks, so frames start evenly apart however long each one's
//! work took; and never with a zero wait, which egui takes as "now, and
//! once more after" (two frames at once).

use std::time::{Duration, Instant};

use eframe::egui;

/// Moving content (playing decks' waveforms, meters) while a separation
/// runs: about 30 frames a second, every other refresh of a 60 Hz screen
/// (every fourth at 120 Hz), so the waveforms scroll in even steps instead
/// of mixing one- and two-refresh steps; a little under 1/30 s so a frame
/// due on the second refresh does not slip to the third.
pub const SEPARATING_FRAME: Duration = Duration::from_millis(30);
/// Nothing moving: a look now and then for what changed in the background.
pub const IDLE: Duration = Duration::from_millis(100);
/// Nothing moving while a separation runs.
pub const SEPARATING_IDLE: Duration = Duration::from_millis(250);
/// A running Performance test: its page (progress, live numbers, the
/// sweeping bar) draws at most this often. Its rows measure the audio and
/// the model, which a busy screen slows down.
pub const TEST_PAGE: Duration = Duration::from_millis(250);

/// What the screen shows and what runs behind it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Activity {
    /// Something moves on its own (a deck plays or loads).
    pub moving: bool,
    /// A realtime separation or a Performance test runs.
    pub separating: bool,
}

/// When the next frame is drawn without input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pace {
    /// At the screen's next refresh.
    Display,
    /// After this long.
    After(Duration),
}

/// The pace for `activity`.
pub const fn pace(activity: Activity) -> Pace {
    match (activity.moving, activity.separating) {
        (true, false) => Pace::Display,
        (true, true) => Pace::After(SEPARATING_FRAME),
        (false, false) => Pace::After(IDLE),
        (false, true) => Pace::After(SEPARATING_IDLE),
    }
}

/// The shortest wait asked for: egui takes a zero wait as two frames.
const SOONEST: Duration = Duration::from_millis(1);

/// The wait that starts the next frame `interval` after this one started,
/// `elapsed` ago: what is left of it, or at once (but not zero) when the
/// frame took longer.
pub fn wait_from_start(interval: Duration, elapsed: Duration) -> Duration {
    interval.saturating_sub(elapsed).max(SOONEST)
}

impl Pace {
    /// Asks `ctx` for the next frame at this pace, counted from this
    /// frame's start ([`set_frame`]; from now when not set).
    pub fn request(self, ctx: &egui::Context) {
        match self {
            Self::Display => ctx.request_repaint(),
            Self::After(interval) => {
                let elapsed = this_frame(ctx).map_or(Duration::ZERO, |f| f.started.elapsed());
                ctx.request_repaint_after(wait_from_start(interval, elapsed));
            }
        }
    }

    /// From one frame's start to the next: zero at the screen's refresh.
    pub fn interval(self) -> Duration {
        match self {
            Self::Display => Duration::ZERO,
            Self::After(interval) => interval,
        }
    }
}

/// This frame's pace of moving content and its start.
#[derive(Debug, Clone, Copy)]
struct Frame {
    moving: Pace,
    started: Instant,
    pass: u64,
}

fn key() -> egui::Id {
    egui::Id::unique("repaint moving")
}

fn this_frame(ctx: &egui::Context) -> Option<Frame> {
    ctx.data(|d| d.get_temp::<Frame>(key()))
        .filter(|f| f.pass == ctx.cumulative_pass_nr())
}

/// A frame starts: keeps its start and the pace of moving content, for
/// the views that animate while a deck plays ([`moving`]).
pub fn set_frame(ctx: &egui::Context, separating: bool) {
    let frame = Frame {
        moving: pace(Activity {
            moving: true,
            separating,
        }),
        started: Instant::now(),
        pass: ctx.cumulative_pass_nr(),
    };
    ctx.data_mut(|d| d.insert_temp(key(), frame));
}

/// Asks for the next frame of content that moves while a deck plays, at
/// this frame's pace ([`set_frame`]; the screen's refresh when not set).
pub fn moving(ctx: &egui::Context) {
    this_frame(ctx)
        .map_or(Pace::Display, |f| f.moving)
        .request(ctx);
}

/// From this frame's start to the next one's while something moves: what
/// the frame watch expects between frames (`frame_gap`).
pub fn planned(ctx: &egui::Context) -> Duration {
    this_frame(ctx).map_or(Duration::ZERO, |f| f.moving.interval())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(moving: bool, separating: bool) -> Pace {
        pace(Activity { moving, separating })
    }

    #[test]
    fn playing_decks_draw_at_every_refresh_until_a_separation_runs() {
        assert_eq!(at(true, false), Pace::Display);
        assert_eq!(at(true, true), Pace::After(SEPARATING_FRAME));
    }

    #[test]
    fn a_still_screen_looks_less_often_while_a_separation_runs() {
        assert_eq!(at(false, false), Pace::After(IDLE));
        assert_eq!(at(false, true), Pace::After(SEPARATING_IDLE));
    }

    #[test]
    fn moving_content_stays_fluid_and_a_running_test_page_calm() {
        let frames = |d: Duration| 1.0 / d.as_secs_f64();
        assert!((30.0..=34.0).contains(&frames(SEPARATING_FRAME)));
        assert!(frames(TEST_PAGE) <= 4.0);
        assert!(SEPARATING_IDLE >= IDLE);
    }

    /// The delay a frame asks for after `work` of its own, when it asks for
    /// moving content, and how long that frame took from its start to its
    /// request.
    fn delay(separating: bool, work: Duration) -> (Duration, Duration) {
        let ctx = egui::Context::default();
        let frame = || {
            let mut took = Duration::ZERO;
            let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
                let start = std::time::Instant::now();
                set_frame(ui.ctx(), separating);
                std::thread::sleep(work);
                moving(ui.ctx());
                took = start.elapsed();
            });
            out.textures_delta.clear();
            (
                out.viewport_output[&egui::ViewportId::ROOT].repaint_delay,
                took,
            )
        };
        // A new context asks for its first few frames itself.
        for _ in 0..4 {
            frame();
        }
        frame()
    }

    #[test]
    fn moving_content_follows_the_frame_s_pace_from_the_frame_s_start() {
        assert_eq!(delay(false, Duration::ZERO).0, Duration::ZERO);
        let ms = Duration::from_millis;
        // The frame asks for what is left of its pace once its own time is
        // counted: the two add up to the pace (to a millisecond).
        let (quick, took) = delay(true, Duration::ZERO);
        assert!(quick <= SEPARATING_FRAME, "{quick:?}");
        assert!(
            quick + took + ms(1) >= SEPARATING_FRAME,
            "{quick:?} + {took:?}"
        );
        // A frame that worked 12 ms asks for what is left of the 30.
        let (worked, _) = delay(true, ms(12));
        assert!(worked <= ms(18), "{worked:?}");
        assert!(worked > Duration::ZERO, "never two frames at once");
    }

    #[test]
    fn the_next_frame_starts_an_interval_after_this_one_started() {
        let ms = Duration::from_millis;
        assert_eq!(wait_from_start(ms(30), ms(4)), ms(26));
        assert_eq!(wait_from_start(ms(30), ms(0)), ms(30));
        // A frame longer than the interval: the next at once, with a wait
        // egui does not take for two frames.
        assert_eq!(wait_from_start(ms(30), ms(45)), SOONEST);
        assert!(SOONEST > Duration::ZERO);
    }

    #[test]
    fn the_plan_is_the_moving_pace_of_this_frame_only() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            set_frame(ui.ctx(), true);
            assert_eq!(planned(ui.ctx()), SEPARATING_FRAME);
        });
        out.textures_delta.clear();
        // A frame that did not set its pace has none from the last.
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            assert_eq!(planned(ui.ctx()), Duration::ZERO);
        });
        out.textures_delta.clear();
    }
}

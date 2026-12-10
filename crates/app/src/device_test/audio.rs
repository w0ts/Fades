//! Phase A's material and numbers: four decks of synthetic stems with
//! keylock, EQ, filter, sync and effects, and what a phase of the callback's
//! load makes of the engine's statistics.

use std::sync::Arc;
use std::time::Duration;

use fades_capability::model::headroom_pct;
use fades_engine::load_hist::LoadHistogram;
use fades_engine::{
    Band, Command, Controller, DeckCommand, EffectKind, FxCommand, Grid, KeylockEngine,
    MixerCommand, StatsSnapshot, Stems, SyncCommand, Track, create_effect,
};

/// The decks the test plays.
pub const DECKS: usize = 4;

/// What one phase of the callback's load came to.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct PhaseStats {
    /// Callbacks in the phase.
    pub calls: u64,
    /// The load the slowest hundredth of the callbacks stayed under, in
    /// permille of their budget (the top of the slice: never too low).
    pub p99_permille: Option<u64>,
    /// The mean load of the same callbacks, in permille of their budget.
    pub mean_permille: Option<u64>,
    /// Callbacks over their budget, stream errors and stalls.
    pub dropouts: u32,
    /// The slowest callback, in milliseconds.
    pub worst_ms: f32,
}

impl PhaseStats {
    /// The headroom the phase left, in percent.
    pub fn headroom_pct(&self) -> Option<f32> {
        self.p99_permille.map(headroom_pct)
    }
}

/// The statistics at one moment: the counters and the spread of the load.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Snap {
    pub stats: StatsSnapshot,
    pub hist: LoadHistogram,
}

/// What lies between two moments, with the slowest callback of that time.
pub fn between(before: &Snap, after: &Snap, worst: Duration) -> PhaseStats {
    let hist = after.hist.since(&before.hist);
    let counted = |a: u64, b: u64| u32::try_from(a.saturating_sub(b)).unwrap_or(u32::MAX);
    PhaseStats {
        calls: after.stats.callbacks.saturating_sub(before.stats.callbacks),
        p99_permille: hist.percentile_permille(0.99),
        mean_permille: hist.mean_permille(),
        dropouts: counted(after.stats.overruns, before.stats.overruns)
            .saturating_add(counted(after.stats.xruns, before.stats.xruns))
            .saturating_add(counted(after.stats.stalls, before.stats.stalls)),
        worst_ms: worst.as_secs_f32() * 1e3,
    }
}

/// A small deterministic noise, so a run is the same every time.
struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

/// `seconds` of stereo that is not a plain tone: a few tones that move, with
/// noise on top, so the resampling and the keylock do real work.
pub fn music_like(rate: u32, seconds: u32, seed: u64) -> Track {
    let mut noise = Noise(seed | 1);
    let step = (seed % 7) as f64 * 0.003;
    let frames = rate as usize * seconds as usize;
    let mut samples = Vec::with_capacity(frames * 2);
    for i in 0..frames {
        let t = i as f64 / f64::from(rate);
        let sweep = 1.0 + 0.5 * (t * 0.25).sin();
        let a = (t * std::f64::consts::TAU * (110.0 + step * 1e3) * sweep).sin();
        let b = (t * std::f64::consts::TAU * 440.0 * (1.0 + step)).sin();
        let n = f64::from(noise.next());
        samples.push(((0.25 * a + 0.15 * b + 0.05 * n) as f32).clamp(-1.0, 1.0));
        samples.push(((0.25 * a - 0.15 * b + 0.05 * n) as f32).clamp(-1.0, 1.0));
    }
    Track::from_stereo(rate, samples)
}

/// A deck's four stems, each its own material.
pub fn stems_for(rate: u32, seconds: u32, deck: usize) -> Arc<Stems> {
    Arc::new(Stems(std::array::from_fn(|k| {
        music_like(rate, seconds, 1 + 31 * deck as u64 + 7 * k as u64)
    })))
}

/// The material a deck plays in the test.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Material {
    /// A plain track.
    Plain,
    /// The four stems, mixed by the stem layer.
    Stems,
}

/// The plain mix deck `deck` plays in the test.
pub fn mix_for(rate: u32, seconds: u32, deck: usize) -> Arc<Track> {
    Arc::new(music_like(rate, seconds, 1 + 31 * deck as u64))
}

/// Loads decks `from..to` with `material`, a grid, keylock, EQ and filter and
/// sync on the followers. Nothing plays yet. `fine` puts the decks on the
/// fine keylock, else on the light one (a deck loaded again keeps the engine
/// it had, so the caller names it every time). A deck loaded again starts
/// from the top, so the caller plays it after.
pub fn load_decks(
    controller: &mut Controller,
    rate: u32,
    seconds: u32,
    fine: bool,
    (from, to): (usize, usize),
    material: Material,
) {
    for deck in from..to.min(DECKS) {
        let load = match material {
            Material::Stems => DeckCommand::LoadStems(stems_for(rate, seconds, deck)),
            Material::Plain => DeckCommand::Load(mix_for(rate, seconds, deck)),
        };
        set_up(controller, deck, fine, load);
    }
}

/// Loads `mix` on `deck` set up like the other decks (a plain track whose
/// stems are separated live afterwards: the caller sends the growing stems).
pub fn load_mix(controller: &mut Controller, deck: usize, fine: bool, mix: Arc<Track>) {
    set_up(controller, deck, fine, DeckCommand::Load(mix));
}

fn set_up(controller: &mut Controller, deck: usize, fine: bool, load: DeckCommand) {
    let mut commands = vec![
        Command::Deck(deck, load),
        Command::Deck(
            deck,
            DeckCommand::SetGrid(Some(Grid::new(124.0 + deck as f64, 0.0))),
        ),
        Command::Deck(deck, DeckCommand::SetKeylock(true)),
        Command::Sync(SyncCommand::SetSync(deck, deck > 0)),
        Command::Mixer(MixerCommand::Eq(deck, Band::Low, 0.3)),
        Command::Mixer(MixerCommand::Filter(deck, -0.4)),
    ];
    let engine = if fine {
        KeylockEngine::Fine
    } else {
        KeylockEngine::Light
    };
    commands.extend(controller.keylock_command(deck, engine));
    for command in commands {
        send(controller, command);
    }
}

/// Sends one command to the test engine (the matrix runner's own).
pub fn send_command(controller: &mut Controller, command: Command) {
    send(controller, command);
}

/// The two effect units on every channel.
pub fn effects(controller: &mut Controller, rate: u32) {
    let units = [
        [EffectKind::Delay, EffectKind::Reverb, EffectKind::Flanger],
        [EffectKind::Phaser, EffectKind::Gater, EffectKind::LoFi],
    ];
    for (unit, kinds) in units.into_iter().enumerate() {
        for (slot, kind) in kinds.into_iter().enumerate() {
            let effects = std::array::from_fn(|_| create_effect(kind, rate));
            for command in [
                FxCommand::SetEffect {
                    unit,
                    slot,
                    effects,
                },
                FxCommand::SetAmount(unit, slot, 0.6),
                FxCommand::SetSlotOn(unit, slot, true),
            ] {
                send(controller, Command::Fx(command));
            }
        }
        send(controller, Command::Fx(FxCommand::SetOn(unit, true)));
        for channel in 0..DECKS {
            send(
                controller,
                Command::Fx(FxCommand::Assign {
                    channel,
                    unit,
                    on: true,
                }),
            );
        }
    }
}

/// Starts the first `decks` decks.
pub fn play(controller: &mut Controller, from: usize, to: usize) {
    for deck in from..to.min(DECKS) {
        send(controller, Command::Deck(deck, DeckCommand::Play));
    }
}

/// The test engine's own queue is not the person's: a full one cannot
/// happen with this few commands, and if it did the phase would only
/// measure less.
fn send(controller: &mut Controller, command: Command) {
    if let Err(lost) = controller.send(command) {
        log::warn!("device test: the test engine's queue is full, dropped {lost:?}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_engine::StatsSnapshot;

    fn snap(callbacks: u64, overruns: u64, xruns: u64, stalls: u64, loads: &[u64]) -> Snap {
        let mut hist = LoadHistogram::default();
        for &l in loads {
            hist.record(l);
        }
        Snap {
            stats: StatsSnapshot {
                callbacks,
                overruns,
                xruns,
                stalls,
                ..StatsSnapshot::default()
            },
            hist,
        }
    }

    #[test]
    fn a_phase_is_the_difference_of_two_moments() {
        let before = snap(100, 1, 0, 0, &[200; 100]);
        let after = snap(300, 3, 1, 2, &[200; 298]);
        let mut loads = vec![300; 198];
        loads.extend([700, 700]);
        let mut later = after;
        later.hist = {
            let mut h = before.hist;
            for l in loads {
                h.record(l);
            }
            h
        };
        let phase = between(&before, &later, Duration::from_millis(3));
        assert_eq!(phase.calls, 200);
        assert_eq!(
            phase.dropouts,
            2 + 1 + 2,
            "overruns, stream errors and stalls"
        );
        assert_eq!(
            phase.p99_permille,
            Some(325),
            "99 of 100 at 30 %: the 700s are 1 %"
        );
        // 198 at 30 % and two at 70 %: (198 x 300 + 2 x 700) / 200 = 304.
        assert_eq!(phase.mean_permille, Some(304));
        assert!((phase.worst_ms - 3.0).abs() < 1e-3);
        assert!((phase.headroom_pct().unwrap() - 67.5).abs() < 1e-3);
    }

    #[test]
    fn nothing_counted_is_not_a_number() {
        let s = snap(5, 0, 0, 0, &[100]);
        let phase = between(&s, &s, Duration::ZERO);
        assert_eq!(phase.calls, 0);
        assert_eq!(phase.headroom_pct(), None);
        assert_eq!(phase.mean_permille, None);
    }

    #[test]
    fn the_material_is_the_same_every_time_and_not_a_tone() {
        let a = music_like(8_000, 1, 5);
        let b = music_like(8_000, 1, 5);
        assert_eq!(a, b);
        assert_ne!(a, music_like(8_000, 1, 6));
        assert_eq!(a.frames(), 8_000);
        let peak = a.samples().iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak > 0.1 && peak <= 1.0);
    }

    #[test]
    fn the_test_engine_plays_the_decks_it_is_told_to() {
        let (mut renderer, mut controller) = fades_engine::channel_with_workers(8_000, 0);
        effects(&mut controller, 8_000);
        load_decks(&mut controller, 8_000, 2, false, (0, 4), Material::Stems);
        play(&mut controller, 0, 2);
        let mut out = vec![0.0; 256 * 2];
        renderer.render(&mut out, 2, None);
        let state = controller.state();
        assert!(state.decks[0].playing && state.decks[1].playing);
        assert!(!state.decks[2].playing, "two decks first, then four");
        assert!(state.decks[0].stems, "the stems layer runs");
        play(&mut controller, 2, 4);
        renderer.render(&mut out, 2, None);
        assert!(controller.state().decks[3].playing);
    }
}

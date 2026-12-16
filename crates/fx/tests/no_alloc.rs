//! Every effect's process path runs on the audio thread: none of them may
//! allocate. Each test builds its effects and commands first (as the
//! control thread does), then counts the allocations while the rack takes
//! the commands and renders. Each runs twice: with a tone, and with a
//! sample that is not a number in some blocks, which makes the effects
//! start over.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use fades_fx::mixer_fx::MixerFx;
use fades_fx::pad_fx::{PadFxType, PadPreset};
use fades_fx::pad_host::{self, PadCommand};
use fades_fx::{CHANNELS, Command, Context, EffectKind, Mode, Rack, Routing, SLOTS, UNITS, create};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
    static FREES: Cell<usize> = const { Cell::new(0) };
}

#[allow(unsafe_code)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        FREES.with(|c| c.set(c.get() + 1));
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

fn allocations() -> usize {
    ALLOCATIONS.with(Cell::get)
}

fn frees() -> usize {
    FREES.with(Cell::get)
}

const RATE: u32 = 44_100;
const FRAMES: usize = 256;
/// Blocks rendered after each step: long enough for the slowest effect
/// to sweep, repeat and ring.
const BLOCKS: usize = 12;

/// A rack fed with a tone on every channel, through every stage: the
/// inserts and pads, the mixer FX, post-fader and the sends.
struct Bench {
    rack: Rack,
    buf: Vec<f32>,
    ctx: Context,
    frame: usize,
    /// Some blocks have a sample that is not a number.
    bad: bool,
}

impl Bench {
    fn new(bad: bool) -> Self {
        Self {
            bad,
            rack: Rack::new(RATE),
            buf: vec![0.0; 2 * FRAMES],
            ctx: Context {
                bpm: 124.0,
                beat: 0.0,
                beat_end: 0.0,
            },
            frame: 0,
        }
    }

    /// Takes `commands` and renders after each one; returns the
    /// allocations it made, and what rendering freed.
    fn run(&mut self, commands: Vec<Command>) -> usize {
        let mut commands = commands.into_iter();
        let before = allocations();
        let mut freed = 0;
        for command in commands.by_ref() {
            drop(self.rack.handle(command));
            let before = frees();
            self.render();
            freed += frees() - before;
        }
        let made = allocations() - before + freed;
        drop(commands);
        made
    }

    fn render(&mut self) {
        let step = self.ctx.bpm / 60.0 / f64::from(RATE);
        for block in 0..BLOCKS {
            let bad = self.bad && block % 5 == 4;
            self.ctx.beat_end = self.ctx.beat + FRAMES as f64 * step;
            self.rack.set_clock(self.ctx);
            for ch in 0..CHANNELS {
                self.tone(ch, bad);
                self.rack.process(ch, &mut self.buf, &self.ctx);
                self.rack.process_mixer_fx(ch, &mut self.buf, &self.ctx);
                self.rack.process_post_fader(ch, &mut self.buf, &self.ctx);
            }
            for unit in 0..UNITS {
                self.tone(unit, bad);
                self.rack.process_send(unit, &mut self.buf, &self.ctx);
            }
            self.frame += FRAMES;
            self.ctx.beat = self.ctx.beat_end;
        }
    }

    fn tone(&mut self, ch: usize, bad: bool) {
        for (i, frame) in self.buf.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let t = (self.frame + i) as f32 / RATE as f32;
            let hz = 110.0 * (ch + 1) as f32;
            let v = 0.4 * (std::f32::consts::TAU * hz * t).sin();
            frame[0] = v;
            frame[1] = -v;
        }
        if bad {
            self.buf[FRAMES / 2] = f32::NAN;
        }
    }
}

fn effects(kind: EffectKind) -> [Box<dyn fades_fx::Effect>; CHANNELS] {
    std::array::from_fn(|_| create(kind, RATE))
}

fn assign_all(unit: usize) -> Vec<Command> {
    (0..CHANNELS)
        .map(|channel| Command::Assign {
            channel,
            unit,
            on: true,
        })
        .collect()
}

/// Its knobs from end to end, each button on and off, the LFO restarted.
fn turn_everything(unit: usize, commands: &mut Vec<Command>) {
    for knob in 0..3 {
        for v in [0.0, 0.5, 1.0, 0.3] {
            commands.push(Command::SetParam(unit, knob, v));
        }
    }
    for button in 0..3 {
        commands.push(Command::SetButton(unit, button, true));
    }
    commands.push(Command::LfoReset);
    for v in [0.0, 1.0, 0.6] {
        commands.push(Command::SetDryWet(unit, v));
    }
    for button in 0..3 {
        commands.push(Command::SetButton(unit, button, false));
    }
}

#[test]
fn every_effect_alone_in_a_unit_does_not_allocate() {
    for bad in [false, true] {
        for (n, kind) in EffectKind::ALL.into_iter().enumerate() {
            // Each routing in turn: inserted, post-fader, as a send.
            let routing = [Routing::Insert, Routing::PostFader, Routing::Send][n % 3];
            let mut bench = Bench::new(bad);
            let mut commands = vec![
                Command::SetMode(0, Mode::Single),
                Command::SetRouting(0, routing),
                Command::SetEffect {
                    unit: 0,
                    slot: 0,
                    effects: effects(kind),
                },
                Command::SetOn(0, true),
            ];
            commands.extend(assign_all(0));
            turn_everything(0, &mut commands);
            commands.push(Command::SetOn(0, false));
            assert_eq!(bench.run(commands), 0, "{kind:?} allocated");
        }
    }
}

#[test]
fn every_effect_in_a_group_does_not_allocate() {
    for bad in [false, true] {
        let others = EffectKind::ALL
            .into_iter()
            .filter(|k| *k != EffectKind::None);
        for kind in others {
            let mut bench = Bench::new(bad);
            let mut commands = vec![Command::SetMode(1, Mode::Group)];
            let group = [kind, EffectKind::Delay, EffectKind::Reverb];
            for (slot, k) in group.into_iter().enumerate() {
                commands.push(Command::SetEffect {
                    unit: 1,
                    slot,
                    effects: effects(k),
                });
                commands.push(Command::SetSlotOn(1, slot, true));
            }
            commands.push(Command::SetOn(1, true));
            commands.extend(assign_all(1));
            // The effect's one knob, then the others left and right of their
            // middles.
            for v in [0.2, 0.8, 1.0, 0.0, 0.6] {
                commands.push(Command::SetAmount(1, 0, v));
            }
            for v in [0.1, 0.9, 0.5] {
                for slot in 1..SLOTS {
                    commands.push(Command::SetAmount(1, slot, v));
                }
            }
            commands.push(Command::SetSlotOn(1, 0, false));
            assert_eq!(bench.run(commands), 0, "{kind:?} in a group allocated");
        }
    }
}

#[test]
fn every_mixer_fx_does_not_allocate() {
    for bad in [false, true] {
        for fx in MixerFx::ALL {
            let mut bench = Bench::new(bad);
            let mut commands = Vec::new();
            for ch in 0..CHANNELS {
                commands.extend([
                    Command::MixerFxSelect(ch, Some(fx)),
                    Command::MixerFxOn(ch, true),
                ]);
                for v in [-1.0, -0.4, 0.0, 0.5, 1.0] {
                    commands.push(Command::MixerFxKnob(ch, v));
                }
                for v in [0.0, 1.0, 0.5] {
                    commands.push(Command::MixerFxParameter(v));
                }
                // Fading or ringing out.
                commands.push(Command::MixerFxOn(ch, false));
            }
            commands.extend((0..CHANNELS).map(|ch| Command::MixerFxSelect(ch, None)));
            assert_eq!(bench.run(commands), 0, "mixer FX {fx:?} allocated");
        }
    }
}

/// Every pad FX type.
const PAD_TYPES: [PadFxType; 39] = {
    use PadFxType as T;
    [
        T::Delay,
        T::Echo,
        T::CoilEcho,
        T::Reverb,
        T::Trans,
        T::FilterLfo,
        T::Flanger,
        T::Phaser,
        T::Robot,
        T::SlipRoll,
        T::Roll,
        T::RevRoll,
        T::MtDelay,
        T::UpEcho,
        T::DownEcho,
        T::RevDelay,
        T::Pan,
        T::Crush,
        T::Space,
        T::DubEcho,
        T::Pitch,
        T::Hpf,
        T::Lpf,
        T::Sweep,
        T::Noise,
        T::GateComp,
        T::SlipLoop,
        T::VBrake,
        T::ReleaseEcho,
        T::Backspin,
        T::BpfEcho,
        T::RmxNoise,
        T::CoilUp,
        T::ReverbUp,
        T::HpfEcho,
        T::LpfEcho,
        T::CrushEcho,
        T::CoilDown,
        T::ReverbDown,
    ]
};

fn pad_commands(kind: PadFxType, channel: usize) -> Vec<Command> {
    let preset = PadPreset {
        kind,
        beat: 0.5,
        level: 70,
        color: 40,
        room: 60,
        hold: true,
    };
    let params = pad_host::params(&preset);
    let changed = pad_host::params(&PadPreset {
        beat: 1.0,
        level: 30,
        color: -40,
        ..preset
    });
    let pad = |command| Command::Pad(channel, command);
    if let Some(release) = pad_host::release_kind(kind) {
        return vec![
            pad(PadCommand::StartRelease {
                kind: release,
                params,
            }),
            pad(PadCommand::StopRelease),
        ];
    }
    let Some(effect) = pad_host::effect(&preset, RATE) else {
        return Vec::new();
    };
    let layer = channel % fades_fx::pad_fx::LAYERS;
    vec![
        pad(PadCommand::Start {
            layer,
            effect: Some(effect),
            params,
            quantized: kind.quantized(),
            tail: kind.tail(),
        }),
        pad(PadCommand::Update {
            layer,
            params: changed,
        }),
        pad(PadCommand::Stop { layer }),
        // Again, with the effect it already holds.
        pad(PadCommand::Start {
            layer,
            effect: None,
            params: changed,
            quantized: false,
            tail: kind.tail(),
        }),
        pad(PadCommand::Stop { layer }),
    ]
}

#[test]
fn every_pad_fx_does_not_allocate() {
    for bad in [false, true] {
        let mut played = 0;
        for (n, kind) in PAD_TYPES.into_iter().enumerate() {
            let commands = pad_commands(kind, n % CHANNELS);
            played += usize::from(!commands.is_empty());
            let mut bench = Bench::new(bad);
            assert_eq!(bench.run(commands), 0, "pad FX {kind:?} allocated");
        }
        let plays = PAD_TYPES
            .into_iter()
            .filter(|&k| pad_host::plays(k))
            .count();
        assert_eq!(played, plays, "every pad FX that plays was played");
    }
}

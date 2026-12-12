//! Switching the master dynamics (off, limiter, compressor and limiter, and
//! the limiter's model) while audio plays: no click, no jump in level, and
//! the steady sound of every setting unchanged.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use fades_mixer::{Command, Dynamics, LimiterModel, Mixer};

struct Counting;

thread_local! {
    static ALLOCATIONS: Cell<usize> = const { Cell::new(0) };
}

#[allow(
    unsafe_code,
    reason = "a counting allocator is the only way to see allocations"
)]
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        ALLOCATIONS.with(|c| c.set(c.get() + 1));
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GLOBAL: Counting = Counting;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;
/// Where the switch happens: about one second in, on a block boundary.
const SWITCH: usize = 188 * BLOCK;
const FRAMES: usize = 2 * SWITCH;

const MODES: [Dynamics; 3] = [
    Dynamics::Off,
    Dynamics::Limiter,
    Dynamics::CompressorLimiter,
];
const MODELS: [LimiterModel; 3] = [
    LimiterModel::Standard,
    LimiterModel::Transparent,
    LimiterModel::Classic,
];

/// A deterministic test signal: a sine, slightly different on each side,
/// with `noise` of white noise on top.
fn signal(frames: usize, hz: f32, amp: f32, noise: f32) -> Vec<[f32; 2]> {
    let mut seed = 0x1234_5678u32;
    let mut white = move || {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (seed >> 8) as f32 / (1u32 << 23) as f32 - 1.0
    };
    (0..frames)
        .map(|n| {
            let t = n as f32 / RATE as f32;
            let s = amp * (std::f32::consts::TAU * hz * t).sin();
            let c = amp * (std::f32::consts::TAU * hz * t + 0.3).sin();
            [s + noise * white(), c + noise * white()]
        })
        .collect()
}

fn mixer(dynamics: Dynamics, model: LimiterModel) -> Mixer {
    let mut m = Mixer::new(RATE);
    m.handle(Command::MasterVolume(1.0));
    m.handle(Command::Headroom(0.0));
    m.handle(Command::LimiterModel(model));
    m.handle(Command::Dynamics(dynamics));
    m
}

type Setting = (Dynamics, LimiterModel);

/// Renders `input` through the master section, changing to each setting of
/// `switches` at its frame (a block boundary). Returns the output and the
/// meters after each block.
fn render(
    m: &mut Mixer,
    input: &[[f32; 2]],
    switches: &[(usize, Setting)],
) -> (Vec<[f32; 2]>, Vec<f32>) {
    let mut out = Vec::with_capacity(input.len());
    let mut meters = Vec::new();
    let mut master = vec![0.0f32; 2 * BLOCK];
    let mut cue = vec![0.0f32; 2 * BLOCK];
    for (b, block) in input.chunks(BLOCK).enumerate() {
        for &(_, (dynamics, model)) in switches.iter().filter(|(at, _)| *at == b * BLOCK) {
            m.handle(Command::LimiterModel(model));
            m.handle(Command::Dynamics(dynamics));
        }
        for (dst, src) in master.as_chunks_mut::<2>().0.iter_mut().zip(block) {
            *dst = *src;
        }
        cue.fill(0.0);
        m.finish(&mut master, &mut cue);
        out.extend_from_slice(master.as_chunks::<2>().0);
        let s = m.state();
        meters.extend([s.limiter_db, s.compressor_db]);
    }
    (out, meters)
}

fn fnv(hash: u64, x: f32) -> u64 {
    x.to_bits().to_le_bytes().iter().fold(hash, |h, &b| {
        (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    })
}

fn hash(out: &[[f32; 2]], meters: &[f32]) -> u64 {
    out.iter()
        .flatten()
        .chain(meters)
        .fold(0xcbf2_9ce4_8422_2325, |h, &x| fnv(h, x))
}

/// A setting that is chosen again while it plays does not change: the
/// output is the same bit for bit as with no command at all. Holds on every
/// platform, whatever its maths library does to the last bit.
#[test]
fn choosing_the_same_setting_again_changes_nothing() {
    let input = signal(96_000, 110.0, 1.4, 0.3);
    for dynamics in MODES {
        for model in MODELS {
            let setting = (dynamics, model);
            let (steady, steady_meters) = render(&mut mixer(dynamics, model), &input, &[]);
            let again = [(10 * BLOCK, setting), (150 * BLOCK, setting)];
            let (out, meters) = render(&mut mixer(dynamics, model), &input, &again);
            assert_eq!(
                hash(&out, &meters),
                hash(&steady, &steady_meters),
                "{setting:?}"
            );
        }
    }
}

/// The steady sound of every setting, hashed bit for bit, as recorded on
/// macOS arm64. A setting that does not change must sound exactly as it did.
const STEADY_MACOS_ARM64: [u64; 9] = [
    0x20d5_fa2c_d44c_f935,
    0x20d5_fa2c_d44c_f935,
    0x20d5_fa2c_d44c_f935,
    0x0237_c9c0_bed9_7699,
    0xbd90_904a_c5eb_41eb,
    0x231f_ad6b_2594_d6eb,
    0x643d_f04b_bfc0_3f8f,
    0x9874_8636_61b9_2f99,
    0x7677_772d_9e7c_fa1e,
];

/// The same on Windows `x86_64`: its maths library (the sine of the test
/// signal, the limiters' `powf` and `log10`) rounds some results to the
/// other neighbour.
const STEADY_WINDOWS_X86_64: [u64; 9] = [
    0x5f6b_34a7_d9cf_e008,
    0x5f6b_34a7_d9cf_e008,
    0x5f6b_34a7_d9cf_e008,
    0x024f_6c15_9c40_bee2,
    0x5dff_a0ba_a914_aea3,
    0x448f_c689_2f1a_b5f4,
    0xf1af_3a4e_beab_5298,
    0x11a9_ea23_4faa_2727,
    0x0448_4af6_6f28_6e65,
];

/// The hashes this platform keeps. Linux has none: its maths library gives
/// other bits on other machines, so there a second render must give the
/// same bits.
fn steady_golden() -> Option<[u64; 9]> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some(STEADY_MACOS_ARM64)
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some(STEADY_WINDOWS_X86_64)
    } else {
        None
    }
}

#[test]
fn steady_settings_sound_as_before() {
    let input = signal(96_000, 110.0, 1.4, 0.3);
    let render_all = || {
        let mut got = Vec::new();
        for dynamics in MODES {
            for model in MODELS {
                let (out, meters) = render(&mut mixer(dynamics, model), &input, &[]);
                got.push(hash(&out, &meters));
            }
        }
        got
    };
    let got = render_all();
    if std::env::var_os("FADES_PRINT_HASHES").is_some() {
        println!("{got:#018x?}");
    }
    match steady_golden() {
        Some(golden) => assert_eq!(got, golden),
        None => assert_eq!(got, render_all(), "a second render gives other bits"),
    }
}

fn steps(out: &[[f32; 2]]) -> f32 {
    out.windows(2)
        .flat_map(|w| [(w[1][0] - w[0][0]).abs(), (w[1][1] - w[0][1]).abs()])
        .fold(0.0, f32::max)
}

fn peak(out: &[[f32; 2]]) -> f32 {
    out.iter().flatten().fold(0.0, |p, x| p.max(x.abs()))
}

fn rms(out: &[[f32; 2]]) -> f32 {
    (out.iter().flatten().map(|x| x * x).sum::<f32>() / (2 * out.len()) as f32).sqrt()
}

fn db(x: f32) -> f32 {
    20.0 * x.max(1e-9).log10()
}

/// What one switch does to the sound, against the two steady settings.
#[derive(Debug)]
struct Switch {
    /// The largest step between samples from 100 ms before the switch to
    /// 200 ms after it.
    step: f32,
    /// The largest step in either steady setting.
    own_step: f32,
    /// What a fade may add to a step: moving the weight by one frame's
    /// share between two sounds that each stay within the peak.
    fade_step: f32,
    /// The lowest and highest level (in 10 ms windows) around the switch,
    /// in dB from the nearer of the two steady settings' levels.
    dip_db: f32,
    bump_db: f32,
}

const WINDOW: usize = 480;
const FADE_FRAMES: f32 = 720.0;

/// Switches from `from` to `to` at `SWITCH`. A round trip starts in `to`
/// and goes to `from` half a second earlier, so that `to`'s processors
/// come back with what they last held.
fn measure(input: &[[f32; 2]], from: Setting, to: Setting, round_trip: bool) -> Switch {
    let first = if round_trip { to } else { from };
    let (out, _) = render(
        &mut mixer(first.0, first.1),
        input,
        &[(SWITCH - 94 * BLOCK, from), (SWITCH, to)],
    );
    let (before, _) = render(&mut mixer(from.0, from.1), input, &[]);
    let (after, _) = render(&mut mixer(to.0, to.1), input, &[]);
    let settled = SWITCH / 2..FRAMES;
    let own_step = steps(&before[settled.clone()]).max(steps(&after[settled.clone()]));
    let fade_step = 2.0 * peak(&before[settled.clone()]).max(peak(&after[settled])) / FADE_FRAMES;
    let around = SWITCH - 4_800..SWITCH + 9_600;
    let step = steps(&out[around.clone()]);
    let (mut dip_db, mut bump_db) = (0.0f32, 0.0f32);
    for at in around.step_by(WINDOW) {
        let w = at..at + WINDOW;
        let level = db(rms(&out[w.clone()]));
        let (a, b) = (db(rms(&before[w.clone()])), db(rms(&after[w])));
        dip_db = dip_db.min(level - a.min(b));
        bump_db = bump_db.max(level - a.max(b));
    }
    Switch {
        step,
        own_step,
        fade_step,
        dip_db,
        bump_db,
    }
}

fn every_switch() -> Vec<(Setting, Setting)> {
    let mut pairs = Vec::new();
    for from in MODES {
        for to in MODES {
            if from != to {
                pairs.push(((from, LimiterModel::Standard), (to, LimiterModel::Standard)));
            }
        }
    }
    for from in MODELS {
        for to in MODELS {
            if from != to {
                pairs.push(((Dynamics::Limiter, from), (Dynamics::Limiter, to)));
            }
        }
    }
    for model in [LimiterModel::Transparent, LimiterModel::Classic] {
        pairs.push(((Dynamics::Off, model), (Dynamics::Limiter, model)));
        pairs.push(((Dynamics::Limiter, model), (Dynamics::Off, model)));
    }
    pairs
}

/// Every switch, and every round trip, on a pure low sine (where a click
/// stands out most), a loud one the limiters must hold, and a noisy one.
/// Before the fades, the worst step was 58 times the sine's own (0.64
/// against 0.011): a switch now steps no more than the sound itself plus
/// what the fade's weight adds. The level may dip while a fade mixes two
/// sounds a look-ahead apart in time (3.2 dB at worst, for 10 ms, between
/// off and the transparent limiter's 2.6 ms), but never rises above both.
#[test]
fn switching_does_not_click() {
    for (name, input) in [
        ("sine", signal(FRAMES, 120.0, 0.7, 0.0)),
        ("loud", signal(FRAMES, 120.0, 1.6, 0.0)),
        ("noisy", signal(FRAMES, 120.0, 0.5, 0.2)),
    ] {
        for (from, to) in every_switch() {
            for round_trip in [false, true] {
                let s = measure(&input, from, to, round_trip);
                let what = format!("{name} {from:?} -> {to:?} (round trip {round_trip}): {s:?}");
                assert!(s.step <= s.own_step + s.fade_step, "{what}");
                assert!(s.dip_db > -3.5, "{what}");
                assert!(s.bump_db < 0.25, "{what}");
            }
        }
    }
}

#[test]
fn switching_does_not_allocate() {
    let input = signal(FRAMES, 120.0, 1.2, 0.1);
    let mut m = mixer(Dynamics::Off, LimiterModel::Standard);
    let mut master = vec![0.0f32; 2 * BLOCK];
    let mut cue = vec![0.0f32; 2 * BLOCK];
    let settings = every_switch();
    let before = ALLOCATIONS.with(Cell::get);
    for (b, block) in input.chunks(BLOCK).enumerate() {
        if b % 3 == 0 {
            let (_, (dynamics, model)) = settings[(b / 3) % settings.len()];
            m.handle(Command::LimiterModel(model));
            m.handle(Command::Dynamics(dynamics));
        }
        for (dst, src) in master.as_chunks_mut::<2>().0.iter_mut().zip(block) {
            *dst = *src;
        }
        m.finish(&mut master, &mut cue);
    }
    assert_eq!(ALLOCATIONS.with(Cell::get), before);
}

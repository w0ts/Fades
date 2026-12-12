//! Bit-for-bit check of the Light keylock engine (the vendored
//! signalsmith-stretch): deterministic synthetic music goes through
//! `Stretcher` at several tempos and transpositions in 256-frame blocks, and
//! the output bits are hashed. The C++'s floating point depends on the
//! platform and its compiler: there are hashes for macOS arm64 and Windows
//! `x86_64`, which repeat on every machine of their kind. Elsewhere (Linux gives
//! other bits on other machines) the check is that a second render gives the
//! same bits. `FADES_PRINT_HASHES=1 cargo test -p fades-stretch --test
//! light_bit_exact -- --nocapture` prints them again. They must not change
//! with a refactor (AGENTS.md).

use fades_stretch::Stretcher;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

struct Noise(u64);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 >> 40) as f32 / (1u64 << 23) as f32 - 1.0
    }
}

/// Stereo test signal: tones, a slow beat, noise bursts, and a silent gap.
fn signal(frames: usize) -> Vec<f32> {
    let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
    (0..frames)
        .flat_map(|i| {
            let t = i as f32 / RATE as f32;
            if (RATE as usize..RATE as usize * 3 / 2).contains(&i) {
                return [0.0, 0.0];
            }
            let beat = 0.6 + 0.4 * (t * 2.5).sin();
            let tone = (t * 220.0 * std::f32::consts::TAU).sin()
                + 0.5 * (t * 1_760.0 * std::f32::consts::TAU).sin();
            let burst = if i % 6_000 < 300 {
                noise.next() * 0.5
            } else {
                0.0
            };
            let n = noise.next() * 0.03;
            [
                0.3 * beat * tone + burst + n,
                0.25 * beat * tone - burst + n,
            ]
        })
        .collect()
}

fn fnv(hash: &mut u64, values: &[f32]) {
    for v in values {
        *hash = (*hash ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3);
    }
}

/// Plays `blocks` blocks at `tempo` (input frames per output frame) with
/// `semitones` of transposition and hashes everything heard.
fn run(tempo: f64, semitones: f32, blocks: usize) -> u64 {
    let audio = signal(RATE as usize * 6);
    let mut s = Stretcher::new(RATE);
    s.set_transpose(semitones);
    let lead = s.input_latency();
    s.prime(&audio[..2 * lead], tempo);
    let (mut at, mut carry, mut hash) = (lead, 0.0, 0xcbf2_9ce4_8422_2325u64);
    let mut out = vec![0.0f32; 2 * BLOCK];
    for _ in 0..blocks {
        let wanted = BLOCK as f64 * tempo + carry;
        let n_in = wanted.floor() as usize;
        carry = wanted - n_in as f64;
        s.process(&audio[2 * at..2 * (at + n_in)], &mut out);
        at += n_in;
        fnv(&mut hash, &out);
    }
    hash
}

/// Tempo and transposition of each case.
const CASES: [(f64, f32); 5] = [
    (1.0, 0.0),
    (1.07, 0.0),
    (0.93, 0.0),
    (1.0, 3.0),
    (1.25, 0.0),
];

const GOLDEN_MACOS_ARM64: [u64; 5] = [
    0x920c_7c5f_7dd5_e65a,
    0xed3f_400d_ee30_bfd0,
    0x47b5_a5b5_a834_9f8d,
    0xa933_873f_06c3_ade7,
    0x18fd_8c0b_6c5e_5c2b,
];

const GOLDEN_WINDOWS_X86_64: [u64; 5] = [
    0x6b6d_ce34_30cd_6d4b,
    0x3984_6c2f_3211_f269,
    0xb793_5097_551c_cec1,
    0x97aa_1939_262e_6703,
    0xdc6a_9bad_ae49_9b94,
];

/// The hashes this platform keeps, if it has some.
fn golden() -> Option<[u64; 5]> {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        Some(GOLDEN_MACOS_ARM64)
    } else if cfg!(all(windows, target_arch = "x86_64")) {
        Some(GOLDEN_WINDOWS_X86_64)
    } else {
        None
    }
}

#[test]
fn light_output_is_bit_for_bit_unchanged() {
    let print = std::env::var_os("FADES_PRINT_HASHES").is_some();
    for (i, (tempo, semitones)) in CASES.into_iter().enumerate() {
        let hash = run(tempo, semitones, 700);
        if print {
            println!("({tempo:?}, {semitones:?}, {hash:#018x}),");
            continue;
        }
        let expected = golden().map_or_else(|| run(tempo, semitones, 700), |g| g[i]);
        assert_eq!(hash, expected, "tempo {tempo}, {semitones} semitones");
    }
}

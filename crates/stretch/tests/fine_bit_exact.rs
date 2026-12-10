//! Bit-for-bit check of the Fine engine (Rubber Band R3): synthetic stereo
//! music (tones, a chirp, noise bursts), stretched at several tempos and
//! transpositions with a tempo change in the middle, every output bit hashed.
//! The golden hashes come from the vendored Rubber Band before the Fades
//! patch set (`vendor/rubberband-sys/FADES-PATCHES.md`): the patches must not
//! change one bit. They hold for macOS arm64 and the release profile (the C++
//! floating point depends on both): `FADES_PRINT_HASHES=1 cargo test --release
//! -p fades-stretch --test fine_bit_exact -- --nocapture` prints them again.

use fades_stretch::{Fine, Stretcher};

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

fn music(seconds: usize) -> Vec<[f32; 2]> {
    let mut noise = Noise(0x9E37_79B9_7F4A_7C15);
    (0..RATE as usize * seconds)
        .map(|i| {
            let t = i as f32 / RATE as f32;
            let tau = std::f32::consts::TAU;
            let bass = (t * 55.0 * tau).sin() * 0.3 * (0.6 + 0.4 * (t * 2.0 * tau).sin());
            let chord = [220.0, 277.2, 329.6]
                .iter()
                .map(|f| (t * f * tau).sin() * 0.1)
                .sum::<f32>();
            let chirp = (t * (400.0 + 300.0 * t) * tau).sin() * 0.05;
            let burst = if i % 12_000 < 300 {
                noise.next() * 0.5
            } else {
                0.0
            };
            let hiss = noise.next() * 0.02;
            let side = (t * 1234.0 * tau).sin() * 0.05;
            [
                bass + chord + chirp + burst + hiss + side,
                bass + chord * 0.9 + chirp + burst * 0.8 - hiss - side,
            ]
        })
        .collect()
}

/// Runs one scenario and returns the FNV-1a hash of every output bit.
fn run(audio: &[[f32; 2]], tempo: f64, semitones: f32, tempo_after: f64) -> u64 {
    let mut stretcher = Stretcher::new(RATE);
    stretcher.use_fine(Fine::new(RATE));
    stretcher.set_transpose(semitones);
    let lead = stretcher.input_latency();
    let prime: Vec<f32> = audio[..lead].iter().flat_map(|f| *f).collect();
    stretcher.prime(&prime, tempo);
    let mut at = lead;
    let mut out = vec![0.0f32; 2 * BLOCK];
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for block in 0..900 {
        let speed = if block < 450 { tempo } else { tempo_after };
        stretcher.pull(&mut out, speed, |buf| {
            for frame in buf.iter_mut() {
                *frame = audio[at % audio.len()];
                at += 1;
            }
        });
        for v in &out {
            hash = (hash ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3);
        }
    }
    hash
}

const GOLDEN: [u64; 4] = [
    0xfca9_cfdb_1ef0_5f39,
    0x6c29_f665_a3e7_f09f,
    0x8f45_66f6_7fb3_7b0e,
    0xf02b_3ae3_a1e1_85e1,
];

#[test]
fn fine_renders_the_same_bits_as_before() {
    let audio = music(6);
    let scenarios = [
        (1.0, 0.0, 1.0),
        (1.0734, 0.0, 0.93),
        (0.93, 3.0, 1.25),
        (1.25, -5.0, 1.25),
    ];
    let hashes: Vec<u64> = scenarios
        .iter()
        .map(|&(tempo, semitones, after)| run(&audio, tempo, semitones, after))
        .collect();
    if std::env::var("FADES_PRINT_HASHES").is_ok() {
        println!("{hashes:#018x?}");
    }
    assert_eq!(hashes, GOLDEN, "Fine's output bits changed");
}

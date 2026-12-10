//! `Stretcher::set_phase` moves the once-per-interval work without moving the
//! sound: an impulse comes out at the same frame whatever the phase, and music
//! at tempo 1 comes out the same to far below hearing.

use fades_stretch::Stretcher;

const RATE: u32 = 48_000;
const BLOCK: usize = 256;

fn play(phase: usize, tempo: f64, audio: &[f32], blocks: usize) -> Vec<f32> {
    let mut s = Stretcher::new(RATE);
    s.set_phase(phase);
    let lead = s.input_latency();
    s.prime(&audio[..2 * lead], tempo);
    let (mut at, mut carry, mut out) = (lead, 0.0, Vec::new());
    let mut buf = vec![0.0f32; 2 * BLOCK];
    for _ in 0..blocks {
        let wanted = BLOCK as f64 * tempo + carry;
        let n_in = wanted.floor() as usize;
        carry = wanted - n_in as f64;
        s.process(&audio[2 * at..2 * (at + n_in)], &mut buf);
        at += n_in;
        out.extend_from_slice(&buf);
    }
    out
}

fn music(frames: usize) -> Vec<f32> {
    let mut x = 0x2545_F491_4F6C_DD1Du64;
    (0..frames)
        .flat_map(|i| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            let n = (x >> 40) as f32 / (1u64 << 23) as f32 - 1.0;
            let t = i as f32 / RATE as f32;
            let v = 0.3 * (t * 330.0 * std::f32::consts::TAU).sin() + 0.1 * n;
            [v, 0.9 * v]
        })
        .collect()
}

#[test]
fn an_impulse_keeps_its_place_whatever_the_phase() {
    let latency = Stretcher::new(RATE).input_latency();
    let mut audio = vec![0.0f32; 2 * RATE as usize];
    let impulse_at = latency + 6_000;
    audio[2 * impulse_at] = 1.0;
    audio[2 * impulse_at + 1] = 1.0;
    let peak = |out: &[f32]| {
        out.iter()
            .step_by(2)
            .enumerate()
            .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
            .map(|(i, v)| (i, *v))
            .unwrap()
    };
    let (base_at, base_v) = peak(&play(0, 1.0, &audio, 100));
    for phase in [90, 360, 721, 1_100, 1_439] {
        let (at, v) = peak(&play(phase, 1.0, &audio, 100));
        assert_eq!(at, base_at, "phase {phase}: the impulse moved");
        assert!(
            (v - base_v).abs() < 1e-3,
            "phase {phase}: {v} against {base_v}"
        );
    }
}

#[test]
fn music_at_tempo_one_is_the_same_to_far_below_hearing() {
    let audio = music(RATE as usize * 5);
    let base = play(0, 1.0, &audio, 600);
    for phase in [90, 721, 1_439] {
        let shifted = play(phase, 1.0, &audio, 600);
        let (mut signal, mut error) = (0.0f64, 0.0f64);
        for (a, b) in base.iter().zip(&shifted).skip(2 * 8_192) {
            signal += f64::from(*a).powi(2);
            error += f64::from(a - b).powi(2);
        }
        let snr = 10.0 * (signal / error.max(1e-30)).log10();
        assert!(snr > 100.0, "phase {phase}: {snr:.1} dB");
    }
}

/// Not a check: the numbers quoted in the doc (`--nocapture`).
#[test]
fn print_the_difference_at_other_tempos() {
    let audio = music(RATE as usize * 5);
    for tempo in [1.0, 1.07, 0.93, 1.25] {
        let base = play(0, tempo, &audio, 600);
        for phase in [90, 721, 1_439] {
            let shifted = play(phase, tempo, &audio, 600);
            let snr = |skip: usize| {
                let (mut signal, mut error) = (0.0f64, 0.0f64);
                for (a, b) in base.iter().zip(&shifted).skip(skip) {
                    signal += f64::from(*a).powi(2);
                    error += f64::from(a - b).powi(2);
                }
                10.0 * (signal / error.max(1e-30)).log10()
            };
            println!(
                "tempo {tempo} phase {phase}: SNR {:.1} dB from the first frame, {:.1} dB after 8192 frames",
                snr(0),
                snr(2 * 8_192)
            );
        }
    }
}

/// Not a check: where an impulse comes out at other tempos (`--nocapture`).
#[test]
fn print_impulse_places_at_other_tempos() {
    let latency = Stretcher::new(RATE).input_latency();
    for tempo in [1.0, 1.07, 0.93, 1.25, 1.5] {
        let mut audio = vec![0.0f32; 4 * RATE as usize];
        let at = latency + (6_000.0 * tempo) as usize;
        audio[2 * at] = 1.0;
        audio[2 * at + 1] = 1.0;
        let peak = |out: &[f32]| {
            out.iter()
                .step_by(2)
                .enumerate()
                .max_by(|a, b| a.1.abs().total_cmp(&b.1.abs()))
                .map(|(i, v)| (i, *v))
                .unwrap()
        };
        let base = peak(&play(0, tempo, &audio, 100));
        let line: Vec<String> = [90, 721, 1_439]
            .iter()
            .map(|&p| format!("{:?}", peak(&play(p, tempo, &audio, 100))))
            .collect();
        println!(
            "tempo {tempo}: phase 0 {base:?}, phases 90/721/1439 {}",
            line.join(" ")
        );
    }
}

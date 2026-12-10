//! Cost of the Fine keylock engine (Rubber Band R3) on real audio: `cargo run
//! --release -p fades-stretch --example fine_bench -- <raw f32le stereo 48 kHz
//! file> [instances] [tempo] [dump.raw] [rounds]`, niced, alone. Prints the
//! median and the fastest round's mean microseconds per 256-frame block per
//! instance, the share of the 5.33 ms budget, and an FNV-1a hash of all output
//! bits (the bit-exactness check). The fastest of `rounds` repeats is the
//! figure to compare: other load only ever adds time.

use fades_stretch::{Fine, Stretcher};
use std::time::Instant;

const BLOCK: usize = 256;
const RATE: u32 = 48_000;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("raw input");
    let instances: usize = args.get(2).map_or(1, |a| a.parse().unwrap());
    let tempo: f64 = args.get(3).map_or(1.0, |a| a.parse().unwrap());
    let rounds: usize = args.get(5).map_or(3, |a| a.parse().unwrap());
    let audio: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let frames = audio.len() / 2;
    let mut stretchers: Vec<Stretcher> = (0..instances)
        .map(|_| {
            let mut s = Stretcher::new(RATE);
            s.use_fine(Fine::new(RATE));
            s
        })
        .collect();
    let blocks: usize = std::env::var("BLOCKS").map_or(3000, |v| v.parse().unwrap());
    let mut means = Vec::new();
    let mut medians = Vec::new();
    let (mut hash, mut dump) = (0xcbf2_9ce4_8422_2325u64, Vec::new());
    for round in 0..rounds {
        let mut reads: Vec<f64> = (0..instances).map(|i| (i * 97_003) as f64).collect();
        for (k, s) in stretchers.iter_mut().enumerate() {
            let lead = s.input_latency();
            let at = reads[k] as usize;
            s.prime(&audio[2 * at..2 * (at + lead)], tempo);
            reads[k] += lead as f64;
        }
        let mut out = vec![0.0f32; 2 * BLOCK];
        let mut times = Vec::new();
        let mut h = 0xcbf2_9ce4_8422_2325u64;
        for block in 0..blocks {
            let t = Instant::now();
            for (k, s) in stretchers.iter_mut().enumerate() {
                let mut at = reads[k];
                s.pull(&mut out, tempo, |buf| {
                    for f in buf.iter_mut() {
                        let i = at as usize % (frames - 1);
                        *f = [audio[2 * i], audio[2 * i + 1]];
                        at += 1.0;
                    }
                });
                reads[k] = at;
                if block >= 500 && k == 0 {
                    if round == 0 {
                        dump.extend_from_slice(&out);
                    }
                    for v in &out {
                        h = (h ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3);
                    }
                }
            }
            if block >= 500 {
                times.push(t.elapsed().as_nanos() as f64 / instances as f64);
            }
        }
        hash = h;
        times.sort_by(f64::total_cmp);
        means.push(times.iter().sum::<f64>() / times.len() as f64);
        medians.push(times[times.len() / 2]);
    }
    let best = means.iter().copied().fold(f64::MAX, f64::min);
    let best_median = medians.iter().copied().fold(f64::MAX, f64::min);
    let budget = BLOCK as f64 / f64::from(RATE) * 1e9;
    println!(
        "instances {instances} tempo {tempo}: best median {:.1} us, best mean {:.1} us per instance-block ({:.2} % of budget per instance, 16 = {:.1} %), hash {hash:016x}",
        best_median / 1e3,
        best / 1e3,
        100.0 * best / budget,
        1600.0 * best / budget,
    );
    if let Some(path) = args.get(4).filter(|p| p.as_str() != "-") {
        let raw: Vec<u8> = dump.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(path, raw).expect("dump");
    }
}

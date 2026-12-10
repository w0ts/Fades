//! Cost of the Light keylock engine on real audio: `cargo run --release -p
//! fades-stretch --example light_bench -- <raw f32le stereo 48 kHz file>
//! [instances] [tempo] [dump.raw]`, niced, alone. Prints the median and mean
//! microseconds per 256-frame block per instance, the share of the 5.33 ms
//! budget, and an FNV-1a hash of all output bits (bit-exactness check).

use fades_stretch::Stretcher;
use signalsmith_stretch::Stretch;
use std::time::Instant;

const BLOCK: usize = 256;
const RATE: u32 = 48_000;

trait Engine {
    fn latency(&self) -> usize;
    fn prime(&mut self, input: &[f32], rate: f64);
    fn run(&mut self, input: &[f32], output: &mut [f32]);
    fn phase(&mut self, frames: usize);
}

impl Engine for Stretcher {
    fn latency(&self) -> usize {
        self.input_latency()
    }
    fn prime(&mut self, input: &[f32], rate: f64) {
        Stretcher::prime(self, input, rate);
    }
    fn run(&mut self, input: &[f32], output: &mut [f32]) {
        self.process(input, output);
    }
    fn phase(&mut self, frames: usize) {
        self.set_phase(frames);
    }
}

impl Engine for Stretch {
    fn latency(&self) -> usize {
        self.input_latency()
    }
    fn prime(&mut self, input: &[f32], rate: f64) {
        self.seek(input, rate);
    }
    fn run(&mut self, input: &[f32], output: &mut [f32]) {
        self.process(input, output);
    }
    fn phase(&mut self, frames: usize) {
        let _ = frames; // bare Stretch has no phase
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let bytes = std::fs::read(&args[1]).expect("raw input");
    let instances: usize = args.get(2).map_or(1, |a| a.parse().unwrap());
    let tempo: f64 = args.get(3).map_or(1.0, |a| a.parse().unwrap());
    let audio: Vec<f32> = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|b| f32::from_le_bytes(*b))
        .collect();
    let frames = audio.len() / 2;
    // LIGHT_MODE=block,interval,split (frames, 0/1) builds a bare Stretch
    // instead of the app's Stretcher, for configuration candidates.
    let mode = std::env::var("LIGHT_MODE").ok();
    let mut stretchers: Vec<Box<dyn Engine>> = (0..instances)
        .map(|_| -> Box<dyn Engine> {
            match &mode {
                None => Box::new(Stretcher::new(RATE)),
                Some(m) => {
                    let v: Vec<usize> = m.split(',').map(|x| x.parse().unwrap()).collect();
                    let mut s = Stretch::configured(2, v[0], v[1], v[2] == 1);
                    let warm = vec![0.0f32; 2 * (RATE as usize / 2 + s.input_latency())];
                    s.seek(&warm, 1.0);
                    s.reset();
                    Box::new(s)
                }
            }
        })
        .collect();
    // STAGGER=none|decks|all: phase of each instance's interval (4 layers per deck)
    let stagger = std::env::var("STAGGER").unwrap_or_default();
    for (k, s) in stretchers.iter_mut().enumerate() {
        let frac = |n: usize| (n as f64 * 0.618_033_988_749_895).fract();
        let phase = match stagger.as_str() {
            "all" => frac(k),
            "decks" => frac(k / 4),
            n => n.parse::<f64>().map_or(0.0, |p| p / 1_440.0),
        };
        s.phase((phase * 1_440.0) as usize);
    }
    let mut reads: Vec<f64> = (0..instances).map(|i| (i * 97_003) as f64).collect();
    for (s, r) in stretchers.iter_mut().zip(&reads) {
        let lead = s.latency();
        let at = *r as usize;
        s.prime(&audio[2 * at..2 * (at + lead)], tempo);
    }
    for r in &mut reads {
        *r += stretchers[0].latency() as f64;
    }
    let mut out = vec![0.0f32; 2 * BLOCK];
    let mut dump = Vec::new();
    let (mut hash, mut times) = (0xcbf2_9ce4_8422_2325u64, Vec::new());
    let mut carry = 0.0;
    let mut totals = Vec::new();
    let blocks: usize = std::env::var("BLOCKS").map_or(3000, |v| v.parse().unwrap());
    for block in 0..blocks {
        let wanted = BLOCK as f64 * tempo + carry;
        let n_in = wanted.floor() as usize;
        carry = wanted - n_in as f64;
        let t = Instant::now();
        for (k, s) in stretchers.iter_mut().enumerate() {
            let at = reads[k] as usize % (frames - 4096);
            s.run(&audio[2 * at..2 * (at + n_in)], &mut out);
            reads[k] += n_in as f64;
            if block >= 500 {
                if k == 0 {
                    dump.extend_from_slice(&out);
                }
                for v in &out {
                    hash = (hash ^ u64::from(v.to_bits())).wrapping_mul(0x100_0000_01b3);
                }
            }
        }
        if block >= 500 {
            totals.push(t.elapsed().as_nanos() as f64);
            times.push(t.elapsed().as_nanos() as f64 / instances as f64);
        }
    }
    times.sort_by(f64::total_cmp);
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    let budget = BLOCK as f64 / f64::from(RATE) * 1e9;
    println!(
        "instances {instances} tempo {tempo}: median {:.1} us, mean {:.1} us per instance-block ({:.2} % of budget per instance, 16 = {:.1} %), p99 {:.1} us, hash {hash:016x}",
        times[times.len() / 2] / 1e3,
        mean / 1e3,
        100.0 * mean / budget,
        1600.0 * mean / budget,
        times[times.len() * 99 / 100] / 1e3
    );
    totals.sort_by(f64::total_cmp);
    let at = |q: f64| totals[((totals.len() as f64 * q) as usize).min(totals.len() - 1)];
    println!(
        "all instances per block, % of budget: p50 {:.1} p99 {:.1} p999 {:.1} max {:.1} (stagger '{stagger}')",
        100.0 * at(0.5) / budget,
        100.0 * at(0.99) / budget,
        100.0 * at(0.999) / budget,
        100.0 * at(1.0) / budget
    );
    if let Some(path) = args.get(4) {
        let raw: Vec<u8> = dump.iter().flat_map(|v| v.to_le_bytes()).collect();
        std::fs::write(path, raw).expect("dump");
    }
}

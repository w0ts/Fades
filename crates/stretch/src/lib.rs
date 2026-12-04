mod fine;

pub use fine::Fine;
use signalsmith_stretch::Stretch;

/// Which keylock engine a deck uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Engine {
    /// Light on the processor.
    #[default]
    Light,
    /// Higher quality (exact pitch), about five times the processor time.
    Fine,
}

/// A keylock time stretcher with two engines. Light takes a block of input
/// and returns a block of output (`process`); Fine pulls the input it needs
/// (`pull`). Light is always there; a Fine engine is handed in when it is
/// chosen (`use_fine`) and handed back when it no longer is (`use_light`), so
/// a stretcher on Light holds no Fine memory.
pub struct Stretcher {
    inner: Stretch,
    fine: Option<Fine>,
    semitones: f32,
    input_latency: usize,
    output_latency: usize,
}

impl std::fmt::Debug for Stretcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Stretcher")
            .field("engine", &self.engine())
            .field("input_latency", &self.input_latency)
            .field("output_latency", &self.output_latency)
            .finish_non_exhaustive()
    }
}

impl Stretcher {
    pub fn new(sample_rate: u32) -> Self {
        let mut inner = Stretch::preset_default(2, sample_rate);
        let input_latency = inner.input_latency();
        let output_latency = inner.output_latency();
        let warm = vec![0.0f32; 2 * (sample_rate as usize / 2 + input_latency).max(1024)];
        inner.seek(&warm, 1.0);
        let mut scratch = vec![0.0f32; 2 * 1024];
        inner.process(&warm[..2 * 1024], &mut scratch);
        inner.reset();
        inner.seek(&warm, 1.0);
        inner.reset();
        Self {
            inner,
            fine: None,
            semitones: 0.0,
            input_latency,
            output_latency,
        }
    }

    pub fn engine(&self) -> Engine {
        if self.fine.is_some() {
            Engine::Fine
        } else {
            Engine::Light
        }
    }

    /// Switches to the Fine engine `fine` (built off the audio thread) and
    /// hands back the one it ran before, if any. The caller primes the
    /// stretcher again afterwards.
    pub fn use_fine(&mut self, mut fine: Fine) -> Option<Fine> {
        fine.set_transpose(self.semitones);
        fine.reset();
        self.fine.replace(fine)
    }

    /// Switches to Light and hands back the Fine engine, to be freed off the
    /// audio thread. The caller primes the stretcher again afterwards.
    pub fn use_light(&mut self) -> Option<Fine> {
        self.inner.reset();
        self.fine.take()
    }

    /// Input frames `prime` takes.
    pub fn input_latency(&self) -> usize {
        self.fine
            .as_ref()
            .map_or(self.input_latency, Fine::input_latency)
    }

    /// The largest `input_latency` of either engine, to size buffers once.
    pub fn max_input_latency(&self) -> usize {
        self.input_latency.max(Fine::max_input_latency())
    }

    pub fn output_latency(&self) -> usize {
        self.fine
            .as_ref()
            .map_or(self.output_latency, Fine::output_latency)
    }

    /// Input frames the stretcher reads ahead of the playhead at speed 1.
    pub fn read_ahead(&self) -> usize {
        self.fine
            .as_ref()
            .map_or(self.input_latency, Fine::read_ahead)
    }

    /// Where priming input starts, in input frames after the playhead, so
    /// that the first output frame after `prime` is the playhead.
    pub fn prime_lead(&self, tempo: f64) -> f64 {
        match &self.fine {
            Some(fine) => -(fine.input_latency() as f64),
            None => self.output_latency as f64 * tempo,
        }
    }

    pub fn reset(&mut self) {
        match &mut self.fine {
            Some(fine) => fine.reset(),
            None => self.inner.reset(),
        }
    }

    /// Starts over with `input_latency` frames read from `prime_lead`.
    pub fn prime(&mut self, input: &[f32], rate: f64) {
        match &mut self.fine {
            Some(fine) => fine.prime(input, rate),
            None => self.inner.seek(input, rate),
        }
    }

    pub fn set_transpose(&mut self, semitones: f32) {
        self.semitones = semitones;
        self.inner.set_transpose_factor_semitones(semitones, None);
        if let Some(fine) = &mut self.fine {
            fine.set_transpose(semitones);
        }
    }

    /// Fine: works out up to `frames` frames of output ahead (reading at
    /// `speed` through `read`), so the next `pull` costs little. Light has
    /// nothing to work out ahead.
    pub fn warm(&mut self, frames: usize, speed: f64, read: impl FnMut(&mut [[f32; 2]])) {
        if let Some(fine) = &mut self.fine {
            fine.warm(frames, speed, read);
        }
    }

    /// Fine: whether its first output after priming is still to be worked
    /// out (`warm_step`). Light starts at once.
    pub fn warming(&self) -> bool {
        self.fine.as_ref().is_some_and(Fine::warming)
    }

    /// Fine: one step of `warm` (about a hop of input), to spread the cost
    /// of a start over blocks.
    pub fn warm_step(&mut self, speed: f64, read: impl FnMut(&mut [[f32; 2]])) {
        if let Some(fine) = &mut self.fine {
            fine.warm_step(speed, read);
        }
    }

    /// Light: stretches `input` (interleaved stereo) to fill `output`.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        debug_assert!(self.fine.is_none(), "Fine pulls its input");
        self.inner.process(input, output);
    }

    /// Fine: fills `output` (interleaved stereo) at `speed` input frames per
    /// output frame, reading the input it needs through `read`. Light takes
    /// its input instead (`process`): without a Fine engine this is silent.
    pub fn pull(&mut self, output: &mut [f32], speed: f64, read: impl FnMut(&mut [[f32; 2]])) {
        match &mut self.fine {
            Some(fine) => fine.pull(output, speed, read),
            None => output.fill(0.0),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    fn sine(freq: f64, start: usize, frames: usize) -> Vec<f32> {
        (start..start + frames)
            .flat_map(|i| {
                let v = (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(RATE)).sin()
                    as f32
                    * 0.5;
                [v, v]
            })
            .collect()
    }

    fn frequency(x: &[f32]) -> f64 {
        let left: Vec<f32> = x.iter().step_by(2).copied().collect();
        let crossings: Vec<usize> = (1..left.len())
            .filter(|&i| left[i - 1] < 0.0 && left[i] >= 0.0)
            .collect();
        let span = (crossings[crossings.len() - 1] - crossings[0]) as f64;
        (crossings.len() - 1) as f64 * f64::from(RATE) / span
    }

    #[test]
    fn stretches_tempo_without_changing_pitch() {
        let mut s = Stretcher::new(RATE);
        let block_out = 512;
        let tempo = 1.25;
        let block_in = (f64::from(block_out) * tempo) as usize;
        let mut read = 0;
        s.prime(&sine(440.0, 0, s.input_latency()), tempo);
        read += s.input_latency();
        let mut out = Vec::new();
        let mut buf = vec![0.0; 2 * block_out as usize];
        for _ in 0..200 {
            s.process(&sine(440.0, read, block_in), &mut buf);
            read += block_in;
            out.extend_from_slice(&buf);
        }
        let settled = &out[2 * 8192..];
        let f = frequency(settled);
        assert!((f - 440.0).abs() < 2.0, "pitch drifted to {f} Hz");
        assert_eq!(out.len() / 2, 200 * block_out as usize);
    }

    #[test]
    fn transposes_by_semitones() {
        let mut s = Stretcher::new(RATE);
        s.set_transpose(12.0);
        let block = 512;
        let mut read = 0;
        s.prime(&sine(440.0, 0, s.input_latency()), 1.0);
        read += s.input_latency();
        let mut out = Vec::new();
        let mut buf = vec![0.0; 2 * block];
        for _ in 0..200 {
            s.process(&sine(440.0, read, block), &mut buf);
            read += block;
            out.extend_from_slice(&buf);
        }
        let f = frequency(&out[2 * 8192..]);
        assert!((f - 880.0).abs() < 4.0, "an octave up: {f} Hz");
    }

    #[test]
    fn latencies_are_reasonable() {
        let s = Stretcher::new(RATE);
        assert!(s.input_latency() > 1_000 && s.input_latency() < 6_000);
        assert!(s.output_latency() > 1_000 && s.output_latency() < 6_000);
    }

    /// Plays a 440 Hz sine through the fine engine at `speed`, transposed by
    /// `semitones`; returns the output and the input frames it read.
    fn fine(speed: f64, semitones: f32, blocks: usize) -> (Vec<f32>, usize) {
        let mut s = Stretcher::new(RATE);
        assert!(s.use_fine(Fine::new(RATE)).is_none());
        assert_eq!(s.engine(), Engine::Fine);
        s.set_transpose(semitones);
        play_fine(&mut s, speed, blocks)
    }

    fn play_fine(s: &mut Stretcher, speed: f64, blocks: usize) -> (Vec<f32>, usize) {
        let pad = s.input_latency();
        s.prime(&sine(440.0, 0, pad), speed);
        let mut read = pad;
        let mut out = Vec::new();
        let mut buf = vec![0.0; 2 * 512];
        for _ in 0..blocks {
            s.pull(&mut buf, speed, |input| {
                let frames = input.len();
                let source = sine(440.0, read, frames);
                for (frame, v) in input.iter_mut().zip(source.chunks(2)) {
                    *frame = [v[0], v[1]];
                }
                read += frames;
            });
            out.extend_from_slice(&buf);
        }
        (out, read - pad)
    }

    #[test]
    fn fine_stretches_tempo_without_changing_pitch_or_leaving_gaps() {
        let (out, read) = fine(1.25, 0.0, 200);
        let f = frequency(&out[2 * 8192..]);
        assert!((f - 440.0).abs() < 1.0, "pitch drifted to {f} Hz");
        // It plays from the first frame: no silence while it fills up.
        let silent = out.chunks(2).take_while(|frame| frame[0] == 0.0).count();
        assert!(silent < 4, "{silent} silent frames first");
        let longest_flat = out
            .chunks(2)
            .map(|frame| frame[0])
            .collect::<Vec<_>>()
            .windows(64)
            .filter(|w| w.iter().all(|&v| v.abs() < 1e-6))
            .count();
        assert_eq!(longest_flat, 0, "a gap in the output");
        // It reads what the speed asks for, plus its look-ahead.
        let expected = 200.0 * 512.0 * 1.25;
        assert!((read as f64 - expected).abs() < 12_000.0, "read {read}");
    }

    #[test]
    fn a_fine_engine_is_handed_in_and_back() {
        let mut s = Stretcher::new(RATE);
        assert_eq!(s.engine(), Engine::Light);
        assert!(s.use_light().is_none(), "Light holds no Fine engine");
        // The key set before the Fine engine arrives carries over to it.
        s.set_transpose(12.0);
        assert!(s.use_fine(Fine::new(RATE)).is_none());
        let (out, _) = play_fine(&mut s, 1.0, 120);
        let f = frequency(&out[2 * 8192..]);
        assert!((f - 880.0).abs() < 2.0, "an octave up: {f} Hz");
        assert!(s.use_light().is_some(), "the Fine engine comes back");
        assert_eq!(s.engine(), Engine::Light);
    }

    #[test]
    fn fine_transposes_by_semitones() {
        let (out, _) = fine(1.0, 12.0, 120);
        let f = frequency(&out[2 * 8192..]);
        assert!((f - 880.0).abs() < 2.0, "an octave up: {f} Hz");
    }
}

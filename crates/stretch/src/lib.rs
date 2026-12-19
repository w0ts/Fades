#[cfg(feature = "fine")]
mod fine;
#[cfg(not(feature = "fine"))]
#[path = "fine_absent.rs"]
mod fine;
mod stagger;
pub mod work;

pub use fine::Fine;
use signalsmith_stretch::Stretch;
pub use stagger::{Group as StaggerGroup, Points as StaggerPoints};

/// How stretchers about to be primed together will start
/// (`Stretcher::restagger_together`): the group's clock at the start of the
/// block they are first fed in (`None`: the block being rendered, primed
/// while the decks render), the output worked out ahead of it
/// (`set_unclocked_lead`), and the rate they are primed at.
#[derive(Debug, Clone, Copy)]
pub struct StaggerStart {
    pub fed_at: Option<u64>,
    pub ahead: usize,
    pub rate: f64,
}

/// The longest shift of the grid (`set_phase`) a prime of `frames` input
/// frames at `rate` can make: its input stretched away takes at most half
/// of it.
fn longest_shift(frames: usize, rate: f64) -> usize {
    let half = frames / 2;
    if rate.is_nan() || rate <= 0.0 {
        return half;
    }
    let mut d = (half as f64 / rate).floor() as usize;
    while d > 0 && (d as f64 * rate).round() as usize > half {
        d -= 1;
    }
    d
}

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
    interval: usize,
    phase: usize,
    discard: Vec<f32>,
    stagger: Option<stagger::Claim>,
    group: Option<std::sync::Arc<StaggerGroup>>,
    /// Light with a group: the input of the last `prime`, held until the
    /// stretcher is first fed (`resolve_prime`), when the clock says where
    /// its first output frame sits.
    held: Vec<f32>,
    held_rate: f64,
    held_valid: bool,
    ahead: usize,
    offset: usize,
    silence: Vec<f32>,
    realigned: u32,
    /// Light with a group, primed for a block not yet rendered
    /// (`settle_prime`): the clock it was primed for, and the frames of
    /// output still to be worked out unheard before the block's own. The
    /// first frame of the block's own checks where its work really falls.
    settled: Option<(u64, usize)>,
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
            interval: (sample_rate as f32 * 0.03) as usize,
            phase: 0,
            stagger: None,
            group: None,
            held: Vec::with_capacity(2 * input_latency),
            held_rate: 1.0,
            held_valid: false,
            ahead: 0,
            offset: 0,
            realigned: 0,
            settled: None,
            silence: vec![0.0; 2 * (sample_rate as f32 * 0.03) as usize],
            discard: vec![0.0; 2 * (sample_rate as f32 * 0.03) as usize],
        }
    }

    /// Light: frames between two spectra. The processor time of a block is
    /// spent in one block of this many frames in every interval.
    pub fn interval(&self) -> usize {
        self.interval
    }

    /// Light: shifts when this stretcher's once-per-interval work falls, by
    /// `frames` (below `interval`), from the next `prime` on. The next
    /// `prime` leaves the last `frames` output frames' worth of its input to
    /// a stretch whose output is thrown away, so the interval grid starts
    /// `frames` earlier while the first heard frame is still the playhead: no
    /// added latency. The sound is the same (an impulse keeps its frame); the
    /// bits differ (not bit-exact). Giving each stretcher another phase keeps
    /// their work out of the same block. 0 (the default) is the unshifted
    /// engine.
    pub fn set_phase(&mut self, frames: usize) {
        self.phase = frames.min(self.interval.saturating_sub(1));
    }

    /// Light: with a group, every `prime` picks the phase itself so that
    /// this stretcher's once-per-interval work falls where the other
    /// stretchers' of the group does not: it holds a point of a 32-point
    /// grid of the interval (`restagger`, or the first `prime` that has
    /// none), kept until it is given back (`release_stagger`), dropped or
    /// switched off, and works out the phase from the group's block clock.
    /// Not bit-exact (see `set_phase`); without a group (the default) the
    /// engine is unshifted.
    pub fn set_stagger(&mut self, group: Option<std::sync::Arc<StaggerGroup>>) {
        self.stagger = None;
        self.settled = None;
        if group.is_none() {
            self.phase = 0;
        }
        self.group = group;
    }

    /// Light with a group: gives back the point held and picks one afresh
    /// for the next `prime`, apart from `siblings` (the points of the other
    /// stretchers its deck plays beside it; `together` stretchers in all,
    /// spread evenly round the grid) and where the fewest stretchers of the
    /// group work. Call before `prime`. Nothing on Fine or without a group.
    /// No allocation.
    pub fn restagger(&mut self, siblings: StaggerPoints, together: u32) {
        self.stagger = None;
        self.settled = None;
        if let (Some(group), None) = (&self.group, &self.fine) {
            self.stagger = Some(stagger::Claim::new(
                group.clone(),
                siblings,
                together,
                self.interval,
            ));
        }
    }

    /// Light with a group: the stretchers `layers` (bit n: `stretchers[n]`)
    /// give back their points and take points afresh together, spread
    /// evenly round the grid with `beside` (the points of the layers their
    /// deck plays on beside them), where the fewest stretchers of the group
    /// work, judged where their work will really fall once primed as
    /// `start` says. Call before priming them. Those on Fine or without a
    /// group are left as they are. No allocation.
    pub fn restagger_together(
        stretchers: &mut [Self],
        layers: u32,
        beside: StaggerPoints,
        start: StaggerStart,
    ) {
        let staggered = |s: &Self| s.group.is_some() && s.fine.is_none();
        let mut chosen = 0u32;
        let mut first = None;
        for (i, s) in stretchers.iter_mut().enumerate().take(32) {
            if layers & (1 << i) != 0 && staggered(s) {
                s.release_stagger();
                chosen |= 1 << i;
                first.get_or_insert(i);
            }
        }
        let Some(first) = first else {
            return;
        };
        let s = &stretchers[first];
        let (group, interval) = (s.group.clone(), s.interval);
        let Some(group) = group else {
            return;
        };
        let i = interval as u64;
        let fed = start.fed_at.unwrap_or_else(|| group.block_start());
        let reach = stagger::Reach {
            start: (fed % i + i - start.ahead as u64 % i) % i,
            most: longest_shift(s.input_latency, start.rate) as u64,
        };
        let mut claims = stagger::Claim::together(
            &group,
            (beside, chosen.count_ones()),
            interval,
            Some(reach),
            start.fed_at.is_some(),
        );
        for (i, s) in stretchers.iter_mut().enumerate() {
            if chosen & (1 << i) != 0 {
                s.stagger = claims.next();
            }
        }
    }

    /// Gives back the point held: nobody hears this stretcher now (a parked
    /// layer, a set given back). The next `prime` picks one again.
    pub fn release_stagger(&mut self) {
        self.stagger = None;
        self.settled = None;
    }

    /// Light with a group: the point of the grid this stretcher holds, if
    /// any (a measure).
    pub fn stagger_point(&self) -> Option<u32> {
        self.stagger.as_ref().map(stagger::Claim::point)
    }

    /// The stagger group set last (`set_stagger`).
    pub fn stagger_group(&self) -> Option<&std::sync::Arc<StaggerGroup>> {
        self.group.as_ref()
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
        work::reset();
        self.held_valid = false;
        // Fine works every hop: no point of Light's grid.
        self.release_stagger();
        fine.set_transpose(self.semitones);
        fine.reset();
        self.fine.replace(fine)
    }

    /// Switches to Light and hands back the Fine engine, to be freed off the
    /// audio thread. The caller primes the stretcher again afterwards.
    pub fn use_light(&mut self) -> Option<Fine> {
        work::reset();
        self.held_valid = false;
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
        work::reset();
        self.held_valid = false;
        match &mut self.fine {
            Some(fine) => fine.reset(),
            None => self.inner.reset(),
        }
    }

    /// Starts over with `input_latency` frames read from `prime_lead`.
    pub fn prime(&mut self, input: &[f32], rate: f64) {
        work::prime();
        self.held_valid = false;
        match &mut self.fine {
            Some(fine) => fine.prime(input, rate),
            None => self.prime_light(input, rate),
        }
    }

    /// Light: `seek`, then (with a phase) the last part of `input` stretched
    /// into `discard`, so the grid of spectra is shifted by the phase. With a
    /// group the phase depends on the clock where the stretcher is first fed,
    /// which a prime does not know (the deck may be primed blocks before, or
    /// in the block of another deck): the input is held and `resolve_prime`
    /// does the work at the first `process`.
    fn prime_light(&mut self, input: &[f32], rate: f64) {
        self.ahead = 0;
        if let Some(group) = &self.group {
            self.settled = None;
            let interval = self.interval;
            self.stagger
                .get_or_insert_with(|| stagger::Claim::new(group.clone(), 0, 1, interval));
            self.held.clear();
            self.held.extend_from_slice(input);
            self.held_rate = rate;
            self.held_valid = true;
            return;
        }
        self.seek_shifted(input, rate);
    }

    fn seek_shifted(&mut self, input: &[f32], rate: f64) {
        work::seek();
        let frames = input.len() / 2;
        // A shift longer than the prime can make is cut to the longest it
        // can (the work then falls a little later than asked, see below).
        let d = self
            .phase
            .min(self.discard.len() / 2)
            .min(longest_shift(frames, rate));
        if let Some(claim) = &mut self.stagger
            && d < self.phase
        {
            // Shifted less than asked: the work falls that much later.
            claim.shift((self.phase - d) as u64, self.interval);
        }
        if d == 0 {
            self.inner.seek(input, rate);
            return;
        }
        let n = (d as f64 * rate).round() as usize;
        let (before, last) = input.split_at(2 * (frames - n));
        self.inner.seek(before, rate);
        self.inner.process(last, &mut self.discard[..2 * d]);
    }

    /// Light with a group: the held prime, with the phase that puts the
    /// work on this stretcher's point given where it is first fed.
    fn resolve_prime(&mut self) {
        self.resolve_prime_from(None);
    }

    /// `resolve_prime` for a stretcher first fed in the block that starts
    /// at `block_start` on the group's clock (`None`: the block being
    /// rendered now).
    fn resolve_prime_from(&mut self, block_start: Option<u64>) {
        self.held_valid = false;
        if let (Some(claim), true) = (&self.stagger, self.group.is_some()) {
            self.phase = claim.phase(self.interval, self.ahead, self.offset, block_start);
        }
        let held = std::mem::take(&mut self.held);
        self.seek_shifted(&held, self.held_rate);
        self.held = held;
    }

    /// Light with a group: works out the held prime now, for a stretcher
    /// that will first be fed at the start of the block that starts at
    /// `block_start` on the group's clock, so that first `process` does no
    /// start-up work. Its once-per-interval work then falls on its point as
    /// if it had been primed in that block. Nothing to do otherwise.
    pub fn settle_prime(&mut self, block_start: u64) {
        if self.held_valid {
            self.offset = 0;
            self.resolve_prime_from(Some(block_start));
            self.settled = Some((block_start, self.ahead));
        }
    }

    /// Light primed for a block not yet rendered (`settle_prime`): once
    /// the `frames` output frames of this call are the block's own (the
    /// unheard ones worked out ahead are done), the point held moves to
    /// where the work falls if the stretcher is first fed later than
    /// planned (a stopped deck played later, a set landing within a block).
    fn follow_settled(&mut self, frames: usize) {
        let Some((planned, ahead)) = self.settled else {
            return;
        };
        if ahead > 0 {
            self.settled = Some((planned, ahead.saturating_sub(frames)));
            return;
        }
        self.settled = None;
        let (Some(claim), Some(group)) = (&mut self.stagger, &self.group) else {
            return;
        };
        let interval = self.interval as u64;
        let fed = group.block_start() + self.offset as u64;
        let late = (fed % interval + interval - planned % interval) % interval;
        if late > 0 {
            claim.shift(late, self.interval);
        }
    }

    /// The group's clock at the start of the block being rendered, if the
    /// stretcher has a group.
    pub fn stagger_clock(&self) -> Option<u64> {
        self.group.as_ref().map(|g| g.block_start())
    }

    /// Light with a group: the next `process` starts `frames` frames into
    /// the block being rendered (a deck renders a block in sub-blocks).
    pub fn set_block_offset(&mut self, frames: usize) {
        self.offset = frames;
    }

    /// Light with a group: a stretcher that comes back from long digital
    /// silence (a stem that was silent) restarts its grid of spectra at that
    /// call, wherever the clock is, which would put it back on top of the
    /// others. Primed again here, from silence, the grid goes back on its
    /// point: the sound is the same (the history is silent).
    fn realign_after_silence(&mut self, input: &[f32]) {
        let Some(claim) = &self.stagger else {
            return;
        };
        if !self.inner.is_silent() || input.iter().map(|x| x * x).sum::<f32>() < 1e-15 {
            return;
        }
        let d = claim
            .phase(self.interval, 0, self.offset, None)
            .min(self.discard.len() / 2);
        work::seek();
        self.realigned += 1;
        self.inner.reset();
        self.inner
            .set_transpose_factor_semitones(self.semitones, None);
        if d > 0 {
            self.inner
                .process(&self.silence[..2 * d], &mut self.discard[..2 * d]);
        }
    }

    /// Light with a group: `frames` frames of output are worked out (and
    /// thrown away) right after the prime, before the block's own, so the
    /// stretcher is `frames` ahead of the clock when it is first fed. Call
    /// after `prime`, before the first `process`.
    pub fn set_unclocked_lead(&mut self, frames: usize) {
        self.ahead = frames;
        self.offset = 0;
    }

    /// The transposition set last (`set_transpose`).
    pub fn transpose(&self) -> f32 {
        self.semitones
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
            work::warm();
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
            work::warm();
            fine.warm_step(speed, read);
        }
    }

    /// Light: stretches `input` (interleaved stereo) to fill `output`.
    pub fn process(&mut self, input: &[f32], output: &mut [f32]) {
        debug_assert!(self.fine.is_none(), "Fine pulls its input");
        if self.held_valid {
            self.resolve_prime();
        } else if self.group.is_some() {
            self.follow_settled(output.len() / 2);
            self.realign_after_silence(input);
        }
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

    #[cfg(feature = "fine")]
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

    #[cfg(feature = "fine")]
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

    #[cfg(feature = "fine")]
    #[test]
    fn fine_transposes_by_semitones() {
        let (out, _) = fine(1.0, 12.0, 120);
        let f = frequency(&out[2 * 8192..]);
        assert!((f - 880.0).abs() < 2.0, "an octave up: {f} Hz");
    }

    /// The phase is worked out where the stretcher is first fed, not where
    /// it is primed: four stretchers primed in different blocks (as after
    /// an engine switch, one deck per block) and first fed in other blocks
    /// have their work spread evenly round the interval of the clock.
    #[test]
    fn staggered_work_follows_where_the_stretchers_are_first_fed() {
        const BLOCK: u64 = 256;
        let group = StaggerGroup::new();
        let mut stretchers: Vec<Stretcher> = (0..4).map(|_| Stretcher::new(RATE)).collect();
        let interval = stretchers[0].interval() as u64;
        let input = sine(440.0, 0, stretchers[0].input_latency());
        let mut out = vec![0.0f32; 2 * BLOCK as usize];
        let mut grid = Vec::new();
        let mut block = 0u64;
        for (i, s) in stretchers.iter_mut().enumerate() {
            s.set_stagger(Some(group.clone()));
            // Primed now, first fed `i + 2` blocks later, other blocks between.
            s.prime(&input, 1.0);
            for _ in 0..i + 2 {
                group.advance(BLOCK);
                block += 1;
            }
            s.process(&sine(440.0, 0, BLOCK as usize), &mut out);
            let start = (block - 1) * BLOCK;
            grid.push((start + interval - s.phase as u64 % interval) % interval);
        }
        grid.sort_unstable();
        for (a, b) in grid.iter().zip(grid.iter().cycle().skip(1)).take(4) {
            let gap = (b + interval - a) % interval;
            assert!(gap.abs_diff(interval / 4) <= 2 * interval / 32, "{grid:?}");
        }
    }

    /// Coming back from long silence puts a staggered stretcher's grid back
    /// on its point (the stretcher restarts its own grid at the first sound),
    /// once; short silences and stretchers without a group are left alone.
    #[test]
    fn a_staggered_stretcher_realigns_once_after_long_silence() {
        let feed = |s: &mut Stretcher, input: &[f32]| {
            let mut out = vec![0.0f32; input.len()];
            s.process(input, &mut out);
        };
        let quiet = vec![0.0f32; 2 * 64];
        let sound = sine(440.0, 0, 64);
        for (grouped, long, expected) in [(true, true, 1), (true, false, 0), (false, true, 0)] {
            let mut s = Stretcher::new(RATE);
            if grouped {
                s.set_stagger(Some(StaggerGroup::new()));
            }
            let input = sine(440.0, 0, s.input_latency());
            s.reset();
            s.prime(&input, 1.0);
            feed(&mut s, &sound);
            let blocks = if long {
                2 * 4 * s.interval() / 64 + 8
            } else {
                4
            };
            for _ in 0..blocks {
                feed(&mut s, &quiet);
            }
            feed(&mut s, &sound);
            feed(&mut s, &sound);
            assert_eq!(s.realigned, expected, "grouped {grouped} long {long}");
        }
    }
}

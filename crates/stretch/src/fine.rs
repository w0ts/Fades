//! The high-quality keylock engine: Rubber Band's R3 ("finer") engine in real-time mode.
//!
//! Rubber Band asks for input as it needs it and hands output back a hop at a
//! time, while the deck asks for exactly `n` output frames per block. So this
//! engine pulls its input from the deck (as much as Rubber Band says it needs)
//! and keeps what comes out in a small FIFO. Every buffer is allocated up front.
//!
//! Timing: after priming, the first frame of the FIFO is the first frame after
//! the start pad, which the deck places at the playhead. Rubber Band keeps that
//! alignment while the speed and pitch stay as primed. Its delay grows with the
//! speed and the pitch, though, so a later change would leave the sound late or
//! early for good. The engine catches that up by reading slightly faster or
//! slower for a moment (the pitch does not move), at a steady rate: smoothly
//! varying ratios make Rubber Band drift.

use rubberband::{Options, Stretcher as Rubberband};

/// Largest block handed to Rubber Band at once (frames).
const MAX_BLOCK: usize = 8192;
/// Output FIFO capacity (frames): far above one block plus one hop.
const FIFO: usize = 4 * MAX_BLOCK;
/// Most start-pad frames the deck supplies; a longer pad starts with silence.
const MAX_PAD: usize = MAX_BLOCK / 2;
/// Rubber Band calls in one pull before giving up (it always asks for > 0 frames).
const MAX_PULLS: usize = 64;
/// Input frames Rubber Band may hold beyond its start pad and delay: about a hop.
const HOP_MARGIN: usize = 1024;
/// Catch-up rate after a speed or pitch change, as a share of the speed.
const CATCH_UP: f64 = 0.02;
/// How much of a change in start pad and in output delay (after a pitch
/// change) moves the sound, measured at keys -12..+12 (within 0.3 ms).
const PAD_SHARE: f64 = 0.72;
const DELAY_SHARE: f64 = 1.09;
/// Output frames a new engine works out once, off the audio thread.
const WARM_UP: usize = 1024;

/// One Fine engine (a stereo layer). Building it allocates a few megabytes,
/// so it is built off the audio thread and handed to a `Stretcher`.
pub struct Fine {
    rb: Rubberband,
    input: Box<[[f32; 2]]>,
    in_l: Box<[f32]>,
    in_r: Box<[f32]>,
    tmp_l: Box<[f32]>,
    tmp_r: Box<[f32]>,
    fifo: Box<[[f32; 2]]>,
    head: usize,
    len: usize,
    to_drop: usize,
    ratio: f64,
    pitch: f64,
    pad: f64,
    delay: f64,
    /// Rubber Band's delay (input frames) as primed, and the share of later
    /// changes to it already caught up.
    primed_delay: f64,
    caught_up: f64,
}

impl std::fmt::Debug for Fine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Fine")
            .field("buffered", &self.len)
            .finish_non_exhaustive()
    }
}

impl Fine {
    pub fn new(sample_rate: u32) -> Self {
        let options = Options::PROCESS_REALTIME | Options::ENGINE_FINER;
        let mut rb = Rubberband::new(sample_rate, 2, options, 1.0, 1.0);
        rb.set_max_process_size(MAX_BLOCK as u32);
        let buffer = || vec![0.0f32; MAX_BLOCK].into_boxed_slice();
        let mut fine = Self {
            rb,
            input: vec![[0.0; 2]; MAX_BLOCK].into_boxed_slice(),
            in_l: buffer(),
            in_r: buffer(),
            tmp_l: buffer(),
            tmp_r: buffer(),
            fifo: vec![[0.0; 2]; FIFO].into_boxed_slice(),
            head: 0,
            len: 0,
            to_drop: 0,
            ratio: 1.0,
            pitch: 1.0,
            pad: 0.0,
            delay: 0.0,
            primed_delay: 0.0,
            caught_up: 0.0,
        };
        fine.measure_delay();
        // Runs once through priming and playing, here off the audio thread,
        // so its memory and code are warm before the first use there.
        fine.prime(&[], 1.0);
        let mut out = [0.0f32; 2 * WARM_UP];
        fine.pull(&mut out, 1.0, |input| input.fill([0.0; 2]));
        fine.reset();
        fine
    }

    /// Input frames to prime with: the start pad, which ends at the playhead.
    /// It depends on the transposition, so set that first.
    pub(crate) fn input_latency(&self) -> usize {
        (self.pad as usize).min(MAX_PAD)
    }

    /// The largest `input_latency`, to size buffers once.
    pub(crate) fn max_input_latency() -> usize {
        MAX_PAD
    }

    /// Output frames between reading a frame and hearing it (about).
    pub(crate) fn output_latency(&self) -> usize {
        self.delay as usize + HOP_MARGIN
    }

    /// Input frames read ahead of the playhead at speed 1 (at most).
    pub(crate) fn read_ahead(&self) -> usize {
        (self.pad + self.delay) as usize + HOP_MARGIN
    }

    pub(crate) fn reset(&mut self) {
        self.rb.reset();
        self.head = 0;
        self.len = 0;
        self.to_drop = 0;
    }

    /// Starts over with `input` (interleaved stereo, ending at the playhead)
    /// as the start pad, read at `rate`. The next output frame is the playhead.
    pub(crate) fn prime(&mut self, input: &[f32], rate: f64) {
        self.reset();
        let rate = rate.max(1e-3);
        self.set_ratio(1.0 / rate);
        // Asked for after the ratios are set: they depend on them.
        self.measure_delay();
        let pad = self.rb.preferred_start_pad() as usize;
        self.to_drop = self.rb.start_delay() as usize;
        self.primed_delay = self.delay_at(rate);
        self.caught_up = 0.0;
        let given = (input.len() / 2).min(pad);
        let mut silent = pad - given;
        while silent > 0 {
            let n = silent.min(MAX_BLOCK);
            self.in_l[..n].fill(0.0);
            self.in_r[..n].fill(0.0);
            self.feed(n);
            silent -= n;
        }
        let pad_frames = input[input.len() - 2 * given..].as_chunks::<2>().0;
        for chunk in pad_frames.chunks(MAX_BLOCK) {
            for (i, &[l, r]) in chunk.iter().enumerate() {
                self.in_l[i] = l;
                self.in_r[i] = r;
            }
            self.feed(chunk.len());
        }
    }

    pub(crate) fn set_transpose(&mut self, semitones: f32) {
        let pitch = 2f64.powf(f64::from(semitones) / 12.0);
        if (pitch - self.pitch).abs() > 1e-9 {
            self.pitch = pitch;
            self.rb.set_pitch_scale(pitch);
            self.measure_delay();
        }
    }

    fn measure_delay(&mut self) {
        self.pad = f64::from(self.rb.preferred_start_pad());
        self.delay = f64::from(self.rb.start_delay());
    }

    /// Input frames between feeding a frame and hearing it, at `speed`, up
    /// to a constant.
    fn delay_at(&self, speed: f64) -> f64 {
        PAD_SHARE * self.pad + DELAY_SHARE * self.delay * speed
    }

    /// The reading speed that also catches up on changes in the delay: a
    /// longer delay leaves the sound late, so it reads faster until even.
    fn catch_up(&mut self, speed: f64, frames: usize) -> f64 {
        let owed = self.delay_at(speed) - self.primed_delay - self.caught_up;
        let limit = CATCH_UP * speed;
        let extra = (owed / frames.max(1) as f64).clamp(-limit, limit);
        self.caught_up += extra * frames as f64;
        speed + extra
    }

    /// Fills `output` (interleaved stereo) with the stretch of the input read
    /// at `speed` input frames per output frame. `read` fills the frames
    /// asked for with the next input, in order.
    pub(crate) fn pull(
        &mut self,
        output: &mut [f32],
        speed: f64,
        mut read: impl FnMut(&mut [[f32; 2]]),
    ) {
        let n_out = output.len() / 2;
        let speed = self.catch_up(speed.max(1e-3), n_out);
        self.set_ratio(1.0 / speed.max(1e-3));
        self.fill(n_out, &mut read);
        for frame in output.as_chunks_mut::<2>().0 {
            *frame = if self.len > 0 {
                let f = self.fifo[self.head];
                self.head = (self.head + 1) % FIFO;
                self.len -= 1;
                f
            } else {
                [0.0; 2]
            };
        }
    }

    /// Works out up to `frames` frames of output ahead, read at `speed`, so
    /// that the next `pull` costs little: the first output after priming
    /// costs as much as a few blocks of playing.
    pub(crate) fn warm(
        &mut self,
        frames: usize,
        speed: f64,
        mut read: impl FnMut(&mut [[f32; 2]]),
    ) {
        self.set_ratio(1.0 / speed.max(1e-3));
        self.fill(frames.min(MAX_BLOCK), &mut read);
    }

    /// Whether no output waits: right after priming, until `warm_step` or
    /// a pull has worked out the first.
    pub(crate) fn warming(&self) -> bool {
        self.len == 0
    }

    /// One step of `warm`, read at `speed`: Rubber Band takes the input it
    /// asks for once (about a hop; the first output after priming takes
    /// about nine), so the cost of starting can be spread over blocks.
    pub(crate) fn warm_step(&mut self, speed: f64, mut read: impl FnMut(&mut [[f32; 2]])) {
        self.set_ratio(1.0 / speed.max(1e-3));
        self.feed_next(&mut read);
    }

    /// Feeds Rubber Band the input it asks for until `frames` frames wait.
    fn fill(&mut self, frames: usize, read: &mut impl FnMut(&mut [[f32; 2]])) {
        let mut pulls = 0;
        while self.len < frames && pulls < MAX_PULLS {
            self.feed_next(read);
            pulls += 1;
        }
    }

    /// Reads and feeds the input Rubber Band asks for next.
    fn feed_next(&mut self, read: &mut impl FnMut(&mut [[f32; 2]])) {
        let need = (self.rb.samples_required() as usize).clamp(1, MAX_BLOCK);
        read(&mut self.input[..need]);
        for (i, &[l, r]) in self.input[..need].iter().enumerate() {
            self.in_l[i] = l;
            self.in_r[i] = r;
        }
        self.feed(need);
    }

    fn set_ratio(&mut self, ratio: f64) {
        if (ratio - self.ratio).abs() > 1e-12 {
            self.ratio = ratio;
            self.rb.set_time_ratio(ratio);
        }
    }

    /// Hands `in_l[..n]` / `in_r[..n]` to Rubber Band and collects what comes out.
    fn feed(&mut self, n: usize) {
        crate::work::feed();
        self.rb.process(&[&self.in_l[..n], &self.in_r[..n]], false);
        while let Some(available) = self.rb.available() {
            let want = (available as usize).min(MAX_BLOCK);
            if want == 0 {
                break;
            }
            let got = self
                .rb
                .retrieve(&mut [&mut self.tmp_l[..want], &mut self.tmp_r[..want]])
                as usize;
            if got == 0 {
                break;
            }
            let skip = self.to_drop.min(got);
            self.to_drop -= skip;
            for i in skip..got {
                if self.len == FIFO {
                    // Cannot happen while the deck pulls only what it plays;
                    // dropping the oldest keeps playback current if it does.
                    self.head = (self.head + 1) % FIFO;
                    self.len -= 1;
                }
                let tail = (self.head + self.len) % FIFO;
                self.fifo[tail] = [self.tmp_l[i], self.tmp_r[i]];
                self.len += 1;
            }
        }
    }
}

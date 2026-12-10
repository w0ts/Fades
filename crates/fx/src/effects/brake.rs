use fades_dsp::{DelayLine, Smoothed};

use super::EffectKind;
use crate::{Context, Effect};

const BRAKE_S: f64 = 6.0;
const MIN_DECAY_MS: f64 = 10.0;
const MAX_DECAY_MS: f64 = 12_000.0;
const TAIL_FROM: f64 = 0.125;
const TAIL_SLOPE: f64 = 0.205_59;
const PRE_START_S: f64 = 0.002;
const SLIDER_BEATS: [f64; 5] = [8.0, 4.0, 2.0, 1.0, 0.5];
const SPIN_HISTORY_S: f64 = 6.0;
const SPIN_PEAK: f64 = 8.0;
const SPIN_END_FROM: f64 = 0.282_35;
const SPIN_END_S: f64 = 0.186_1;
const SPIN_GATE_S: f64 = 0.003_333;

fn brake_gain(v: f64) -> f32 {
    (if v <= 0.01 {
        0.0
    } else if v <= 0.05 {
        12.5 * v - 0.125
    } else if v <= 0.125 {
        0.5
    } else if v <= 1.0 {
        4.0 / 7.0 * v + 3.0 / 7.0
    } else {
        1.0
    }) as f32
}

fn slider_beats(v: f32) -> f64 {
    SLIDER_BEATS[((v.clamp(0.0, 1.0) * 5.0) as usize).min(4)]
}

fn slider_for(beats: f64) -> f32 {
    let b = super::nearest_beat(&SLIDER_BEATS, beats);
    let i = SLIDER_BEATS
        .iter()
        .position(|&s| (s - b).abs() < 1e-9)
        .unwrap_or(0);
    (i as f32 + 0.5) / SLIDER_BEATS.len() as f32
}

#[derive(Debug)]
struct Core {
    ring: Box<[[f32; 2]]>,
    written: usize,
    read: f64,
    speed: f64,
    decay_frames: f64,
    running: bool,
}

impl Core {
    fn new(rate: f64) -> Self {
        Self {
            ring: vec![[0.0; 2]; (BRAKE_S * rate) as usize].into_boxed_slice(),
            written: 0,
            read: 0.0,
            speed: 1.0,
            decay_frames: 1.0,
            running: false,
        }
    }

    fn start(&mut self, decay_ms: f64, rate: f64) {
        self.decay_frames = decay_ms.clamp(MIN_DECAY_MS, MAX_DECAY_MS) / 1000.0 * rate;
        self.written = 0;
        self.read = 0.0;
        self.speed = 1.0;
        self.running = true;
    }

    fn tick(&mut self, x: [f32; 2], rate: f64) -> [f32; 2] {
        if !self.running {
            return [0.0; 2];
        }
        if self.written < self.ring.len() {
            self.ring[self.written] = x;
            self.written += 1;
        }
        let i = self.read as usize;
        let frac = (self.read - i as f64) as f32;
        let last = self.written.saturating_sub(1);
        let (a, b) = (self.ring[i.min(last)], self.ring[(i + 1).min(last)]);
        let gain = brake_gain(self.speed);
        let out = [
            (a[0] + (b[0] - a[0]) * frac) * gain,
            (a[1] + (b[1] - a[1]) * frac) * gain,
        ];
        self.read += self.speed;
        self.speed -= if self.speed >= TAIL_FROM {
            1.0 / self.decay_frames
        } else {
            TAIL_SLOPE / rate
        };
        if self.speed <= 0.0 {
            self.speed = 0.0;
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum State {
    Idle,
    PreStart { left: f64 },
    Braking,
}

/// The pad's release brake: while held, the track slows to a stop over
/// the slider's length in beats.
#[derive(Debug)]
pub struct Brake {
    rate: f64,
    core: Core,
    slider: f32,
    active: bool,
    state: State,
    ring_gain: Smoothed,
    dry: Smoothed,
}

impl Brake {
    pub fn new(rate: f64) -> Self {
        let fast = |v| Smoothed::new(v, PRE_START_S / 3.0, rate);
        Self {
            rate,
            core: Core::new(rate),
            slider: 0.6,
            active: false,
            state: State::Idle,
            ring_gain: fast(0.0),
            dry: fast(1.0),
        }
    }

    fn decay_ms(&self, bpm: f64) -> f64 {
        slider_beats(self.slider) * 60_000.0 / bpm.max(20.0)
    }

    fn arm(&mut self) {
        let ring = self.ring_gain.value();
        self.ring_gain = Smoothed::new(ring, PRE_START_S / 3.0, self.rate);
        self.state = State::PreStart {
            left: PRE_START_S * self.rate,
        };
    }

    fn update(&mut self) {
        if !self.active {
            self.state = State::Idle;
        } else if self.state == State::Idle {
            self.arm();
        }
        let braking = self.state == State::Braking;
        self.ring_gain.set(if braking { 1.0 } else { 0.0 });
        self.dry
            .set(if self.state == State::Idle { 1.0 } else { 0.0 });
    }

    fn frame(&mut self, x: [f32; 2], bpm: f64) -> [f32; 2] {
        if let State::PreStart { left } = self.state {
            if left <= 1.0 {
                self.core.start(self.decay_ms(bpm), self.rate);
                self.arm();
                self.state = State::Braking;
            } else {
                self.state = State::PreStart { left: left - 1.0 };
            }
        }
        let braked = self.core.tick(x, self.rate);
        let ring = self.ring_gain.tick();
        let dry = self.dry.tick();
        [x[0] * dry + braked[0] * ring, x[1] * dry + braked[1] * ring]
    }
}

impl Effect for Brake {
    fn kind(&self) -> EffectKind {
        EffectKind::PartReleaseBrake
    }

    fn process(&mut self, buf: &mut [f32], ctx: &Context) {
        self.update();
        let (frames, _) = buf.as_chunks_mut::<2>();
        for frame in frames {
            *frame = self.frame(*frame, ctx.bpm);
        }
    }

    fn set_amount(&mut self, amount: f32) {
        self.slider = amount;
    }

    fn set_pad(&mut self, pad: &crate::PadParams) {
        self.slider = slider_for(pad.beats);
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            self.slider = value;
        }
    }

    fn set_button(&mut self, _index: usize, _on: bool) {}

    fn set_active(&mut self, on: bool) {
        self.active = on;
    }

    fn reset(&mut self) {
        self.core.running = false;
        self.state = State::Idle;
    }
}

#[derive(Debug)]
pub struct BackSpin {
    rate: f64,
    history: DelayLine,
    written: u64,
    slider: f32,
    active: bool,
    origin: Option<u64>,
    head: f64,
    window: f64,
    speed: f64,
    elapsed: f64,
    up: f64,
    down: f64,
    gate: f32,
}

fn spin_gain(s: f64) -> f32 {
    let g = if s < 0.0 {
        0.0
    } else if s < 0.283_48 {
        18.165 * s * s * (1.0 - 2.0 * s)
    } else if s < 1.0 {
        3.0 * s - 3.0 * s * s + s * s * s
    } else if s <= SPIN_PEAK {
        0.02 * s + 0.98
    } else {
        0.0
    };
    (g * 0.559_8) as f32
}

impl BackSpin {
    pub fn new(rate: f64) -> Self {
        Self {
            rate,
            history: DelayLine::new((SPIN_HISTORY_S * rate) as usize),
            written: 0,
            slider: 0.6,
            active: false,
            origin: None,
            head: 0.0,
            window: 1.0,
            speed: 0.0,
            elapsed: 0.0,
            up: 1.0,
            down: 1.0,
            gate: 1.0,
        }
    }

    fn start(&mut self, now: u64, bpm: f64) {
        let beat_ms = 60_000.0 / bpm.max(20.0);
        let stop = (slider_beats(self.slider) * beat_ms).clamp(10.0, 100_000.0);
        let two_beats = (2.0 * beat_ms).clamp(10.0, 4000.0);
        let mut up = 0.16 * two_beats;
        let mut down = stop - up;
        if down < up {
            up = stop / 2.0;
            down = stop / 2.0;
        }
        let frames = |ms: f64| ms / 1000.0 * self.rate;
        self.up = frames(up);
        self.down = frames(down);
        self.window = frames(two_beats).min(self.history.capacity() as f64 - 2.0);
        self.origin = Some(now);
        self.head = now as f64;
        self.speed = 0.0;
        self.elapsed = 0.0;
        self.gate = 1.0;
    }

    fn advance(&mut self) {
        self.elapsed += 1.0;
        if self.elapsed <= self.up {
            self.speed = SPIN_PEAK * self.elapsed / self.up;
        } else if self.speed > SPIN_END_FROM {
            self.speed = (self.speed - SPIN_PEAK / self.down).max(SPIN_END_FROM);
            if self.speed <= SPIN_END_FROM {
                self.speed = SPIN_END_FROM - 1e-9;
            }
        } else {
            self.speed = (self.speed - SPIN_END_FROM / (SPIN_END_S * self.rate)).max(0.0);
        }
    }

    fn frame(&mut self, x: [f32; 2], bpm: f64) -> [f32; 2] {
        self.history.push(x);
        let now = self.written;
        self.written += 1;
        if !self.active {
            self.origin = None;
            return x;
        }
        if self.origin.is_none() {
            self.start(now, bpm);
        }
        let origin = self.origin.unwrap_or(now) as f64;
        self.advance();
        self.head -= self.speed;
        let step = 1.0 / (SPIN_GATE_S * self.rate) as f32;
        if self.head < origin - self.window {
            self.gate -= step;
            if self.gate <= 0.0 {
                self.head += self.window;
            }
        } else {
            self.gate = (self.gate + step).min(1.0);
        }
        let at = self.head.floor().max(0.0) as u64;
        let played = if now - at.min(now) >= self.history.capacity() as u64 {
            [0.0; 2]
        } else {
            self.history.at(at as usize)
        };
        let gain = spin_gain(self.speed) * self.gate.max(0.0);
        [played[0] * gain, played[1] * gain]
    }
}

impl Effect for BackSpin {
    fn kind(&self) -> EffectKind {
        EffectKind::PartBackSpin
    }

    fn process(&mut self, buf: &mut [f32], ctx: &Context) {
        let (frames, _) = buf.as_chunks_mut::<2>();
        for frame in frames {
            *frame = self.frame(*frame, ctx.bpm);
        }
    }

    fn set_amount(&mut self, amount: f32) {
        self.slider = amount;
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            self.slider = value;
        }
    }

    fn set_pad(&mut self, pad: &crate::PadParams) {
        self.slider = slider_for(pad.beats);
    }

    fn set_button(&mut self, _index: usize, _on: bool) {}

    fn set_active(&mut self, on: bool) {
        self.active = on;
    }

    fn listens(&self) -> bool {
        true
    }

    fn reset(&mut self) {
        self.history.clear();
        self.origin = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_util::*;
    use super::*;

    #[test]
    fn curves_follow_the_spec_values() {
        assert!(brake_gain(0.0).abs() < 1e-9 && (brake_gain(1.0) - 1.0).abs() < 1e-6);
        assert!((brake_gain(0.1) - 0.5).abs() < 1e-6);
        assert!((slider_beats(0.0) - 8.0).abs() < 1e-9 && (slider_beats(1.0) - 0.5).abs() < 1e-9);
        assert!((spin_gain(1.0) - 0.559_8).abs() < 1e-3);
        assert!(spin_gain(0.0).abs() < 1e-9);
    }

    #[test]
    fn release_brake_slows_the_track_to_silence_and_lets_it_go() {
        let mut b = Brake::new(f64::from(RATE));
        b.set_param(0, 1.0);
        let input = sine(440.0, RATE as usize, 0.5);
        let out = run(&mut b, &input, ctx());
        assert!((rms(&out) - rms(&input)).abs() < 1e-3, "off: untouched");
        b.set_active(true);
        let out = run(&mut b, &input, ctx());
        assert!(rms(&out[..2 * 2_000]) > 0.1, "still turning");
        assert!(rms(&out[2 * 40_000..]) < 1e-4, "stopped after the tail");
        b.set_active(false);
        let out = run(&mut b, &input, ctx());
        assert!(rms(&out[2 * 1_000..]) > 0.3, "the track again");
    }

    #[test]
    fn back_spin_plays_what_came_before_backwards() {
        let mut s = BackSpin::new(f64::from(RATE));
        s.set_amount(0.5);
        let ramp: Vec<f32> = (0..RATE as usize)
            .flat_map(|i| [i as f32 / 48_000.0; 2])
            .collect();
        let _ = run(&mut s, &ramp, ctx());
        s.set_active(true);
        let out = run(&mut s, &ramp[..2 * 12_000], ctx());
        let left: Vec<f32> = out.iter().step_by(2).copied().collect();
        assert!(left[4_000] > 0.0 && left[4_000] < 0.6);
        assert!(left[3_000] > left[4_000]);
    }
}

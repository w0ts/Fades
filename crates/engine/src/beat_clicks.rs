//! The Track Editor's click: a short sound on every beat of the editor
//! deck's grid, mixed into that deck's channel. The four sounds are
//! synthesised once, when the renderer is made; the audio thread only
//! copies from them.

use std::f32::consts::TAU;

/// The sounds the click can make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ClickSound {
    #[default]
    Click,
    Kick,
    Hat,
    Rim,
}

impl ClickSound {
    pub const ALL: [Self; 4] = [Self::Click, Self::Kick, Self::Hat, Self::Rim];

    fn index(self) -> usize {
        match self {
            Self::Click => 0,
            Self::Kick => 1,
            Self::Hat => 2,
            Self::Rim => 3,
        }
    }
}

/// Level of a beat that does not start a bar, against bar one.
const OFF_BAR_GAIN: f32 = 0.55;
/// Level of the sounds as synthesised.
const LEVEL: f32 = 0.5;

/// Seconds each sound lasts.
const LENGTHS_S: [f32; 4] = [0.03, 0.2, 0.06, 0.04];

fn decay(t: f32, time_s: f32) -> f32 {
    (-t / time_s).exp()
}

/// A short sine blip.
fn click(t: f32) -> f32 {
    (TAU * 2_000.0 * t).sin() * decay(t, 0.006)
}

/// A sine whose pitch falls from about 150 Hz to 50 Hz.
fn kick(t: f32) -> f32 {
    const START_HZ: f32 = 150.0;
    const END_HZ: f32 = 50.0;
    const SWEEP_S: f32 = 0.04;
    // The phase is the integral of the falling frequency.
    let phase = END_HZ * t + (START_HZ - END_HZ) * SWEEP_S * (1.0 - decay(t, SWEEP_S));
    (TAU * phase).sin() * decay(t, 0.07)
}

/// Two short tones with a click of noise on top.
fn rim(t: f32, noise: f32) -> f32 {
    let tones = 0.6 * (TAU * 1_650.0 * t).sin() + 0.4 * (TAU * 820.0 * t).sin();
    tones * decay(t, 0.008) + 0.4 * noise * decay(t, 0.002)
}

/// The same noise every time (xorshift), from -1 to 1.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

fn synthesise(sound: ClickSound, sample_rate: u32) -> Box<[f32]> {
    let rate = sample_rate as f32;
    let len = (LENGTHS_S[sound.index()] * rate) as usize;
    let mut noise = Noise(0x9E37_79B9);
    // Hat: noise through a one-pole high-pass.
    let pole = (-TAU * 7_000.0 / rate).exp();
    let (mut last_in, mut last_out) = (0.0f32, 0.0f32);
    (0..len)
        .map(|i| {
            let t = i as f32 / rate;
            let n = noise.next();
            let x = match sound {
                ClickSound::Click => click(t),
                ClickSound::Kick => kick(t),
                ClickSound::Hat => {
                    last_out = pole * (last_out + n - last_in);
                    last_in = n;
                    last_out * decay(t, 0.012)
                }
                ClickSound::Rim => rim(t, n),
            };
            x * LEVEL
        })
        .collect()
}

/// Where in a block (frames from its start) the beats fall, from the
/// deck's positions at the block's start and end and the grid's time of
/// each beat. Only forward play within a beat: a jump, a stop or reverse
/// play clicks nothing.
pub fn beats_in_block(
    from_s: f64,
    to_s: f64,
    frames: usize,
    beat_at: impl Fn(f64) -> f64,
    time_of: impl Fn(f64) -> f64,
) -> impl Iterator<Item = (usize, bool)> {
    let (b0, b1) = (beat_at(from_s), beat_at(to_s));
    let forward = to_s > from_s && b1 - b0 < 1.0;
    let first = b0.floor() + 1.0;
    let beat = (forward && first <= b1).then_some(first);
    beat.into_iter().filter_map(move |beat| {
        let at = (time_of(beat) - from_s) / (to_s - from_s) * frames as f64;
        let frame = (at.round().max(0.0) as usize).min(frames.saturating_sub(1));
        (frames > 0).then_some((frame, fades_formats::tempo::is_bar_one(beat)))
    })
}

/// The click of the editor deck: its sounds and the one that plays.
#[derive(Debug)]
pub struct BeatClicks {
    tables: [Box<[f32]>; 4],
    sound: Option<ClickSound>,
    /// The table playing and how far it got.
    voice: Option<(usize, usize, f32)>,
}

impl BeatClicks {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            tables: ClickSound::ALL.map(|s| synthesise(s, sample_rate)),
            sound: None,
            voice: None,
        }
    }

    pub fn set(&mut self, sound: Option<ClickSound>) {
        self.sound = sound;
        if sound.is_none() {
            self.voice = None;
        }
    }

    pub fn sound(&self) -> Option<ClickSound> {
        self.sound
    }

    /// Adds the clicks into `out` (stereo): the sound still ringing from
    /// the last block, then a new one at `beat` (frame, bar one).
    pub fn render(&mut self, beat: Option<(usize, bool)>, out: &mut [f32]) {
        let frames = out.len() / 2;
        let (Some(sound), Some((frame, bar))) = (self.sound, beat) else {
            self.continue_voice(out);
            return;
        };
        let start = frame.min(frames);
        self.continue_voice(&mut out[..2 * start]);
        let gain = if bar { 1.0 } else { OFF_BAR_GAIN };
        self.voice = Some((sound.index(), 0, gain));
        self.continue_voice(&mut out[2 * start..]);
    }

    fn continue_voice(&mut self, out: &mut [f32]) {
        let Some((table, done, gain)) = self.voice else {
            return;
        };
        let rest = &self.tables[table][done..];
        let (frames, _) = out.as_chunks_mut::<2>();
        for (frame, x) in frames.iter_mut().zip(rest) {
            frame[0] += x * gain;
            frame[1] += x * gain;
        }
        let done = done + frames.len().min(rest.len());
        self.voice = (done < self.tables[table].len()).then_some((table, done, gain));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn silent(out: &[f32]) -> bool {
        out.iter().all(|x| x.to_bits() == 0)
    }

    fn same(a: f32, b: f32) -> bool {
        a.to_bits() == b.to_bits()
    }

    const RATE: u32 = 44_100;

    fn constant(bpm: f64) -> (impl Fn(f64) -> f64, impl Fn(f64) -> f64) {
        (move |t: f64| t * bpm / 60.0, move |b: f64| b * 60.0 / bpm)
    }

    #[test]
    fn a_beat_lands_on_its_exact_frame() {
        let (beat_at, time_of) = constant(120.0);
        // Beat 1 at 0.5 s; the block runs from 0.49 s for 1000 frames.
        let from = 0.49;
        let to = from + 1000.0 / f64::from(RATE);
        let beats: Vec<_> = beats_in_block(from, to, 1000, beat_at, time_of).collect();
        assert_eq!(beats, vec![(441, false)]);
    }

    #[test]
    fn a_beat_after_a_tempo_step_lands_on_its_time() {
        // 120 BPM up to beat 4 at 2 s, then 60 BPM: beat 5 at 3 s.
        let beat_at = |t: f64| if t < 2.0 { t * 2.0 } else { 4.0 + (t - 2.0) };
        let time_of = |b: f64| if b < 4.0 { b / 2.0 } else { 2.0 + (b - 4.0) };
        let from = 2.99;
        let to = from + 882.0 / f64::from(RATE);
        let beats: Vec<_> = beats_in_block(from, to, 882, beat_at, time_of).collect();
        assert_eq!(beats.len(), 1);
        assert_eq!(beats[0].0, 441);
        let bar: Vec<_> = beats_in_block(1.99, 2.01, 882, beat_at, time_of).collect();
        assert_eq!(bar, vec![(441, true)], "beat 4 starts bar 2");
    }

    #[test]
    fn jumps_stops_and_reverse_play_click_nothing() {
        let (beat_at, time_of) = constant(120.0);
        assert_eq!(beats_in_block(0.4, 2.4, 256, &beat_at, &time_of).count(), 0);
        assert_eq!(beats_in_block(0.6, 0.4, 256, &beat_at, &time_of).count(), 0);
        assert_eq!(beats_in_block(0.5, 0.5, 256, &beat_at, &time_of).count(), 0);
        assert_eq!(beats_in_block(0.1, 0.2, 256, &beat_at, &time_of).count(), 0);
    }

    #[test]
    fn the_sounds_are_short_quiet_and_finite() {
        for sound in ClickSound::ALL {
            let table = synthesise(sound, RATE);
            assert!(!table.is_empty());
            assert!(table.len() < RATE as usize / 4, "{sound:?}");
            assert!(table.iter().all(|x| x.is_finite() && x.abs() <= 1.0));
            assert!(table.iter().any(|x| x.abs() > 0.05), "{sound:?} is heard");
            assert_eq!(table, synthesise(sound, RATE), "the same every time");
        }
    }

    #[test]
    fn a_click_starts_on_its_frame_and_rings_into_the_next_block() {
        let mut clicks = BeatClicks::new(RATE);
        clicks.set(Some(ClickSound::Kick));
        let mut out = vec![0.0f32; 2 * 256];
        clicks.render(Some((200, true)), &mut out);
        assert!(silent(&out[..400]));
        assert!(same(out[400], clicks.tables[1][0]));
        assert!(same(out[402], clicks.tables[1][1]));
        let mut next = vec![0.0f32; 2 * 256];
        clicks.render(None, &mut next);
        assert!(same(next[0], clicks.tables[1][56]));
        assert!(same(next[0], next[1]), "the same on both sides");
    }

    #[test]
    fn beats_off_the_bar_are_quieter_and_off_is_silent() {
        let mut clicks = BeatClicks::new(RATE);
        clicks.set(Some(ClickSound::Click));
        let mut bar = vec![0.0f32; 2 * 64];
        clicks.render(Some((0, true)), &mut bar);
        let mut beat = vec![0.0f32; 2 * 64];
        clicks.render(Some((0, false)), &mut beat);
        assert!(same(beat[20], clicks.tables[0][10] * OFF_BAR_GAIN));
        assert!(same(bar[20], clicks.tables[0][10]));
        clicks.set(None);
        let mut quiet = vec![0.0f32; 2 * 64];
        clicks.render(Some((0, true)), &mut quiet);
        assert!(silent(&quiet));
    }
}

use crate::transparent_limiter::{LimiterSettings, TransparentLimiter};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompressorSettings {
    pub enabled: bool,
    pub input_gain_db: f32,
    pub output_gain_db: f32,
    pub threshold_db: f32,
    pub dry_wet: f32,
    pub attack_s: f32,
    pub release_s: f32,
    pub ratio: f32,
    pub hp_cutoff: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StemLimiterSettings {
    pub enabled: bool,
    pub threshold_db: f32,
    pub ceiling_db: f32,
    pub release_s: f32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StemMasterSettings {
    pub compressor: CompressorSettings,
    pub limiter: StemLimiterSettings,
}

impl Default for StemMasterSettings {
    fn default() -> Self {
        Self {
            compressor: CompressorSettings {
                enabled: false,
                input_gain_db: 0.0,
                output_gain_db: 0.0,
                threshold_db: 0.0,
                dry_wet: 50.0,
                attack_s: 0.003,
                release_s: 0.3,
                ratio: 3.0,
                hp_cutoff: 300.0,
            },
            limiter: StemLimiterSettings {
                enabled: false,
                threshold_db: 0.0,
                ceiling_db: 0.0,
                release_s: 0.001,
            },
        }
    }
}

const RATIOS: [(f32, f32); 6] = [
    (1.5, -12.0),
    (2.0, -9.0),
    (3.0, -5.0),
    (4.0, -4.0),
    (5.0, -3.3),
    (10.0, -0.2),
];
const WET_MAKEUP_EXP10: f32 = 0.117_27;
const DETECTOR_SCALE: f32 = 1.0 / 128.0;
const LEVEL_FLOOR: f32 = -0.75;
const LN_0_8: f32 = -0.223_143_55;
const RELEASE_SCALE: f32 = 1.0 / 16.0;
const LIMITER_LOOKAHEAD: usize = 32;

fn level(x: f32) -> f32 {
    if x < 2f32.powi(-24) {
        LEVEL_FLOOR
    } else {
        x.log2() / 32.0
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct HighPass {
    b0: f64,
    b1: f64,
    a1: f64,
    a2: f64,
    s1: f64,
    s2: f64,
}

impl HighPass {
    fn new(freq: f32, rate: f32) -> Self {
        let k = 1.0 / (std::f64::consts::PI * f64::from(freq) / f64::from(rate)).tan();
        let k2 = k * k;
        let norm = 1.0 / (k2 + std::f64::consts::SQRT_2 * k + 1.0);
        Self {
            b0: k2 * norm,
            b1: -2.0 * k2 * norm,
            a1: 2.0 * (1.0 - k2) * norm,
            a2: (k2 - std::f64::consts::SQRT_2 * k + 1.0) * norm,
            s1: 0.0,
            s2: 0.0,
        }
    }

    fn process(&mut self, x: f64) -> f64 {
        let y = self.b0 * x + self.s1;
        self.s1 = self.b1 * x - self.a1 * y + self.s2;
        self.s2 = self.b0 * x - self.a2 * y;
        y
    }
}

#[derive(Debug, Clone)]
struct Compressor {
    input_gain: f32,
    high_pass: Option<[HighPass; 2]>,
    threshold: f32,
    slope: f32,
    attack: f32,
    release: f32,
    wet: f32,
    dry: f32,
    state: f32,
    feedback: f32,
}

impl Compressor {
    fn new(s: &CompressorSettings, rate: f32) -> Self {
        let db_to_gain = |db: f32| 10f32.powf(db / 20.0);
        let index = RATIOS
            .iter()
            .position(|&(r, _)| s.ratio <= r)
            .unwrap_or(RATIOS.len() - 1);
        let (ratio, offset) = RATIOS[index];
        let threshold_db = s.threshold_db.clamp(-40.0, 0.0) + offset;
        let input_gain = db_to_gain(s.input_gain_db.clamp(-12.0, 12.0));
        let output_gain = db_to_gain(s.output_gain_db.clamp(-12.0, 12.0));
        let wet = s.dry_wet.clamp(0.0, 100.0) / 100.0;
        let attack_s = s.attack_s.clamp(1e-4, 0.03);
        let release_s = s.release_s.clamp(0.1, 1.6) * RELEASE_SCALE;
        let time = |t: f32| 1.0 - (LN_0_8 / (rate * t)).exp();
        let cutoff = s.hp_cutoff.min(500.0);
        Self {
            input_gain,
            high_pass: (s.hp_cutoff >= 20.0).then(|| [HighPass::new(cutoff, rate); 2]),
            threshold: level(db_to_gain(threshold_db) * DETECTOR_SCALE),
            slope: ratio - 1.0,
            attack: time(attack_s),
            release: time(release_s),
            wet: input_gain * 10f32.powf(WET_MAKEUP_EXP10) * wet * output_gain,
            dry: (1.0 - wet) * output_gain,
            state: 0.0,
            feedback: 0.0,
        }
    }

    fn reset(&mut self) {
        if let Some(filters) = &mut self.high_pass {
            for filter in filters {
                filter.s1 = 0.0;
                filter.s2 = 0.0;
            }
        }
        self.state = 0.0;
        self.feedback = 0.0;
    }

    fn gain(&mut self, frame: [f32; 2]) -> f32 {
        let x = frame.map(|s| s * self.input_gain);
        let detected = match &mut self.high_pass {
            Some(filters) => {
                let l = filters[0].process(f64::from(x[0])) as f32;
                let r = filters[1].process(f64::from(x[1])) as f32;
                l.abs().max(r.abs())
            }
            None => x[0].abs().max(x[1].abs()),
        };
        let over = (level(self.feedback.min(1.0)) - self.threshold) * self.slope;
        let target = if over < 0.0 { 0.0 } else { over.min(1.0) };
        let coef = if target > self.state {
            self.attack
        } else {
            self.release
        };
        self.state += (target - self.state) * coef;
        let gain = (self.state * -32.0).clamp(-32.0, 0.0).exp2();
        self.feedback = detected * DETECTOR_SCALE * gain;
        self.wet * gain + self.dry
    }
}

#[derive(Debug, Clone)]
struct Delay {
    frames: Box<[[f32; 2]]>,
    pos: usize,
}

impl Delay {
    fn new(len: usize) -> Self {
        Self {
            frames: vec![[0.0; 2]; len.max(1)].into_boxed_slice(),
            pos: 0,
        }
    }

    fn process(&mut self, frame: [f32; 2]) -> [f32; 2] {
        if self.frames.len() == 1 {
            return frame;
        }
        let out = self.frames[self.pos];
        self.frames[self.pos] = frame;
        self.pos = (self.pos + 1) % self.frames.len();
        out
    }

    fn reset(&mut self) {
        self.frames.fill([0.0; 2]);
    }
}

/// A gentle compressor for the master bus, ahead of the limiter: no delay,
/// level unchanged while it does not work.
#[derive(Debug, Clone)]
pub struct BusCompressor(Compressor);

const BUS_COMPRESSOR: CompressorSettings = CompressorSettings {
    enabled: true,
    input_gain_db: 0.0,
    // Takes back the compressor's built-in make-up gain.
    output_gain_db: -20.0 * WET_MAKEUP_EXP10,
    threshold_db: BUS_THRESHOLD_DB,
    dry_wet: 100.0,
    attack_s: 0.01,
    release_s: 0.3,
    ratio: 2.0,
    hp_cutoff: 0.0,
};
const BUS_THRESHOLD_DB: f32 = -6.0;

/// The master compressor's amount out of the box: -6 dB threshold, 2:1.
pub const BUS_DEFAULT_AMOUNT: f32 = 0.25;

/// The bus compressor's threshold and ratio for `amount` from 0 (light:
/// -2 dB, 1.5:1) to 1 (strong: -18 dB, 3.5:1).
fn bus_curve(amount: f32) -> (f32, f32) {
    let a = amount.clamp(0.0, 1.0);
    (BUS_THRESHOLD_DB + 4.0 - 16.0 * a, 1.5 + 2.0 * a)
}

/// How much a full-scale peak is turned down at `amount`, in dB.
fn bus_full_scale_reduction_db(amount: f32) -> f32 {
    let (threshold_db, ratio) = bus_curve(amount);
    -threshold_db * (1.0 - 1.0 / ratio)
}

/// The make-up gain at `amount`, in dB: half of what a full-scale peak
/// loses beyond the default amount. None at the default or lighter, so the
/// default sounds as it always did.
fn bus_makeup_db(amount: f32) -> f32 {
    let beyond =
        bus_full_scale_reduction_db(amount) - bus_full_scale_reduction_db(BUS_DEFAULT_AMOUNT);
    0.5 * beyond.max(0.0)
}

/// The bus compressor's settings for `amount` (see [`bus_curve`]), with
/// its make-up gain.
fn bus_settings(amount: f32) -> CompressorSettings {
    let (threshold_db, ratio) = bus_curve(amount);
    CompressorSettings {
        threshold_db,
        ratio,
        output_gain_db: BUS_COMPRESSOR.output_gain_db + bus_makeup_db(amount),
        ..BUS_COMPRESSOR
    }
}

impl BusCompressor {
    pub fn new(rate: f64) -> Self {
        Self(Compressor::new(&BUS_COMPRESSOR, rate as f32))
    }

    /// Changes how hard it works, keeping its envelope (no jump in level).
    /// Allocates nothing: safe in the audio callback.
    pub fn set_amount(&mut self, amount: f32, rate: f64) {
        let (state, feedback) = (self.0.state, self.0.feedback);
        self.0 = Compressor::new(&bus_settings(amount), rate as f32);
        self.0.state = state;
        self.0.feedback = feedback;
    }

    /// Back to rest: no gain reduction, nothing heard. Allocates nothing.
    pub fn reset(&mut self) {
        self.0.reset();
    }

    #[inline]
    pub fn tick(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let gain = self.0.gain(frame);
        frame.map(|s| s * gain)
    }

    /// How much it turns the sound down now, as a gain (1 = not at all).
    pub fn reduction(&self) -> f32 {
        (self.0.state * -32.0).clamp(-32.0, 0.0).exp2()
    }
}

#[derive(Debug, Clone)]
pub struct StemMaster {
    compressor: Option<Compressor>,
    limiter: TransparentLimiter,
    limiter_on: bool,
    delay: Delay,
}

impl StemMaster {
    pub fn new(settings: &StemMasterSettings, rate: f64) -> Self {
        let l = &settings.limiter;
        let limiter = TransparentLimiter::with(
            rate,
            LimiterSettings {
                lookahead: LIMITER_LOOKAHEAD,
                drive: 10f32.powf(-l.threshold_db.clamp(-40.0, 0.0) / 20.0),
                ceiling: 10f32.powf(l.ceiling_db.clamp(-40.0, -0.001) / 20.0),
                release_s: l.release_s.clamp(0.001, 1.0),
            },
        );
        let delay = Delay::new(limiter.latency());
        Self {
            compressor: settings
                .compressor
                .enabled
                .then(|| Compressor::new(&settings.compressor, rate as f32)),
            limiter,
            limiter_on: l.enabled,
            delay,
        }
    }

    pub fn latency(&self) -> usize {
        self.limiter.latency()
    }

    /// Forgets the sound it holds, keeping the settings. Allocates nothing.
    pub fn reset(&mut self) {
        if let Some(compressor) = &mut self.compressor {
            compressor.reset();
        }
        self.limiter.reset();
        self.delay.reset();
    }

    #[inline]
    pub fn tick(&mut self, frame: [f32; 2]) -> [f32; 2] {
        let gain = self.compressor.as_mut().map_or(1.0, |c| c.gain(frame));
        let x = frame.map(|s| s * gain);
        if self.limiter_on {
            self.limiter.tick(x)
        } else {
            self.delay.process(x)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_amount_is_the_built_in_bus_compressor() {
        let d = bus_settings(BUS_DEFAULT_AMOUNT);
        assert!((d.threshold_db - BUS_COMPRESSOR.threshold_db).abs() < 1e-6);
        assert!((d.ratio - BUS_COMPRESSOR.ratio).abs() < 1e-6);
        assert!((d.output_gain_db - BUS_COMPRESSOR.output_gain_db).abs() < 1e-6);
        assert!(
            bus_settings(1.0).threshold_db < d.threshold_db,
            "stronger goes lower"
        );
        assert!(bus_settings(0.0).ratio < d.ratio);
    }

    const RATE: f64 = 44_100.0;

    #[test]
    fn a_stronger_amount_makes_up_some_of_the_level_it_takes() {
        assert!(bus_makeup_db(BUS_DEFAULT_AMOUNT).abs() < 1e-6);
        assert!(bus_makeup_db(0.0).abs() < 1e-6, "lighter: no cut either");
        let strong = bus_makeup_db(1.0);
        assert!((4.7..5.1).contains(&strong), "half of the extra ({strong})");
        let mut last = 0.0;
        for i in 0..=20 {
            let m = bus_makeup_db(i as f32 / 20.0);
            assert!(m >= last - 1e-6, "never less for a stronger amount");
            last = m;
        }
        // Quiet music, under every threshold, comes out louder by the make-up.
        let mut c = BusCompressor::new(RATE);
        c.set_amount(1.0, RATE);
        let [out, _] = c.tick([0.01, 0.01]);
        let gain_db = 20.0 * (out / 0.01).log10();
        assert!((gain_db - strong).abs() < 0.05, "{gain_db} vs {strong}");
    }

    #[test]
    fn a_reset_bus_compressor_sounds_like_new() {
        let input: Vec<[f32; 2]> = (0..8_000)
            .map(|n| [(n as f32 * 0.02).sin(), 0.5 * (n as f32 * 0.05).cos()])
            .collect();
        let mut used = BusCompressor::new(RATE);
        for &f in &input {
            used.tick(f);
        }
        assert!(used.reduction() < 1.0, "it worked");
        used.reset();
        let mut fresh = BusCompressor::new(RATE);
        for &f in &input {
            assert_eq!(used.tick(f), fresh.tick(f));
        }
    }

    /// Probe: the bus compressor's reduction in dB for a sine at `db` dBFS.
    fn bus_reduction_db(db: f32) -> (f32, f32) {
        let mut c = BusCompressor::new(RATE);
        let amp = 10f32.powf(db / 20.0);
        let mut out_peak = 0.0f32;
        let n = (2.0 * RATE) as usize;
        for i in 0..n {
            let x = amp * (std::f32::consts::TAU * 1_000.0 * i as f32 / RATE as f32).sin();
            let [l, _] = c.tick([x, x]);
            if i > n / 2 {
                out_peak = out_peak.max(l.abs());
            }
        }
        (
            20.0 * c.reduction().log10(),
            20.0 * (out_peak / amp).log10(),
        )
    }

    #[test]
    fn the_bus_compressor_leaves_quiet_music_alone_and_tames_loud_music() {
        let (r, g) = bus_reduction_db(-20.0);
        assert!(
            r.abs() < 0.01 && g.abs() < 0.01,
            "quiet: untouched ({r}, {g})"
        );
        let (r, g) = bus_reduction_db(-6.0);
        assert!((-4.0..-2.5).contains(&r), "loud: about 3 dB less ({r})");
        assert!((g - r).abs() < 0.05, "what it reports is what it does");
        let (r, _) = bus_reduction_db(0.0);
        assert!((-7.0..-5.0).contains(&r), "about 2:1 ({r})");
    }

    fn sine_peak(master: &mut StemMaster, amplitude: f32, seconds: f32) -> f32 {
        let n = (seconds * RATE as f32) as usize;
        let mut peak = 0.0f32;
        for i in 0..n {
            let x = amplitude * (std::f32::consts::TAU * 1_000.0 * i as f32 / RATE as f32).sin();
            let [l, _] = master.tick([x, x]);
            if i > n / 2 {
                peak = peak.max(l.abs());
            }
        }
        peak
    }

    fn compressor_only(threshold_db: f32, ratio: f32, dry_wet: f32) -> StemMasterSettings {
        let mut s = StemMasterSettings::default();
        s.compressor = CompressorSettings {
            enabled: true,
            threshold_db,
            ratio,
            dry_wet,
            ..s.compressor
        };
        s
    }

    #[test]
    fn with_both_parts_off_the_signal_passes_late_by_the_look_ahead() {
        let mut m = StemMaster::new(&StemMasterSettings::default(), RATE);
        assert_eq!(m.latency(), 31);
        let out: Vec<f32> = (0..40)
            .map(|i| m.tick([if i == 0 { 0.5 } else { 0.0 }; 2])[0])
            .collect();
        assert_eq!(out.iter().position(|&v| v != 0.0), Some(31));
        assert!((out[31] - 0.5).abs() < 1e-6);
    }

    #[test]
    fn above_the_threshold_the_ratio_holds_the_level_down() {
        let mut s = compressor_only(-20.0, 3.0, 100.0);
        s.compressor.hp_cutoff = 0.0;
        let mut m = StemMaster::new(&s, RATE);
        let amplitude = 10f32.powf(-5.0 / 20.0);
        let mut last = 0.0;
        for i in 0..88_200 {
            let x = if (i / 22) % 2 == 0 {
                amplitude
            } else {
                -amplitude
            };
            last = m.tick([x, x])[0].abs();
        }
        let got = 20.0 * last.log10();
        let want = -25.0 + 20.0 / 3.0 + 20.0 * WET_MAKEUP_EXP10;
        assert!((got - want).abs() < 0.05, "{got} dB, want {want}");
    }

    #[test]
    fn below_the_threshold_only_the_fixed_gains_apply() {
        let mut m = StemMaster::new(&compressor_only(0.0, 3.0, 50.0), RATE);
        let peak = sine_peak(&mut m, 0.01, 1.0);
        let want = 0.01 * (0.5 * 10f32.powf(WET_MAKEUP_EXP10) + 0.5);
        assert!((peak - want).abs() < 1e-4, "{peak} vs {want}");
    }

    #[test]
    fn the_limiter_keeps_peaks_under_the_ceiling() {
        let mut s = StemMasterSettings::default();
        s.limiter.enabled = true;
        s.limiter.ceiling_db = -1.0;
        let mut m = StemMaster::new(&s, RATE);
        let peak = sine_peak(&mut m, 2.0, 1.0);
        assert!(peak <= 10f32.powf(-1.0 / 20.0) + 1e-3, "{peak}");
        assert!(peak > 0.8, "{peak}");
    }

    #[test]
    fn ratios_pick_the_next_step_up() {
        let pick = |r: f32| {
            let c = Compressor::new(
                &CompressorSettings {
                    ratio: r,
                    ..StemMasterSettings::default().compressor
                },
                RATE as f32,
            );
            c.slope + 1.0
        };
        assert!((pick(1.0) - 1.5).abs() < 1e-6);
        assert!((pick(2.5) - 3.0).abs() < 1e-6);
        assert!((pick(50.0) - 10.0).abs() < 1e-6);
    }
}

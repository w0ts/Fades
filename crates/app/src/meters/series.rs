//! What the meters read once a second, as pure rules over an injected
//! source: the sampler thread feeds it the real system, the tests a fake.

use super::ring::Ring;

/// Seconds of history each meter keeps.
pub const SAMPLES: usize = 120;

const MIB: f32 = (1u64 << 20) as f32;

/// The series the strip draws.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Series {
    /// The app's memory in MiB, as the system's limit counts it.
    pub memory: Ring<SAMPLES>,
    /// What the app may use at most, in MiB (`None` when not known).
    pub memory_limit: Option<f32>,
    /// The app's processor use, percent of all cores.
    pub cpu: Ring<SAMPLES>,
    /// The audio callback's load, percent of its period.
    pub audio: Ring<SAMPLES>,
    /// The share of each second the separator spent inside the model,
    /// percent. It is the share of each second inside the model's run, not
    /// the graphics processor's true utilisation: there is no public
    /// per-process figure for it.
    pub stems: Ring<SAMPLES>,
    /// The separator's last run was on a graphics processor: only then is
    /// there a "GPU" meter (on the processor, the CPU meter shows it).
    pub stems_gpu: bool,
    /// The share of real time one stem window uses, percent (0 to 100:
    /// the window's time over the audio it covers, capped).
    pub stem_load: Ring<SAMPLES>,
    /// How many times faster than real time the latest window ran (`None`:
    /// no window lately).
    pub stem_speed: Option<f32>,
}

/// The app's memory now, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MemoryReading {
    pub used: u64,
    /// What it may grow to (`None`: not known).
    pub limit: Option<u64>,
}

/// Where the numbers come from.
pub trait Source {
    /// The processor's threads.
    fn cores(&self) -> usize;
    /// The processor time this process has used, in ns (`None`: this
    /// platform does not tell).
    fn cpu_ns(&self) -> Option<u64>;
    fn memory(&self) -> Option<MemoryReading>;
    /// Total ns the separator has spent inside the model.
    fn stems_ns(&self) -> u64;
    /// Whether the separator's last run was on a graphics processor.
    fn stems_on_gpu(&self) -> bool;
    /// How many times faster than real time the separator made the stems
    /// of its latest window (`None`: no window lately).
    fn stem_speed(&self) -> Option<f32>;
    /// The audio callback's load in thousandths (`None`: no audio).
    fn audio_permille(&self) -> Option<u32>;
}

/// Percent of all cores that `cpu_ns` of processor time in `wall_ns` is.
pub fn cpu_percent(cpu_ns: u64, wall_ns: u64, cores: usize) -> f32 {
    if wall_ns == 0 || cores == 0 {
        return 0.0;
    }
    (cpu_ns as f64 * 100.0 / (wall_ns as f64 * cores as f64)).clamp(0.0, 100.0) as f32
}

/// Percent of `wall_ns` that `busy_ns` is (over 100 when several
/// separators run together: capped).
pub fn busy_percent(busy_ns: u64, wall_ns: u64) -> f32 {
    cpu_percent(busy_ns, wall_ns, 1)
}

/// Percent of real time a window uses when it runs `speed` times faster
/// than real time: 100 when it only just keeps up, capped there (a speed
/// that is not positive keeps up with nothing).
pub fn stem_load_percent(speed: f32) -> f32 {
    if speed > 0.0 {
        (100.0 / speed).clamp(0.0, 100.0)
    } else {
        100.0
    }
}

/// Reads a source once a second and pushes into the series.
pub struct Sampler<S: Source> {
    source: S,
    cpu_before: Option<u64>,
    stems_before: u64,
}

impl<S: Source> Sampler<S> {
    pub fn new(source: S) -> Self {
        let cpu_before = source.cpu_ns();
        let stems_before = source.stems_ns();
        Self {
            source,
            cpu_before,
            stems_before,
        }
    }

    /// One reading, `wall_ns` after the one before.
    pub fn tick(&mut self, wall_ns: u64, series: &mut Series) {
        if let Some(now) = self.source.cpu_ns() {
            if let Some(before) = self.cpu_before {
                let cores = self.source.cores();
                series
                    .cpu
                    .push(cpu_percent(now.saturating_sub(before), wall_ns, cores));
            }
            self.cpu_before = Some(now);
        }
        let stems = self.source.stems_ns();
        series.stems.push(busy_percent(
            stems.saturating_sub(self.stems_before),
            wall_ns,
        ));
        self.stems_before = stems;
        series.stems_gpu = self.source.stems_on_gpu();
        series.stem_speed = self.source.stem_speed();
        // Idle is 0, so the graph keeps moving along the bottom.
        series
            .stem_load
            .push(series.stem_speed.map_or(0.0, stem_load_percent));
        if let Some(memory) = self.source.memory() {
            series.memory.push(memory.used as f32 / MIB);
            series.memory_limit = memory.limit.map(|l| l as f32 / MIB);
        }
        if let Some(permille) = self.source.audio_permille() {
            series.audio.push(permille as f32 / 10.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct Fake {
        cpu: Cell<Option<u64>>,
        stems: Cell<u64>,
        gpu: bool,
        speed: Option<f32>,
        memory: Option<MemoryReading>,
        audio: Option<u32>,
    }

    impl Source for Fake {
        fn cores(&self) -> usize {
            4
        }
        fn cpu_ns(&self) -> Option<u64> {
            self.cpu.get()
        }
        fn memory(&self) -> Option<MemoryReading> {
            self.memory
        }
        fn stems_ns(&self) -> u64 {
            self.stems.get()
        }
        fn stems_on_gpu(&self) -> bool {
            self.gpu
        }
        fn stem_speed(&self) -> Option<f32> {
            self.speed
        }
        fn audio_permille(&self) -> Option<u32> {
            self.audio
        }
    }

    const SECOND: u64 = 1_000_000_000;

    fn fake() -> Fake {
        Fake {
            cpu: Cell::new(Some(0)),
            stems: Cell::new(0),
            gpu: true,
            speed: Some(4.0),
            memory: Some(MemoryReading {
                used: 512 << 20,
                limit: Some(2048 << 20),
            }),
            audio: Some(125),
        }
    }

    #[test]
    fn cpu_percent_is_a_share_of_all_cores() {
        // One core's worth of work on four cores.
        assert_eq!(cpu_percent(SECOND, SECOND, 4), 25.0);
        assert_eq!(cpu_percent(4 * SECOND, SECOND, 4), 100.0);
        assert_eq!(cpu_percent(0, SECOND, 4), 0.0);
    }

    #[test]
    fn cpu_percent_never_leaves_zero_to_a_hundred() {
        assert_eq!(cpu_percent(9 * SECOND, SECOND, 4), 100.0);
        assert_eq!(cpu_percent(SECOND, 0, 4), 0.0);
        assert_eq!(cpu_percent(SECOND, SECOND, 0), 0.0);
    }

    #[test]
    fn busy_percent_is_the_share_of_the_second() {
        assert_eq!(busy_percent(SECOND / 4, SECOND), 25.0);
        assert_eq!(busy_percent(3 * SECOND, SECOND), 100.0);
    }

    #[test]
    fn a_window_uses_the_inverse_of_its_speed_of_real_time() {
        assert_eq!(stem_load_percent(4.0), 25.0);
        assert_eq!(stem_load_percent(1.0), 100.0);
        assert_eq!(stem_load_percent(0.5), 100.0);
        assert_eq!(stem_load_percent(0.0), 100.0);
        assert_eq!(stem_load_percent(f32::INFINITY), 0.0);
    }

    #[test]
    fn a_tick_pushes_the_speed_and_its_load_and_zero_when_idle() {
        let mut sampler = Sampler::new(fake());
        let mut series = Series::default();
        sampler.tick(SECOND, &mut series);
        assert_eq!(series.stem_speed, Some(4.0));
        assert_eq!(series.stem_load.last(), Some(25.0));
        sampler.source.speed = None;
        sampler.tick(SECOND, &mut series);
        assert_eq!(series.stem_speed, None);
        assert_eq!(series.stem_load.len(), 2, "the graph keeps moving");
        assert_eq!(series.stem_load.last(), Some(0.0), "and rests at 0");
    }

    #[test]
    fn a_tick_pushes_the_deltas() {
        let mut sampler = Sampler::new(fake());
        let mut series = Series::default();
        sampler.source.cpu.set(Some(SECOND));
        sampler.source.stems.set(SECOND / 2);
        sampler.tick(SECOND, &mut series);
        assert_eq!(series.cpu.last(), Some(25.0));
        assert_eq!(series.stems.last(), Some(50.0));
        assert_eq!(series.audio.last(), Some(12.5));
        assert_eq!(series.memory.last(), Some(512.0));
        assert_eq!(series.memory_limit, Some(2048.0));
        // The next second uses the new baseline, not the first one.
        sampler.source.cpu.set(Some(SECOND));
        sampler.source.stems.set(SECOND / 2);
        sampler.tick(SECOND, &mut series);
        assert_eq!(series.cpu.last(), Some(0.0));
        assert_eq!(series.stems.last(), Some(0.0));
        assert_eq!(series.cpu.len(), 2);
    }

    #[test]
    fn what_the_platform_does_not_tell_stays_empty() {
        let mut source = fake();
        source.cpu.set(None);
        source.memory = None;
        source.audio = None;
        let mut sampler = Sampler::new(source);
        let mut series = Series::default();
        sampler.tick(SECOND, &mut series);
        assert!(series.cpu.is_empty());
        assert!(series.memory.is_empty());
        assert!(series.audio.is_empty());
        assert_eq!(series.memory_limit, None);
        // The stems counter works everywhere.
        assert_eq!(series.stems.len(), 1);
    }
}

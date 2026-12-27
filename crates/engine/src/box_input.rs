//! A box whose tracks come in as an ordinary audio input of the computer
//! (an FM-1), as the frames a box deck plays: opened beside the app's own
//! input, at the box's own rate (the deck follows its clock).
//!
//! The device's channels are the deck's four stems: one channel each when
//! there are up to four (in the middle), else a stereo pair each. The
//! frames have the layout every box's have: the stems on the first track of
//! each group, their sum as the box's main, all else silent.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::Instant;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, SampleFormat, StreamConfig};
use fades_dn2::audio::{GROUP_TRACKS, GROUPS, MAIN_LEFT, TRACK_LEFT};
use fades_dn2::ring::{CAPACITY, CHANNELS, FrameSource};

/// What the input's callback tells.
#[derive(Debug)]
struct Told {
    /// Frames that arrived.
    arrived: AtomicU64,
    /// Times frames arrived with no room for them.
    dropped: AtomicU64,
    /// The most frames one callback brought.
    burst: AtomicU32,
    /// The device is gone.
    lost: AtomicBool,
    /// What the channels are multiplied by, as bits.
    gain: AtomicU32,
}

impl Default for Told {
    fn default() -> Self {
        Self {
            arrived: AtomicU64::new(0),
            dropped: AtomicU64::new(0),
            burst: AtomicU32::new(0),
            lost: AtomicBool::new(false),
            gain: AtomicU32::new(1.0f32.to_bits()),
        }
    }
}

/// How slowly the arrival times are smoothed once settled: each delivery
/// counts this much.
const ARRIVAL_SMOOTHING: f64 = 0.005;
/// A delivery this far (s) from where it was expected starts afresh.
const ARRIVAL_JUMP_S: f64 = 0.05;
/// Deliveries off by more than this (s), so many in a row to the same side:
/// the box left sound out, and the smoothing starts afresh. A late callback
/// or two is no shift.
const ARRIVAL_SHIFT_S: f64 = 0.005;
const ARRIVAL_SHIFTED: i32 = 4;

/// When the frames of a box's ring arrive: the time of its frame 0,
/// smoothed over the deliveries. Written by the input's callback, read
/// anywhere without waiting.
#[derive(Debug)]
pub struct Arrivals {
    epoch: Instant,
    /// Seconds after `epoch`, as bits; not a number before any frame.
    zero: AtomicU64,
    rate: f64,
}

impl Arrivals {
    pub fn new(rate: f64) -> Self {
        Self {
            epoch: Instant::now(),
            zero: AtomicU64::new(f64::NAN.to_bits()),
            rate,
        }
    }

    /// The box's rate.
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// The ring's first `queued` frames had arrived at `at`; the `n`th word.
    /// How far (s) that was from what was expected.
    pub fn note(&self, queued: u64, at: Instant, n: u64) -> f64 {
        let now = at.saturating_duration_since(self.epoch).as_secs_f64();
        let zero = now - queued as f64 / self.rate;
        let old = f64::from_bits(self.zero.load(Relaxed));
        let share = (1.0 / n.max(1) as f64).max(ARRIVAL_SMOOTHING);
        let new = if (zero - old).abs() < ARRIVAL_JUMP_S {
            old + (zero - old) * share
        } else {
            zero
        };
        self.zero.store(new.to_bits(), Relaxed);
        zero - old
    }

    /// The ring frame that arrives at `at`, with its fraction; `None`
    /// before anything came.
    pub fn frame_at(&self, at: Instant) -> Option<f64> {
        let zero = f64::from_bits(self.zero.load(Relaxed));
        let now = at.saturating_duration_since(self.epoch).as_secs_f64();
        zero.is_finite().then_some((now - zero) * self.rate)
    }
}

/// An open input of a box.
pub struct BoxInput {
    _stream: cpal::Stream,
    told: Arc<Told>,
    arrivals: Arc<Arrivals>,
    frames: Option<BoxFrames>,
    rate: u32,
    channels: usize,
}

impl std::fmt::Debug for BoxInput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("BoxInput")
            .field("rate", &self.rate)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

/// Whether an input is the box's: its id holds the box's serial, or its
/// name the box's own (where the system's ids say nothing of the box).
fn is_input_of(id: Option<&str>, name: Option<&str>, serial: &str, label: &str) -> bool {
    let holds =
        |text: Option<&str>, part: &str| !part.is_empty() && text.is_some_and(|t| t.contains(part));
    holds(id, serial) || holds(name, label)
}

impl BoxInput {
    /// Opens the input of the box with this USB `serial` and product name
    /// (`label`). Not on the audio thread.
    pub fn open(serial: &str, label: &str) -> Result<Self, String> {
        let device = cpal::default_host()
            .input_devices()
            .map_err(|e| format!("cannot list the audio inputs: {e}"))?
            .find(|d| {
                let id = d.id().ok().map(|i| i.to_string());
                let description = d.description().ok();
                let name = description.as_ref().map(cpal::DeviceDescription::name);
                is_input_of(id.as_deref(), name, serial, label)
            })
            .ok_or_else(|| format!("no audio input of {label}"))?;
        let offered = device
            .default_input_config()
            .map_err(|e| format!("{label}: its format cannot be read: {e}"))?;
        if offered.sample_format() != SampleFormat::F32 {
            return Err(format!("{label}: samples of {}", offered.sample_format()));
        }
        let (rate, channels) = (offered.sample_rate(), usize::from(offered.channels()));
        let config = StreamConfig {
            channels: offered.channels(),
            sample_rate: rate,
            buffer_size: cpal::BufferSize::Default,
        };
        let told = Arc::new(Told::default());
        let arrivals = Arc::new(Arrivals::new(f64::from(rate)));
        let (mut writer, frames) = pipe(channels, Arc::clone(&told), Arc::clone(&arrivals));
        let lost = Arc::clone(&told);
        let stream = device
            .build_input_stream::<f32, _, _>(
                config,
                move |data, _| writer.write(data, Instant::now()),
                move |e| {
                    log::warn!("box input: {e}");
                    if e.kind() == ErrorKind::DeviceNotAvailable {
                        lost.lost.store(true, Relaxed);
                    }
                },
                None,
            )
            .map_err(|e| format!("cannot open {label}: {e}"))?;
        stream
            .play()
            .map_err(|e| format!("cannot start {label}: {e}"))?;
        Ok(Self {
            _stream: stream,
            told,
            arrivals,
            frames: Some(frames),
            rate,
            channels,
        })
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    pub fn channels(&self) -> usize {
        self.channels
    }

    /// Frames that arrived so far: a count that stands still is a device
    /// that stopped.
    pub fn arrived(&self) -> u64 {
        self.told.arrived.load(Relaxed)
    }

    /// When the ring's frames arrive, for a clock that drives the box.
    pub fn arrivals(&self) -> Arc<Arrivals> {
        Arc::clone(&self.arrivals)
    }

    /// The gain (linear) that takes back what the box lowered its channels
    /// by.
    pub fn set_gain(&self, gain: f32) {
        self.told.gain.store(gain.to_bits(), Relaxed);
    }

    /// The frames one delivery brings, once some came.
    pub fn burst(&self) -> Option<u32> {
        Some(self.told.burst.load(Relaxed)).filter(|b| *b > 0)
    }

    pub fn is_lost(&self) -> bool {
        self.told.lost.load(Relaxed)
    }

    /// The frames for a deck, once: another deck needs the input opened
    /// again.
    pub fn take_frames(&mut self) -> Option<BoxFrames> {
        self.frames.take()
    }
}

/// The callback's end: never waits; what finds no room is dropped.
struct Writer {
    samples: rtrb::Producer<f32>,
    channels: usize,
    told: Arc<Told>,
    arrivals: Arc<Arrivals>,
    /// Frames put in the ring, and the deliveries they came in.
    queued: u64,
    deliveries: u64,
    /// Deliveries in a row that came late (or early: below 0).
    shifted: i32,
}

impl Writer {
    fn write(&mut self, data: &[f32], at: Instant) {
        let frames = data.len() / self.channels;
        self.told.burst.fetch_max(frames as u32, Relaxed);
        self.told.arrived.fetch_add(frames as u64, Relaxed);
        let data = &data[..frames * self.channels];
        // All or nothing: a frame is never torn.
        let Ok(mut chunk) = self.samples.write_chunk(data.len()) else {
            self.told.dropped.fetch_add(1, Relaxed);
            return;
        };
        let (a, b) = chunk.as_mut_slices();
        let (first, second) = data.split_at(a.len());
        a.copy_from_slice(first);
        b.copy_from_slice(second);
        chunk.commit_all();
        self.queued += frames as u64;
        self.deliveries += 1;
        let off = self.arrivals.note(self.queued, at, self.deliveries);
        self.shifted = if off > ARRIVAL_SHIFT_S {
            self.shifted.max(0) + 1
        } else if off < -ARRIVAL_SHIFT_S {
            self.shifted.min(0) - 1
        } else {
            0
        };
        if self.shifted.abs() >= ARRIVAL_SHIFTED {
            (self.shifted, self.deliveries) = (0, 1);
            self.arrivals.note(self.queued, at, self.deliveries);
        }
    }
}

fn pipe(channels: usize, told: Arc<Told>, arrivals: Arc<Arrivals>) -> (Writer, BoxFrames) {
    let channels = channels.max(1);
    let (producer, consumer) = rtrb::RingBuffer::new(CAPACITY * channels);
    let writer = Writer {
        samples: producer,
        channels,
        told: Arc::clone(&told),
        arrivals,
        queued: 0,
        deliveries: 0,
        shifted: 0,
    };
    let frames = BoxFrames {
        samples: consumer,
        channels,
        position: 0,
        seen_dropped: 0,
        overruns: 0,
        told,
    };
    (writer, frames)
}

/// The deck's end of a box's input. Real-time safe.
#[derive(Debug)]
pub struct BoxFrames {
    samples: rtrb::Consumer<f32>,
    channels: usize,
    position: u64,
    seen_dropped: u64,
    overruns: u64,
    told: Arc<Told>,
}

/// Stem `g`'s left and right channel on a device of `channels`: one
/// channel for both sides with up to one per stem, else a pair. A stereo
/// device is its mix: one pair, on the first stem.
fn stem_channels(g: usize, channels: usize) -> (usize, usize) {
    if channels > 2 && channels <= GROUPS {
        (g, g)
    } else {
        (2 * g, 2 * g + 1)
    }
}

/// One device frame as a box's frame, `gain` times as loud.
fn lay_out(device: &[f32], gain: f32, out: &mut [f32]) {
    out.fill(0.0);
    // A sample that is not a number would silence the channel for good.
    let sample = |c: usize| {
        device
            .get(c)
            .copied()
            .filter(|x| x.is_finite())
            .map_or(0.0, |x| x * gain)
    };
    for g in 0..GROUPS {
        let (l, r) = stem_channels(g, device.len());
        let (l, r) = (sample(l), sample(r));
        let at = TRACK_LEFT + 2 * GROUP_TRACKS * g;
        out[at] = l;
        out[at + 1] = r;
        out[MAIN_LEFT] += l;
        out[MAIN_LEFT + 1] += r;
    }
}

impl BoxFrames {
    fn drop_frames(&mut self, frames: usize) -> u64 {
        let Ok(chunk) = self.samples.read_chunk(frames * self.channels) else {
            return 0;
        };
        chunk.commit_all();
        self.position += frames as u64;
        frames as u64
    }

    fn waiting(&self) -> usize {
        self.samples.slots() / self.channels
    }
}

impl FrameSource for BoxFrames {
    fn available(&self) -> u64 {
        self.waiting() as u64
    }

    fn position(&self) -> u64 {
        self.position
    }

    fn read_all(&mut self, out: &mut [f32], max: usize) -> usize {
        let frames = max.min(self.waiting()).min(out.len() / CHANNELS);
        let Ok(chunk) = self.samples.read_chunk(frames * self.channels) else {
            return 0;
        };
        let gain = f32::from_bits(self.told.gain.load(Relaxed));
        let (a, b) = chunk.as_slices();
        // The ring holds whole frames and is a whole number of them long:
        // neither part ends inside one.
        let device = a
            .chunks_exact(self.channels)
            .chain(b.chunks_exact(self.channels));
        for (from, to) in device.zip(out.as_chunks_mut::<CHANNELS>().0) {
            lay_out(from, gain, to);
        }
        chunk.commit_all();
        self.position += frames as u64;
        frames
    }

    /// After a drop everything waiting is older than what was lost: it all
    /// goes, so the sound goes on in one piece.
    fn skip(&mut self, frames: u64) -> u64 {
        let dropped = self.told.dropped.load(Relaxed);
        let waiting = self.waiting();
        if dropped != self.seen_dropped {
            self.seen_dropped = dropped;
            self.overruns += 1;
            return self.drop_frames(waiting);
        }
        self.drop_frames(usize::try_from(frames).unwrap_or(usize::MAX).min(waiting))
    }

    fn overruns(&self) -> u64 {
        self.overruns
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use fades_dn2::audio::{BUS_GROUP, BUS_MAIN, Engine};

    fn arrivals() -> Arc<Arrivals> {
        Arc::new(Arrivals::new(44_100.0))
    }

    #[test]
    fn a_frame_s_arrival_is_known_within_the_deliveries_jitter() {
        let a = Arrivals::new(44_100.0);
        assert_eq!(a.frame_at(a.epoch), None, "nothing came yet");
        for n in 1..=2_000u64 {
            let late = [0.0, 0.002, 0.001][(n % 3) as usize];
            let at = 1.0 + n as f64 * 512.0 / 44_100.0 + late;
            a.note(n * 512, a.epoch + Duration::from_secs_f64(at), n);
        }
        // 2 s in: 44,100 frames, less the deliveries' mean delay of 1 ms
        let f = a.frame_at(a.epoch + Duration::from_secs(2)).unwrap();
        assert!((f - (44_100.0 - 44.1)).abs() < 5.0, "{f}");
        // a gap: the frames after it are placed afresh
        a.note(10, a.epoch + Duration::from_secs(50), 2_001);
        let f = a.frame_at(a.epoch + Duration::from_secs(50)).unwrap();
        assert!((f - 10.0).abs() < 1e-3, "{f}");
    }

    #[test]
    fn what_the_box_lowered_is_given_back() {
        let told = Arc::new(Told::default());
        told.gain.store(4.0f32.to_bits(), Relaxed);
        let (mut w, mut r) = pipe(8, told, arrivals());
        w.write(&[0.1; 8], Instant::now());
        let mut out = [0.0; CHANNELS];
        assert_eq!(r.read_all(&mut out, 1), 1);
        assert!((out[TRACK_LEFT] - 0.4).abs() < 1e-6);
    }

    fn frame(device: &[f32]) -> [f32; CHANNELS] {
        let mut out = [9.0; CHANNELS];
        lay_out(device, 1.0, &mut out);
        out
    }

    #[test]
    fn four_channels_are_four_stems_in_the_middle_and_their_sum_the_main() {
        let out = frame(&[0.1, 0.2, 0.3, 0.4]);
        for (g, x) in [0.1, 0.2, 0.3, 0.4].into_iter().enumerate() {
            let at = TRACK_LEFT + 2 * GROUP_TRACKS * g;
            assert_eq!(out[at..at + 2], [x, x], "stem {g}");
        }
        assert!((out[0] - 1.0).abs() < 1e-6 && (out[1] - 1.0).abs() < 1e-6);
        let used = 2 + 2 * GROUPS;
        assert_eq!(out.iter().filter(|x| **x != 0.0).count(), used);
    }

    #[test]
    fn a_stereo_device_stays_stereo() {
        let out = frame(&[0.1, 0.2]);
        assert_eq!(out[TRACK_LEFT..TRACK_LEFT + 2], [0.1, 0.2]);
        assert_eq!(out[..2], [0.1, 0.2]);
        assert_eq!(out.iter().filter(|x| **x != 0.0).count(), 4);
    }

    #[test]
    fn eight_channels_are_four_stereo_stems() {
        let out = frame(&[0.1, 0.2, 0.0, 0.0, 0.0, 0.0, 0.3, f32::NAN]);
        assert_eq!(out[TRACK_LEFT..TRACK_LEFT + 2], [0.1, 0.2]);
        let last = TRACK_LEFT + 2 * GROUP_TRACKS * 3;
        assert_eq!(out[last..last + 2], [0.3, 0.0], "no number: silent");
        assert!((out[0] - 0.4).abs() < 1e-6 && (out[1] - 0.2).abs() < 1e-6);
    }

    #[test]
    fn the_input_is_found_by_serial_or_by_name() {
        let of = |id, name| is_input_of(id, name, "S9", "FM1-620C");
        assert!(of(Some("AppleUSBAudioEngine:x:S9:3"), None));
        assert!(of(None, Some("Line (FM1-620C In)")));
        assert!(!of(Some("other"), Some("FM1-1A2B In")));
        assert!(!is_input_of(Some("other"), Some("Mic"), "", ""));
    }

    #[test]
    fn frames_come_out_in_order_across_the_ring_s_end() {
        let (mut w, mut r) = pipe(4, Arc::default(), arrivals());
        let mut out = vec![0.0; 100 * CHANNELS];
        let mut next = 0;
        for n in 0..1000 {
            let block: Vec<f32> = (0..100)
                .flat_map(|k| [(n * 100 + k) as f32, 0.0, 0.0, 0.0])
                .collect();
            w.write(&block, Instant::now());
            assert_eq!(r.read_all(&mut out, 100), 100);
            for f in out.as_chunks::<CHANNELS>().0 {
                assert_eq!(f[TRACK_LEFT], next as f32);
                next += 1;
            }
        }
        assert_eq!((r.position(), r.overruns()), (100_000, 0));
    }

    /// An FM-1 on its own clock: 44,117.6 Hz, told as 44,100.
    const OWN_CLOCK: f64 = 44_117.6;

    /// A box 400 ppm fast: its arrivals stay within a millisecond, the whole
    /// time, and are never taken for a shift.
    #[test]
    fn a_box_on_its_own_clock_keeps_its_arrivals() {
        let times = arrivals();
        let (mut w, mut r) = pipe(8, Arc::default(), Arc::clone(&times));
        let block = [0.5; 512 * 8];
        for n in 1..20_000u64 {
            let at = times.epoch + Duration::from_secs_f64(n as f64 * 512.0 / OWN_CLOCK);
            w.write(&block, at);
            r.skip(u64::MAX);
            let off = times.frame_at(at).unwrap() - n as f64 * 512.0;
            assert!(off.abs() < 0.001 * times.rate(), "{off} frames at {n}");
        }
    }

    /// The same through a 48 kHz deck for a minute: no gap, and each
    /// stem keeps its left and its right.
    #[test]
    fn eight_channels_on_their_own_clock_play_as_stereo_stems() {
        let (mut w, mut r) = pipe(8, Arc::default(), arrivals());
        let mut e = Engine::with_in_rate(44_100.0, 48_000.0, 480, 480);
        e.set_pattern_volume(127.0);
        e.set_fill(fades_dn2::audio::Fill {
            burst: Some(442),
            ..Default::default()
        });
        let level = |c: usize| 0.05 * (c + 1) as f32;
        let frame: [f32; 8] = std::array::from_fn(level);
        let mut sent = 0u64;
        for n in 1..=6_000u32 {
            let due = (f64::from(n) * 0.01 * OWN_CLOCK) as u64;
            let block = frame.repeat((due - sent) as usize);
            sent = due;
            w.write(&block, Instant::now());
            e.render(&mut r, 480);
            if n < 100 {
                continue;
            }
            for g in 0..GROUPS {
                let bus = e.bus(BUS_GROUP + g, 480);
                for (side, x) in bus.iter().take(2).enumerate() {
                    let want = level(2 * g + side);
                    assert!((x - want).abs() < 0.001, "stem {g} side {side}: {x}");
                }
            }
        }
        let gaps = (e.stats.underruns, e.stats.backlogs, r.overruns());
        assert_eq!(gaps, (0, 0, 0));
    }

    /// A box that leaves 40 ms out is on time again within a few deliveries;
    /// one late delivery changes next to nothing.
    #[test]
    fn sound_left_out_moves_the_arrivals_at_once() {
        let times = arrivals();
        let rate = times.rate();
        let (mut w, mut r) = pipe(4, Arc::default(), Arc::clone(&times));
        let block = [0.5; 512 * 4];
        let mut deliver = |n: u64, late: f64| {
            let at = n as f64 * 512.0 / rate + late;
            w.write(&block, times.epoch + Duration::from_secs_f64(at));
            r.skip(u64::MAX);
            // against the frames that came
            let now = times.epoch + Duration::from_secs_f64(n as f64 * 512.0 / rate + 0.04);
            times.frame_at(now).unwrap() - (n as f64 * 512.0 + 0.04 * rate)
        };
        for n in 1..400 {
            deliver(n, 0.0);
        }
        assert!(deliver(400, 0.012).abs() < 0.0002 * rate, "one late");
        for n in 401..404 {
            deliver(n, 0.04);
        }
        let off = deliver(404, 0.04) + 0.04 * rate;
        assert!(off.abs() < 1.0, "{off} frames off");
    }

    #[test]
    fn after_a_drop_what_waited_goes() {
        let (mut w, mut r) = pipe(4, Arc::default(), arrivals());
        for _ in 0..CAPACITY / 512 + 3 {
            w.write(&[0.5; 512 * 4], Instant::now());
        }
        assert_eq!(r.available(), CAPACITY as u64);
        assert_eq!(r.skip(10), CAPACITY as u64, "all of it, not ten");
        assert_eq!((r.available(), r.overruns()), (0, 1));
        w.write(&[0.5; 512 * 4], Instant::now());
        assert_eq!(r.skip(10), 10, "as asked again");
    }

    /// A 44.1 kHz box on a 48 kHz output: the pitch stays, the stems are at
    /// the box's own level, and nothing runs dry.
    #[test]
    fn a_44_100_box_keeps_its_pitch_on_a_48_000_output() {
        let (mut w, mut r) = pipe(4, Arc::default(), arrivals());
        let mut e = Engine::with_in_rate(44_100.0, 48_000.0, 480, 480);
        e.set_pattern_volume(127.0);
        let (mut phase, mut rises, mut heard) = (0u64, 0, 0);
        let (mut last, mut peak, mut off) = (0.0f32, 0.0f32, 0.0f32);
        for _ in 0..600 {
            // 10 ms each way
            let block: Vec<f32> = (0..441)
                .flat_map(|_| {
                    let x = (phase as f64 / 44_100.0 * 441.0 * std::f64::consts::TAU).sin();
                    phase += 1;
                    [0.0, 0.5 * x as f32, 0.0, 0.0]
                })
                .collect();
            w.write(&block, Instant::now());
            e.render(&mut r, 480);
            if !e.is_running() {
                continue;
            }
            heard += 1;
            let (stem, main) = (e.bus(BUS_GROUP + 1, 480), e.bus(BUS_MAIN, 480));
            for (s, m) in stem.iter().zip(main).step_by(2) {
                rises += u32::from(last <= 0.0 && *s > 0.0);
                last = *s;
                peak = peak.max(s.abs());
                off = off.max((s - m).abs());
            }
        }
        assert_eq!(e.stats.underruns, 0);
        let hz = f64::from(rises) / (f64::from(heard) * 0.01);
        assert!((hz - 441.0).abs() < 2.0, "{hz} Hz");
        assert!((peak - 0.5).abs() < 0.01, "level {peak}");
        assert!(off < 1e-6, "main is the stems' sum");
    }

    /// A real FM-1, named by `FADES_FM1` ("FM1-XXXX"): 20 seconds through a
    /// 48 kHz deck's ring and resampler, paced by the clock.
    #[test]
    #[ignore = "needs an FM-1 on USB: FADES_FM1=FM1-XXXX"]
    fn a_real_fm1_streams_without_a_gap() {
        let label = std::env::var("FADES_FM1").expect("FADES_FM1 names the box");
        let mut input = BoxInput::open("", &label).expect("its input opens");
        let mut frames = input.take_frames().expect("once");
        let until = Instant::now() + Duration::from_secs(5);
        while input.burst().is_none() {
            assert!(Instant::now() < until, "nothing came");
            std::thread::sleep(Duration::from_millis(5));
        }
        let rate = f64::from(input.rate());
        let mut e = Engine::with_in_rate(rate, 48_000.0, 512, 512);
        e.set_pattern_volume(127.0);
        e.set_fill(fades_dn2::audio::Fill {
            burst: input.burst(),
            ..Default::default()
        });
        let start = Instant::now();
        let (blocks, mut silent, mut peaks) = (20 * 48_000 / 512, 0, [0.0f32; GROUPS]);
        for n in 0..blocks {
            let due = start + Duration::from_secs_f64(f64::from(n) * 512.0 / 48_000.0);
            std::thread::sleep(due.saturating_duration_since(Instant::now()));
            e.render(&mut frames, 512);
            silent += u32::from(e.played().is_none());
            for (g, peak) in peaks.iter_mut().enumerate() {
                let loudest = e
                    .bus(BUS_GROUP + g, 512)
                    .iter()
                    .fold(0.0f32, |a, x| a.max(x.abs()));
                *peak = peak.max(loudest);
            }
        }
        println!(
            "{} channels at {rate} Hz, burst {:?}, latency {:.1} ms, silent blocks {silent}, peaks {peaks:?}, {:?}",
            input.channels(),
            input.burst(),
            e.latency_frames() / 48.0,
            e.stats
        );
        assert_eq!(
            (e.stats.underruns, e.stats.backlogs, frames.overruns()),
            (0, 0, 0)
        );
    }
}

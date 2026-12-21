// SPDX-License-Identifier: GPL-3.0-or-later
//! The USB audio pipe of an Overbridge box (protocol 2 / 2.1): interface 1
//! alt 3 (EP 0x83 interrupt IN) and interface 2 alt 3 (EP 0x03 interrupt
//! OUT).
//!
//! The start sequence follows Overwitch's `usb_init_v2`,
//! `ow_engine_load_overbridge_name` and `prepare_v2` in `src/engine.c`
//! (<https://github.com/dagargo/overwitch>, commit
//! 2412fe69497d0ded49c1536dc434df18d21be65d); Overwitch is licensed under
//! the GNU General Public License, version 3 or (at your option) any later
//! version (GPL-3.0-or-later), and so is this file. Credit also in
//! `NOTICE`.
//!
//! Minus the parts macOS must not see (no kernel-driver detach there; on
//! Linux one is detached only if bound, which none is expected to be; no
//! `set_configuration`: configuration 1 is active and the MIDI server holds
//! the device): claim 1, alt 3; claim 2, alt 3; clear halt 0x83, 0x03;
//! vendor IN requests 1 (name, 32 B) and 2, then 100 ms (the next packet
//! sent at once can make boxes crash); then the IN and OUT transfers. OUT
//! always runs next to IN (silence, or the sink's private bytes).
//!
//! One thread polls both queues; each IN completion is resubmitted (with a
//! spare buffer) BEFORE its data is decoded, so the host controller's queue
//! is topped up first. The box is the clock master: while no IN transfer
//! is queued its blocks are dropped. The pipe's thread and the USB
//! library's event thread run under the time-constraint policy (`rt`). The
//! hot path does no allocation, no lock and no printing: decoded frames go
//! to the sink, counters are relaxed atomics.

use super::blocks::{
    BlockError, CounterTracker, FRAMES_PER_BLOCK, PRIVATE_LEN, SAMPLE_RATE, decode_in_block_for,
    out_is_safe_for, out_transfer_for, silence_transfer_for,
};
use super::devices::Device;
use super::find_box;
use super::owners::CLAIM_HINT;
use super::rt::{self, RT_NOT_TRIED, RT_OK, RtPolicy};
use super::transfer;
use crate::sys::raise_thread_priority;
use nusb::transfer::{Buffer, ControlIn, ControlType, In, Interrupt, Out, Recipient};
use nusb::{Endpoint, MaybeFuture};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::thread::{JoinHandle, Thread};
use std::time::{Duration, Instant};

pub const AUDIO_IN_INTERFACE: u8 = 1;
pub const AUDIO_OUT_INTERFACE: u8 = 2;
pub const AUDIO_ALT: u8 = 3;
pub const AUDIO_EP_IN: u8 = 0x83;
pub const AUDIO_EP_OUT: u8 = 0x03;
/// Overwitch: 6..24 blocks a transfer, default 24; its README: under 10 can hang a device.
pub const MIN_BLOCKS: usize = 10;
pub const MAX_BLOCKS: usize = 24;
/// Transfers in flight, IN: 12 x 3.5 ms = 42 ms queued at the host controller, so the queue survives a thread
/// stall of (12 - 1) x 3.5 = 38.5 ms, above the worst gap measured on 2026-12-17 (33.3 ms). IN latency does not grow
/// with this number (a transfer completes as soon as its 24 blocks are in); it costs 12 x 24 KiB of buffers.
/// Measured 2026-12-17 (20 s each): 2 in flight lost 228 blocks, 4 in flight lost 0 (max gap 9.7 ms).
pub const DEFAULT_IN_FLIGHT: usize = 12;
/// OUT carries silence today; when it carries audio, each queued OUT transfer adds 3.5 ms to the DN2's input.
pub const DEFAULT_OUT_IN_FLIGHT: usize = 4;
pub use super::transfer::MAX_IN_FLIGHT;
/// The ring's allowance for a late delivery beyond one transfer (a reader may size its fill target from it). The 33.3 ms
/// gap of 2026-12-17 was before the real-time threads; with them two 2-minute soaks on the DN2 passed with worst gaps
/// 4.4 and 4.0 ms (0 lost, 0 underruns), the second with 10 ms (ring 26 ms instead of 48 ms). --usb-jitter-ms raises it.
pub const DEFAULT_JITTER_MS: f64 = 10.0;
/// Consecutive failed IN transfers before the pipe gives up.
const MAX_ERRORS_IN_A_ROW: u32 = 50;

#[derive(Debug, Clone, Copy)]
pub struct AudioOptions {
    /// Blocks of 7 frames per transfer (10..=24).
    pub blocks_per_transfer: usize,
    /// IN transfers kept in flight (2..=32).
    pub in_flight: usize,
    /// OUT transfers kept in flight (1..=32).
    pub out_in_flight: usize,
    /// Also run interface 2 (silence to the DN2), as Overwitch always does.
    pub run_out: bool,
    /// Send vendor requests 1 and 2 before streaming, as Overwitch does.
    pub vendor_requests: bool,
    /// Put the pipe's thread and nusb's event thread under the time-constraint policy (else user-interactive `QoS`).
    pub realtime: bool,
    /// How late (ms beyond one transfer) a delivery may be without an output underrun: sizes the ring's fill
    /// target (= latency); a gap above transfer period + this counts as "late".
    pub jitter_ms: f64,
}

impl Default for AudioOptions {
    fn default() -> Self {
        AudioOptions {
            blocks_per_transfer: transfer::DEFAULT_BLOCKS,
            in_flight: DEFAULT_IN_FLIGHT,
            out_in_flight: DEFAULT_OUT_IN_FLIGHT,
            run_out: true,
            vendor_requests: true,
            realtime: true,
            jitter_ms: DEFAULT_JITTER_MS,
        }
    }
}

impl AudioOptions {
    /// The defaults with `blocks` per transfer (an allowed size), and as many IN transfers in flight as queue the
    /// same time as the default (`transfer::in_flight`).
    pub fn for_transfer(blocks: usize) -> Self {
        let blocks = transfer::allowed(blocks);
        AudioOptions {
            blocks_per_transfer: blocks,
            in_flight: transfer::in_flight(blocks),
            ..AudioOptions::default()
        }
    }

    pub fn checked(self) -> Result<AudioOptions, String> {
        if !(MIN_BLOCKS..=MAX_BLOCKS).contains(&self.blocks_per_transfer) {
            return Err(format!(
                "blocks per transfer must be {MIN_BLOCKS}..={MAX_BLOCKS} (small transfers can hang the DN2)"
            ));
        }
        if !(2..=MAX_IN_FLIGHT).contains(&self.in_flight) {
            return Err(format!(
                "IN transfers in flight must be 2..={MAX_IN_FLIGHT}"
            ));
        }
        if !(1..=MAX_IN_FLIGHT).contains(&self.out_in_flight) {
            return Err(format!(
                "OUT transfers in flight must be 1..={MAX_IN_FLIGHT}"
            ));
        }
        if !(0.0..=500.0).contains(&self.jitter_ms) {
            return Err("jitter must be 0..=500 ms".into());
        }
        Ok(self)
    }

    pub fn frames_per_transfer(&self) -> usize {
        self.blocks_per_transfer * FRAMES_PER_BLOCK
    }

    /// The time one transfer covers at 48 kHz.
    pub fn transfer_period(&self) -> Duration {
        Duration::from_secs_f64(self.frames_per_transfer() as f64 / SAMPLE_RATE)
    }

    /// The longest thread stall the queued IN transfers ride out: (in flight - 1) x period.
    pub fn queue_headroom(&self) -> Duration {
        self.transfer_period() * (self.in_flight as u32 - 1)
    }

    /// A gap between two IN deliveries above this underruns the ring: one period + the jitter allowance.
    pub fn late_after(&self) -> Duration {
        self.transfer_period() + Duration::from_secs_f64(self.jitter_ms / 1000.0)
    }

    pub fn jitter_frames(&self) -> u32 {
        (self.jitter_ms / 1000.0 * SAMPLE_RATE).round() as u32
    }

    pub fn rt_policy(&self) -> RtPolicy {
        RtPolicy::for_period(self.transfer_period())
    }
}

/// Counters, updated by the pipe's thread (relaxed atomics).
#[derive(Debug)]
pub struct AudioStats {
    pub in_transfers: AtomicU64,
    pub blocks: AtomicU64,
    pub lost_blocks: AtomicU64,
    pub counter_jumps: AtomicU64,
    pub bad_headers: AtomicU64,
    pub short_transfers: AtomicU64,
    pub in_errors: AtomicU64,
    /// IN deliveries later than `AudioOptions::late_after` after the previous one (would underrun the ring).
    pub late_transfers: AtomicU64,
    pub max_gap_us: AtomicU64,
    /// Max gap since the last `take_window_max_gap_us` (for per-window soak lines).
    pub window_max_gap_us: AtomicU64,
    /// Gaps above the IN queue's headroom: the queue may have run dry (lost blocks follow).
    pub over_headroom: AtomicU64,
    /// Longest time (us) the pipe thread spent on one IN completion: resubmit, decode, ring pushes.
    pub max_work_us: AtomicU64,
    pub out_transfers: AtomicU64,
    pub out_errors: AtomicU64,
    /// Pipes started on these stats (more than 1 = the stream was restarted).
    pub starts: AtomicU64,
    /// Time-constraint policy of the pipe's thread / nusb's event thread (`rt::RT_*` or the kernel's error).
    pub rt_pipe: AtomicI64,
    pub rt_event: AtomicI64,
    /// First / last IN delivery, microseconds since `epoch` + 1 (0 = none yet): the DN2's measured block rate.
    pub first_in_us: AtomicU64,
    pub last_in_us: AtomicU64,
    epoch: Instant,
}

impl Default for AudioStats {
    fn default() -> Self {
        AudioStats {
            in_transfers: AtomicU64::new(0),
            blocks: AtomicU64::new(0),
            lost_blocks: AtomicU64::new(0),
            counter_jumps: AtomicU64::new(0),
            bad_headers: AtomicU64::new(0),
            short_transfers: AtomicU64::new(0),
            in_errors: AtomicU64::new(0),
            late_transfers: AtomicU64::new(0),
            max_gap_us: AtomicU64::new(0),
            window_max_gap_us: AtomicU64::new(0),
            over_headroom: AtomicU64::new(0),
            max_work_us: AtomicU64::new(0),
            out_transfers: AtomicU64::new(0),
            out_errors: AtomicU64::new(0),
            starts: AtomicU64::new(0),
            rt_pipe: AtomicI64::new(RT_NOT_TRIED),
            rt_event: AtomicI64::new(RT_NOT_TRIED),
            first_in_us: AtomicU64::new(0),
            last_in_us: AtomicU64::new(0),
            epoch: Instant::now(),
        }
    }
}

impl AudioStats {
    pub fn line(&self) -> String {
        format!(
            "usb: start {}, {} transfers, {} blocks, lost {}, jumps {}, bad headers {}, short {}, late {} (max gap {:.1} ms, over queue headroom {}), in errors {}, out {} / errors {}, threads: pipe {} / event {}, max work {} us",
            self.starts.load(Relaxed),
            self.in_transfers.load(Relaxed),
            self.blocks.load(Relaxed),
            self.lost_blocks.load(Relaxed),
            self.counter_jumps.load(Relaxed),
            self.bad_headers.load(Relaxed),
            self.short_transfers.load(Relaxed),
            self.late_transfers.load(Relaxed),
            self.max_gap_us.load(Relaxed) as f64 / 1000.0,
            self.over_headroom.load(Relaxed),
            self.in_errors.load(Relaxed),
            self.out_transfers.load(Relaxed),
            self.out_errors.load(Relaxed),
            rt::describe(self.rt_pipe.load(Relaxed)),
            rt::describe(self.rt_event.load(Relaxed)),
            self.max_work_us.load(Relaxed),
        )
    }

    pub fn take_window_max_gap_us(&self) -> u64 {
        self.window_max_gap_us.swap(0, Relaxed)
    }

    /// Note one IN delivery at `now`; `gap` = time since the previous one on this pipe.
    fn note_delivery(&self, now: Instant, gap: Option<Duration>, opts: &AudioOptions) {
        let us = now.saturating_duration_since(self.epoch).as_micros() as u64 + 1;
        let _ = self.first_in_us.compare_exchange(0, us, Relaxed, Relaxed);
        self.last_in_us.store(us, Relaxed);
        if let Some(gap) = gap {
            let g = gap.as_micros() as u64;
            self.max_gap_us.fetch_max(g, Relaxed);
            self.window_max_gap_us.fetch_max(g, Relaxed);
            if gap > opts.late_after() {
                self.late_transfers.fetch_add(1, Relaxed);
            }
            if gap > opts.queue_headroom() {
                self.over_headroom.fetch_add(1, Relaxed);
            }
        }
    }

    /// Blocks per second between the first and the last IN delivery (the DN2's clock; 48,000 / 7 = 6,857.14
    /// nominal). None until two deliveries 1 s apart.
    pub fn block_rate(&self) -> Option<f64> {
        let (a, b) = (
            self.first_in_us.load(Relaxed),
            self.last_in_us.load(Relaxed),
        );
        let span = b.checked_sub(a)? as f64 / 1e6;
        let first =
            self.blocks.load(Relaxed) as f64 / self.in_transfers.load(Relaxed).max(1) as f64;
        (span >= 1.0).then(|| (self.blocks.load(Relaxed) as f64 - first) / span)
    }
}

/// Where decoded audio goes: `samples` = `frames` x the box's input channels (42 on the DN2), frame-interleaved, in
/// [-1, 1). Called on the pipe's thread: must not block.
pub trait BlockSink: Send + 'static {
    fn frames(&mut self, samples: &[f32], frames: usize);
    /// After the last block of one IN transfer, which completed at `at` (the stream stamps its ring with it).
    fn transfer_end(&mut self, _at: Instant) {}
    /// The IN counter says that blocks are missing before the ones that come next.
    fn lost(&mut self, _blocks: u64) {}
    /// Before the blocks of each OUT transfer. `dry`: how long the queue may have been empty before it.
    fn out_begin(&mut self, _dry: Duration) {}
    /// The stream is to stop. True = the DN2 must still hear something: it goes on for `LEAVE`.
    fn leaving(&mut self) -> bool {
        false
    }
    /// The private bytes of the next OUT block; returns the header's second byte (ff = no message starts in it).
    fn out_private(&mut self, _private: &mut [u8; PRIVATE_LEN]) -> u8 {
        0xff
    }
}

impl<F: FnMut(&[f32], usize) + Send + 'static> BlockSink for F {
    fn frames(&mut self, samples: &[f32], frames: usize) {
        self(samples, frames);
    }
}

/// Decodes the blocks of IN transfers, follows their counters, feeds the sink. No USB: unit-testable.
#[derive(Debug)]
pub struct InDecoder {
    dev: &'static Device,
    tracker: CounterTracker,
    scratch: Vec<f32>,
    bad_headers: u64,
    short: u64,
    published: [u64; 5],
}

/// The DN2's.
impl Default for InDecoder {
    fn default() -> Self {
        InDecoder::new(&super::devices::DIGITONE_II)
    }
}

impl InDecoder {
    /// For `dev` (version 2 or 2.1). Allocates its buffer here, never later.
    pub fn new(dev: &'static Device) -> Self {
        InDecoder {
            dev,
            tracker: CounterTracker::default(),
            scratch: vec![0.0; FRAMES_PER_BLOCK * dev.ins.len()],
            bad_headers: 0,
            short: 0,
            published: [0; 5],
        }
    }

    /// One completed IN transfer (whole blocks of the box's IN block length, 1,012 B on the DN2; a trailing partial
    /// block counts as short).
    pub fn transfer(&mut self, data: &[u8], sink: &mut impl BlockSink) {
        let blocks = data.chunks_exact(self.dev.in_block_len());
        let rest = blocks.remainder();
        for b in blocks {
            match decode_in_block_for(self.dev, b, &mut self.scratch) {
                Ok(counter) => {
                    let was = self.tracker.lost;
                    self.tracker.note(counter);
                    if self.tracker.lost > was {
                        sink.lost(self.tracker.lost - was);
                    }
                    sink.frames(&self.scratch[..], FRAMES_PER_BLOCK);
                }
                Err(BlockError::Header(_)) => self.bad_headers += 1,
                Err(BlockError::Short(_)) => self.short += 1,
            }
        }
        if !rest.is_empty() {
            self.short += 1;
        }
    }

    /// Add what this decoder counted since its last publish (the stats outlive one pipe: a restart adds on).
    fn publish(&mut self, s: &AudioStats) {
        let now = [
            self.tracker.blocks,
            self.tracker.lost,
            self.tracker.jumps,
            self.bad_headers,
            self.short,
        ];
        let slots = [
            &s.blocks,
            &s.lost_blocks,
            &s.counter_jumps,
            &s.bad_headers,
            &s.short_transfers,
        ];
        for ((slot, n), was) in slots.iter().zip(now).zip(self.published) {
            slot.fetch_add(n - was, Relaxed);
        }
        self.published = now;
    }
}

#[derive(Debug)]
pub struct AudioPipe {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    wake: Thread,
    stats: Arc<AudioStats>,
    failure: Arc<Mutex<Option<String>>>,
    name: String,
    opts: AudioOptions,
    dev: &'static Device,
}

/// Through a claimed interface: Windows has no other way to the control endpoint.
fn vendor_in(dev: &nusb::Interface, request: u8) -> Result<Vec<u8>, String> {
    let c = ControlIn {
        control_type: ControlType::Vendor,
        recipient: Recipient::Device,
        request,
        value: 0,
        index: 0,
        length: 32,
    };
    dev.control_in(c, Duration::from_secs(1))
        .wait()
        .map_err(|e| format!("vendor request {request}: {e}"))
}

fn claim(dev: &nusb::Device, n: u8) -> Result<nusb::Interface, String> {
    let i = super::claim(dev, n)
        .map_err(|e| format!("cannot claim USB interface {n}: {e} ({CLAIM_HINT})"))?;
    i.set_alt_setting(AUDIO_ALT)
        .wait()
        .map_err(|e| format!("interface {n} alt {AUDIO_ALT}: {e}"))?;
    Ok(i)
}

type Endpoints = (
    nusb::Interface,
    Option<nusb::Interface>,
    Endpoint<Interrupt, In>,
    Option<Endpoint<Interrupt, Out>>,
);

/// Claims interface 1 (and 2 when `run_out`) at alt 3 and clears their
/// endpoints' halts.
fn open_endpoints(dev: &nusb::Device, run_out: bool) -> Result<Endpoints, String> {
    let intf_in = claim(dev, AUDIO_IN_INTERFACE)?;
    log::info!("interface {AUDIO_IN_INTERFACE} claimed, alt {AUDIO_ALT}");
    let intf_out = if run_out {
        let i = claim(dev, AUDIO_OUT_INTERFACE)?;
        log::info!("interface {AUDIO_OUT_INTERFACE} claimed, alt {AUDIO_ALT}");
        Some(i)
    } else {
        log::info!("interface {AUDIO_OUT_INTERFACE} left alone (no OUT stream)");
        None
    };
    let mut ep_in = intf_in
        .endpoint::<Interrupt, In>(AUDIO_EP_IN)
        .map_err(|e| format!("endpoint {AUDIO_EP_IN:#04x}: {e}"))?;
    ep_in
        .clear_halt()
        .wait()
        .map_err(|e| format!("clear halt {AUDIO_EP_IN:#04x}: {e}"))?;
    let ep_out = match &intf_out {
        Some(o) => {
            let mut ep = o
                .endpoint::<Interrupt, Out>(AUDIO_EP_OUT)
                .map_err(|e| format!("endpoint {AUDIO_EP_OUT:#04x}: {e}"))?;
            ep.clear_halt()
                .wait()
                .map_err(|e| format!("clear halt {AUDIO_EP_OUT:#04x}: {e}"))?;
            Some(ep)
        }
        None => None,
    };
    Ok((intf_in, intf_out, ep_in, ep_out))
}

/// Vendor requests 1 (the box's name) and 2, then the pause the box needs
/// before the first transfer. The name, if the box gave it.
fn ask_name(intf: &nusb::Interface) -> Option<String> {
    let name = match vendor_in(intf, 1) {
        Ok(b) => {
            let end = b.iter().position(|c| *c == 0).unwrap_or(b.len());
            let name = String::from_utf8_lossy(&b[..end]).to_string();
            log::info!("vendor request 1 (name): \"{name}\"");
            Some(name)
        }
        Err(e) => {
            log::info!("{e} (not fatal)");
            None
        }
    };
    match vendor_in(intf, 2) {
        Ok(b) => log::info!("vendor request 2: {} B {:02x?}", b.len(), b),
        Err(e) => log::info!("{e} (not fatal)"),
    }
    std::thread::sleep(Duration::from_millis(100));
    name
}

/// The stream's shape, for the log.
fn describe(model: &Device, opts: &AudioOptions) -> String {
    let p = opts.rt_policy();
    format!(
        "streaming: {} blocks x {} B per IN transfer ({:.2} ms), {} IN in flight (queue rides out {:.1} ms), OUT {}, threads {}",
        opts.blocks_per_transfer,
        model.in_block_len(),
        opts.transfer_period().as_secs_f64() * 1000.0,
        opts.in_flight,
        opts.queue_headroom().as_secs_f64() * 1000.0,
        if opts.run_out {
            format!("silence, {} in flight", opts.out_in_flight)
        } else {
            "off".into()
        },
        if opts.realtime {
            format!(
                "time-constraint (period {:.2} ms, computation {:.2} ms, constraint {:.2} ms)",
                p.period_ns as f64 / 1e6,
                p.computation_ns as f64 / 1e6,
                p.constraint_ns as f64 / 1e6
            )
        } else {
            "user-interactive QoS".into()
        }
    )
}

impl AudioPipe {
    /// Claim the audio interfaces of the box `model` and start streaming into `sink`, for the box (version 2 or 2.1) with this USB serial (None = the first of its product id).
    /// Interfaces, alt setting, endpoints and start sequence are the same for both versions (Overwitch's
    /// `usb_init_v2`); the block lengths are the box's.
    pub fn start_box(
        model: &'static Device,
        serial: Option<&str>,
        opts: AudioOptions,
        stats: Arc<AudioStats>,
        sink: impl BlockSink,
    ) -> Result<AudioPipe, String> {
        if !model.supported() {
            return Err(format!(
                "the {} speaks Overbridge {}, which is not supported yet",
                model.name,
                model.version.label()
            ));
        }
        let opts = opts.checked()?;
        let info = find_box(model.pid, serial)?;
        let dev = super::open_box(&info)?;
        let (intf_in, intf_out, ep_in, ep_out) = open_endpoints(&dev, opts.run_out)?;
        let mut name = info.product_string().unwrap_or(model.name).to_string();
        if opts.vendor_requests {
            name = ask_name(&intf_in).unwrap_or(name);
        }
        let stop = Arc::new(AtomicBool::new(false));
        stats.starts.fetch_add(1, Relaxed);
        let failure = Arc::new(Mutex::new(None));
        let (t_stop, t_stats, t_fail) = (stop.clone(), stats.clone(), failure.clone());
        let thread = std::thread::Builder::new()
            .name("obusb-audio".into())
            .spawn(move || {
                let _dev = dev; // keep the device open as long as the stream runs
                let r = run(model, ep_in, ep_out, opts, sink, &t_stop, &t_stats);
                if let Err(e) = r {
                    *t_fail
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(e);
                }
                // back to alt 0 (the OS does it too on release): the DN2 stops streaming
                let _ = intf_in.set_alt_setting(0).wait();
                if let Some(o) = &intf_out {
                    let _ = o.set_alt_setting(0).wait();
                }
            })
            .map_err(|e| e.to_string())?;
        let wake = thread.thread().clone();
        log::info!("{}", describe(model, &opts));
        Ok(AudioPipe {
            stop,
            thread: Some(thread),
            wake,
            stats,
            failure,
            name,
            opts,
            dev: model,
        })
    }

    pub fn stats(&self) -> Arc<AudioStats> {
        self.stats.clone()
    }

    pub fn options(&self) -> AudioOptions {
        self.opts
    }

    /// The box this pipe streams.
    pub fn device(&self) -> &'static Device {
        self.dev
    }

    /// The Overbridge name (vendor request 1) or the USB product string.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_running(&self) -> bool {
        self.thread.as_ref().is_some_and(|t| !t.is_finished())
    }

    pub fn failure(&self) -> Option<String> {
        self.failure
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Stop streaming and release interfaces 1 and 2. Safe to call twice.
    pub fn stop(&mut self) {
        self.stop.store(true, Relaxed);
        self.wake.unpark();
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for AudioPipe {
    fn drop(&mut self) {
        self.stop();
    }
}

/// One OUT transfer with the sink's private bytes. Checked before it goes out: should it hold any sound or a wrong header, it is replaced by
/// plain silence and counted as an error.
fn fill_out(
    dev: &Device,
    b: &mut [u8],
    blocks: usize,
    counter: &mut u16,
    sink: &mut impl BlockSink,
    stats: &AudioStats,
) {
    let mut again = *counter;
    out_transfer_for(dev, b, blocks, counter, |p| sink.out_private(p));
    if !out_is_safe_for(dev, b) {
        stats.out_errors.fetch_add(1, Relaxed);
        b.fill(0);
        silence_transfer_for(dev, b, blocks, &mut again);
    }
}

/// Two messages, the OUT queue and the DN2's own buffer take about 25 ms.
const LEAVE: Duration = Duration::from_millis(60);

/// The pipe thread's waker, after raising the thread: under the
/// time-constraint policy (else the user-interactive class).
fn thread_waker(
    opts: &AudioOptions,
    stats: &AudioStats,
    event_rt: &Arc<AtomicI64>,
) -> std::task::Waker {
    if opts.realtime {
        let r = rt::set_current_thread(&opts.rt_policy());
        stats.rt_pipe.store(r, Relaxed);
        if r != RT_OK && !raise_thread_priority() {
            log::warn!("USB audio thread: neither real-time nor user-interactive");
        }
        rt::rt_thread_waker(opts.rt_policy(), Arc::clone(event_rt))
    } else {
        if !raise_thread_priority() {
            log::warn!("USB audio thread: not user-interactive");
        }
        super::wait::thread_waker()
    }
}

/// The first OUT transfers, filled by the sink.
fn prime_out(
    dev: &Device,
    q: &mut Endpoint<Interrupt, Out>,
    opts: &AudioOptions,
    out_counter: &mut u16,
    sink: &mut impl BlockSink,
    stats: &AudioStats,
) {
    let out_len = opts.blocks_per_transfer * dev.out_block_len();
    for _ in 0..opts.out_in_flight {
        let mut b = q.allocate(out_len);
        b.extend_fill(out_len, 0);
        sink.out_begin(Duration::ZERO);
        fill_out(
            dev,
            &mut b,
            opts.blocks_per_transfer,
            out_counter,
            sink,
            stats,
        );
        q.submit(b);
    }
}

/// Cancels what is queued and waits (at most 500 ms) until it came back.
fn drain(
    qin: &mut Endpoint<Interrupt, In>,
    mut qout: Option<&mut Endpoint<Interrupt, Out>>,
    cx: &mut Context<'_>,
) {
    qin.cancel_all();
    if let Some(q) = qout.as_mut() {
        q.cancel_all();
    }
    let end = Instant::now() + Duration::from_millis(500);
    while (qin.pending() > 0 || qout.as_ref().is_some_and(|q| q.pending() > 0))
        && Instant::now() < end
    {
        let a = qin.pending() > 0 && qin.poll_next_complete(cx).is_ready();
        let b = qout
            .as_mut()
            .is_some_and(|q| q.pending() > 0 && q.poll_next_complete(cx).is_ready());
        if !a && !b {
            std::thread::park_timeout(Duration::from_millis(5));
        }
    }
}

fn run(
    dev: &'static Device,
    mut qin: Endpoint<Interrupt, In>,
    mut qout: Option<Endpoint<Interrupt, Out>>,
    opts: AudioOptions,
    mut sink: impl BlockSink,
    stop: &AtomicBool,
    stats: &AudioStats,
) -> Result<(), String> {
    let event_rt = Arc::new(AtomicI64::new(RT_NOT_TRIED));
    let waker = thread_waker(&opts, stats, &event_rt);
    let mut cx = Context::from_waker(&waker);
    let in_len = opts.blocks_per_transfer * dev.in_block_len();
    let out_len = opts.blocks_per_transfer * dev.out_block_len();
    for _ in 0..opts.in_flight {
        qin.submit(qin.allocate(in_len));
    }
    // the one spare: a completion is replaced by it at once, then decoded, then becomes the spare
    let mut spare = Some(qin.allocate(in_len));
    let mut out_counter = 0u16;
    if let Some(q) = qout.as_mut() {
        prime_out(dev, q, &opts, &mut out_counter, &mut sink, stats);
    }
    let mut last_out = Instant::now();
    // every queued transfer has gone out by then
    let queued = opts.transfer_period() * opts.out_in_flight as u32;
    let mut dec = InDecoder::new(dev);
    let mut last_in: Option<Instant> = None;
    let mut errors_in_a_row = 0u32;
    let mut result = Ok(());
    let mut until = None;
    loop {
        if stop.load(Relaxed) {
            if until.is_none() && (qout.is_none() || !sink.leaving()) {
                break;
            }
            if Instant::now() >= *until.get_or_insert_with(|| Instant::now() + LEAVE) {
                break;
            }
        }
        let mut progressed = false;
        if let Poll::Ready(c) = qin.poll_next_complete(&mut cx) {
            progressed = true;
            let now = Instant::now();
            // top the queue up before anything else
            qin.submit(spare.take().unwrap_or_else(|| Buffer::new(in_len)));
            match c.status {
                Ok(()) => {
                    errors_in_a_row = 0;
                    stats.in_transfers.fetch_add(1, Relaxed);
                    stats.note_delivery(now, last_in.map(|p| now - p), &opts);
                    last_in = Some(now);
                    dec.transfer(&c.buffer, &mut sink);
                    sink.transfer_end(now);
                    dec.publish(stats);
                    stats
                        .max_work_us
                        .fetch_max(now.elapsed().as_micros() as u64, Relaxed);
                }
                Err(e) => {
                    stats.in_errors.fetch_add(1, Relaxed);
                    errors_in_a_row += 1;
                    if errors_in_a_row >= MAX_ERRORS_IN_A_ROW {
                        result = Err(format!(
                            "{errors_in_a_row} IN transfers failed in a row, last: {e}"
                        ));
                        break;
                    }
                }
            }
            let mut done = c.buffer;
            done.clear();
            done.set_requested_len(in_len);
            spare = Some(done);
            stats.rt_event.store(event_rt.load(Relaxed), Relaxed);
        }
        if let Some(q) = qout.as_mut()
            && let Poll::Ready(c) = q.poll_next_complete(&mut cx)
        {
            progressed = true;
            if c.status.is_ok() {
                stats.out_transfers.fetch_add(1, Relaxed);
            } else {
                stats.out_errors.fetch_add(1, Relaxed);
            }
            let mut b = c.buffer;
            b.clear();
            b.extend_fill(out_len, 0);
            let now = Instant::now();
            sink.out_begin((now - last_out).saturating_sub(queued));
            last_out = now;
            fill_out(
                dev,
                &mut b,
                opts.blocks_per_transfer,
                &mut out_counter,
                &mut sink,
                stats,
            );
            q.submit(b);
        }
        if !progressed {
            std::thread::park_timeout(Duration::from_millis(2));
        }
    }
    drain(&mut qin, qout.as_mut(), &mut cx);
    result
}

#[cfg(test)]
mod tests {
    use super::super::blocks::{IN_BLOCK_LEN, IN_CHANNELS, IN_HEADER, PRIVATE_LEN};
    use super::*;

    fn block(counter: u16, value: u8) -> Vec<u8> {
        let mut b = IN_HEADER.to_be_bytes().to_vec();
        b.extend_from_slice(&counter.to_be_bytes());
        b.extend(std::iter::repeat_n(0, PRIVATE_LEN));
        b.resize(IN_BLOCK_LEN, value);
        b
    }

    #[test]
    fn options_are_bounded() {
        assert!(AudioOptions::default().checked().is_ok());
        assert!(
            AudioOptions {
                blocks_per_transfer: 6,
                ..Default::default()
            }
            .checked()
            .is_err()
        );
        assert!(
            AudioOptions {
                in_flight: 1,
                ..Default::default()
            }
            .checked()
            .is_err()
        );
        assert!(
            AudioOptions {
                in_flight: 33,
                ..Default::default()
            }
            .checked()
            .is_err()
        );
        assert!(
            AudioOptions {
                in_flight: 6,
                ..Default::default()
            }
            .checked()
            .is_ok()
        );
        assert!(
            AudioOptions {
                out_in_flight: 0,
                ..Default::default()
            }
            .checked()
            .is_err()
        );
        assert!(
            AudioOptions {
                jitter_ms: -1.0,
                ..Default::default()
            }
            .checked()
            .is_err()
        );
        let o = AudioOptions::default();
        assert_eq!(o.frames_per_transfer(), 168);
        assert!((o.transfer_period().as_secs_f64() - 0.0035).abs() < 1e-9);
    }

    #[test]
    fn every_transfer_choice_is_a_valid_stream_with_the_same_queue() {
        let d = AudioOptions::default();
        assert_eq!(
            AudioOptions::for_transfer(transfer::DEFAULT_BLOCKS).in_flight,
            d.in_flight,
            "the default size keeps today's queue"
        );
        for blocks in transfer::CHOICES {
            let o = AudioOptions::for_transfer(blocks).checked().unwrap();
            assert_eq!(o.blocks_per_transfer, blocks);
            assert!(
                o.queue_headroom() >= Duration::from_micros(33_300),
                "{blocks}"
            );
            assert_eq!(o.jitter_ms, d.jitter_ms);
        }
        assert_eq!(
            AudioOptions::for_transfer(3).blocks_per_transfer,
            MIN_BLOCKS
        );
    }

    /// The USB queue rides out the worst stall measured before the real-time threads (33.3 ms, 2026-12-17); the ring
    /// allowance covers the worst gap measured with them (4.4 ms in two 2-minute soaks) with margin.
    #[test]
    fn defaults_cover_the_measured_worst_gap() {
        let o = AudioOptions::default();
        let worst = Duration::from_micros(33_300);
        assert!(
            o.queue_headroom() >= worst,
            "queue headroom {:?}",
            o.queue_headroom()
        );
        let worst_rt = Duration::from_micros(4_400);
        assert!(
            o.late_after() >= worst_rt * 2,
            "ring allowance {:?}",
            o.late_after()
        );
        assert_eq!(o.jitter_frames(), 480);
        // the old default (2 in flight) did not: 3.5 ms of headroom
        assert!(AudioOptions { in_flight: 2, ..o }.queue_headroom() < worst);
        let p = o.rt_policy();
        assert_eq!(
            (p.period_ns, p.computation_ns, p.constraint_ns),
            (3_500_000, 500_000, 1_750_000)
        );
    }

    #[test]
    fn deliveries_count_gaps_and_rate() {
        let o = AudioOptions {
            jitter_ms: 10.0,
            ..Default::default()
        }; // late after 13.5 ms; headroom 38.5 ms
        let s = AudioStats::default();
        let t0 = s.epoch + Duration::from_millis(5);
        s.note_delivery(t0, None, &o);
        s.in_transfers.store(1, Relaxed);
        s.blocks.store(24, Relaxed);
        assert_eq!(s.block_rate(), None);
        let ms = Duration::from_millis;
        s.note_delivery(t0 + ms(4), Some(ms(4)), &o);
        s.note_delivery(t0 + ms(18), Some(ms(14)), &o); // late
        s.note_delivery(t0 + ms(58), Some(ms(40)), &o); // late and over the queue's headroom
        assert_eq!(s.late_transfers.load(Relaxed), 2);
        assert_eq!(s.over_headroom.load(Relaxed), 1);
        assert_eq!(s.max_gap_us.load(Relaxed), 40_000);
        assert_eq!(s.take_window_max_gap_us(), 40_000);
        assert_eq!(s.take_window_max_gap_us(), 0);
        // 2 s of deliveries carrying exactly 48 kHz: 1 + 2 x 6857.14 / 24 transfers
        s.note_delivery(t0 + Duration::from_secs(2), Some(ms(3)), &o);
        s.in_transfers.store(572, Relaxed);
        s.blocks.store(24 + 13_714, Relaxed); // the first transfer + 2 s x 6,857.14
        let r = s.block_rate().unwrap();
        assert!((r - SAMPLE_RATE / 7.0).abs() < 2.0, "rate {r}");
    }

    #[test]
    fn decoder_feeds_every_block_and_counts_losses() {
        #[derive(Default)]
        struct Count(usize, Vec<(usize, u64)>);
        impl BlockSink for Count {
            fn frames(&mut self, s: &[f32], n: usize) {
                assert_eq!(s.len(), n * IN_CHANNELS);
                self.0 += n;
            }
            fn lost(&mut self, blocks: u64) {
                self.1.push((self.0, blocks));
            }
        }
        let mut t1 = block(0, 0);
        t1.extend(block(7, 0));
        let mut t2 = block(28, 0); // 14 and 21 lost
        t2.extend(block(35, 0));
        let mut bad = block(42, 0);
        bad[1] = 0x01;
        t2.extend(bad);
        t2.extend_from_slice(&[0u8; 100]); // a partial block
        let mut dec = InDecoder::default();
        let mut sink = Count::default();
        dec.transfer(&t1, &mut sink);
        dec.transfer(&t2, &mut sink);
        assert_eq!(sink.0, 4 * FRAMES_PER_BLOCK);
        assert_eq!(
            sink.1,
            [(2 * FRAMES_PER_BLOCK, 2)],
            "told before the next block"
        );
        let s = AudioStats::default();
        dec.publish(&s);
        assert_eq!(
            (
                s.blocks.load(Relaxed),
                s.lost_blocks.load(Relaxed),
                s.bad_headers.load(Relaxed),
                s.short_transfers.load(Relaxed)
            ),
            (4, 2, 1, 1)
        );
        assert!(s.line().contains("lost 2"));
    }

    #[test]
    fn a_version_2_box_is_decoded_with_its_own_width() {
        use super::super::devices::{Device, SYNTAKT, TONVERK, Version};
        static S: Device = SYNTAKT;
        struct Count(usize, u64);
        impl BlockSink for Count {
            fn frames(&mut self, s: &[f32], n: usize) {
                assert_eq!(s.len(), n * 20);
                assert!(s.iter().all(|v| {
                    (f64::from(*v) - f64::from(0x0101_0101) / 2_147_483_648.0).abs() < 1e-7
                }));
                self.0 += n;
            }
            fn lost(&mut self, b: u64) {
                self.1 += b;
            }
        }
        let blk = |counter: u16| {
            let mut b = vec![0x12, 0x34]; // version 2: the header is not checked
            b.extend_from_slice(&counter.to_be_bytes());
            b.resize(S.in_block_len(), 0x01);
            b
        };
        let mut t = blk(0);
        t.extend(blk(14)); // 7 lost
        let mut dec = InDecoder::new(&S);
        let mut c = Count(0, 0);
        dec.transfer(&t, &mut c);
        assert_eq!((c.0, c.1), (14, 1));
        assert_eq!(S.version, Version::V2);
        let e = AudioPipe::start_box(
            &TONVERK,
            None,
            AudioOptions::default(),
            Arc::new(AudioStats::default()),
            |_: &[f32], _: usize| {},
        );
        assert!(
            e.is_err_and(|e| e.contains("not supported")),
            "version 3 is refused before USB is touched"
        );
    }
}

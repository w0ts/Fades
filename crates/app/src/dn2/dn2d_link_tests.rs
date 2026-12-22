//! The dn2d adapters against a fake DN2 (`dn2d::fake`): no USB at all.
//! Each test runs its own dn2d in a directory of its own.

use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use dn2d::backend::{Backend, Deliver};
use dn2d::fake::{FakeBackend, fake_sample};
use dn2d::firmware::Firmware;

use super::*;

static N: AtomicUsize = AtomicUsize::new(0);

/// A fresh directory for one dn2d (removed on drop). `FADES_DN2D_TEST_DIR`
/// moves them out of the system's temporary folder.
struct Dir(PathBuf);

impl Dir {
    fn new(tag: &str) -> Self {
        let base =
            std::env::var_os("FADES_DN2D_TEST_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let dir = base.join(format!("fd-{tag}-{}-{n}", std::process::id()));
        drop(std::fs::remove_dir_all(&dir));
        std::fs::create_dir_all(&dir).expect("a test directory");
        Self(dir)
    }

    fn config(&self) -> Config {
        let mut cfg = Config::in_dir(self.0.clone());
        cfg.idle_exit = None;
        cfg.retry = Duration::from_millis(100);
        cfg.audio_linger = Duration::from_millis(100);
        cfg.sync = dn2d::follow::Allow::Song;
        cfg
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        drop(std::fs::remove_dir_all(&self.0));
    }
}

fn wait_for(limit: Duration, mut ok: impl FnMut() -> bool) -> bool {
    let end = Instant::now() + limit;
    while Instant::now() < end {
        if ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    ok()
}

fn fake_link(dir: &Dir) -> Dn2dLink {
    Dn2dLink::launch(dir.config(), |cfg| {
        embedded::start_with(cfg, Box::new(FakeBackend::new().0))
    })
    .expect("Fades' dn2d on a fake DN2")
}

fn ring_of(link: &mut Dn2dLink) -> Ring {
    let mut ring = None;
    assert!(
        wait_for(Duration::from_secs(5), || {
            ring = link.ring().expect("the ring maps");
            ring.is_some()
        }),
        "the fake's sound streams"
    );
    ring.expect("a ring")
}

#[test]
fn the_box_s_frames_arrive_bit_for_bit() {
    let dir = Dir::new("frames");
    let mut link = fake_link(&dir);
    assert_eq!(link.device().as_deref(), Some(dn2d::fake::FAKE_NAME));
    let ring = ring_of(&mut link);
    assert_eq!(ring.burst, dn2d::fake::FAKE_TRANSFER as u32);
    let mut frames = link.frames().expect("a reader");
    let mut out = vec![0.0f32; 4096 * CHANNELS];
    let mut got = 0;
    let end = Instant::now() + Duration::from_secs(5);
    while got < 2_000 && Instant::now() < end {
        let n = frames.read_all(&mut out, 4096);
        let first = frames.position() - n as u64;
        for k in 0..n {
            for ch in 0..CHANNELS {
                let want = fake_sample(ch, first + k as u64);
                assert_eq!(
                    out[k * CHANNELS + ch].to_bits(),
                    want.to_bits(),
                    "frame {}, channel {ch}",
                    first + k as u64
                );
            }
        }
        got += n;
        if n == 0 {
            std::thread::sleep(Duration::from_millis(2));
        }
    }
    assert!(got >= 2_000, "{got} frames");
    assert!(link.failure().is_none());
}

/// The fake DN2, delivering bursts of 128 frames as the maker's driver
/// does.
struct EngineBlocks(FakeBackend);

impl Backend for EngineBlocks {
    fn kind(&self) -> &'static str {
        self.0.kind()
    }
    fn firmware(&self) -> Box<dyn Firmware> {
        self.0.firmware()
    }
    fn open(&mut self, deliver: Deliver) -> Result<Option<String>, String> {
        self.0.open(deliver)
    }
    fn send(&mut self, body: &[u8]) -> Result<(), String> {
        self.0.send(body)
    }
    fn close(&mut self) {
        self.0.close();
    }
    fn start_audio(
        &mut self,
        writer: dn2d::RingWriter,
        log: &mut dyn FnMut(String),
    ) -> Result<(), String> {
        self.0.start_audio(writer, log)
    }
    fn stop_audio(&mut self) -> Option<String> {
        self.0.stop_audio()
    }
    fn audio_alive(&self) -> bool {
        self.0.audio_alive()
    }
    fn audio_status(&self) -> Option<String> {
        self.0.audio_status()
    }
    fn transfer_frames(&self) -> u32 {
        if self.0.audio_alive() { 128 } else { 0 }
    }
}

#[test]
fn the_ring_target_follows_the_burst_the_stream_says() {
    let dir = Dir::new("burst");
    let mut link = Dn2dLink::launch(dir.config(), |cfg| {
        embedded::start_with(cfg, Box::new(EngineBlocks(FakeBackend::new().0)))
    })
    .expect("a fake behind the maker's driver");
    let ring = ring_of(&mut link);
    assert_eq!(ring.burst, 128, "not the 168 of 24 USB blocks");
    let deck = fades_engine::dn2_deck::Dn2Deck::new(
        Box::new(link.frames().expect("a reader")),
        None,
        48_000.0,
        256,
        4096,
        1,
    );
    let usual = deck.latency_frames();
    let deck = deck.with_burst(ring.burst);
    assert!((usual - deck.latency_frames() - 40.0).abs() < 1e-9);
}

#[test]
fn the_master_clock_s_segments_reach_dn2d_as_they_are_and_tight_starts_set_the_reach() {
    let dir = Dir::new("sync");
    let mut link = fake_link(&dir);
    ring_of(&mut link);
    let sync = link.sync().expect("the sync memory");
    let reader = SyncShm::open(&link.mapped().expect("mapped").name()).expect("dn2d's side");
    assert_eq!(reader.reach(), 0, "a new dn2d's memory: dn2d's own reach");
    let before = reader.written();
    let s = Segment {
        frame: 1_000.5,
        beats: 8.0,
        beats_per_frame: 2.0 / 48_000.0,
        tempo120: 14_400,
        run: 7,
        start_beat: 8.0,
        bar_beats: 4.0,
    };
    sync.push(&s);
    assert_eq!(reader.written(), before + 1);
    assert_eq!(reader.segment(before), Some(segment(&s)));
    assert_eq!(segment(&s).frame, 1_000.5);
    sync.set_reach(1_728);
    assert_eq!(reader.reach(), 1_728, "36 ms");
    sync.push(&s);
    assert_eq!(
        reader.segment(before + 1).map(|t| t.frame),
        Some(1_000.5),
        "the segment as it is: dn2d reaches ahead itself"
    );
    sync.set_reach(0);
    assert_eq!(reader.reach(), 0);
    sync.push(&Segment::default());
    assert_eq!(
        reader.segment(before + 2).map(|s| s.tempo120),
        Some(0),
        "let go"
    );
    assert!(sync.report().allowed, "dn2d may send the song");
}

#[test]
fn the_deck_writes_the_reach_once_tuned_on_each_dn2d_it_is_built_on() {
    use fades_engine::dn2_deck::{Dn2Deck, Tuning};
    let dir = Dir::new("reach");
    let mut link = fake_link(&dir);
    ring_of(&mut link);
    let reader = SyncShm::open(&link.mapped().expect("mapped").name()).expect("dn2d's side");
    let build = |link: &mut Dn2dLink| {
        let sync: Box<dyn fades_dn2::follow::SyncSink + Send> =
            Box::new(link.sync().expect("the sync memory"));
        Dn2Deck::new(
            Box::new(link.frames().expect("the ring")),
            Some(sync),
            48_000.0,
            256,
            4096,
            1,
        )
    };
    let tight = Tuning {
        tight_starts: true,
        ..Tuning::default()
    };
    let mut deck = build(&mut link);
    deck.set_tuning(tight);
    assert_eq!(reader.reach(), 1_728, "tight starts");
    let lead = deck.latency_frames();
    deck.set_tuning(Tuning {
        tight_starts: false,
        ..tight
    });
    assert_eq!(reader.reach(), 0, "Low latency: dn2d's own");
    assert!(
        deck.latency_frames() < lead,
        "the lead is counted in the latency"
    );
    // The memory of the next dn2d starts at 0: the deck built on it is
    // tuned again (the runtime sends the tuning with every deck built).
    reader.set_reach(0);
    let mut again = build(&mut link);
    again.set_tuning(tight);
    assert_eq!(reader.reach(), 1_728, "written again after the attach");
}

#[test]
fn a_second_dn2d_is_never_joined_and_the_first_lets_go_on_finish() {
    let dir = Dir::new("busy");
    let link = fake_link(&dir);
    let second = Dn2dLink::launch(dir.config(), |cfg| {
        embedded::start_with(cfg, Box::new(FakeBackend::new().0))
    });
    assert!(
        matches!(second, Err(StartError::Busy(Busy::Wait(_)))),
        "this process's own dn2d holds the box: wait, never join"
    );
    link.finish();
    assert!(!dir.0.join("dn2d.sock").exists(), "dn2d is gone");
    let again = fake_link(&dir);
    drop(again);
}

#[test]
fn dn2d_stopping_under_the_link_is_its_failure() {
    let dir = Dir::new("stop");
    let mut link = fake_link(&dir);
    assert!(link.failure().is_none());
    if let Some(h) = link.handle.take() {
        h.stop().expect("stops");
    }
    assert!(link.failure().is_some());
}

#[test]
fn who_holds_the_dn2_decides_between_a_message_and_a_wait() {
    assert_eq!(
        busy(Ok(Holders::Held("Wishes (Live plugin)".into()))),
        Busy::Held("Wishes (Live plugin)".into())
    );
    assert!(matches!(busy(Ok(Holders::NoDn2d)), Busy::Wait(_)));
    assert!(matches!(busy(Ok(Holders::Clients(vec![]))), Busy::Wait(_)));
    assert!(matches!(busy(Err("no answer".into())), Busy::Wait(_)));
}

#[test]
fn the_box_s_settings_become_dn2d_s_stream() {
    for blocks in transfer::CHOICES {
        let s = stream_options(blocks, 32.0);
        assert_eq!(s.transfer_blocks, blocks);
        assert!(s.checked().is_ok(), "{blocks} blocks");
    }
    assert_eq!(stream_options(3, 8.0).transfer_blocks, 10);
    assert!((stream_options(24, 8.0).jitter_ms - 8.0).abs() < 1e-9);
    assert!((stream_options(24, 900.0).jitter_ms - 500.0).abs() < 1e-9);
    assert!(stream_options(24, f32::NAN).checked().is_ok());
    let cfg = host_config(stream_options(12, 8.0));
    assert_eq!(cfg.sync, host_sync(dn2d::follow::Allow::current()));
    assert_eq!(cfg.idle_exit, None, "Fades decides when it stops");
    assert_eq!(cfg.stream.transfer_blocks, 12);
}

const CHANNELS: usize = fades_dn2::ring::CHANNELS;

#[test]
fn what_dn2d_says_the_box_is_names_it_only_when_it_is_not_the_model() {
    let dir = Dir::new("device-name");
    let link = fake_link(&dir);
    let told = link.device().expect("dn2d says the box");
    // The fake's name is no model's: it counts as the box's own.
    assert_eq!(
        super::own_name(&told, "Digitone II").as_deref(),
        Some(dn2d::fake::FAKE_NAME)
    );
    link.finish();
    // Over USB dn2d says the product name, through the maker's driver the
    // model with the link: neither is the box's own name.
    assert_eq!(super::own_name("Digitone II", "Digitone II"), None);
    assert_eq!(
        super::own_name("Digitone II (Overbridge Engine :49165)", "Digitone II"),
        None
    );
    assert_eq!(
        super::own_name(" Digitone II mots ", "Digitone II").as_deref(),
        Some("Digitone II mots")
    );
}

#[test]
fn fades_syncs_the_song_and_adds_the_pulse_only_when_wishes_switch_asks() {
    use dn2d::follow::Allow;
    assert_eq!(host_sync(Allow::Song), Allow::Song);
    assert_eq!(host_sync(Allow::Off), Allow::Song, "never switched off");
    assert_eq!(host_sync(Allow::SongAndPulse), Allow::SongAndPulse);
}

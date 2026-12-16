use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Instant;

pub mod core;
pub mod measure;
pub mod net;
mod plan;
mod report;
pub mod timeline;
pub mod wire;

pub use timeline::{Beats, StartStop, Tempo, Timeline};

fn start() -> Instant {
    static START: OnceLock<Instant> = OnceLock::new();
    *START.get_or_init(Instant::now)
}

pub fn host_micros() -> i64 {
    start().elapsed().as_micros() as i64
}

pub fn micros_at(at: Instant) -> i64 {
    at.saturating_duration_since(start()).as_micros() as i64
}

pub fn phase_at(timeline: &Timeline, time: i64, quantum: f64) -> f64 {
    let q = Beats::from_f64(quantum);
    timeline::phase(timeline::to_phase_encoded_beats(timeline, time, q), q).floating()
}

#[derive(Debug)]
pub struct Link {
    shared: Arc<Mutex<net::Shared>>,
    running: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    /// Peers named by `FADES_LINK_PEERS`, always part of the known peers.
    fixed: Vec<SocketAddr>,
}

/// Peers from a comma separated list of `ip` or `ip:port` (IPv6 as
/// `[ip]:port`); an entry without a port gets the Link unicast port.
/// Entries that do not parse are skipped.
pub fn parse_peers(list: &str) -> Vec<SocketAddr> {
    list.split(',')
        .map(str::trim)
        .filter_map(|e| {
            e.parse::<SocketAddr>().ok().or_else(|| {
                e.trim_matches(['[', ']'])
                    .parse::<IpAddr>()
                    .ok()
                    .map(|ip| SocketAddr::new(ip, net::UNICAST_PORT))
            })
        })
        .collect()
}

impl Link {
    pub fn new(bpm: f64) -> Self {
        Self::with_options(bpm, net::Options::default())
    }

    pub fn with_options(bpm: f64, options: net::Options) -> Self {
        let fixed =
            std::env::var("FADES_LINK_PEERS").map_or_else(|_| Vec::new(), |v| parse_peers(&v));
        let link = Self {
            shared: Arc::new(Mutex::new(net::Shared {
                core: core::Core::new(bpm, host_micros()),
                pending: Vec::new(),
                known: Vec::new(),
                options,
            })),
            running: Arc::new(AtomicBool::new(false)),
            thread: None,
            fixed,
        };
        link.set_peers(Vec::new());
        link
    }

    /// The peers discovery goes to directly, where multicast does not reach
    /// (the sync connections' LAN addresses). The `FADES_LINK_PEERS` ones are
    /// added; nothing happens when the list has not changed.
    pub fn set_peers(&self, peers: Vec<SocketAddr>) {
        let mut all: Vec<SocketAddr> = self.fixed.iter().copied().chain(peers).collect();
        all.sort();
        all.dedup();
        if let Ok(mut s) = self.shared.lock()
            && s.known != all
        {
            s.known = all;
        }
    }

    pub fn enabled(&self) -> bool {
        self.thread.is_some()
    }

    pub fn enable(&mut self, on: bool) {
        if on == self.enabled() {
            return;
        }
        log::info!("link: {}", if on { "enabled" } else { "disabled" });
        if on {
            if let Ok(mut s) = self.shared.lock() {
                s.core.reset(host_micros());
            }
            self.running.store(true, Ordering::Relaxed);
            let (shared, running) = (Arc::clone(&self.shared), Arc::clone(&self.running));
            self.thread = std::thread::Builder::new()
                .name("link".into())
                .spawn(move || net::run(&shared, &running))
                .ok();
        } else {
            self.running.store(false, Ordering::Relaxed);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// The peers discovery goes to directly (see [`Link::set_peers`]).
    pub fn peers(&self) -> Vec<SocketAddr> {
        self.shared
            .lock()
            .map_or_else(|_| Vec::new(), |s| s.known.clone())
    }

    pub fn num_peers(&self) -> usize {
        self.shared.lock().map_or(0, |s| s.core.num_peers())
    }

    pub fn capture(&self) -> (Timeline, StartStop) {
        self.shared.lock().map_or_else(
            |_| (Timeline::default(), StartStop::default()),
            |s| s.core.client(),
        )
    }

    pub fn commit(&self, timeline: Timeline) {
        if let Ok(mut s) = self.shared.lock() {
            let fx = s.core.commit_timeline(timeline, host_micros());
            s.pending.extend(fx);
        }
    }

    pub fn enable_start_stop_sync(&self, on: bool) {
        if let Ok(mut s) = self.shared.lock() {
            s.core.start_stop_sync = on;
        }
    }

    pub fn set_playing(&self, playing: bool, time: i64) {
        if let Ok(mut s) = self.shared.lock() {
            let fx = s.core.commit_start_stop(playing, time, host_micros());
            s.pending.extend(fx);
        }
    }

    pub fn tempo(&self) -> f64 {
        self.capture().0.tempo.0
    }

    pub fn set_tempo(&self, bpm: f64, time: i64) {
        let (tl, _) = self.capture();
        let d = Timeline {
            tempo: Tempo(bpm),
            beat_origin: tl.to_beats(time),
            time_origin: time,
        }
        .clamped();
        self.commit(Timeline {
            tempo: d.tempo,
            time_origin: d.from_beats(tl.beat_origin),
            ..tl
        });
    }

    pub fn beat_at_time(&self, time: i64, quantum: f64) -> f64 {
        let (tl, _) = self.capture();
        timeline::to_phase_encoded_beats(&tl, time, Beats::from_f64(quantum)).floating()
    }

    pub fn phase_at_time(&self, time: i64, quantum: f64) -> f64 {
        phase_at(&self.capture().0, time, quantum)
    }

    pub fn force_beat_at_time(&self, beat: f64, time: i64, quantum: f64) {
        let (mut tl, _) = self.capture();
        let (b, q) = (Beats::from_f64(beat), Beats::from_f64(quantum));
        for t in [time, time + 1] {
            let cur = timeline::to_phase_encoded_beats(&tl, t, q);
            let c = timeline::closest_phase_match(cur, b, q);
            tl = timeline::shift_client(&tl, c - cur);
            tl.beat_origin = tl.beat_origin + (b - c);
            if timeline::to_phase_encoded_beats(&tl, t, q) <= b {
                break;
            }
        }
        self.commit(tl);
    }

    pub fn time_at_beat(&self, beat: f64, quantum: f64) -> i64 {
        let (tl, _) = self.capture();
        timeline::from_phase_encoded_beats(&tl, Beats::from_f64(beat), Beats::from_f64(quantum))
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        self.enable(false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn peers_parse_with_or_without_a_port() {
        let list = parse_peers("10.0.0.2, 10.0.0.3:5000,[fe80::1]:6000,fe80::2,nonsense,");
        let shown: Vec<String> = list.iter().map(ToString::to_string).collect();
        assert_eq!(
            shown,
            [
                "10.0.0.2:20809",
                "10.0.0.3:5000",
                "[fe80::1]:6000",
                "[fe80::2]:20809"
            ]
        );
    }

    fn free_port() -> u16 {
        std::net::UdpSocket::bind("127.0.0.1:0")
            .and_then(|s| s.local_addr())
            .map_or(0, |a| a.port())
    }

    #[test]
    fn two_nodes_without_multicast_share_a_tempo_through_known_peers() {
        let (pa, pb) = (free_port(), free_port());
        let options = |port| net::Options {
            unicast_port: port,
            multicast: false,
            interfaces: net::Interfaces::Loopback,
            ..net::Options::default()
        };
        let mut a = Link::with_options(120.0, options(pa));
        let mut b = Link::with_options(90.0, options(pb));
        let at = |port| SocketAddr::new("127.0.0.1".parse().unwrap(), port);
        a.set_peers(vec![at(pb)]);
        b.set_peers(vec![at(pa)]);
        a.enable(true);
        b.enable(true);
        let t0 = Instant::now();
        while (a.num_peers() == 0 || b.num_peers() == 0)
            && t0.elapsed() < std::time::Duration::from_secs(8)
        {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(a.num_peers() > 0 && b.num_peers() > 0, "never met");
        a.set_tempo(128.0, host_micros());
        let t0 = Instant::now();
        while (b.tempo() - 128.0).abs() > 0.01 && t0.elapsed() < std::time::Duration::from_secs(4) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!((b.tempo() - 128.0).abs() < 0.01, "{}", b.tempo());
        a.enable(false);
        b.enable(false);
    }

    #[test]
    fn a_forced_bar_moves_the_beat_one_of_the_session() {
        let link = Link::new(120.0);
        let time = host_micros() + 30_000;
        for beat in [0.0, 9.25, 2.5, -3.0] {
            link.force_beat_at_time(beat, time, 4.0);
            let want = beat.rem_euclid(4.0);
            let phase = link.phase_at_time(time, 4.0);
            assert!((phase - want).abs() < 1e-4, "{phase} for {want}");
            // Two beats on (1 s at 120), the bar has counted on.
            let later = link.phase_at_time(time + 1_000_000, 4.0);
            let want = (beat + 2.0).rem_euclid(4.0);
            assert!((later - want).abs() < 1e-4, "{later} for {want}");
        }
    }

    #[test]
    fn a_peer_on_this_machine_jumps_to_a_forced_bar() {
        let (pa, pb) = (free_port(), free_port());
        let options = |port| net::Options {
            unicast_port: port,
            multicast: false,
            interfaces: net::Interfaces::Loopback,
            ..net::Options::default()
        };
        let mut a = Link::with_options(120.0, options(pa));
        let mut b = Link::with_options(120.0, options(pb));
        let at = |port| SocketAddr::new("127.0.0.1".parse().unwrap(), port);
        a.set_peers(vec![at(pb)]);
        b.set_peers(vec![at(pa)]);
        a.enable(true);
        b.enable(true);
        let t0 = Instant::now();
        while (a.num_peers() == 0 || b.num_peers() == 0)
            && t0.elapsed() < std::time::Duration::from_secs(8)
        {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(a.num_peers() > 0 && b.num_peers() > 0, "never met");
        // Half a bar away from where the session is.
        let time = host_micros();
        let beat = a.phase_at_time(time, 4.0) + 2.0;
        a.force_beat_at_time(beat, time, 4.0);
        let gap = || {
            let later = time + 1_000_000;
            let off = b.phase_at_time(later, 4.0) - (beat + 2.0);
            (off + 2.0).rem_euclid(4.0) - 2.0
        };
        let t0 = Instant::now();
        while gap().abs() > 0.05 && t0.elapsed() < std::time::Duration::from_secs(4) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!(gap().abs() <= 0.05, "{} beats off", gap());
        a.enable(false);
        b.enable(false);
    }

    /// Multicast discovery between two apps of one machine, on the loopback
    /// interface and a port of its own: nothing reaches the network or a
    /// session that is running here.
    #[test]
    fn two_nodes_on_this_machine_share_a_tempo() {
        let options = net::Options {
            unicast_port: 0,
            group_port: free_port(),
            interfaces: net::Interfaces::Loopback,
            ..net::Options::default()
        };
        let mut a = Link::with_options(120.0, options);
        let mut b = Link::with_options(90.0, options);
        a.enable(true);
        b.enable(true);
        let t0 = Instant::now();
        while (a.num_peers() == 0 || b.num_peers() == 0)
            && t0.elapsed() < std::time::Duration::from_secs(8)
        {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(a.num_peers() == 1 && b.num_peers() == 1, "never met");
        a.set_tempo(128.0, host_micros());
        let t0 = Instant::now();
        while (b.tempo() - 128.0).abs() > 0.01 && t0.elapsed() < std::time::Duration::from_secs(4) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert!((b.tempo() - 128.0).abs() < 0.01, "{}", b.tempo());
        a.enable(false);
        b.enable(false);
    }
}

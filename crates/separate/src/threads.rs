//! How many threads the separation uses, and at what priority.
//!
//! Computers keep the old rule (half the cores). On iOS the audio and the
//! screen share six cores with the separation, and only two of them are fast
//! (A14, A15, A16 and A17 Pro/A18: 2 fast and 4 efficiency cores): a
//! separation on every core starved the audio thread (callback load 106 to
//! 183 % while it ran). While a deck plays the separation takes the fast
//! cores' count, and the rest of the time every core but one.

/// The processors of the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cores {
    /// The cores the system runs programs on now.
    pub active: usize,
    /// The fast ones among them.
    pub performance: usize,
}

/// Threads for a separation on `cores`: while a deck plays, one per fast
/// core, so the efficiency cores are left to the audio and the screen;
/// otherwise every core but one. Always at least one.
pub fn plan(cores: Cores, playing: bool) -> usize {
    let threads = if playing {
        cores.performance
    } else {
        cores.active.saturating_sub(1)
    };
    threads.clamp(1, cores.active.max(1))
}

/// Threads for a separation while decks play, when the audio's load is
/// known. With two or more decks playing, or one playing with keylock on, the
/// audio worker takes 2.6 to 5 ms of a 5.8 ms period on a device with two
/// fast cores, so any competing thread tips it into dropouts: one thread then.
/// Otherwise [`plan`] for a playing deck.
pub fn plan_for_audio(cores: Cores, playing_decks: usize, keylock_on: bool) -> usize {
    let crowded = playing_decks >= 2 || (playing_decks == 1 && keylock_on);
    if crowded && cores.performance <= 2 {
        1
    } else {
        plan(cores, playing_decks > 0)
    }
}

/// The fast cores among `active` on an iPhone or iPad. iOS has no safe call
/// that asks (`hw.perflevel0.physicalcpu` is a `sysctl`, and the workspace
/// has no `unsafe`), so this is the known layout of the Apple chips by core
/// count: 2 fast cores up to 6 cores (A11 to A18), 4 above (the M-series
/// iPads have 4 fast cores and 4 or 6 efficiency cores).
pub fn ios_performance_cores(active: usize) -> usize {
    if active <= 6 { 2.min(active) } else { 4 }
}

/// The processors now.
pub fn cores() -> Cores {
    let active = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    Cores {
        active,
        performance: ios_performance_cores(active),
    }
}

/// The threads to separate with. Computers: half the cores, as ever.
/// iOS: [`plan`].
pub fn for_device(playing: bool) -> usize {
    if cfg!(target_os = "ios") {
        plan(cores(), playing)
    } else {
        crate::cpu_threads()
    }
}

/// [`for_device`] with what the audio is doing: `playing_decks` decks play,
/// `keylock_on` says one of them runs the keylock. Computers: half the cores.
pub fn for_device_audio(playing_decks: usize, keylock_on: bool) -> usize {
    if cfg!(target_os = "ios") {
        plan_for_audio(cores(), playing_decks, keylock_on)
    } else {
        crate::cpu_threads()
    }
}

/// Lowers the priority of the calling thread below the audio's and the
/// screen's (iOS; elsewhere nothing). `NSThread` takes 0.0 to 1.0, 0.5 being
/// the normal priority.
pub fn lower_current_priority() {
    #[cfg(target_os = "ios")]
    {
        let _ = objc2_foundation::NSThread::setThreadPriority_class(0.1);
    }
}

/// The quality of service a stems thread asks the system for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Qos {
    /// Leave the thread as the system made it.
    Default,
    /// Below the audio and the screen, still on every kind of core.
    Utility,
    /// The lowest: the system may keep it on the efficiency cores.
    Background,
}

impl Qos {
    /// A word of the marker file (already lower case).
    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "default" | "none" => Some(Self::Default),
            "utility" => Some(Self::Utility),
            "background" => Some(Self::Background),
            _ => None,
        }
    }

    pub const fn name(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Utility => "utility",
            Self::Background => "background",
        }
    }
}

/// The policy: what the stems thread runs at. Only the iPhone and iPad
/// (`ios`) lower it, to `chosen` (the marker's word) or utility; the
/// computers keep their threads as they are.
pub const fn stem_qos(ios: bool, chosen: Option<Qos>) -> Qos {
    if !ios {
        return Qos::Default;
    }
    match chosen {
        Some(qos) => qos,
        None => Qos::Utility,
    }
}

static REQUESTED_QOS: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(0);

/// Keeps the marker's choice (`None`: not said) for the stems threads.
pub fn set_requested_qos(chosen: Option<Qos>) {
    let code = match chosen {
        None => 0,
        Some(Qos::Default) => 1,
        Some(Qos::Utility) => 2,
        Some(Qos::Background) => 3,
    };
    REQUESTED_QOS.store(code, std::sync::atomic::Ordering::Relaxed);
}

fn requested_qos() -> Option<Qos> {
    match REQUESTED_QOS.load(std::sync::atomic::Ordering::Relaxed) {
        1 => Some(Qos::Default),
        2 => Some(Qos::Utility),
        3 => Some(Qos::Background),
        _ => None,
    }
}

/// Puts the calling thread at the stems policy (`stem_qos`): on iOS the
/// quality of service, and the older low priority as well; elsewhere
/// nothing. Returns what the system says the thread runs at afterwards
/// (for the log; "unchanged" off iOS).
pub fn lower_for_stems() -> &'static str {
    let qos = stem_qos(cfg!(target_os = "ios"), requested_qos());
    #[cfg(target_os = "ios")]
    {
        use objc2_foundation::{NSQualityOfService, NSThread};
        let wanted = match qos {
            Qos::Default => None,
            Qos::Utility => Some(NSQualityOfService::Utility),
            Qos::Background => Some(NSQualityOfService::Background),
        };
        let thread = NSThread::currentThread();
        if let Some(wanted) = wanted {
            thread.setQualityOfService(wanted);
        }
        lower_current_priority();
        let now = thread.qualityOfService();
        return if now == NSQualityOfService::UserInteractive {
            "user-interactive"
        } else if now == NSQualityOfService::UserInitiated {
            "user-initiated"
        } else if now == NSQualityOfService::Utility {
            "utility"
        } else if now == NSQualityOfService::Background {
            "background"
        } else {
            "default"
        };
    }
    #[cfg(not(target_os = "ios"))]
    {
        let _ = qos;
        "unchanged"
    }
}

/// The threads of the runtime's pool, started at a low priority.
#[cfg(target_os = "ios")]
#[derive(Debug)]
pub struct LowPriorityThreads;

#[cfg(target_os = "ios")]
impl ort::environment::ThreadManager for LowPriorityThreads {
    type Thread = std::thread::JoinHandle<()>;

    fn create(&self, work: impl FnOnce() + Send + 'static) -> ort::Result<Self::Thread> {
        Ok(std::thread::spawn(move || {
            lower_current_priority();
            work();
        }))
    }

    fn join(thread: Self::Thread) -> ort::Result<()> {
        let _ = thread.join();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A14: Cores = Cores {
        active: 6,
        performance: 2,
    };

    #[test]
    fn a_playing_deck_leaves_the_efficiency_cores_to_the_audio() {
        assert_eq!(plan(A14, true), 2);
    }

    #[test]
    fn with_no_deck_playing_one_core_stays_free() {
        assert_eq!(plan(A14, false), 5);
    }

    #[test]
    fn two_decks_or_a_keylock_leave_the_audio_a_whole_fast_core() {
        assert_eq!(plan_for_audio(A14, 2, false), 1);
        assert_eq!(plan_for_audio(A14, 2, true), 1);
        assert_eq!(plan_for_audio(A14, 1, true), 1);
    }

    #[test]
    fn one_deck_without_keylock_keeps_the_plan() {
        assert_eq!(plan_for_audio(A14, 1, false), plan(A14, true));
        assert_eq!(plan_for_audio(A14, 0, true), plan(A14, false));
        assert_eq!(plan_for_audio(A14, 0, false), plan(A14, false));
    }

    #[test]
    fn many_fast_cores_keep_the_plan() {
        let mac = Cores {
            active: 12,
            performance: 8,
        };
        assert_eq!(plan_for_audio(mac, 2, true), plan(mac, true));
        assert_eq!(plan_for_audio(mac, 1, true), 8);
    }

    #[test]
    fn there_is_always_a_thread() {
        let one = Cores {
            active: 1,
            performance: 1,
        };
        assert_eq!(plan(one, true), 1);
        assert_eq!(plan(one, false), 1);
        let none = Cores {
            active: 0,
            performance: 0,
        };
        assert_eq!(plan(none, true), 1);
        assert_eq!(plan(none, false), 1);
    }

    #[test]
    fn never_more_threads_than_cores() {
        let odd = Cores {
            active: 2,
            performance: 4,
        };
        assert_eq!(plan(odd, true), 2);
    }

    #[test]
    fn the_known_chips_have_their_fast_cores() {
        assert_eq!(ios_performance_cores(6), 2, "A14, A15, A16, A17 Pro, A18");
        assert_eq!(ios_performance_cores(4), 2);
        assert_eq!(ios_performance_cores(2), 2);
        assert_eq!(ios_performance_cores(1), 1);
        assert_eq!(ios_performance_cores(8), 4, "M-series iPads");
        assert_eq!(ios_performance_cores(10), 4);
    }

    #[test]
    fn only_ios_lowers_the_stems_thread() {
        assert_eq!(stem_qos(false, None), Qos::Default);
        assert_eq!(stem_qos(false, Some(Qos::Background)), Qos::Default);
        assert_eq!(stem_qos(true, None), Qos::Utility);
        assert_eq!(stem_qos(true, Some(Qos::Background)), Qos::Background);
        assert_eq!(stem_qos(true, Some(Qos::Default)), Qos::Default);
    }

    #[test]
    fn the_words_of_the_marker_name_a_quality() {
        assert_eq!(Qos::parse("utility"), Some(Qos::Utility));
        assert_eq!(Qos::parse("background"), Some(Qos::Background));
        assert_eq!(Qos::parse("default"), Some(Qos::Default));
        assert_eq!(Qos::parse("high"), None);
    }

    #[test]
    fn computers_keep_half_the_cores() {
        if !cfg!(target_os = "ios") {
            assert_eq!(for_device(true), crate::cpu_threads());
            assert_eq!(for_device(false), crate::cpu_threads());
        }
    }
}

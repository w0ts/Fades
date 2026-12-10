//! When the device test must not start and when it must stop: pure rules
//! with tests. The test plays on the running engine (its decks rendered
//! inside the real callback, silent), so what it must never meet is the
//! person's own music, a lost audio stream and a device short of memory.

/// The footprint peak the test measured on the iPad for its heaviest plan
/// (MiB): 4 decks of material and the stem windows (`footprint_peak_mib` of a
/// saved result: 1058). Kept as the start gate: the scenarios run the 4 deck
/// cases whatever the person's deck count, and the measured peak of a first
/// run is not known before it starts.
const PLAN_PEAK_MIB: u64 = 1058;
/// The room kept above that peak (MiB).
const MARGIN_MIB: u64 = 64;
const MIB: u64 = 1 << 20;

/// What a device that stops an app by its memory needs left to start (MiB):
/// the plan's measured peak and a margin. Under it, a running test stops at
/// `realtime_stems::MIN_AVAILABLE` anyway, far above the system's ceiling
/// (the footprint plus what it allows is about 2866 MiB on the iPad).
pub const fn start_mib() -> u64 {
    PLAN_PEAK_MIB + MARGIN_MIB
}

/// What else keeps the app busy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Busy {
    #[default]
    No,
    /// A live input deck, a recording or the MIDI clock is running.
    Audio,
    /// Decks are loading or the library is busy with analysis or stems.
    Library,
}

/// The memory side of the machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Memory {
    /// The system's figure for the memory the app may still use.
    pub available: Option<u64>,
    /// The device stops an app by its memory (`memory::limited`).
    pub limited: bool,
}

/// What is going on when the person asks for the test.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Env {
    /// A deck the person loaded is playing (a timecode deck counts).
    pub deck_playing: bool,
    /// The audio stream was lost (the device went away, or failed).
    pub engine_lost: bool,
    pub busy: Busy,
    pub memory: Memory,
}

/// Why the test does not start.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    DeckPlaying,
    AudioBusy,
    EngineLost,
    LibraryBusy,
    /// The system allows `available_mib` more; the test needs `needed_mib`.
    MemoryLow {
        available_mib: u64,
        needed_mib: u64,
    },
}

impl Refusal {
    /// The reason beside the button, in a word or two.
    pub fn text(self) -> &'static str {
        match self {
            Self::DeckPlaying => "Stop decks",
            Self::AudioBusy => "Stop input",
            Self::EngineLost => "No audio",
            Self::LibraryBusy => "Library busy",
            Self::MemoryLow { .. } => "Low memory",
        }
    }
}

impl Refusal {
    /// The reason with its figures where it has them.
    pub fn message(self) -> String {
        use crate::i18n::tr;
        match self {
            Self::MemoryLow {
                available_mib,
                needed_mib,
            } => format!(
                "{}: {} {available_mib} {}, {} {needed_mib} {}",
                tr(self.text()),
                tr("the system allows"),
                tr("MiB more"),
                tr("the test needs"),
                tr("MiB"),
            ),
            _ => tr(self.text()).to_owned(),
        }
    }
}

/// Whether the test may start now.
pub fn may_start(env: &Env) -> Result<(), Refusal> {
    if env.engine_lost {
        return Err(Refusal::EngineLost);
    }
    if env.deck_playing {
        return Err(Refusal::DeckPlaying);
    }
    if env.busy == Busy::Audio {
        return Err(Refusal::AudioBusy);
    }
    if let (true, Some(available)) = (env.memory.limited, env.memory.available)
        && available < start_mib() * MIB
    {
        return Err(Refusal::MemoryLow {
            available_mib: available / MIB,
            needed_mib: start_mib(),
        });
    }
    if env.busy == Busy::Library {
        return Err(Refusal::LibraryBusy);
    }
    Ok(())
}

/// Why a running test stops at once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Abort {
    /// A deck started to play.
    DeckStarted,
    /// The stream was lost.
    EngineLost,
    /// The system allows less than `realtime_stems::MIN_AVAILABLE` more.
    MemoryPressure,
    /// The person pressed Cancel.
    Cancelled,
    /// The audio engine took no more commands.
    Busy,
}

impl Abort {
    pub fn text(self) -> &'static str {
        match self {
            Self::DeckStarted => "Deck started",
            Self::EngineLost => "No audio",
            Self::MemoryPressure => "Low memory",
            Self::Cancelled => "Stopped",
            Self::Busy => "Audio busy",
        }
    }
}

/// What a running test watches, each time round.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Watch {
    pub cancelled: bool,
    pub deck_playing: bool,
    pub engine_lost: bool,
    pub memory: Memory,
}

/// Whether the test must stop now, and why.
pub fn should_abort(w: &Watch) -> Option<Abort> {
    if w.cancelled {
        Some(Abort::Cancelled)
    } else if w.deck_playing {
        Some(Abort::DeckStarted)
    } else if w.engine_lost {
        Some(Abort::EngineLost)
    } else if crate::realtime_stems::memory_tight(w.memory.limited, w.memory.available) {
        Some(Abort::MemoryPressure)
    } else {
        None
    }
}

/// The seconds of each synthetic deck's material: shorter where memory is
/// short.
pub fn material_seconds(limited: bool, available: Option<u64>) -> u32 {
    if limited || available.is_some_and(|a| a < 1024 * MIB) {
        20
    } else {
        60
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GIB: u64 = 1 << 30;

    #[test]
    fn it_starts_when_nothing_plays_and_the_audio_runs() {
        assert_eq!(may_start(&Env::default()), Ok(()));
    }

    #[test]
    fn the_persons_music_and_a_lost_stream_refuse_it() {
        let playing = Env {
            deck_playing: true,
            ..Env::default()
        };
        assert_eq!(may_start(&playing), Err(Refusal::DeckPlaying));
        let lost = Env {
            engine_lost: true,
            deck_playing: true,
            ..Env::default()
        };
        assert_eq!(
            may_start(&lost),
            Err(Refusal::EngineLost),
            "the first reason"
        );
        let live = Env {
            busy: Busy::Audio,
            ..Env::default()
        };
        assert_eq!(may_start(&live), Err(Refusal::AudioBusy));
        let busy = Env {
            busy: Busy::Library,
            ..Env::default()
        };
        assert_eq!(may_start(&busy), Err(Refusal::LibraryBusy));
    }

    #[test]
    fn a_device_short_of_memory_refuses_and_a_computer_does_not() {
        let tight = Env {
            memory: Memory {
                limited: true,
                available: Some(GIB),
            },
            ..Env::default()
        };
        assert_eq!(
            may_start(&tight),
            Err(Refusal::MemoryLow {
                available_mib: 1024,
                needed_mib: start_mib()
            })
        );
        let roomy = Env {
            memory: Memory {
                available: Some(2 * GIB),
                ..tight.memory
            },
            ..tight
        };
        assert_eq!(may_start(&roomy), Ok(()));
        let computer = Env {
            memory: Memory {
                limited: false,
                available: None,
            },
            ..Env::default()
        };
        assert_eq!(may_start(&computer), Ok(()));
    }

    #[test]
    fn the_requirement_is_the_measured_peak_and_a_margin() {
        assert!(start_mib() >= PLAN_PEAK_MIB, "never below the peak");
        assert_eq!(start_mib(), 1122);
        assert!(start_mib() * MIB > crate::realtime_stems::MIN_AVAILABLE);
    }

    #[test]
    fn it_starts_at_the_requirement_and_not_a_byte_under() {
        let at = |bytes: u64| Env {
            memory: Memory {
                limited: true,
                available: Some(bytes),
            },
            ..Env::default()
        };
        assert_eq!(may_start(&at(start_mib() * MIB)), Ok(()));
        assert_eq!(
            may_start(&at(start_mib() * MIB - 1)),
            Err(Refusal::MemoryLow {
                available_mib: start_mib() - 1,
                needed_mib: start_mib()
            })
        );
    }

    #[test]
    fn the_memory_refusal_shows_its_figures() {
        let low = Refusal::MemoryLow {
            available_mib: 1100,
            needed_mib: 1122,
        };
        assert_eq!(low.text(), "Low memory");
        assert_eq!(
            low.message(),
            "Low memory: the system allows 1100 MiB more, the test needs 1122 MiB"
        );
        assert_eq!(Refusal::DeckPlaying.message(), "Stop decks");
    }

    #[test]
    fn a_deck_starting_a_lost_stream_pressure_or_cancel_stop_it() {
        let w = Watch::default();
        assert_eq!(should_abort(&w), None);
        assert_eq!(
            should_abort(&Watch {
                deck_playing: true,
                ..w
            }),
            Some(Abort::DeckStarted)
        );
        assert_eq!(
            should_abort(&Watch {
                engine_lost: true,
                ..w
            }),
            Some(Abort::EngineLost)
        );
        assert_eq!(
            should_abort(&Watch {
                cancelled: true,
                deck_playing: true,
                ..w
            }),
            Some(Abort::Cancelled)
        );
        let low = Watch {
            memory: Memory {
                limited: true,
                available: Some(499 << 20),
            },
            ..w
        };
        assert_eq!(should_abort(&low), Some(Abort::MemoryPressure));
        let enough = Watch {
            memory: Memory {
                available: Some(500 << 20),
                ..low.memory
            },
            ..low
        };
        assert_eq!(should_abort(&enough), None);
        let computer = Watch {
            memory: Memory {
                limited: false,
                available: Some(0),
            },
            ..w
        };
        assert_eq!(
            should_abort(&computer),
            None,
            "computers are not held by it"
        );
    }

    #[test]
    fn the_material_is_shorter_where_memory_is_short() {
        assert_eq!(material_seconds(true, Some(2 * GIB)), 20);
        assert_eq!(material_seconds(false, Some(GIB / 2)), 20);
        assert_eq!(material_seconds(false, None), 60);
    }
}

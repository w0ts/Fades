//! The status line of a pair of own devices, as pure functions: made of what
//! both devices know of each other (each says it in its summary), so both
//! cards say the same thing.

use std::time::{Duration, SystemTime};

use fades_syncdata::Short;

use super::device_shares::short_name;
use crate::i18n::tr;
use crate::toolkit::ink::Ink;
use crate::wifi_sync::audio::size_text;
use crate::wifi_sync::rules::ago;

/// Which of the two devices something is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum On {
    Here,
    There,
}

/// `Here` or `There`, as `here` and `there` say; this device first.
pub(crate) fn on(here: bool, there: bool) -> Option<On> {
    match (here, there) {
        (true, _) => Some(On::Here),
        (false, true) => Some(On::There),
        (false, false) => None,
    }
}

/// What both devices know of the pair.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PairFacts {
    /// Where syncing is switched off.
    pub off: Option<On>,
    /// Either device paused the other.
    pub paused: bool,
    /// Nothing is ticked.
    pub empty: bool,
    /// Name conflicts waiting for an answer.
    pub conflicts: usize,
    /// Where the person is asked whether most of a collection, gone there,
    /// leaves the other device too.
    pub removal: Option<On>,
    /// Where audio does not fit.
    pub short: Option<(On, Short)>,
}

/// What this device sees of the connection and of the work going on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Now {
    pub connected: bool,
    pub last_seen: Option<SystemTime>,
    /// Records or audio of the pair still travel, either way.
    pub busy: bool,
    pub synced: Option<SystemTime>,
}

/// The state of a pair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PairState {
    Off(On),
    Paused,
    Empty,
    Asks,
    /// Waits for an answer given on that device.
    Removal(On),
    Short(On, Short),
    Away,
    Busy,
    UpToDate,
}

/// The one state of the pair: the first that holds.
pub(crate) fn pair_state(f: &PairFacts, now: &Now) -> PairState {
    if let Some(on) = f.off {
        PairState::Off(on)
    } else if f.paused {
        PairState::Paused
    } else if f.empty {
        PairState::Empty
    } else if f.conflicts > 0 {
        PairState::Asks
    } else if let Some(on) = f.removal {
        PairState::Removal(on)
    } else if let Some((on, short)) = f.short {
        PairState::Short(on, short)
    } else if !now.connected {
        PairState::Away
    } else if now.busy {
        PairState::Busy
    } else {
        PairState::UpToDate
    }
}

/// The line of a pair with the device called `name`; `audio`: what its audio
/// is doing, while some is coming.
pub(crate) fn pair_line(
    state: PairState,
    name: &str,
    audio: Option<&str>,
    (now, at): (&Now, SystemTime),
) -> String {
    let name = short_name(name);
    let since = |t: SystemTime| ago(at.duration_since(t).unwrap_or(Duration::ZERO));
    let space = |on: &str, s: Short| {
        format!(
            "{} {on}: {} {}, {} {}",
            tr("Not enough space on"),
            tr("needs"),
            size_text(s.need),
            size_text(s.free),
            tr("free")
        )
    };
    match state {
        PairState::Off(On::Here) => tr("Sync is off on this device").to_owned(),
        PairState::Off(On::There) => format!("{} {name}", tr("Sync is off on")),
        PairState::Paused => tr("Paused").to_owned(),
        PairState::Empty => tr("Nothing shared yet").to_owned(),
        PairState::Asks | PairState::Removal(On::Here) => tr("Needs your answer").to_owned(),
        PairState::Removal(On::There) => format!("{} {name}", tr("Waiting for your answer on")),
        PairState::Short(On::Here, s) => space(tr("this device"), s),
        PairState::Short(On::There, s) => space(&name, s),
        PairState::Away => match now.last_seen {
            Some(t) => format!("{} {}", tr("Last seen"), since(t)),
            None => tr("Not seen yet").to_owned(),
        },
        PairState::Busy => audio.map_or_else(|| tr("Syncing…").to_owned(), str::to_owned),
        PairState::UpToDate => match now.synced {
            Some(t) => format!("{}, {}", tr("Up to date"), since(t)),
            None => tr("Up to date").to_owned(),
        },
    }
}

/// The line's ink: good when up to date, the accent while syncing, a
/// warning where the person is needed, faint while nothing can travel.
pub(crate) fn pair_ink(state: PairState) -> Ink {
    match state {
        PairState::UpToDate => Ink::Good,
        PairState::Busy => Ink::Accent,
        PairState::Asks | PairState::Removal(_) | PairState::Short(..) => Ink::Danger,
        PairState::Off(_) | PairState::Empty => Ink::Dim,
        PairState::Paused | PairState::Away => Ink::Faint,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ON: Now = Now {
        connected: true,
        last_seen: None,
        busy: false,
        synced: None,
    };

    fn across(on: On) -> On {
        match on {
            On::Here => On::There,
            On::There => On::Here,
        }
    }

    /// The same pair as the other device sees it.
    fn other_side(f: &PairFacts) -> PairFacts {
        PairFacts {
            off: f.off.map(across),
            removal: f.removal.map(across),
            short: f.short.map(|(on, s)| (across(on), s)),
            ..*f
        }
    }

    fn mirrored(s: PairState) -> PairState {
        match s {
            PairState::Off(on) => PairState::Off(across(on)),
            PairState::Removal(on) => PairState::Removal(across(on)),
            PairState::Short(on, x) => PairState::Short(across(on), x),
            same => same,
        }
    }

    #[test]
    fn both_devices_say_the_same_in_every_state() {
        let short = Short {
            need: 22_000_000_000,
            free: 4_000_000_000,
        };
        let base = PairFacts::default();
        let asks = PairFacts {
            conflicts: 1,
            short: Some((On::Here, short)),
            ..base
        };
        let all = [
            PairFacts {
                off: Some(On::Here),
                ..base
            },
            PairFacts {
                off: Some(On::There),
                empty: true,
                ..base
            },
            PairFacts {
                paused: true,
                ..base
            },
            PairFacts {
                empty: true,
                ..base
            },
            asks,
            PairFacts {
                removal: Some(On::Here),
                short: Some((On::Here, short)),
                ..base
            },
            PairFacts {
                short: Some((On::There, short)),
                ..base
            },
            base,
        ];
        let away = Now {
            connected: false,
            ..ON
        };
        let busy = Now { busy: true, ..ON };
        for f in &all {
            for now in [ON, away, busy] {
                let (here, there) = (pair_state(f, &now), pair_state(&other_side(f), &now));
                assert_eq!(mirrored(here), there, "{f:?}");
            }
        }
        assert_eq!(pair_state(&base, &away), PairState::Away);
        assert_eq!(pair_state(&base, &busy), PairState::Busy);
        assert_eq!(pair_state(&base, &ON), PairState::UpToDate);
        assert_eq!(pair_state(&asks, &ON), PairState::Asks);
        assert_eq!(on(true, true), Some(On::Here));
        assert_eq!(on(false, true), Some(On::There));
    }

    #[test]
    fn the_line_names_the_device_the_words_are_about() {
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000);
        let line = |s, audio| pair_line(s, "mopad", audio, (&ON, at));
        let s = Short {
            need: 22_000_000_000,
            free: 4_000_000_000,
        };
        let there = line(PairState::Short(On::There, s), None);
        assert!(
            there.starts_with("Not enough space on mopad: needs 2"),
            "{there}"
        );
        let here = line(PairState::Short(On::Here, s), None);
        assert!(
            here.starts_with("Not enough space on this device: needs"),
            "{here}"
        );
        assert_eq!(
            line(PairState::Off(On::There), None),
            "Sync is off on mopad"
        );
        assert_eq!(line(PairState::Busy, None), "Syncing…");
        assert_eq!(
            line(PairState::Removal(On::Here), None),
            "Needs your answer"
        );
        assert_eq!(
            line(PairState::Removal(On::There), None),
            "Waiting for your answer on mopad"
        );
        assert_eq!(
            line(PairState::Busy, Some("Receiving audio 12 of 340")),
            "Receiving audio 12 of 340"
        );
        assert_eq!(line(PairState::Away, None), "Not seen yet");
        let seen = Now {
            last_seen: Some(at - Duration::from_mins(5)),
            synced: Some(at - Duration::from_mins(2)),
            ..ON
        };
        let away = pair_line(PairState::Away, "mopad", None, (&seen, at));
        assert!(away.starts_with("Last seen "), "{away}");
        let done = pair_line(PairState::UpToDate, "mopad", None, (&seen, at));
        assert!(done.starts_with("Up to date, "), "{done}");
    }
}

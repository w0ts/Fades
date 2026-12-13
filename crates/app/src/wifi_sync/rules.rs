//! The rules of Wi-Fi sync that need no network and no screen: when a sync is
//! refused, how errors read to the user, how the pairing text is cleaned, how
//! times and counts are said. Each is tested next to it.

use std::time::Duration;

use fades_wifisync::Error;

use crate::i18n::tr;

/// Why a desktop refuses to give its whole library to one of the person's
/// devices right now: a full sync never runs during a set. (What was
/// shared, a track or a playlist, is served during the set at the
/// background's pace: see `host`.) Nothing retries by itself, so the text
/// says to sync again.
pub(crate) fn refusal_reason(deck_playing: bool) -> Option<String> {
    deck_playing
        .then(|| tr("A deck is playing on the computer. Sync again after the set.").to_owned())
}

/// 21336 as "21,336".
pub(crate) fn group_digits(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// "just now", "3 min ago", "2 h ago", "5 days ago".
pub(crate) fn ago(elapsed: Duration) -> String {
    let secs = elapsed.as_secs();
    match secs {
        0..=44 => tr("just now").to_owned(),
        45..=3_599 => format!("{} {}", (secs + 30) / 60, tr("min ago")),
        3_600..=86_399 => format!("{} {}", secs / 3_600, tr("h ago")),
        _ => format!("{} {}", secs / 86_400, tr("days ago")),
    }
}

/// A name usable as a DNS host label: lower case letters, digits and single
/// hyphens, never empty.
pub(crate) fn host_label(name: &str) -> String {
    let mut label = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            label.push(c.to_ascii_lowercase());
        } else if !label.is_empty() && !label.ends_with('-') {
            label.push('-');
        }
    }
    let label = label.trim_matches('-');
    let label: String = label.chars().take(40).collect();
    if label.is_empty() {
        "fades".to_owned()
    } else {
        format!("fades-{label}")
    }
}

/// What kind of trouble a sync ended in, for the choice of advice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FailureKind {
    /// The computer does not know this device (forgotten there, or never paired).
    NotPaired,
    /// A deck is playing on the computer.
    Busy,
    /// The device may not use the local network (iPadOS asks once).
    LocalNetwork,
    /// The computer could not be reached or was lost on the way: the next
    /// pull continues where this one stopped.
    Interrupted,
    /// The computer showed another identity than the one paired.
    Identity,
    /// The user stopped it.
    Cancelled,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Failure {
    pub kind: FailureKind,
    pub message: String,
}

/// What an error means to the user. `ios`: a refused connection there is most
/// likely the local-network permission.
pub(crate) fn describe(error: &Error, ios: bool) -> Failure {
    use std::io::ErrorKind as K;
    let (kind, text) = match error {
        Error::Unpaired => (
            FailureKind::NotPaired,
            "The computer does not know this device any more. Pair with it again.",
        ),
        Error::Busy(_) => (
            FailureKind::Busy,
            "A deck is playing on the computer. Try again when the set is over.",
        ),
        Error::Stopped => (FailureKind::Cancelled, "Stopped."),
        Error::StorageFull => (
            FailureKind::Other,
            "This device is out of space. Free some and copy again: what arrived is kept.",
        ),
        Error::Tls(_) => (
            FailureKind::Identity,
            "The computer showed a different identity than the one paired. Pair with it again.",
        ),
        Error::NoAddress(_) => (
            FailureKind::Interrupted,
            "The computer was not found on this network. Is it on, with Let my other devices sync from this computer switched on?",
        ),
        Error::Io(e)
            if ios
                && matches!(
                    e.kind(),
                    K::PermissionDenied | K::HostUnreachable | K::NetworkUnreachable
                ) =>
        {
            (
                FailureKind::LocalNetwork,
                "Fades may not use the local network. Allow it in Settings, Fades, Local Network.",
            )
        }
        Error::Io(_) | Error::Closed | Error::Timeout => (
            FailureKind::Interrupted,
            "Cannot reach the computer, or the connection was lost. Pull again to go on where it stopped.",
        ),
        Error::Refused(message) => {
            return Failure {
                kind: FailureKind::Other,
                message: format!("{} {message}", tr("The computer refused:")),
            };
        }
        other => {
            return Failure {
                kind: FailureKind::Other,
                message: other.to_string(),
            };
        }
    };
    Failure {
        kind,
        message: tr(text).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_deck_playing_refuses_and_a_quiet_deck_allows() {
        let said = refusal_reason(true).unwrap();
        assert!(said.contains("deck is playing"));
        // Nothing starts by itself after the set: it never says it waits.
        assert!(!said.contains("waits") && said.contains("again"), "{said}");
        assert_eq!(refusal_reason(false), None);
    }

    #[test]
    fn counts_and_times_read_plainly() {
        assert_eq!(group_digits(0), "0");
        assert_eq!(group_digits(999), "999");
        assert_eq!(group_digits(21_336), "21,336");
        assert_eq!(group_digits(1_000_000), "1,000,000");
        assert_eq!(ago(Duration::from_secs(10)), "just now");
        assert_eq!(ago(Duration::from_secs(180)), "3 min ago");
        assert_eq!(ago(Duration::from_secs(7_300)), "2 h ago");
        assert_eq!(ago(Duration::from_hours(72)), "3 days ago");
    }

    #[test]
    fn a_device_name_becomes_a_host_label() {
        assert_eq!(host_label("Studio Mac"), "fades-studio-mac");
        assert_eq!(host_label("  --Mac's  (2) "), "fades-mac-s-2");
        assert_eq!(host_label("日本語"), "fades");
        assert_eq!(host_label(""), "fades");
        assert!(host_label(&"a".repeat(200)).len() <= 46);
    }

    #[test]
    fn errors_read_as_advice() {
        let kind = |e: Error, ios| describe(&e, ios).kind;
        assert_eq!(kind(Error::Unpaired, false), FailureKind::NotPaired);
        assert_eq!(kind(Error::Busy("x".into()), false), FailureKind::Busy);
        assert_eq!(kind(Error::Closed, false), FailureKind::Interrupted);
        assert_eq!(kind(Error::Timeout, false), FailureKind::Interrupted);
        assert_eq!(kind(Error::Tls("x".into()), false), FailureKind::Identity);
        assert_eq!(kind(Error::Stopped, false), FailureKind::Cancelled);
        assert_eq!(
            kind(Error::NoAddress("h".into()), false),
            FailureKind::Interrupted
        );
        let denied = || Error::Io(std::io::Error::from(std::io::ErrorKind::PermissionDenied));
        assert_eq!(kind(denied(), true), FailureKind::LocalNetwork);
        assert_eq!(
            kind(denied(), false),
            FailureKind::Interrupted,
            "only iPadOS asks"
        );
        assert!(
            describe(&Error::Busy("x".into()), false)
                .message
                .contains("deck is playing")
        );
        assert!(
            describe(&Error::Refused("no".into()), false)
                .message
                .ends_with("no")
        );
    }
}

//! Whether the device runs on its battery, for idle sleep
//! (`idle_sleep`). Only a clear "on battery" counts: a device with no
//! battery, a source that cannot tell, Windows and Linux (no safe call is
//! used there) all read as on mains, so such a device never sleeps by this.
//!
//! The Mac asks the system's power-source service (`iokit`); iOS asks
//! `UIKit` for the battery state, as the status readout does.

#[cfg(target_os = "macos")]
mod iokit;

/// Whether `supply`, the power-source service's name for the supply in
/// use ("AC Power", "Battery Power", "UPS Power"), is the battery.
#[cfg(any(target_os = "macos", test))]
fn is_battery(supply: &str) -> bool {
    supply == "Battery Power"
}

/// Where the answer comes from (the wiring tests swap it).
pub(crate) type Source = fn() -> bool;

/// Whether the device runs on its battery now.
#[cfg(target_os = "macos")]
pub(crate) fn on_battery() -> bool {
    iokit::supply().is_some_and(|supply| is_battery(&supply))
}

/// Whether the device runs on its battery now: not charging or full.
#[cfg(target_os = "ios")]
pub(crate) fn on_battery() -> bool {
    crate::status_bar::system()
        .battery
        .is_some_and(|battery| !battery.charging)
}

/// Whether the device runs on its battery now: not asked here.
#[cfg(not(any(target_os = "macos", target_os = "ios")))]
pub(crate) fn on_battery() -> bool {
    false
}

/// A source that is always on mains (tests; a device that cannot tell).
#[cfg(test)]
pub(crate) fn mains() -> bool {
    false
}

/// A source that is always on battery (tests).
#[cfg(test)]
pub(crate) fn battery() -> bool {
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_battery_supply_counts() {
        assert!(is_battery("Battery Power"));
        assert!(!is_battery("AC Power"));
        assert!(!is_battery("UPS Power"));
        assert!(!is_battery(""));
    }
}

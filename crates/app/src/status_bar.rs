//! The clock and the battery on the phone's hub: the app hides the system's
//! status bar to gain room, so the two small readouts stand under MASTER.
//! What they show is pure (`clock_label`, `battery_label`, `battery_ink`);
//! where it comes from is a [`Source`], fixed in the tests.

use std::time::Duration;

use crate::toolkit::ink::Ink;

/// The local time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Clock {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

/// The battery: its level in percent and whether it is charging.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Battery {
    pub percent: u8,
    pub charging: bool,
}

/// What the system says now; a part it cannot tell is `None`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Status {
    pub clock: Option<Clock>,
    pub battery: Option<Battery>,
}

/// Where the status comes from.
pub(crate) type Source = fn() -> Status;

/// At or under this level, off the charger, the battery is a warning.
pub(crate) const LOW_PERCENT: u8 = 20;
/// Up to this level the battery reads as getting low (warning ink).
pub(crate) const HALF_PERCENT: u8 = 50;

/// "13:37", 24 hours.
pub(crate) fn clock_label(clock: Clock) -> String {
    format!("{:02}:{:02}", clock.hour, clock.minute)
}

/// "82%", with a "+" in front while charging.
pub(crate) fn battery_label(battery: Battery) -> String {
    let mark = if battery.charging { "+" } else { "" };
    format!("{mark}{}%", battery.percent)
}

/// The battery's ink by its state of charge: good while charging or above
/// half, a warning up to half, danger at the low level.
pub(crate) fn battery_ink(battery: Battery) -> Ink {
    if battery.charging || battery.percent > HALF_PERCENT {
        Ink::Good
    } else if battery.percent > LOW_PERCENT {
        Ink::Warn
    } else {
        Ink::Danger
    }
}

/// The time to the next minute's start, for the one repaint the clock needs.
pub(crate) fn until_next_minute(clock: Clock) -> Duration {
    Duration::from_secs(u64::from(60 - clock.second.min(59))) + Duration::from_millis(50)
}

/// What the device says: the time from the system's calendar (macOS and
/// iOS), the battery from `UIKit` (iOS). Elsewhere nothing.
pub(crate) fn system() -> Status {
    Status {
        clock: system_clock(),
        battery: system_battery(),
    }
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
fn system_clock() -> Option<Clock> {
    use objc2_foundation::{NSCalendar, NSCalendarUnit, NSDate};
    let parts = NSCalendar::currentCalendar().components_fromDate(
        NSCalendarUnit::Hour | NSCalendarUnit::Minute | NSCalendarUnit::Second,
        &NSDate::now(),
    );
    let part = |n: isize| u8::try_from(n).ok();
    Some(Clock {
        hour: part(parts.hour())?,
        minute: part(parts.minute())?,
        second: part(parts.second())?,
    })
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn system_clock() -> Option<Clock> {
    None
}

#[cfg(target_os = "ios")]
fn system_battery() -> Option<Battery> {
    use objc2::MainThreadMarker;
    use objc2_ui_kit::{UIDevice, UIDeviceBatteryState};
    let device = UIDevice::currentDevice(MainThreadMarker::new()?);
    device.setBatteryMonitoringEnabled(true);
    let level = device.batteryLevel();
    // -1 is "unknown" (a simulator, or monitoring just switched on).
    if !(0.0..=1.0).contains(&level) {
        return None;
    }
    let state = device.batteryState();
    Some(Battery {
        percent: (0..=100u8)
            .find(|p| f32::from(*p) >= level * 100.0 - 0.5)
            .unwrap_or(100),
        charging: state == UIDeviceBatteryState::Charging || state == UIDeviceBatteryState::Full,
    })
}

#[cfg(not(target_os = "ios"))]
fn system_battery() -> Option<Battery> {
    None
}

/// The tests' clock: 13:37:00, and no battery unless a test sets one.
#[cfg(test)]
pub(crate) fn fixed() -> Status {
    Status {
        clock: Some(Clock {
            hour: 13,
            minute: 37,
            second: 0,
        }),
        battery: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const fn battery(percent: u8, charging: bool) -> Battery {
        Battery { percent, charging }
    }

    #[test]
    fn the_labels_are_digits_and_a_charging_mark() {
        let clock = Clock {
            hour: 7,
            minute: 5,
            second: 0,
        };
        assert_eq!(clock_label(clock), "07:05");
        assert_eq!(battery_label(battery(82, false)), "82%");
        assert_eq!(battery_label(battery(82, true)), "+82%");
    }

    #[test]
    fn a_low_battery_off_the_charger_is_a_warning() {
        assert_eq!(battery_ink(battery(20, false)), Ink::Danger);
        assert_eq!(battery_ink(battery(5, false)), Ink::Danger);
        assert_eq!(battery_ink(battery(21, false)), Ink::Warn);
        assert_eq!(battery_ink(battery(50, false)), Ink::Warn);
        assert_eq!(battery_ink(battery(51, false)), Ink::Good);
        assert_eq!(battery_ink(battery(5, true)), Ink::Good);
    }

    #[test]
    fn the_repaint_waits_for_the_next_minute() {
        let at = |second| Clock {
            hour: 0,
            minute: 0,
            second,
        };
        assert_eq!(until_next_minute(at(0)), Duration::from_millis(60_050));
        assert_eq!(until_next_minute(at(59)), Duration::from_millis(1_050));
    }
}

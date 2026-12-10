//! What the system says about its own state, for the spike files: on an
//! iPhone or iPad the thermal state and Low Power Mode (`NSProcessInfo`);
//! elsewhere nothing.

use super::file::System;

/// The thermal state's name for its number (0 nominal to 3 critical).
pub fn thermal_name(state: i64) -> &'static str {
    match state {
        0 => "nominal",
        1 => "fair",
        2 => "serious",
        3 => "critical",
        _ => "unknown",
    }
}

/// The thermal state's number and Low Power Mode, now.
#[cfg(target_os = "ios")]
pub fn now() -> Option<(i64, bool)> {
    let info = objc2_foundation::NSProcessInfo::processInfo();
    Some((info.thermalState().0 as i64, info.isLowPowerModeEnabled()))
}

/// Not asked on this system.
#[cfg(not(target_os = "ios"))]
pub fn now() -> Option<(i64, bool)> {
    None
}

/// The state as a spike file has it.
pub fn describe((thermal, low_power): (i64, bool)) -> System {
    System {
        thermal: thermal_name(thermal).to_owned(),
        low_power,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_states_have_their_system_names() {
        assert_eq!(describe((1, true)).thermal, "fair");
        assert_eq!(thermal_name(3), "critical");
        assert_eq!(thermal_name(9), "unknown");
        assert_eq!(now().is_some(), cfg!(target_os = "ios"));
    }
}

//! What the person reads when there is no sound: which output, and what
//! happens next. The log keeps the technical reason.

use fades_engine::Error;

use crate::i18n::tr;

/// Why the audio did not start on `wanted` (none: the system's output).
pub(crate) fn no_start(error: &Error, wanted: Option<&str>) -> String {
    match (error, wanted) {
        (Error::DeviceNotFound(name), _) => format!("{name} {}", tr("is gone. Waiting for it.")),
        (Error::NoDevice, _) => tr("There is no sound output. Waiting for one.").to_owned(),
        (Error::UnsupportedFormat(_), _) => {
            tr("This sound output cannot be used. Choose another one.").to_owned()
        }
        (_, Some(name)) => format!("{name} {}", tr("does not answer. Fades keeps trying.")),
        (_, None) => tr("The sound output does not answer. Fades keeps trying.").to_owned(),
    }
}

/// The output stopped while the app ran: what is waited for.
pub(crate) fn lost(wanted: Option<&str>) -> String {
    wanted.map_or_else(
        || tr("The sound output is gone. Waiting for one.").to_owned(),
        |name| format!("{name} {}", tr("is gone. Waiting for it.")),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_chosen_that_is_not_there_is_said_to_be_gone() {
        let error = Error::DeviceNotFound("Interface".to_owned());
        let said = "Interface is gone. Waiting for it.";
        assert_eq!(no_start(&error, Some("Interface")), said);
        assert_eq!(lost(Some("Interface")), said);
    }

    #[test]
    fn the_technical_reason_is_never_shown() {
        for error in [
            Error::NoDevice,
            Error::RateUnavailable(44_100),
            Error::NotReady {
                rate: 0,
                channels: 0,
            },
        ] {
            for wanted in [None, Some("Interface")] {
                let text = no_start(&error, wanted);
                for jargon in ["backend", "Hz", "timed out", "channels", "engine"] {
                    assert!(!text.contains(jargon), "{text}");
                }
            }
        }
    }
}

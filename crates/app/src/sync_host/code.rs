//! What the Add a device fields take from a scanned QR code or the
//! clipboard: the device ID in it, checked.
//!
//! The QR code the Fades Sync page draws holds the device ID alone, in its
//! usual text form (`XXXXXXX-XXXXXXX-…`), with no prefix and no name: a
//! scan and a paste read the same text, and other sync programs' QR codes
//! of a device ID read the same way.

use fades_bep::DeviceId;

#[cfg(any(target_os = "ios", test))]
use crate::camera_scan::Scan;

/// The device ID in a scanned or pasted text, in its usual form. Spaces,
/// line breaks, dashes and lower case are tolerated; this device's own ID
/// is refused.
pub(crate) fn id_from_code(text: &str, own: Option<DeviceId>) -> Result<String, String> {
    let bare: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if bare.is_empty() {
        return Err("There is no device ID in it.".to_owned());
    }
    let id = DeviceId::parse(&bare).map_err(|e| format!("That is not a device ID: {e}"))?;
    if Some(id) == own {
        return Err(
            "That is this device's own ID. Scan or paste the ID shown on the other device."
                .to_owned(),
        );
    }
    Ok(id.to_string())
}

/// What the page does with the camera's answer: the ID for the field, a
/// notice to show, or nothing when the person cancelled.
#[cfg(any(target_os = "ios", test))]
pub(crate) fn after_scan(scan: &Scan, own: Option<DeviceId>) -> Option<Result<String, String>> {
    match scan {
        Scan::Code(text) => {
            Some(id_from_code(text, own).map_err(|why| format!("The QR code was read. {why}")))
        }
        Scan::Cancelled => None,
        Scan::Denied => Some(Err(
            "Fades may not use the camera. Allow it in the Settings app (Privacy & Security, \
             Camera), or type the ID."
                .to_owned(),
        )),
        Scan::NoCamera => Some(Err(
            "This device has no camera to scan with. Type or paste the ID.".to_owned(),
        )),
        Scan::Failed(why) => Some(Err(format!("The camera could not scan: {why}"))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id(n: u8) -> DeviceId {
        DeviceId::from_bytes([n; 32])
    }

    #[test]
    fn the_text_we_draw_reads_back_as_the_same_id() {
        let text = id(3).to_string();
        assert_eq!(id_from_code(&text, Some(id(1))), Ok(text));
    }

    #[test]
    fn spaces_line_breaks_case_and_missing_dashes_are_tolerated() {
        let text = id(3).to_string();
        let messy = format!(" {}\n", text.to_lowercase().replace('-', " "));
        assert_eq!(id_from_code(&messy, None), Ok(text.clone()));
        assert_eq!(id_from_code(&text.replace('-', ""), None), Ok(text));
    }

    #[test]
    fn other_texts_and_our_own_id_are_refused() {
        assert!(id_from_code("", None).is_err());
        assert!(id_from_code("  \n", None).is_err());
        assert!(id_from_code("https://example.org", None).is_err());
        let mut broken: Vec<char> = id(3).to_string().chars().collect();
        broken[0] = if broken[0] == 'A' { 'B' } else { 'A' };
        let broken: String = broken.into_iter().collect();
        assert!(id_from_code(&broken, None).is_err(), "check characters");
        let own = id(1);
        let refused = id_from_code(&own.to_string(), Some(own)).unwrap_err();
        assert!(refused.contains("own ID"), "{refused}");
    }

    #[test]
    fn each_answer_of_the_camera_has_its_outcome() {
        let text = id(3).to_string();
        assert_eq!(after_scan(&Scan::Code(text.clone()), None), Some(Ok(text)));
        assert_eq!(after_scan(&Scan::Cancelled, None), None);
        for scan in [
            Scan::Code("hello".to_owned()),
            Scan::Denied,
            Scan::NoCamera,
            Scan::Failed("busy".to_owned()),
        ] {
            assert!(matches!(after_scan(&scan, None), Some(Err(_))), "{scan:?}");
        }
    }
}

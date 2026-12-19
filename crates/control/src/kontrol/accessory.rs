//! The accessory link of a Kontrol controller on iOS, where apps cannot open
//! HID devices: the controller is reached as an external accessory, and sends
//! the same input reports as over HID, several to a frame.
//!
//! A frame is a five byte header (a two byte mark, the body's length on two
//! bytes, big end first, and a zero) followed by the body: the input reports
//! one after the other, each with its report id first, cut to the bytes the
//! controller uses.
//!
//! The lights go the other way in one frame of the same shape, under a mark
//! of their own: one id, then every light block of the controller's HID
//! layout, one after the other.

use std::sync::atomic::{AtomicBool, Ordering};

use crate::s4mk3::Layout;

/// Whether accessory links are used at all. Off, a controller is reached
/// through the bridge box only, as in a build without this module.
static ALLOWED: AtomicBool = AtomicBool::new(true);

/// Switches the accessory links on or off; a session that is open ends.
pub fn allow(on: bool) {
    ALLOWED.store(on, Ordering::Relaxed);
}

#[must_use]
pub fn allowed() -> bool {
    ALLOWED.load(Ordering::Relaxed)
}

/// The link to use now: none while the links are switched off.
#[must_use]
pub fn usable(link: Option<Link>, allowed: bool) -> Option<Link> {
    link.filter(|_| allowed)
}

#[cfg(target_os = "ios")]
pub(crate) mod session;

/// What a controller's accessory link carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Link {
    /// The protocol name the controller announces to the system. The app's
    /// `Info.plist` must list it (`scripts/ios-bundle.sh`).
    pub protocol: &'static str,
    /// The sizes of the input reports in a frame's body, in order.
    pub reports: &'static [usize],
    /// The id that opens the body of a frame of lights.
    pub lights: u8,
}

/// The S4 MK2: its buttons and jog wheels (report 1), then its encoders,
/// knobs and faders (report 2).
const S4_MK2: Link = Link {
    protocol: "com.native-instruments.traktordj.kontrols4mk2",
    reports: &[20, 79],
    lights: 0x83,
};

const MARK: [u8; 2] = [0x33, 0xC3];
/// The mark of a frame of lights, sent to the controller.
const LIGHTS_MARK: [u8; 2] = [0xB3, 0xC3];
const HEADER: usize = 5;

/// The accessory link of `layout`'s controller, when it has one we can read.
#[must_use]
pub fn link(layout: &Layout) -> Option<Link> {
    let s4_mk2 = (super::s4mk2::VENDOR_ID, super::s4mk2::PRODUCT_ID);
    ((layout.vendor_id, layout.product_id) == s4_mk2).then_some(S4_MK2)
}

/// The bodies of the complete frames at the start of `bytes`, and how many
/// bytes they took. Bytes before a frame's mark are skipped; an incomplete
/// frame at the end is left for the next read.
#[must_use]
pub fn split(bytes: &[u8]) -> (Vec<&[u8]>, usize) {
    let mut bodies = Vec::new();
    let mut at = 0;
    loop {
        let rest = &bytes[at..];
        let Some(start) = rest.windows(MARK.len()).position(|w| w == MARK) else {
            // Keep a last byte that may be the first half of a mark.
            let keep = usize::from(rest.last() == Some(&MARK[0]));
            return (bodies, bytes.len() - keep);
        };
        let frame = &rest[start..];
        let Some(length) = frame.get(2..4) else {
            return (bodies, at + start);
        };
        let end = HEADER + usize::from(u16::from_be_bytes([length[0], length[1]]));
        let Some(body) = frame.get(HEADER..end) else {
            return (bodies, at + start);
        };
        bodies.push(body);
        at += start + end;
    }
}

/// The input reports in a frame's `body`, or `None` when the body is not the
/// size `link` describes.
#[must_use]
pub fn reports<'a>(body: &'a [u8], link: &Link) -> Option<Vec<&'a [u8]>> {
    if body.len() != link.reports.iter().sum::<usize>() {
        return None;
    }
    let mut rest = body;
    Some(
        link.reports
            .iter()
            .map(|&size| {
                let (report, after) = rest.split_at(size);
                rest = after;
                report
            })
            .collect(),
    )
}

/// The frame that sets every light of `layout`'s controller from `leds`, its
/// light blocks one after the other. Missing bytes are sent dark and extra
/// ones left out, so the frame always has the size the controller expects.
#[must_use]
pub fn lights(link: &Link, layout: &Layout, leds: &[u8]) -> Vec<u8> {
    let size: usize = layout.led_reports.iter().map(|&(_, len)| len).sum();
    let length = u16::try_from(size + 1).unwrap_or(u16::MAX).to_be_bytes();
    let mut frame = Vec::with_capacity(HEADER + 1 + size);
    frame.extend_from_slice(&LIGHTS_MARK);
    frame.extend_from_slice(&length);
    frame.extend_from_slice(&[0, link.lights]);
    frame.extend(leds.iter().copied().chain(std::iter::repeat(0)).take(size));
    frame
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_link_is_unused_while_the_links_are_switched_off() {
        let link = Some(super::S4_MK2);
        assert_eq!(super::usable(link, true), link);
        assert_eq!(super::usable(link, false), None);
        assert_eq!(super::usable(None, true), None);
    }

    use super::*;
    use crate::kontrol::s4mk2;
    use crate::s4mk3::Decoder;
    use crate::{Input, InputEvent};

    fn frame(body: &[u8]) -> Vec<u8> {
        let length = u16::try_from(body.len()).unwrap().to_be_bytes();
        [&MARK[..], &length, &[0], body].concat()
    }

    /// A frame's body as the S4 MK2 sends it at rest: report 1, then report 2.
    fn body() -> Vec<u8> {
        let mut body = vec![0u8; 99];
        body[0] = 0x01;
        body[20] = 0x02;
        body
    }

    #[test]
    fn the_s4_mk2_has_a_link_and_other_controllers_none() {
        assert_eq!(link(&s4mk2::LAYOUT), Some(S4_MK2));
        assert_eq!(link(&crate::kontrol::z1::LAYOUT), None);
    }

    #[test]
    fn the_bundle_script_lists_the_protocol() {
        let script = include_str!("../../../../scripts/ios-bundle.sh");
        assert!(script.contains(S4_MK2.protocol));
    }

    #[test]
    fn frames_split_one_after_the_other() {
        let bytes = [frame(&[1, 2, 3]), frame(&[4])].concat();
        let (bodies, used) = split(&bytes);
        assert_eq!(bodies, vec![&[1u8, 2, 3][..], &[4][..]]);
        assert_eq!(used, bytes.len());
    }

    #[test]
    fn an_incomplete_frame_waits_for_the_rest() {
        let whole = frame(&[1, 2, 3]);
        for cut in 0..whole.len() {
            let (bodies, used) = split(&whole[..cut]);
            assert!(bodies.is_empty(), "cut at {cut}");
            assert_eq!(used, 0, "cut at {cut}");
        }
        let bytes = [frame(&[9]), whole[..4].to_vec()].concat();
        let (bodies, used) = split(&bytes);
        assert_eq!(bodies, vec![&[9u8][..]]);
        assert_eq!(used, frame(&[9]).len());
    }

    #[test]
    fn bytes_before_a_mark_are_skipped() {
        let bytes = [vec![7, 7, 0x33], frame(&[5])].concat();
        let (bodies, used) = split(&bytes);
        assert_eq!(bodies, vec![&[5u8][..]]);
        assert_eq!(used, bytes.len());
        assert_eq!(split(&[7, 7, 7]), (Vec::new(), 3));
        assert_eq!(split(&[7, 7, 0x33]), (Vec::new(), 2));
    }

    #[test]
    fn a_body_gives_the_two_reports() {
        let body = body();
        let reports = reports(&body, &S4_MK2).unwrap();
        assert_eq!(reports.len(), 2);
        assert_eq!((reports[0].len(), reports[0][0]), (20, 0x01));
        assert_eq!((reports[1].len(), reports[1][0]), (79, 0x02));
        assert_eq!(super::reports(&body[1..], &S4_MK2), None);
    }

    #[test]
    fn the_lights_go_out_in_one_frame() {
        // The S4 MK2's three light blocks hold 52, 62 and 60 bytes.
        let leds: Vec<u8> = (0..174u8).collect();
        let frame = lights(&S4_MK2, &s4mk2::LAYOUT, &leds);
        assert_eq!(frame[..6], [0xB3, 0xC3, 0x00, 0xAF, 0x00, 0x83]);
        assert_eq!(frame[6..], leds[..]);
    }

    #[test]
    fn a_frame_of_lights_always_has_its_full_size() {
        let short = lights(&S4_MK2, &s4mk2::LAYOUT, &[0x7F; 3]);
        assert_eq!(short.len(), 6 + 174);
        assert_eq!(short[6..10], [0x7F, 0x7F, 0x7F, 0]);
        let long = lights(&S4_MK2, &s4mk2::LAYOUT, &[0x7F; 300]);
        assert_eq!(long.len(), 6 + 174);
    }

    fn decode(decoder: &mut Decoder, body: &[u8]) -> Vec<InputEvent> {
        let bytes = frame(body);
        let (bodies, _) = split(&bytes);
        bodies
            .into_iter()
            .filter_map(|b| reports(b, &S4_MK2))
            .flatten()
            .flat_map(|report| decoder.decode(report))
            .collect()
    }

    #[test]
    fn a_frame_reaches_the_s4_mk2_controls() {
        let mut decoder = Decoder::new(&s4mk2::LAYOUT);
        decode(&mut decoder, &body());
        // Left PLAY is report 1's byte 0x0D, bit 0.
        let mut pressed = body();
        pressed[0x0D] = 0x01;
        let events = decode(&mut decoder, &pressed);
        let play = Input::Hid("Left.Play".into());
        assert!(
            events
                .iter()
                .any(|e| e.input == play && e.pressed == Some(true)),
            "{events:?}"
        );
        // The crossfader is report 2's bytes 0x07 and 0x08.
        let mut moved = body();
        moved[20 + 0x07] = 0xFF;
        moved[20 + 0x08] = 0x0F;
        let events = decode(&mut decoder, &moved);
        let crossfader = Input::Hid("Mixer.Xfader".into());
        assert!(events.iter().any(|e| e.input == crossfader), "{events:?}");
    }
}

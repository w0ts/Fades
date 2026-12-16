use std::sync::LazyLock;

use super::{analog, button, encoder, jog, level_meter, loop_display};
use crate::feedback::Feedback;
use crate::poti::StoredCalibration;
use crate::s4mk3::{Analog, Button, Decoder, Encoder, Jog, Layout, Leds};

pub const NAME: &str = "Kontrol S4 MK2";
pub const SOURCE: &str = "S4 MK2";
pub const VENDOR_ID: u16 = 0x17CC;
pub const PRODUCT_ID: u16 = 0x1310;

const LED_REPORTS: &[(u8, usize)] = &[(0x80, 52), (0x81, 62), (0x82, 60)];
const R80: usize = 0;
const R81: usize = 52;
const R82: usize = 114;
/// A one-colour button lit bright or dim (`led_language`).
const SINGLE: Option<(u8, u8)> = Some((led_language::BRIGHT, led_language::DIM));
const METER_ON: u8 = 0x7F;
/// The light byte that sets the brightness of the main out level meter,
/// which the device drives from the audio itself.
pub(crate) const MAIN_OUT_BRIGHTNESS: usize = at(R80, 0x2A);
pub(crate) const FULL: u8 = 0x7F;
/// Sent once at every connect: feature report 0xF0 at full in all 36
/// places sets the brightness of the lights the device drives itself, the
/// main out level meter among them.
pub(crate) const FULL_BRIGHTNESS: [u8; 37] = {
    let mut report = [0x7F; 37];
    report[0] = 0xF0;
    report
};
const JOG_STEPS: f64 = 1024.0;

const fn at(base: usize, offset: usize) -> usize {
    base + offset - 1
}

fn b(name: impl Into<String>, byte: usize, mask: u8, led: usize) -> Button {
    button(name, byte, mask, Some(led), SINGLE)
}

fn plain(name: impl Into<String>, byte: usize, mask: u8) -> Button {
    button(name, byte, mask, None, None)
}

fn led_only(name: &str, bit: u8, led: usize) -> Button {
    Button {
        name: name.to_owned(),
        byte: 0,
        bit,
        led: Some(led),
        single: SINGLE,
        rgb: None,
    }
}

fn pad(name: impl Into<String>, byte: usize, mask: u8, rgb: usize) -> Button {
    Button {
        rgb: Some(at(R81, rgb)),
        ..button(name, byte, mask, None, None)
    }
}

#[allow(clippy::too_many_lines)]
fn buttons() -> Vec<Button> {
    let mut v = vec![
        b("Left.Shift", 0x0D, 0x08, at(R81, 0x1D)),
        b("Left.Sync", 0x0D, 0x04, at(R81, 0x1E)),
        b("Left.Cue", 0x0D, 0x02, at(R81, 0x1F)),
        b("Left.Play", 0x0D, 0x01, at(R81, 0x20)),
        b("Left.Loop.Out", 0x0E, 0x08, at(R81, 0x2A)),
        b("Left.Loop.In", 0x0E, 0x04, at(R81, 0x29)),
        b("Left.Transport Mode.Flux", 0x0E, 0x02, at(R81, 0x39)),
        b("Left.Tempo Reset", 0x0E, 0x01, at(R81, 0x2F)),
        plain("Left.Loop.Push", 0x13, 0x02),
        plain("Left.Loop.Active", 0x13, 0x01),
        plain("Left.Jog.Touch", 0x11, 0x01),
        // The DECK C button's own light; the deck letters A and C beside the
        // loop display are separate lights (`DECK_LETTERS`, Display.Deck C/D).
        b("Left.Deck Select", 0x0F, 0x20, at(R82, 0x13)),
        led_only("Left.Display.Deck C/D", 1, at(R81, 0x31)),
        b("Left.Load", 0x0F, 0x10, at(R82, 0x14)),
        b("Left.FX.Button 1", 0x12, 0x80, at(R82, 0x01)),
        b("Left.FX.Button 2", 0x12, 0x40, at(R82, 0x02)),
        b("Left.FX.Button 3", 0x12, 0x20, at(R82, 0x03)),
        b("Left.FX.Button 4", 0x12, 0x10, at(R82, 0x04)),
        b("Left.FX.Mode", 0x11, 0x08, at(R82, 0x11)),
        b("Right.Shift", 0x0C, 0x08, at(R81, 0x25)),
        b("Right.Sync", 0x0C, 0x04, at(R81, 0x26)),
        b("Right.Cue", 0x0C, 0x02, at(R81, 0x27)),
        b("Right.Play", 0x0C, 0x01, at(R81, 0x28)),
        b("Right.Loop.Out", 0x0B, 0x08, at(R81, 0x2C)),
        b("Right.Loop.In", 0x0B, 0x04, at(R81, 0x2B)),
        b("Right.Transport Mode.Flux", 0x0B, 0x02, at(R81, 0x3B)),
        b("Right.Tempo Reset", 0x0B, 0x01, at(R81, 0x35)),
        plain("Right.Loop.Push", 0x13, 0x10),
        plain("Right.Loop.Active", 0x13, 0x08),
        plain("Right.Jog.Touch", 0x11, 0x02),
        b("Right.Deck Select", 0x0A, 0x20, at(R82, 0x16)),
        led_only("Right.Display.Deck C/D", 2, at(R81, 0x37)),
        b("Right.Load", 0x0A, 0x10, at(R82, 0x15)),
        b("Right.FX.Button 1", 0x10, 0x08, at(R82, 0x0D)),
        b("Right.FX.Button 2", 0x10, 0x04, at(R82, 0x0E)),
        b("Right.FX.Button 3", 0x10, 0x02, at(R82, 0x0F)),
        b("Right.FX.Button 4", 0x10, 0x01, at(R82, 0x10)),
        b("Right.FX.Mode", 0x11, 0x04, at(R82, 0x12)),
        b("Mixer.A.Cue", 0x0F, 0x40, at(R82, 0x18)),
        b("Mixer.B.Cue", 0x0A, 0x40, at(R82, 0x19)),
        b("Mixer.C.Cue", 0x0F, 0x80, at(R82, 0x17)),
        b("Mixer.D.Cue", 0x0A, 0x80, at(R82, 0x1A)),
        plain("Mixer.A.Gain Push", 0x11, 0x20),
        plain("Mixer.B.Gain Push", 0x11, 0x40),
        plain("Mixer.C.Gain Push", 0x11, 0x10),
        plain("Mixer.D.Gain Push", 0x11, 0x80),
        b("Mixer.A.FX Assign 1", 0x12, 0x02, at(R82, 0x07)),
        b("Mixer.B.FX Assign 1", 0x10, 0x80, at(R82, 0x09)),
        b("Mixer.C.FX Assign 1", 0x12, 0x08, at(R82, 0x05)),
        b("Mixer.D.FX Assign 1", 0x10, 0x20, at(R82, 0x0B)),
        b("Mixer.A.FX Assign 2", 0x12, 0x01, at(R82, 0x08)),
        b("Mixer.B.FX Assign 2", 0x10, 0x40, at(R82, 0x0A)),
        b("Mixer.C.FX Assign 2", 0x12, 0x04, at(R82, 0x06)),
        b("Mixer.D.FX Assign 2", 0x10, 0x10, at(R82, 0x0C)),
        plain("Mixer.Browse.Push", 0x13, 0x04),
        b("Mixer.Preview", 0x0F, 0x01, at(R81, 0x3D)),
        b("Mixer.LoopRec.Record", 0x0F, 0x04, at(R80, 0x34)),
        // Read from the device: SIZE and PLAY beside REC, UNDO above PLAY
        // (named Delete in mapping files), MASTER between SNAP and QUANT.
        plain("Mixer.LoopRec.Size", 0x0F, 0x08),
        plain("Mixer.LoopRec.Play", 0x0F, 0x02),
        plain("Mixer.LoopRec.Delete", 0x0A, 0x01),
        b("Mixer.Master Button", 0x0A, 0x04, at(R80, 0x30)),
        b("Mixer.Quant", 0x0A, 0x08, at(R80, 0x31)),
        // Its light sits left of MASTER's (0x30), as QUANT's is right of it.
        b("Mixer.Snap", 0x0A, 0x02, at(R80, 0x2F)),
        led_only("Mixer.A.Loaded", 3, at(R80, 0x10)),
        led_only("Mixer.B.Loaded", 4, at(R80, 0x18)),
        led_only("Mixer.C.Loaded", 5, at(R80, 0x08)),
        led_only("Mixer.D.Loaded", 6, at(R80, 0x20)),
    ];
    for (side, byte, masks, rgb, remix_byte, remix_led) in [
        ("Left", 0x0D, [0x80u8, 0x40, 0x20, 0x10], 0x01, 0x0E, 0x19),
        ("Right", 0x0C, [0x80, 0x40, 0x20, 0x10], 0x0D, 0x0B, 0x21),
    ] {
        for (i, mask) in masks.into_iter().enumerate() {
            v.push(pad(
                format!("{side}.Pads.{}", i + 1),
                byte,
                mask,
                rgb + 3 * i,
            ));
            v.push(b(
                format!("{side}.Remix.{}", i + 1),
                remix_byte,
                mask,
                at(R81, remix_led + i),
            ));
        }
    }
    v
}

/// The MASTER knob: it sets the controller's own audio output in hardware,
/// so the app neither reads nor maps it.
pub(crate) const MASTER: &str = "Mixer.Master";

const ANALOGS: &[Analog] = &[
    analog("Left.Tempo", 0x09),
    analog("Right.Tempo", 0x0B),
    analog("Mixer.Xfader", 0x07),
    analog("Mixer.Cue Mix", 0x0D),
    analog("Mixer.A.Volume", 0x37),
    analog("Mixer.B.Volume", 0x39),
    analog("Mixer.C.Volume", 0x3B),
    analog("Mixer.D.Volume", 0x3D),
    analog("Mixer.A.Mixer FX.Amount", 0x1D),
    analog("Mixer.B.Mixer FX.Amount", 0x25),
    analog("Mixer.C.Mixer FX.Amount", 0x2D),
    analog("Mixer.D.Mixer FX.Amount", 0x35),
    analog("Mixer.A.EQ.Low", 0x1B),
    analog("Mixer.A.EQ.Mid", 0x19),
    analog("Mixer.A.EQ.High", 0x17),
    analog("Mixer.B.EQ.Low", 0x23),
    analog("Mixer.B.EQ.Mid", 0x21),
    analog("Mixer.B.EQ.High", 0x1F),
    analog("Mixer.C.EQ.Low", 0x2B),
    analog("Mixer.C.EQ.Mid", 0x29),
    analog("Mixer.C.EQ.High", 0x27),
    analog("Mixer.D.EQ.Low", 0x33),
    analog("Mixer.D.EQ.Mid", 0x31),
    analog("Mixer.D.EQ.High", 0x2F),
    analog("Left.FX.Knob 1", 0x3F),
    analog("Left.FX.Knob 2", 0x41),
    analog("Left.FX.Knob 3", 0x43),
    analog("Left.FX.Knob 4", 0x45),
    analog("Right.FX.Knob 1", 0x47),
    analog("Right.FX.Knob 2", 0x49),
    analog("Right.FX.Knob 3", 0x4B),
    analog("Right.FX.Knob 4", 0x4D),
];

const ENCODERS: &[Encoder] = &[
    encoder("Left.Move.Turn", 0x01, false),
    encoder("Left.Loop.Turn", 0x01, true),
    encoder("Mixer.Browse.Turn", 0x02, false),
    encoder("Right.Move.Turn", 0x02, true),
    encoder("Right.Loop.Turn", 0x03, false),
    encoder("Mixer.A.Gain", 0x03, true),
    encoder("Mixer.B.Gain", 0x04, false),
    encoder("Mixer.C.Gain", 0x04, true),
    encoder("Mixer.D.Gain", 0x05, false),
];

const JOGS: &[Jog] = &[
    jog("Left.Jog.Turn", 0x01, 8),
    jog("Right.Jog.Turn", 0x05, 8),
];

const INITIAL_REPORTS: &[(u8, usize)] = &[(0x01, 32), (0x02, 80)];

static CALIBRATION: StoredCalibration = StoredCalibration {
    reports: &[0xD0, 0xD1, 0xD2, 0xD3, 0xD4, 0xD5],
    product_id: PRODUCT_ID,
    first_entry: 0x0E,
    with_centre: &[
        28, 29, 30, 31, 32, 33, 34, 35, 11, 15, 19, 23, 10, 14, 18, 22, 9, 13, 17, 21, 8, 12, 16,
        20, 7,
    ],
    faders: &[24, 25, 26, 27, 1, 2, 0],
    no_centre: &[24, 25, 26, 27, 1, 2, 0],
    first_analog: 0x07,
};

const METER_FIRST: [usize; 4] = [0x09, 0x11, 0x01, 0x19];
const METER_SEGMENTS: usize = 6;
const MASTER_PEAK: [usize; 2] = [0x3B, 0x3C];

const LOOP_DISPLAY: [usize; 2] = [0x1B, 0x2B];
const SEGMENT_ON: u8 = 0x7F;
/// The letters A (left) and B (right) beside each loop display: lit while
/// the side plays its upper deck, dim on C / D.
const DECK_LETTERS: [usize; 2] = [at(R81, 0x2E), at(R81, 0x34)];

fn deck_leds(feedback: &Feedback, decoder: &Decoder, layer: [usize; 2], leds: &mut Leds) {
    for (&deck, &led) in layer.iter().zip(&DECK_LETTERS) {
        if let (Some(byte), Some((on, off))) = (leds.0.get_mut(led), SINGLE) {
            *byte = if deck < 2 { on } else { off };
        }
    }
    let phase = loop_display::phase_ms();
    for (&deck, &first) in layer.iter().zip(&LOOP_DISPLAY) {
        let d = &feedback.decks[deck];
        let digits = loop_display::loop_display(d.loop_size, d.loop_active, d.live, phase);
        loop_display::write_digits(&mut leds.0, at(R82, first), digits, SEGMENT_ON);
    }
    stem_leds(feedback, decoder, layer, leds);
}

/// On a side whose deck has stems the remix slot buttons show them: lit
/// while the stem plays, dim while it is muted.
fn stem_leds(feedback: &Feedback, decoder: &Decoder, layer: [usize; 2], leds: &mut Leds) {
    for (&deck, side) in layer.iter().zip(["Left", "Right"]) {
        let Some(stems) = feedback.decks[deck].stems else {
            continue;
        };
        for (slot, stem) in stems.iter().enumerate().take(4) {
            if let Some(led) = decoder.led(&format!("{side}.Remix.{}", slot + 1)) {
                leds.0[led] = led_language::Level::of(true, !stem.muted).byte();
            }
        }
    }
}

/// The remix slot buttons show the sample deck of the lower layer.
pub(super) fn remix_leds(
    feedback: &Feedback,
    decoder: &Decoder,
    layer: [usize; 2],
    leds: &mut Leds,
    on: u8,
) {
    for (i, side) in ["Left", "Right"].into_iter().enumerate() {
        let slots = (layer[i] >= 2)
            .then(|| feedback.decks[i + 2].sample_deck)
            .flatten();
        for slot in 0..4 {
            if let Some(led) = decoder.led(&format!("{side}.Remix.{}", slot + 1)) {
                let state = slots.map_or(0, |s| s.slots[slot].state.min(4));
                leds.0[led] = remix_led(state, on);
            }
        }
    }
}

fn remix_led(state: u8, on: u8) -> u8 {
    u8::try_from(u32::from(state.min(4)) * u32::from(on) / 4).unwrap_or(on)
}

fn meter_leds(feedback: &Feedback, _decoder: &Decoder, leds: &mut Leds) {
    for (ch, &first) in METER_FIRST.iter().enumerate() {
        level_meter(
            &mut leds.0,
            at(R80, first),
            METER_SEGMENTS,
            feedback.channels[ch].level,
            METER_ON,
        );
    }
    for (side, &offset) in MASTER_PEAK.iter().enumerate() {
        leds.0[at(R82, offset)] = if feedback.master_level[side] > 1.0 {
            METER_ON
        } else {
            0
        };
    }
}

mod family;
pub mod led_language;
pub mod pad_mode;
mod stock;

pub(super) use family::{rows as family_mappings, shifted as family_shifted};
pub(crate) use stock::{PICKER, side_shifted};
use stock::{default_mappings, shifted};

/// The mixer channel a control belongs to, as its index.
pub(crate) fn channel(name: &str) -> Option<usize> {
    let (channel, _) = name.strip_prefix("Mixer.")?.split_once('.')?;
    ["A", "B", "C", "D"].iter().position(|&c| c == channel)
}

pub static LAYOUT: LazyLock<Layout> = LazyLock::new(|| Layout {
    name: NAME,
    source: SOURCE,
    vendor_id: VENDOR_ID,
    product_id: PRODUCT_ID,
    buttons: buttons(),
    switches: &[],
    analogs: ANALOGS,
    encoders: ENCODERS,
    erps: &[],
    jogs: JOGS,
    jog_steps_per_turn: JOG_STEPS,
    analog_report: 0x02,
    jog_report: 0x01,
    encoder_report: 0x02,
    led_reports: LED_REPORTS,
    meter_report: None,
    initial_reports: INITIAL_REPORTS,
    motors: false,
    sound_card: None,
    calibration: &[],
    stored_calibration: Some(&CALIBRATION),
    rings: false,
    screens: None,
    tempo_leds: None,
    wheel_leds: None,
    strip_leds: None,
    meters: None,
    meter_leds: Some(meter_leds),
    deck_leds: Some(deck_leds),
    // MASTER sets the controller's own audio output in hardware; the
    // app does not read it.
    hardware_main: false,
    default_mappings,
    shifted,
    modifier_hooks: None,
    upgrade: None,
    jog_button_toggles_touch: false,
    samples_button_stems: false,
    samples_button_toggles: false,
    fx_select_toggles: false,
    mx2_transport: false,
    shared_shift: false,
    connect_reports: &[],
    touch_strips: &[],
    displays: None,
});

pub fn start(
    events: crate::controller::EventSender,
    wake: crate::controller::Waker,
) -> Result<Box<dyn crate::controller::Controller>, String> {
    crate::s4mk3::driver::start_with(&LAYOUT, events, wake)
}

/// The driver with no controller behind it: it maps and lights as for a
/// plugged one (it says it is connected, from the moment it is handed
/// back) but reaches no device, for tests of the app around it.
pub fn offline(
    events: crate::controller::EventSender,
    wake: crate::controller::Waker,
) -> Result<Box<dyn crate::controller::Controller>, String> {
    crate::s4mk3::driver::start_connected(&LAYOUT, events, wake)
}

/// The driver waiting for its controller, as the app starts it when none
/// is plugged in, for tests of the app around it: no device is looked for.
pub fn unplugged(
    events: crate::controller::EventSender,
    wake: crate::controller::Waker,
) -> Result<Box<dyn crate::controller::Controller>, String> {
    crate::s4mk3::driver::start_on(&LAYOUT, events, wake, |_, _, _, _, _, _| {})
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Input;
    use crate::s4mk3::ANALOG_NOISE;

    #[test]
    fn a_dropped_link_lets_go_of_the_touched_jog() {
        let mut d = crate::s4mk3::Decoder::new(&LAYOUT);
        let mut r = vec![0u8; 26];
        r[0] = 0x01;
        d.decode(&r);
        r[0x11] |= 0x01;
        d.decode(&r);
        let released = d.release_all();
        let touch = Input::Hid("Left.Jog.Touch".into());
        assert!(
            released
                .iter()
                .any(|e| e.input == touch && e.pressed == Some(false))
        );
        assert_eq!(released.len(), 1, "only what was held");
        assert!(d.release_all().is_empty(), "released once");
    }

    #[test]
    fn channel_meters_light_full_segments_on_the_app_s_decibel_scale() {
        let mut f = Feedback::default();
        // Channel A at -12 dB (a typical level), B silent, C clipping.
        f.channels[0].level = 10f32.powf(-12.0 / 20.0);
        f.channels[2].level = 1.2;
        let mut leds = Leds::for_layout(&LAYOUT);
        meter_leds(&f, &Decoder::new(&LAYOUT), &mut leds);
        let meter = |ch: usize| {
            let first = at(R80, METER_FIRST[ch]);
            leds.0[first..=first + METER_SEGMENTS].to_vec()
        };
        let on = METER_ON;
        assert_eq!(meter(0), [on, on, on, on, on, 0, 0], "five of six, no clip");
        assert_eq!(meter(1), [0; 7], "silence: dark");
        assert_eq!(meter(2), [on; 7], "full and the clip");
        assert_eq!(on, 0x7F, "lit at the brightness of a lit button");
    }

    #[test]
    fn leds_span_the_three_reports() {
        let leds = Leds::for_layout(&LAYOUT);
        assert_eq!(leds.0.len(), 52 + 62 + 60);
        let reports: Vec<(u8, usize)> =
            leds.reports(&LAYOUT).map(|(id, b)| (id, b.len())).collect();
        assert_eq!(reports, [(0x80, 52), (0x81, 62), (0x82, 60)]);
        let mut leds = Leds::for_layout(&LAYOUT);
        let d = Decoder::new(&LAYOUT);
        leds.set(&d, "Left.Pads.1", crate::s4mk3::colour::RED, true);
        assert_eq!(&leds.0[R81..R81 + 3], &[0x7F, 0, 0], "red triplet");
        leds.set(&d, "Mixer.A.Cue", crate::s4mk3::colour::BLUE, false);
        assert_eq!(
            leds.0[at(R82, 0x18)],
            led_language::DIM,
            "dim one-colour LED"
        );
    }

    #[test]
    fn the_centre_buttons_have_their_lights_side_by_side() {
        let d = Decoder::new(&LAYOUT);
        assert_eq!(d.led("Mixer.Snap"), Some(at(R80, 0x2F)));
        assert_eq!(d.led("Mixer.Master Button"), Some(at(R80, 0x30)));
        assert_eq!(d.led("Mixer.Quant"), Some(at(R80, 0x31)));
    }

    #[test]
    fn deck_letters_show_the_upper_deck_and_the_deck_buttons_have_their_own_lights() {
        let f = Feedback::default();
        let d = Decoder::new(&LAYOUT);
        let mut leds = Leds::for_layout(&LAYOUT);
        deck_leds(&f, &d, [0, 3], &mut leds);
        assert_eq!(leds.0[at(R81, 0x2E)], 0x7F, "A lit");
        assert_eq!(leds.0[at(R81, 0x34)], led_language::DIM, "B dim on D");
        assert_eq!(d.led("Left.Deck Select"), Some(at(R82, 0x13)));
        assert_eq!(d.led("Right.Deck Select"), Some(at(R82, 0x16)));
    }

    #[test]
    fn displays_show_each_side_s_loop_size() {
        let mut f = Feedback::default();
        f.decks[0].loop_size = 7;
        f.decks[3].loop_size = 0;
        let mut slots = crate::feedback::SampleFeedback::default();
        slots.slots[1].state = 2;
        slots.slots[2].state = 1;
        f.decks[2].sample_deck = Some(slots);
        let d = Decoder::new(&LAYOUT);
        let mut leds = Leds::for_layout(&LAYOUT);
        deck_leds(&f, &d, [0, 3], &mut leds);
        let mut want = [0u8; 16];
        loop_display::write_digits(&mut want, 0, loop_display::loop_size_digits(7), 0x7F);
        assert_eq!(&leds.0[at(R82, 0x1B)..at(R82, 0x2B)], &want);
        loop_display::write_digits(&mut want, 0, loop_display::loop_size_digits(0), 0x7F);
        assert_eq!(&leds.0[at(R82, 0x2B)..at(R82, 0x3B)], &want);
        deck_leds(&f, &d, [2, 3], &mut leds);
        assert_eq!(
            leds.0[d.led("Left.Remix.2").expect("led")],
            0,
            "the remix slots hold hotcues, lit by what they do"
        );
    }

    #[test]
    fn the_brightness_report_sets_every_place_to_full() {
        assert_eq!(FULL_BRIGHTNESS[0], 0xF0);
        assert!(FULL_BRIGHTNESS[1..].iter().all(|&b| b == 0x7F));
    }

    /// The values `name` sends while report 0x02 carries `readings` at its
    /// analog byte, one report each.
    fn analog_values(name: &str, readings: &[u16]) -> Vec<f32> {
        let byte = ANALOGS
            .iter()
            .find(|a| a.name == name)
            .expect("analog")
            .byte;
        let mut d = Decoder::new(&LAYOUT);
        let mut r = vec![0u8; 80];
        r[0] = 0x02;
        let input = Input::Hid(name.into());
        readings
            .iter()
            .flat_map(|&raw| {
                r[byte..byte + 2].copy_from_slice(&raw.to_le_bytes());
                d.decode(&r)
            })
            .filter(|e| e.input == input)
            .map(|e| e.value)
            .collect()
    }

    #[test]
    fn a_slow_fader_sweep_moves_at_the_full_twelve_bit_resolution() {
        // A volume fader pushed up one count per report, as a slow hand
        // moves it: past the first move out of rest (the noise band),
        // every count goes out, none held back and jumped.
        let sweep: Vec<u16> = (1000..=1400).collect();
        let values = analog_values("Mixer.A.Volume", &sweep);
        let first_move = usize::from(ANALOG_NOISE) - 1;
        assert_eq!(
            values.len(),
            sweep.len() - first_move,
            "one value per count"
        );
        let count = 1.0 / f32::from(crate::poti::RANGE - 4 * crate::poti::MARGIN);
        for pair in values[1..].windows(2) {
            let step = pair[1] - pair[0];
            assert!(step > 0.0 && step <= count * 1.01, "step {step} > {count}");
        }
        // Down again, after the turn back clears the noise band.
        let down: Vec<u16> = sweep.iter().rev().copied().collect();
        let values = analog_values("Mixer.A.Volume", &[sweep.clone(), down].concat());
        let after_turn = &values[sweep.len() - first_move..];
        assert!(after_turn.len() >= sweep.len() - usize::from(ANALOG_NOISE));
        for pair in after_turn.windows(2) {
            assert!(pair[1] < pair[0] && pair[0] - pair[1] <= count * 1.01);
        }
    }

    #[test]
    fn a_still_knob_s_noise_stays_quiet() {
        // A knob turned up to 2000, then left: its reading wanders a few
        // counts either way. At most the top of that wander goes out once.
        let mut readings: Vec<u16> = (1990..=2000).collect();
        let settled = readings.len();
        for _ in 0..200 {
            readings.extend([1998, 2001, 1997, 2002, 2000, 1999]);
        }
        let values = analog_values("Mixer.A.EQ.Mid", &readings);
        assert!(values.len() <= settled + 2, "{} values", values.len());
        // And a knob that only wanders sends nothing past its first value.
        let still = [1998u16, 2001, 1997, 2002, 2000, 1999].repeat(100);
        assert_eq!(analog_values("Mixer.A.EQ.Mid", &still).len(), 1);
    }

    #[test]
    fn the_ends_always_arrive() {
        let values = analog_values("Mixer.Xfader", &[4092, 4093, 4095, 3, 2, 0]);
        let first = *values.first().expect("first");
        assert!(values.contains(&1.0), "{values:?}");
        assert_eq!(*values.last().expect("last"), 0.0, "{values:?}");
        assert!(first > 0.99);
    }

    #[test]
    fn encoders_come_in_report_two() {
        let mut d = Decoder::new(&LAYOUT);
        let mut r = vec![0u8; 80];
        r[0] = 0x02;
        d.decode(&r);
        r[0x03] = 0x10;
        let events = d.decode(&r);
        assert!(
            events
                .iter()
                .any(|e| e.input == Input::Hid("Mixer.A.Gain".into())
                    && (e.value - 1.0).abs() < 1e-6),
            "{events:?}"
        );
    }
}

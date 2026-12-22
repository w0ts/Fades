use super::Shown;
use super::decode::decode;
use super::diff::LIGHT_MAX;
use super::frame::{Ev, EvKind, Frame, LEDS, LOGO, Led, LedMode, PAD0, SIDE0, TOP0};
use super::model::{MODELS, Model, find};

/// No messages.
const NONE: [Vec<u8>; 0] = [];

fn x() -> &'static Model {
    &MODELS[0]
}
fn mini() -> &'static Model {
    &MODELS[1]
}
fn mk2() -> &'static Model {
    &MODELS[2]
}
fn pro() -> &'static Model {
    &MODELS[3]
}

fn dec(s: u8, a: u8, b: u8) -> Option<Ev> {
    x().decode(&[s, a, b])
}

fn led(color: u8, alt: u8, mode: LedMode) -> Led {
    Led { color, alt, mode }
}

/// A Launchpad known to show every light off.
fn dark() -> Shown {
    Shown::known(&Frame::default())
}

#[test]
fn pads_decode_with_row_zero_at_the_bottom() {
    let e = dec(0x90, 11, 127).unwrap();
    assert_eq!((e.kind, e.row, e.col, e.value), (EvKind::Pad, 0, 0, 127));
    let e = dec(0x90, 88, 64).unwrap();
    assert_eq!((e.kind, e.row, e.col, e.value), (EvKind::Pad, 7, 7, 64));
    let e = dec(0x93, 18, 100).unwrap();
    assert_eq!((e.kind, e.row, e.col, e.value), (EvKind::Pad, 0, 7, 100));
}

#[test]
fn a_note_on_at_zero_and_any_note_off_are_releases() {
    let e = dec(0x90, 45, 0).unwrap();
    assert_eq!((e.kind, e.row, e.col, e.value), (EvKind::Pad, 3, 4, 0));
    assert_eq!(dec(0x80, 45, 90).unwrap().value, 0);
}

#[test]
fn other_messages_and_numbers_are_not_pads() {
    for (s, a, b) in [
        (0x90, 10, 100),
        (0x90, 9, 100),
        (0x90, 0, 100),
        (0xA0, 45, 100),
        (0xD0, 45, 0),
        (0xE0, 0, 64),
    ] {
        assert_eq!(dec(s, a, b), None, "{s:02X} {a} {b}");
    }
    assert_eq!(decode(&[0x90, 11]), None);
    assert_eq!(decode(&[0x90, 11, 127, 0]), None);
}

#[test]
fn top_and_side_buttons_decode_on_every_model() {
    for i in 0..8u8 {
        for v in [127, 0] {
            let e = dec(0xB0, 91 + i, v).unwrap();
            assert_eq!((e.kind, e.idx, e.value), (EvKind::Top, i, v));
        }
        let n = 89 - 10 * i;
        for s in [0xB0, 0x90] {
            let e = dec(s, n, 127).unwrap();
            assert_eq!((e.kind, e.idx, e.value), (EvKind::Side, i, 127));
        }
        let e = dec(0x80, n, 64).unwrap();
        assert_eq!((e.kind, e.idx, e.value), (EvKind::Side, i, 0));
        let e = dec(0xB0, 104 + i, 127).unwrap();
        assert_eq!((e.kind, e.idx), (EvKind::Top, i));
    }
}

#[test]
fn numbers_no_button_has_are_not_read() {
    assert_eq!(dec(0x90, 95, 127), None, "top buttons are CCs");
    assert_eq!(dec(0xB0, 112, 127), None);
    for i in 1..=8u8 {
        assert_eq!(dec(0xB0, 10 * i, 127), None, "the Pro's left column");
        assert_eq!(dec(0xB0, i, 127), None, "the Pro's bottom row");
    }
    for n in [99, 90, 30, 7] {
        assert_eq!(dec(0xB0, n, 127), None, "{n}");
    }
}

#[test]
fn every_light_has_its_own_number_that_decodes_back() {
    for m in &MODELS {
        let mut seen = [[false; 128]; 2];
        for i in 0..LEDS {
            let n = usize::from(m.number(i));
            let note = usize::from(m.is_note(i));
            assert!(n < 128 && !seen[note][n], "{} light {i}", m.label);
            seen[note][n] = true;
        }
        for i in 0..LOGO {
            let s = if m.is_note(i) { 0x90 } else { 0xB0 };
            let e = m.decode(&[s, m.number(i), 100]).unwrap();
            let (kind, at) = if i < TOP0 {
                (EvKind::Pad, usize::from(e.row) * 8 + usize::from(e.col))
            } else if i < SIDE0 {
                (EvKind::Top, TOP0 + usize::from(e.idx))
            } else {
                (EvKind::Side, SIDE0 + usize::from(e.idx))
            };
            assert_eq!((e.kind, at), (kind, i), "{} light {i}", m.label);
        }
    }
}

#[test]
fn light_numbers_follow_each_manual() {
    let x = x();
    assert_eq!(
        [x.number(PAD0), x.number(PAD0 + 7), x.number(PAD0 + 63)],
        [11, 18, 88]
    );
    assert_eq!([x.number(TOP0), x.number(TOP0 + 7)], [91, 98]);
    assert_eq!([x.number(SIDE0), x.number(SIDE0 + 7)], [89, 19]);
    assert_eq!(x.number(LOGO), 99);
    assert_eq!([mk2().number(TOP0), mk2().number(TOP0 + 7)], [104, 111]);
    assert_eq!(pro().number(TOP0), 91);
    assert_eq!(mini().number(SIDE0 + 7), 19);
}

#[test]
fn models_are_found_by_usb_product_name() {
    assert_eq!(find("Launchpad X"), Some(x()));
    assert_eq!(find("Launchpad Mini MK3"), Some(mini()));
    assert_eq!(find("Launchpad MK2"), Some(mk2()));
    assert_eq!(find("Launchpad Pro"), Some(pro()));
    for other in [
        "Launchpad Pro MK3",
        "Launchpad Mini",
        "Launchpad S",
        "Launchpad",
        "Launchpad Open",
        "Launchkey Mini",
        "Digitone II",
        "",
    ] {
        assert_eq!(find(other), None, "{other}");
    }
}

#[test]
fn models_are_found_by_midi_port_name() {
    for (port, model) in [
        ("LPX MIDI", x()),
        ("LPX DAW", x()),
        ("Launchpad X LPX MIDI", x()),
        ("MIDIIN2 (LPX MIDI)", x()),
        ("Launchpad X:Launchpad X LPX MIDI 20:1", x()),
        ("LPMiniMK3 MIDI", mini()),
        ("LPMiniMK3 DAW", mini()),
        ("MIDIIN2 (LPMiniMK3 MIDI)", mini()),
        ("Launchpad MK2", mk2()),
        ("2- Launchpad MK2", mk2()),
        ("Launchpad Pro Standalone Port", pro()),
        ("MIDIIN2 (Launchpad Pro)", pro()),
    ] {
        assert_eq!(find(port), Some(model), "{port}");
    }
    for other in ["LPProMK3 MIDI", "Launchpad Pro MK3 LPProMK3 MIDI", "LPXS"] {
        assert_eq!(find(other), None, "{other}");
    }
}

#[test]
fn only_the_x_and_the_pro_send_velocity() {
    assert!(x().velocity && pro().velocity);
    assert!(!mini().velocity && !mk2().velocity);
}

#[test]
fn the_x_enters_programmer_mode_on_its_midi_port() {
    assert_eq!(
        x().start_messages(),
        vec![vec![0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0x01, 0xF7]]
    );
    assert_eq!((x().cable, x().sysex_cable), (1, 1));
}

#[test]
fn the_x_setup_turns_host_lights_on_and_sleep_off() {
    assert_eq!(
        x().setup_messages(),
        vec![
            vec![0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0A, 0x00, 0x01, 0xF7],
            vec![0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x09, 0x01, 0xF7],
        ]
    );
}

#[test]
fn the_x_mode_query() {
    assert_eq!(
        x().query_messages(),
        vec![vec![0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0xF7]]
    );
}

#[test]
fn the_mini_mk3_takes_the_mode_on_its_daw_port_and_lights_on_midi() {
    assert_eq!(
        mini().start_messages(),
        vec![vec![0xF0, 0x00, 0x20, 0x29, 0x02, 0x0D, 0x0E, 0x01, 0xF7]]
    );
    let setup = mini().setup_messages();
    assert_eq!(setup.len(), 2);
    assert!(setup.iter().all(|m| m[5] == 0x0D));
    assert_eq!((mini().sysex_cable, mini().cable), (0, 1));
}

#[test]
fn the_mk2_enters_session_layout_and_has_no_setup_or_query() {
    assert_eq!(
        mk2().start_messages(),
        vec![vec![0xF0, 0x00, 0x20, 0x29, 0x02, 0x18, 0x22, 0x00, 0xF7]]
    );
    assert!(mk2().setup_messages().is_empty() && mk2().query_messages().is_empty());
    assert_eq!((mk2().cable, mk2().sysex_cable), (0, 0));
}

#[test]
fn the_pro_enters_standalone_programmer_layout_and_asks_its_layout() {
    let h = [0xF0, 0x00, 0x20, 0x29, 0x02, 0x10];
    let msg = |b: &[u8]| [&h[..], b, &[0xF7]].concat();
    assert_eq!(
        pro().start_messages(),
        vec![msg(&[0x21, 0x01]), msg(&[0x2C, 0x03]), msg(&[0x2F])]
    );
    assert_eq!(pro().setup_messages(), NONE);
    assert_eq!(pro().query_messages(), vec![msg(&[0x2F])]);
}

#[test]
fn the_programmer_mode_answer_says_whether_it_is_in_the_mode() {
    let on = [0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0x01, 0xF7];
    let off = [0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0x00, 0xF7];
    assert_eq!(x().ack(&on), Some(true));
    assert_eq!(x().ack(&off), Some(false));
    assert_eq!(
        x().ack(&x().start_messages()[0]),
        Some(true),
        "it answers with the same message"
    );
    assert_eq!(mini().ack(&on), Some(true));
    assert_eq!(mk2().ack(&on), None, "the MK2 answers nothing");
}

#[test]
fn other_messages_are_not_the_answer() {
    for msg in [
        &[0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0x01, 0x00][..],
        &[0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0x01, 0xF7],
        &[0x90, 0x18, 0x00],
        &[0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0F, 0x01, 0xF7],
        &[0xF0, 0xF7],
        &[],
    ] {
        assert_eq!(x().ack(msg), None, "{msg:02X?}");
    }
}

#[test]
fn the_pro_answers_with_its_layout() {
    let programmer = [0xF0, 0x00, 0x20, 0x29, 0x02, 0x10, 0x2F, 0x03, 0xF7];
    let note = [0xF0, 0x00, 0x20, 0x29, 0x02, 0x10, 0x2F, 0x00, 0xF7];
    let x_on = [0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0x01, 0xF7];
    assert_eq!(pro().ack(&programmer), Some(true));
    assert_eq!(pro().ack(&note), Some(false));
    assert_eq!(pro().ack(&x_on), None);
}

#[test]
fn nothing_changed_sends_nothing() {
    let mut shown = dark();
    assert_eq!(x().diff(&mut shown, &Frame::default(), 100), NONE);
}

#[test]
fn a_static_pad_is_a_note_and_a_button_a_cc() {
    let mut shown = dark();
    let mut want = Frame::default();
    want.led[PAD0].color = 5;
    assert_eq!(x().diff(&mut shown, &want, 4), vec![vec![0x90, 11, 5]]);
    assert_eq!(shown.get(0), Some(Led::on(5)));
    assert_eq!(x().diff(&mut shown, &want, 4), NONE);
    want.led[TOP0].color = 21;
    assert_eq!(x().diff(&mut shown, &want, 4), vec![vec![0xB0, 91, 21]]);
}

#[test]
fn off_is_a_static_zero_that_stops_a_pulse() {
    let mut f = Frame::default();
    f.led[1] = led(9, 0, LedMode::Pulse);
    let mut shown = Shown::known(&f);
    assert_eq!(
        x().diff(&mut shown, &Frame::default(), 4),
        vec![vec![0x90, 12, 0]]
    );
    assert_eq!(shown.get(1), Some(Led::default()));
}

#[test]
fn a_flash_is_its_static_colour_then_the_flashing_one() {
    let mut shown = dark();
    let mut want = Frame::default();
    want.led[0] = led(5, 3, LedMode::Flash);
    assert_eq!(
        x().diff(&mut shown, &want, 8),
        vec![vec![0x90, 11, 3], vec![0x91, 11, 5]]
    );
    assert_eq!(x().diff(&mut shown, &want, 8), NONE);
    want.led[1] = led(45, 0, LedMode::Pulse);
    assert_eq!(x().diff(&mut shown, &want, 8), vec![vec![0x92, 12, 45]]);
    want.led[0].alt = 7;
    let out = x().diff(&mut shown, &want, 8);
    assert_eq!(out.len(), 2, "a changed static colour sends the pair again");
    assert_eq!(out[0][2], 7);
}

#[test]
fn what_does_not_fit_goes_in_the_next_call() {
    let mut shown = dark();
    let mut want = Frame::default();
    for (i, l) in want.led.iter_mut().enumerate() {
        l.color = u8::try_from(1 + i).unwrap();
    }
    let first = x().diff(&mut shown, &want, 16);
    assert_eq!(first.len(), 16);
    let mut total = first.len();
    loop {
        let n = x().diff(&mut shown, &want, 16).len();
        if n == 0 {
            break;
        }
        total += n;
    }
    assert_eq!(total, LEDS, "every light sent once, none twice");
    assert_eq!(shown, Shown::known(&want));
}

#[test]
fn a_flash_waits_for_room_and_nothing_jumps_it() {
    let mut shown = dark();
    let mut want = Frame::default();
    want.led[0] = led(5, 0, LedMode::Flash);
    assert!(x().diff(&mut shown, &want, 1).is_empty(), "no half a flash");
    assert_eq!(shown.get(0), Some(Led::default()));
    want.led[1].color = 9;
    assert!(
        x().diff(&mut shown, &want, 1).is_empty(),
        "a later light waits too"
    );
    assert_eq!(x().diff(&mut shown, &want, 3).len(), 3);
}

#[test]
fn forget_sends_every_light_once() {
    let mut shown = dark();
    let want = Frame::default();
    assert_eq!(x().diff(&mut shown, &want, LEDS), NONE);
    shown.forget();
    assert_eq!(shown.get(0), None);
    assert_eq!(x().diff(&mut shown, &want, LEDS).len(), LEDS);
    assert_eq!(x().diff(&mut shown, &want, LEDS), NONE);
    shown.forget();
    assert_eq!(
        mk2().diff(&mut shown, &want, LEDS).len(),
        LEDS - 1,
        "the MK2 has no logo"
    );
}

#[test]
fn the_mk2_top_row_is_cc_104_and_its_side_buttons_notes() {
    let mut shown = dark();
    let mut want = Frame::default();
    want.led[TOP0].color = 21;
    want.led[SIDE0].color = 5;
    want.led[LOGO].color = 3;
    assert_eq!(
        mk2().diff(&mut shown, &want, 8),
        vec![vec![0xB0, 104, 21], vec![0x90, 89, 5]]
    );
    assert!(
        mk2().diff(&mut shown, &want, 8).is_empty(),
        "no logo: nothing, every time"
    );
    want.led[SIDE0 + 7] = led(9, 0, LedMode::Flash);
    assert_eq!(
        mk2().diff(&mut shown, &want, 8),
        vec![vec![0x90, 19, 0], vec![0x91, 19, 9]]
    );
}

#[test]
fn the_pro_flashes_and_pulses_by_sysex() {
    let h = [0xF0, 0x00, 0x20, 0x29, 0x02, 0x10];
    let mut shown = dark();
    let mut want = Frame::default();
    want.led[0] = led(5, 3, LedMode::Flash);
    assert!(
        pro().diff(&mut shown, &want, 1).is_empty(),
        "both messages or none"
    );
    assert_eq!(
        pro().diff(&mut shown, &want, LIGHT_MAX),
        vec![vec![0x90, 11, 3], [&h[..], &[0x23, 11, 5, 0xF7]].concat()]
    );
    want.led[LOGO] = led(45, 0, LedMode::Pulse);
    assert_eq!(
        pro().diff(&mut shown, &want, 16),
        vec![vec![0xB0, 99, 0], [&h[..], &[0x28, 99, 45, 0xF7]].concat()]
    );
    want.led[LOGO].mode = LedMode::Static;
    assert_eq!(pro().diff(&mut shown, &want, 16), vec![vec![0xB0, 99, 45]]);
}

#[test]
fn a_new_shown_knows_no_light() {
    let shown = Shown::default();
    assert!((0..LEDS).all(|i| shown.get(i).is_none()));
    assert_eq!(shown.get(LEDS), None);
}

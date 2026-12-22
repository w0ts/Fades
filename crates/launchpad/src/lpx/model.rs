//! The RGB Launchpads Fades drives (X, Mini MK3, MK2, Pro) in Programmer
//! mode (the MK2 in its Session layout): what tells them apart, the sysex
//! that brings each into the mode, and its answer.
//!
//! All four share one surface: a pad's number is `10 x row + column` (rows
//! 1..8 from the bottom, columns 1..8), the side buttons are 89 (top) down
//! to 19 (bottom), and a colour is the velocity (value) of a Note On (pads)
//! or a CC (buttons), an index in the same 128-colour palette (0 off).
//!
//! **Cables.** A Launchpad shows the computer one MIDI port per USB-MIDI
//! cable; the host maps cable `k` to the device's `k`-th MIDI port (in the
//! order the system lists that device's ports). On a Mac the X lists
//! `LPX DAW` (cable 0) and `LPX MIDI` (cable 1), the Mini MK3
//! `LPMiniMK3 DAW` (0) and `LPMiniMK3 MIDI` (1); the MK2 has one port (0);
//! the Pro lists its Live (0), Standalone (1) and MIDI (2) ports.

/// The answer a model gives to its start and query sysex: the message
/// ends `byte <value> F7`, and it is in the mode when `value == on`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Ack {
    pub byte: u8,
    pub on: u8,
}

/// What a model's side buttons send and take.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    /// Control Changes (the X, Mini MK3, Pro).
    Cc,
    /// Notes (the MK2).
    Note,
}

/// How a model flashes and pulses a light.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blink {
    /// By the message's channel: 2 flashing, 3 pulsing.
    Channel,
    /// By sysex `23h` (flash) and `28h` (pulse): the Pro.
    Sysex,
}

/// One Launchpad model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Model {
    /// The model's name as people know it ("Launchpad X").
    pub label: &'static str,
    /// A USB product or MIDI port name containing one of these is this
    /// model ...
    pub names: &'static [&'static str],
    /// ... unless it also contains this ("Launchpad Pro MK3" speaks
    /// another protocol).
    pub not_name: Option<&'static str>,
    /// The sysex header's device byte: `F0 00 20 29 02 <dev>`.
    pub dev: u8,
    /// The cable (port index, see the module doc) that takes lights.
    pub cable: u8,
    /// The cable the sysex goes to: the Mini MK3 takes Programmer mode on
    /// its DAW port only.
    pub sysex_cable: u8,
    /// The top buttons' first CC number.
    pub top: u8,
    /// What the side buttons send and take.
    pub side: Side,
    /// A light at CC 99 (the Pro's is its side LED).
    pub logo: bool,
    /// How a light flashes or pulses.
    pub blink: Blink,
    /// The pads send how hard they are hit (else always 127).
    pub velocity: bool,
    /// Its answer to start and query; `None`: it answers nothing.
    pub ack: Option<Ack>,
    /// The sysex bodies (after the header) that bring it into the mode.
    pub start: &'static [&'static [u8]],
    /// Sent once it answered.
    pub setup: &'static [&'static [u8]],
    /// Asks which mode it is in.
    pub query: &'static [&'static [u8]],
}

/// Programmer mode on.
const PROG: &[&[u8]] = &[&[0x0E, 0x01]];
/// After Programmer mode, without which the X takes the mode and every
/// light message but shows nothing: the pads' own light off and the
/// host's on (`0Ah 0 1`), sleep off (`09h 1`).
const PROG_SETUP: &[&[u8]] = &[&[0x0A, 0x00, 0x01], &[0x09, 0x01]];
const PROG_QUERY: &[&[u8]] = &[&[0x0E]];
/// The MK2: Session layout; it answers nothing.
const MK2_START: &[&[u8]] = &[&[0x22, 0x00]];
/// The Pro: Standalone mode, Programmer layout, then which layout it is in
/// (it answers `2Fh <layout>`).
const PRO_START: &[&[u8]] = &[&[0x21, 0x01], &[0x2C, 0x03], &[0x2F]];
const PRO_QUERY: &[&[u8]] = &[&[0x2F]];

/// Every model, the X first.
pub static MODELS: [Model; 4] = [
    Model {
        label: "Launchpad X",
        names: &["Launchpad X", "LPX "],
        not_name: None,
        dev: 0x0C,
        cable: 1,
        sysex_cable: 1,
        top: 91,
        side: Side::Cc,
        logo: true,
        blink: Blink::Channel,
        velocity: true,
        ack: Some(Ack { byte: 0x0E, on: 1 }),
        start: PROG,
        setup: PROG_SETUP,
        query: PROG_QUERY,
    },
    Model {
        label: "Launchpad Mini MK3",
        names: &["Launchpad Mini MK3", "LPMiniMK3"],
        not_name: None,
        dev: 0x0D,
        cable: 1,
        sysex_cable: 0,
        top: 91,
        side: Side::Cc,
        logo: true,
        blink: Blink::Channel,
        velocity: false,
        ack: Some(Ack { byte: 0x0E, on: 1 }),
        start: PROG,
        setup: PROG_SETUP,
        query: PROG_QUERY,
    },
    Model {
        label: "Launchpad MK2",
        names: &["Launchpad MK2"],
        not_name: None,
        dev: 0x18,
        cable: 0,
        sysex_cable: 0,
        top: 104,
        side: Side::Note,
        logo: false,
        blink: Blink::Channel,
        velocity: false,
        ack: None,
        start: MK2_START,
        setup: &[],
        query: &[],
    },
    Model {
        label: "Launchpad Pro",
        names: &["Launchpad Pro"],
        not_name: Some("MK3"),
        dev: 0x10,
        cable: 1,
        sysex_cable: 1,
        top: 91,
        side: Side::Cc,
        logo: true,
        blink: Blink::Sysex,
        velocity: true,
        ack: Some(Ack { byte: 0x2F, on: 3 }),
        start: PRO_START,
        setup: &[],
        query: PRO_QUERY,
    },
];

/// The model a USB product name or MIDI port name names (`Launchpad X`,
/// `LPX MIDI`, `LPMiniMK3 MIDI`, `Launchpad MK2`, `Launchpad Pro
/// Standalone Port`, `MIDIIN2 (LPX MIDI)`...); `None`: not a Launchpad
/// Fades drives.
pub fn find(name: &str) -> Option<&'static Model> {
    // A bare "LPX" (a port listed without a suffix) still names the X.
    let padded = format!("{name} ");
    MODELS.iter().find(|m| {
        m.names.iter().any(|n| padded.contains(n)) && !m.not_name.is_some_and(|n| name.contains(n))
    })
}

/// The sysex header: Novation, then the model's device byte.
const HEADER: [u8; 5] = [0xF0, 0x00, 0x20, 0x29, 0x02];

impl Model {
    /// One whole sysex message: `F0 00 20 29 02 <dev> body F7`.
    pub fn sysex(&self, body: &[u8]) -> Vec<u8> {
        let mut m = Vec::with_capacity(HEADER.len() + 2 + body.len());
        m.extend_from_slice(&HEADER);
        m.push(self.dev);
        m.extend_from_slice(body);
        m.push(0xF7);
        m
    }

    fn messages(&self, list: &[&[u8]]) -> Vec<Vec<u8>> {
        list.iter().map(|b| self.sysex(b)).collect()
    }

    /// The sysex messages that bring it into the mode (to `sysex_cable`).
    pub fn start_messages(&self) -> Vec<Vec<u8>> {
        self.messages(self.start)
    }

    /// The sysex messages sent once it answered (empty: none).
    pub fn setup_messages(&self) -> Vec<Vec<u8>> {
        self.messages(self.setup)
    }

    /// The sysex messages that ask which mode it is in (empty: none).
    pub fn query_messages(&self) -> Vec<Vec<u8>> {
        self.messages(self.query)
    }

    /// `Some(in_mode)` when `msg` (a whole received message) is its answer
    /// to start or query: a sysex ending `ack <value> F7`. The X answers
    /// the Programmer mode message with the same message.
    pub fn ack(&self, msg: &[u8]) -> Option<bool> {
        let ack = self.ack?;
        match msg {
            [0xF0, .., byte, value, 0xF7] if *byte == ack.byte => Some(*value == ack.on),
            _ => None,
        }
    }

    /// The number (note or CC) of light `i` (< `LEDS`).
    pub fn number(&self, i: usize) -> u8 {
        use super::frame::{LOGO, SIDE0, TOP0};
        let n = if i < TOP0 {
            10 * (i / 8 + 1) + i % 8 + 1
        } else if i < SIDE0 {
            usize::from(self.top) + (i - TOP0)
        } else if i < LOGO {
            89 - 10 * (i - SIDE0)
        } else {
            99
        };
        u8::try_from(n).unwrap_or(0)
    }

    /// Light `i` is set by a Note On (the pads, and the MK2's side
    /// buttons), else by a CC.
    pub fn is_note(&self, i: usize) -> bool {
        use super::frame::{LOGO, SIDE0, TOP0};
        i < TOP0 || (self.side == Side::Note && (SIDE0..LOGO).contains(&i))
    }
}

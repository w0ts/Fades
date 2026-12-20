// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The USB MODE command (Wishes 2.0, command 0x57; spec `design/usb-mode-command.md`): the requests and the answer.
//!
//! These requests are NOT [`crate::request::Request`]s: that type is the read-only allow-list (HELLO, GET) and stays
//! `[1, 13]`. A `UsbModeRequest` can only be sent through [`crate::link::UsbModeWire`] /
//! `WishesLink::usb_mode`, so code that only reads never has the means to switch the unit's USB mode.
//!
//! ```text
//!     request  F0 00 20 3C 7D 01 <pack7( u16 seq, 0x57, op, args... )> F7
//!     reply    F0 00 20 3C 7D 01 <pack7( u16 seq, 0xD7, status, 18 bytes )> F7
//! ```
//!
//! Bit 15 of the sequence number is the "pause engine" bit of the link: it must always be 0 here.

use crate::wishes::frame::{self, Reply};
use std::time::Duration;

pub const CMD_USB_MODE: u8 = 0x57;
pub const OP_READ: u8 = 0;
pub const OP_SWITCH: u8 = 1;
pub const OP_SWITCH_BACK: u8 = 2;
/// Bytes of answer data, every op.
pub const ANSWER_LEN: usize = 18;
/// No answer within this: stock or older firmware (the command does not exist).
pub const REPLY_TIMEOUT: Duration = Duration::from_millis(500);
/// The longest lease the unit takes, seconds.
pub const MAX_LEASE_S: u16 = 3600;
/// Flags byte of SWITCH: bit 0 FORCE skips only the streaming checks (reasons 9, 10).
pub const FLAG_FORCE: u8 = 1;

pub const ST_OK: u8 = 0;
pub const ST_BAD_ARGS: u8 = 2;
pub const ST_BUSY: u8 = 4;
pub const ST_REMOTE_OFF: u8 = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UsbModeError {
    /// Bit 15 of the sequence number is set (it would pause the engine).
    SeqBit15(u16),
    /// A lease over 3600 s.
    LeaseTooLong(u16),
    /// Not one USB MODE answer (wrong command, too short, version 0).
    BadAnswer(String),
}

impl std::fmt::Display for UsbModeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            UsbModeError::SeqBit15(s) => write!(
                f,
                "sequence number {s:#06x} has bit 15 set (the pause-engine bit)"
            ),
            UsbModeError::LeaseTooLong(l) => write!(f, "lease {l} s is over {MAX_LEASE_S} s"),
            UsbModeError::BadAnswer(m) => write!(f, "bad USB MODE answer: {m}"),
        }
    }
}

impl std::error::Error for UsbModeError {}

/// The mode codes (spec: 2 USB MIDI, 5 USB AUDIO/MIDI, 6 OVERBRIDGE, 16 USB CUE, 17 42-channel class compliant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    UsbMidi,
    UsbAudioMidi,
    Overbridge,
    UsbCue,
    Class42,
    /// 0, 1, 3, 4 (the unit refuses them) and any other code.
    Other(u8),
}

impl Mode {
    pub fn code(self) -> u8 {
        match self {
            Mode::UsbMidi => 2,
            Mode::UsbAudioMidi => 5,
            Mode::Overbridge => 6,
            Mode::UsbCue => 16,
            Mode::Class42 => 17,
            Mode::Other(c) => c,
        }
    }

    pub fn from_code(c: u8) -> Self {
        match c {
            2 => Mode::UsbMidi,
            5 => Mode::UsbAudioMidi,
            6 => Mode::Overbridge,
            16 => Mode::UsbCue,
            17 => Mode::Class42,
            o => Mode::Other(o),
        }
    }

    pub fn name(self) -> String {
        match self {
            Mode::UsbMidi => "USB MIDI".into(),
            Mode::UsbAudioMidi => "USB AUDIO/MIDI".into(),
            Mode::Overbridge => "OVERBRIDGE".into(),
            Mode::UsbCue => "USB CUE".into(),
            Mode::Class42 => "42-channel class compliant".into(),
            Mode::Other(c) => format!("mode {c}"),
        }
    }
}

/// The answer's status byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Ok,
    /// 2: bad arguments or mode not offered; also what a build without the command could answer.
    BadArgs,
    /// 4: busy (see the reason).
    Busy,
    /// 7: REMOTE CONTROL off. The final spec never sends it; kept so an old build is still named.
    RemoteControlOff,
    Other(u8),
}

impl Status {
    pub fn from_code(c: u8) -> Self {
        match c {
            ST_OK => Status::Ok,
            ST_BAD_ARGS => Status::BadArgs,
            ST_BUSY => Status::Busy,
            ST_REMOTE_OFF => Status::RemoteControlOff,
            o => Status::Other(o),
        }
    }
}

/// The reason codes (answer byte 2, "busy reason now" byte 10, "last result" byte 11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    None,
    ModeNotOffered,
    BadArgs,
    RemoteControlOff,
    FullSpeedLinkOrAutoSwitch,
    WishesLinkTransfer,
    MultitoneInstallOrRestart,
    ElektronTransfer,
    TransferWithPauseBit,
    OverbridgeStreaming,
    UsbAudioStreaming,
    UsbBusy,
    AcceptReplyNotSent,
    EndedUsbConfigChosen,
    EndedUnplugOrSuspend,
    EndedLeaseRanOut,
    EraseRunning,
    Unknown(u8),
}

impl Reason {
    pub fn from_code(c: u8) -> Self {
        match c {
            0 => Reason::None,
            1 => Reason::ModeNotOffered,
            2 => Reason::BadArgs,
            3 => Reason::RemoteControlOff,
            4 => Reason::FullSpeedLinkOrAutoSwitch,
            5 => Reason::WishesLinkTransfer,
            6 => Reason::MultitoneInstallOrRestart,
            7 => Reason::ElektronTransfer,
            8 => Reason::TransferWithPauseBit,
            9 => Reason::OverbridgeStreaming,
            10 => Reason::UsbAudioStreaming,
            11 => Reason::UsbBusy,
            12 => Reason::AcceptReplyNotSent,
            13 => Reason::EndedUsbConfigChosen,
            14 => Reason::EndedUnplugOrSuspend,
            15 => Reason::EndedLeaseRanOut,
            17 => Reason::EraseRunning,
            o => Reason::Unknown(o),
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Reason::None => 0,
            Reason::ModeNotOffered => 1,
            Reason::BadArgs => 2,
            Reason::RemoteControlOff => 3,
            Reason::FullSpeedLinkOrAutoSwitch => 4,
            Reason::WishesLinkTransfer => 5,
            Reason::MultitoneInstallOrRestart => 6,
            Reason::ElektronTransfer => 7,
            Reason::TransferWithPauseBit => 8,
            Reason::OverbridgeStreaming => 9,
            Reason::UsbAudioStreaming => 10,
            Reason::UsbBusy => 11,
            Reason::AcceptReplyNotSent => 12,
            Reason::EndedUsbConfigChosen => 13,
            Reason::EndedUnplugOrSuspend => 14,
            Reason::EndedLeaseRanOut => 15,
            Reason::EraseRunning => 17,
            Reason::Unknown(c) => c,
        }
    }

    /// What the UI says when the unit refuses ("DN2 busy: Elektron Transfer running").
    pub fn busy_text(self) -> String {
        let what = match self {
            Reason::FullSpeedLinkOrAutoSwitch => "full-speed link or auto switch",
            Reason::WishesLinkTransfer => "Wishes link, library or pool transfer",
            Reason::MultitoneInstallOrRestart => "Multitone install or restart",
            Reason::ElektronTransfer => "Elektron Transfer running",
            Reason::TransferWithPauseBit => "a transfer is running",
            Reason::OverbridgeStreaming => "Overbridge streaming (stop it first, or use FORCE)",
            Reason::UsbAudioStreaming => "USB audio streaming (stop it first, or use FORCE)",
            Reason::UsbBusy => "USB busy",
            Reason::AcceptReplyNotSent => "the accept reply was not sent, the switch was dropped",
            Reason::EraseRunning => "erase running",
            Reason::ModeNotOffered => "mode not offered",
            Reason::BadArgs => "bad arguments",
            Reason::RemoteControlOff => "REMOTE CONTROL off",
            Reason::None => "no reason given",
            Reason::EndedUsbConfigChosen => "USB CONFIG was chosen on the DN2",
            Reason::EndedUnplugOrSuspend => "unplugged or suspended",
            Reason::EndedLeaseRanOut => "lease ran out",
            Reason::Unknown(c) => return format!("DN2 busy: reason {c}"),
        };
        format!("DN2 busy: {what}")
    }
}

/// Answer byte 7.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeFlags(u8);

impl ModeFlags {
    pub fn from_byte(b: u8) -> Self {
        Self(b)
    }

    /// Bit 0: a temporary mode is on (it is not saved).
    pub fn temporary_on(self) -> bool {
        self.0 & 1 != 0
    }

    pub fn auto_switch_on(self) -> bool {
        self.0 & 2 != 0
    }

    pub fn switch_pending(self) -> bool {
        self.0 & 4 != 0
    }

    pub fn full_speed_link(self) -> bool {
        self.0 & 8 != 0
    }

    /// Bit 4: REMOTE CONTROL's state (reported only).
    pub fn remote_control_on(self) -> bool {
        self.0 & 16 != 0
    }
}

/// The 18 bytes every op answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbModeAnswer {
    pub version: u8,
    pub op: u8,
    pub reason: Reason,
    /// 0 none, 1 re-enumeration follows (the unit drops off the bus `delay_ms` later).
    pub action: u8,
    pub delay_ms: u16,
    /// The mode before the switch.
    pub current_mode: Mode,
    pub flags: ModeFlags,
    pub saved_mode: Mode,
    /// The stock mode word, raw.
    pub stock_mode_word: u8,
    pub busy_reason: Reason,
    pub last_result: Reason,
    pub lease_left_s: u16,
    /// Bit n = mode code n.
    pub offered_modes: u32,
}

impl UsbModeAnswer {
    pub fn decode_data(d: &[u8]) -> Result<Self, UsbModeError> {
        if d.len() < ANSWER_LEN {
            return Err(UsbModeError::BadAnswer(format!(
                "{} data bytes, wanted {ANSWER_LEN}",
                d.len()
            )));
        }
        if d[0] == 0 {
            return Err(UsbModeError::BadAnswer("version 0".into()));
        }
        Ok(Self {
            version: d[0],
            op: d[1],
            reason: Reason::from_code(d[2]),
            action: d[3],
            delay_ms: u16::from_be_bytes([d[4], d[5]]),
            current_mode: Mode::from_code(d[6]),
            flags: ModeFlags::from_byte(d[7]),
            saved_mode: Mode::from_code(d[8]),
            stock_mode_word: d[9],
            busy_reason: Reason::from_code(d[10]),
            last_result: Reason::from_code(d[11]),
            lease_left_s: u16::from_be_bytes([d[12], d[13]]),
            offered_modes: u32::from_be_bytes([d[14], d[15], d[16], d[17]]),
        })
    }

    /// Is mode `m` offered (bit `code` of the offered word)?
    pub fn offers(&self, m: Mode) -> bool {
        let c = m.code();
        c < 32 && self.offered_modes & (1u32 << c) != 0
    }

    /// The offered modes, lowest code first.
    pub fn offered_list(&self) -> Vec<Mode> {
        (0u8..32)
            .filter(|c| self.offered_modes & (1u32 << c) != 0)
            .map(Mode::from_code)
            .collect()
    }
}

/// Status and, when the unit sent them, the 18 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbModeReply {
    pub seq: u16,
    pub status: Status,
    pub answer: Option<UsbModeAnswer>,
}

/// Decodes a frame reply of command 0x57. Status 0 needs the 18 bytes; a refusal (status 2, 4, ...) may come with or
/// without them.
pub fn decode_reply(r: &Reply) -> Result<UsbModeReply, UsbModeError> {
    if r.cmd != CMD_USB_MODE {
        return Err(UsbModeError::BadAnswer(format!(
            "command {:#04x}, not {CMD_USB_MODE:#04x}",
            r.cmd
        )));
    }
    let status = Status::from_code(r.status);
    let answer = match UsbModeAnswer::decode_data(&r.data) {
        Ok(a) => Some(a),
        Err(e) if status == Status::Ok => return Err(e),
        Err(_) => None,
    };
    Ok(UsbModeReply {
        seq: r.seq,
        status,
        answer,
    })
}

/// A USB MODE request. Not a [`crate::request::Request`]: it can change the unit's USB mode, so it has its own type
/// and its own send path (`WishesLink::usb_mode`). Bit 15 of `seq` is always 0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsbModeRequest {
    seq: u16,
    op: u8,
    msg: Vec<u8>,
}

impl UsbModeRequest {
    /// Op 0 READ: the state; also renews the lease.
    pub fn read(seq: u16) -> Result<Self, UsbModeError> {
        Self::build(seq, OP_READ, &[])
    }

    /// Op 1 SWITCH to `mode`; `force` skips only the streaming checks; `lease_s` 0 = none, 1..=3600.
    pub fn switch(seq: u16, mode: Mode, force: bool, lease_s: u16) -> Result<Self, UsbModeError> {
        if lease_s > MAX_LEASE_S {
            return Err(UsbModeError::LeaseTooLong(lease_s));
        }
        let mut args = vec![mode.code(), if force { FLAG_FORCE } else { 0 }];
        args.extend_from_slice(&lease_s.to_be_bytes());
        Self::build(seq, OP_SWITCH, &args)
    }

    /// Op 2 SWITCH BACK to the mode saved in USB CONFIG.
    pub fn switch_back(seq: u16) -> Result<Self, UsbModeError> {
        Self::build(seq, OP_SWITCH_BACK, &[])
    }

    fn build(seq: u16, op: u8, args: &[u8]) -> Result<Self, UsbModeError> {
        if seq & 0x8000 != 0 {
            return Err(UsbModeError::SeqBit15(seq));
        }
        let mut a = Vec::with_capacity(1 + args.len());
        a.push(op);
        a.extend_from_slice(args);
        Ok(Self {
            seq,
            op,
            msg: frame::encode(seq, CMD_USB_MODE, &a),
        })
    }

    pub fn seq(&self) -> u16 {
        self.seq
    }

    pub fn op(&self) -> u8 {
        self.op
    }

    /// The whole message, `F0 .. F7`.
    pub fn bytes(&self) -> &[u8] {
        &self.msg
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn the_three_spec_examples_are_byte_exact() {
        assert_eq!(
            UsbModeRequest::read(1).unwrap().bytes(),
            [
                0xF0, 0x00, 0x20, 0x3C, 0x7D, 0x01, 0x00, 0x00, 0x01, 0x57, 0x00, 0xF7
            ]
        );
        assert_eq!(
            UsbModeRequest::switch(2, Mode::Overbridge, false, 10)
                .unwrap()
                .bytes(),
            [
                0xF0, 0x00, 0x20, 0x3C, 0x7D, 0x01, 0x00, 0x00, 0x02, 0x57, 0x01, 0x06, 0x00, 0x00,
                0x00, 0x0A, 0xF7
            ]
        );
        assert_eq!(
            UsbModeRequest::switch_back(3).unwrap().bytes(),
            [
                0xF0, 0x00, 0x20, 0x3C, 0x7D, 0x01, 0x00, 0x00, 0x03, 0x57, 0x02, 0xF7
            ]
        );
    }

    #[test]
    fn force_and_lease_land_in_the_arguments() {
        let r = UsbModeRequest::switch(0x0102, Mode::Overbridge, true, 3600).unwrap();
        let d = frame::unpack7(&r.bytes()[6..r.bytes().len() - 1]);
        assert_eq!(d, [0x01, 0x02, 0x57, 1, 6, 1, 0x0E, 0x10]);
        assert_eq!((r.seq(), r.op()), (0x0102, 1));
    }

    #[test]
    fn seq_bit_15_is_refused_for_every_op() {
        for s in [0x8000u16, 0x8001, 0xFFFF] {
            assert_eq!(UsbModeRequest::read(s), Err(UsbModeError::SeqBit15(s)));
            assert_eq!(
                UsbModeRequest::switch(s, Mode::Overbridge, false, 0),
                Err(UsbModeError::SeqBit15(s))
            );
            assert_eq!(
                UsbModeRequest::switch_back(s),
                Err(UsbModeError::SeqBit15(s))
            );
        }
        assert!(UsbModeRequest::read(0x7FFF).is_ok());
    }

    #[test]
    fn a_lease_over_3600_is_refused() {
        assert!(UsbModeRequest::switch(1, Mode::Overbridge, false, 3600).is_ok());
        assert_eq!(
            UsbModeRequest::switch(1, Mode::Overbridge, false, 3601),
            Err(UsbModeError::LeaseTooLong(3601))
        );
    }

    /// The 18 answer bytes a unit sends, field by field.
    #[derive(Clone, Copy)]
    pub(crate) struct Fields {
        pub op: u8,
        pub reason: u8,
        pub action: u8,
        pub current: u8,
        pub flags: u8,
        pub saved: u8,
        pub busy: u8,
        pub last: u8,
        pub lease: u16,
        pub offered: u32,
    }

    pub(crate) fn data(f: &Fields) -> Vec<u8> {
        let Fields {
            op,
            reason,
            action,
            current,
            flags,
            saved,
            busy,
            last,
            lease,
            offered,
        } = *f;
        let mut d = vec![
            1, op, reason, action, 0x00, 0xC8, current, flags, saved, 0x42, busy, last,
        ];
        d.extend_from_slice(&lease.to_be_bytes());
        d.extend_from_slice(&offered.to_be_bytes());
        d
    }

    #[test]
    fn an_answer_decodes_every_field() {
        let d = data(&Fields {
            op: 1,
            reason: 0,
            action: 1,
            current: 2,
            flags: 0b10101,
            saved: 5,
            busy: 7,
            last: 11,
            lease: 9,
            offered: (1 << 2) | (1 << 5) | (1 << 6) | (1 << 16),
        });
        let r = decode_reply(&Reply {
            seq: 2,
            cmd: CMD_USB_MODE,
            status: 0,
            data: d,
        })
        .unwrap();
        assert_eq!((r.seq, r.status), (2, Status::Ok));
        let a = r.answer.unwrap();
        assert_eq!(
            (a.version, a.op, a.reason, a.action, a.delay_ms),
            (1, 1, Reason::None, 1, 200)
        );
        assert_eq!(
            (a.current_mode, a.saved_mode, a.stock_mode_word),
            (Mode::UsbMidi, Mode::UsbAudioMidi, 0x42)
        );
        let f = a.flags;
        assert_eq!(
            (
                f.temporary_on(),
                f.auto_switch_on(),
                f.switch_pending(),
                f.full_speed_link(),
                f.remote_control_on()
            ),
            (true, false, true, false, true)
        );
        assert_eq!(
            (a.busy_reason, a.last_result, a.lease_left_s),
            (Reason::ElektronTransfer, Reason::UsbBusy, 9)
        );
        assert!(a.offers(Mode::Overbridge) && a.offers(Mode::UsbCue) && !a.offers(Mode::Class42));
        assert_eq!(
            a.offered_list(),
            [
                Mode::UsbMidi,
                Mode::UsbAudioMidi,
                Mode::Overbridge,
                Mode::UsbCue
            ]
        );
    }

    #[test]
    fn the_answer_travels_through_the_real_framing() {
        let mut body = vec![0x00, 0x05, 0xD7, 0x00];
        body.extend(data(&Fields {
            op: 0,
            reason: 0,
            action: 0,
            current: 6,
            flags: 0,
            saved: 2,
            busy: 0,
            last: 0,
            lease: 0,
            offered: 1 << 6,
        }));
        let mut msg = frame::HEADER.to_vec();
        msg.extend(frame::pack7(&body));
        msg.push(frame::EOX);
        let r = decode_reply(&frame::decode_reply(&msg).unwrap()).unwrap();
        assert_eq!(r.seq, 5);
        assert_eq!(r.answer.unwrap().current_mode, Mode::Overbridge);
    }

    #[test]
    fn codes_round_trip_and_unknown_ones_survive() {
        for c in 0..=255u8 {
            assert_eq!(Mode::from_code(c).code(), c);
            assert_eq!(Reason::from_code(c).code(), c);
        }
        assert_eq!(Mode::from_code(3), Mode::Other(3));
        assert_eq!(Reason::from_code(16), Reason::Unknown(16));
        assert_eq!(Status::from_code(2), Status::BadArgs);
        assert_eq!(Status::from_code(9), Status::Other(9));
    }

    #[test]
    fn a_short_ok_answer_is_an_error_but_a_bare_refusal_is_not() {
        let short = Reply {
            seq: 1,
            cmd: CMD_USB_MODE,
            status: 0,
            data: vec![1, 0, 0],
        };
        assert!(matches!(
            decode_reply(&short),
            Err(UsbModeError::BadAnswer(_))
        ));
        let bare = Reply {
            seq: 1,
            cmd: CMD_USB_MODE,
            status: 2,
            data: vec![],
        };
        let r = decode_reply(&bare).unwrap();
        assert_eq!((r.status, r.answer), (Status::BadArgs, None));
        let wrong_cmd = Reply {
            seq: 1,
            cmd: 13,
            status: 0,
            data: data(&Fields {
                op: 0,
                reason: 0,
                action: 0,
                current: 6,
                flags: 0,
                saved: 2,
                busy: 0,
                last: 0,
                lease: 0,
                offered: 0,
            }),
        };
        assert!(decode_reply(&wrong_cmd).is_err());
    }

    #[test]
    fn busy_texts_name_the_cause() {
        assert_eq!(
            Reason::ElektronTransfer.busy_text(),
            "DN2 busy: Elektron Transfer running"
        );
        assert!(Reason::OverbridgeStreaming.busy_text().contains("FORCE"));
        assert!(Reason::Unknown(99).busy_text().contains("99"));
    }
}

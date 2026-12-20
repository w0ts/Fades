// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! `UsbModeKeeper`: the app's automatic switch of the DN2 to OVERBRIDGE mode, as pure logic.
//!
//! No threads, no I/O, no clock of its own. The caller owns the MIDI port and the time:
//!
//! - every method takes `now` and returns at most one [`UsbModeRequest`] to send (through `WishesLink::usb_mode`);
//! - the caller feeds back the answer ([`UsbModeKeeper::on_reply`]) or, after [`crate::wishes::usbmode::REPLY_TIMEOUT`]
//!   (500 ms) without one, [`UsbModeKeeper::on_timeout`];
//! - it reports the port events (`on_port_gone` / `on_port_back`: the port named "Elektron Digitone II" vanishes
//!   and returns as the mode changes) and `on_wake` after the Mac slept;
//! - [`UsbModeKeeper::tick`] runs the clock (the READ every 3 s, the 2.5 s disconnect wait);
//! - [`UsbModeKeeper::quit`] asks for SWITCH BACK; call it after closing the app's own USB streams, and keep ticking
//!   until [`UsbModeKeeper::is_done`].
//!
//! At most one request is in flight. After a SWITCH the unit accepted with "re-enumeration follows", NOTHING is sent
//! on MIDI until the port is back (a `SysEx` cut mid-way leaks stock's RX blocks); if the port does not vanish within
//! 2.5 s, one READ finds out why (the "last result").

use crate::wishes::usbmode::{
    MAX_LEASE_S, Mode, Reason, Status, UsbModeAnswer, UsbModeReply, UsbModeRequest, decode_reply,
};
use std::time::{Duration, Instant};

pub const DEFAULT_LEASE_S: u16 = 10;
pub const POLL_EVERY: Duration = Duration::from_secs(3);
pub const DISCONNECT_WAIT: Duration = Duration::from_millis(2500);
/// `quit` gives up waiting for the unit to come back after this (the lease then ends the temporary mode).
pub const QUIT_GIVE_UP: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeeperConfig {
    /// SWITCH with FORCE (skips only the streaming checks). Only when the caller asks.
    pub force: bool,
    pub lease_s: u16,
    pub poll_every: Duration,
    pub disconnect_wait: Duration,
}

impl Default for KeeperConfig {
    fn default() -> Self {
        Self {
            force: false,
            lease_s: DEFAULT_LEASE_S,
            poll_every: POLL_EVERY,
            disconnect_wait: DISCONNECT_WAIT,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeeperState {
    /// Not started.
    Idle,
    /// A READ is out (first one, after a wake, after the port came back).
    Reading,
    /// A SWITCH is out.
    Switching,
    /// The unit accepted the switch: waiting for the port to vanish (nothing is sent).
    WaitDisconnect,
    /// The port vanished: waiting for it to come back (nothing is sent).
    WaitReconnect,
    /// The unit is in OVERBRIDGE mode; READ every 3 s keeps the lease.
    Running,
    /// The unit refused the SWITCH (status 4); tried again on the next poll.
    Refused(Reason),
    /// No disconnect followed the accepted switch; the READ's "last result" says why. Tried again on the next poll.
    Failed(Reason),
    /// The unit does not offer OVERBRIDGE (or refused the mode as bad arguments).
    Unavailable,
    /// No answer in 500 ms (`no_answer`), or status 2 to READ: stock / older firmware.
    NotSupported {
        no_answer: bool,
    },
    /// The User chose USB CONFIG on the DN2: left alone until a wake or a replug.
    UserChoseConfig,
    /// The unit stopped answering or the port is gone; asked again when it is back.
    Lost,
    /// SWITCH BACK is out.
    Leaving,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Start,
    Poll,
    Verify,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pending {
    Read(Purpose),
    Switch,
    Back,
}

/// Whether the DN2's MIDI port is there: it vanishes while the mode changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Port {
    Up,
    Gone,
}

#[derive(Debug)]
pub struct UsbModeKeeper {
    cfg: KeeperConfig,
    state: KeeperState,
    port: Port,
    seq: u16,
    in_flight: Option<(Pending, u16)>,
    next_poll: Instant,
    disconnect_deadline: Instant,
    was_running: bool,
    we_switched: bool,
    last: Option<UsbModeAnswer>,
    quit_deadline: Option<Instant>,
    restart: bool,
}

impl UsbModeKeeper {
    pub fn new(cfg: KeeperConfig, now: Instant) -> Self {
        let cfg = KeeperConfig {
            lease_s: cfg.lease_s.min(MAX_LEASE_S),
            ..cfg
        };
        Self {
            cfg,
            state: KeeperState::Idle,
            port: Port::Up,
            // Its own range: the Wishes app numbers from 0x7B00, and both may
            // see the same answers.
            seq: 0x5A00,
            in_flight: None,
            next_poll: now,
            disconnect_deadline: now,
            was_running: false,
            we_switched: false,
            last: None,
            quit_deadline: None,
            restart: false,
        }
    }

    pub fn state(&self) -> &KeeperState {
        &self.state
    }

    pub fn last_answer(&self) -> Option<&UsbModeAnswer> {
        self.last.as_ref()
    }

    pub fn is_done(&self) -> bool {
        self.state == KeeperState::Done
    }

    /// Is a request out, waiting for its answer or its timeout?
    pub fn waiting_for_reply(&self) -> bool {
        self.in_flight.is_some()
    }

    /// The next instant `tick` has something to do (so the caller can sleep until then); `None`: only events.
    pub fn next_deadline(&self) -> Option<Instant> {
        if self.in_flight.is_some() {
            return None;
        }
        if self.quit_deadline.is_some() {
            return self.quit_deadline;
        }
        match self.state {
            KeeperState::WaitDisconnect => Some(self.disconnect_deadline),
            KeeperState::Running
            | KeeperState::Refused(_)
            | KeeperState::Failed(_)
            | KeeperState::Lost
                if self.port == Port::Up =>
            {
                Some(self.next_poll)
            }
            _ => None,
        }
    }

    /// What the UI says, in plain words.
    pub fn message(&self) -> String {
        match &self.state {
            KeeperState::Idle => "USB MODE: not started".into(),
            KeeperState::Reading => "Asking the DN2 for its USB mode...".into(),
            KeeperState::Switching => "Switching the DN2 to Overbridge mode...".into(),
            KeeperState::WaitDisconnect | KeeperState::WaitReconnect => "DN2 is switching to Overbridge mode, waiting for it to come back...".into(),
            KeeperState::Running => "DN2 in Overbridge mode".into(),
            KeeperState::Refused(r) => r.busy_text(),
            KeeperState::Failed(r) => match r {
                Reason::UsbBusy | Reason::AcceptReplyNotSent => format!("DN2 did not switch: {}", r.busy_text().trim_start_matches("DN2 busy: ")),
                _ => "DN2 did not switch to Overbridge mode (it did not disconnect)".into(),
            },
            KeeperState::Unavailable => match &self.last {
                Some(a) => format!("this DN2 does not offer Overbridge mode (offers: {})", a.offered_list().iter().map(|m| m.name()).collect::<Vec<_>>().join(", ")),
                None => "this DN2 does not offer Overbridge mode".into(),
            },
            KeeperState::NotSupported { no_answer: true } => "this firmware has no USB MODE command (Wishes 2.0 needed)".into(),
            KeeperState::NotSupported { no_answer: false } => "this firmware build has no USB MODE command, or refused it (status 2; Wishes 2.0 needed)".into(),
            KeeperState::UserChoseConfig => "USB CONFIG was chosen on the DN2: the app leaves the mode alone".into(),
            KeeperState::Lost => "DN2 not answering".into(),
            KeeperState::Leaving => "Switching the DN2 back...".into(),
            KeeperState::Done => "USB MODE: done".into(),
        }
    }

    // ---- events -----------------------------------------------------------------------------------------------

    /// On start: READ.
    pub fn start(&mut self, now: Instant) -> Option<UsbModeRequest> {
        self.begin_start_read(now)
    }

    /// The clock: the 3 s READ, the 2.5 s disconnect wait, `quit`'s give-up.
    pub fn tick(&mut self, now: Instant) -> Option<UsbModeRequest> {
        if self.quit_deadline.is_some() {
            if self.state != KeeperState::Done && self.quit_deadline.is_some_and(|d| now >= d) {
                self.in_flight = None;
                self.state = KeeperState::Done;
                return None;
            }
            if self.in_flight.is_none()
                && self.state == KeeperState::WaitDisconnect
                && now >= self.disconnect_deadline
                && self.port == Port::Up
            {
                // the switch never happened (no disconnect): nothing temporary, SWITCH BACK is harmless
                self.state = KeeperState::Leaving;
                return self.send(Pending::Back, now);
            }
            return None;
        }
        if self.in_flight.is_some() || self.port == Port::Gone {
            return None;
        }
        match self.state {
            KeeperState::WaitDisconnect if now >= self.disconnect_deadline => {
                self.send(Pending::Read(Purpose::Verify), now)
            }
            KeeperState::Running
            | KeeperState::Refused(_)
            | KeeperState::Failed(_)
            | KeeperState::Lost
                if now >= self.next_poll =>
            {
                self.send(Pending::Read(Purpose::Poll), now)
            }
            _ => None,
        }
    }

    /// The unit's answer (decoded) to the request in flight. A stray or late answer is ignored.
    pub fn on_reply(&mut self, now: Instant, reply: &UsbModeReply) -> Option<UsbModeRequest> {
        match self.in_flight {
            Some((p, seq)) if seq == reply.seq => {
                self.in_flight = None;
                let out = match p {
                    Pending::Read(purpose) => self.read_answered(now, purpose, reply),
                    Pending::Switch => self.switch_answered(now, reply),
                    Pending::Back => {
                        self.we_switched = false;
                        self.state = KeeperState::Done;
                        None
                    }
                };
                out.or_else(|| self.pump(now))
            }
            _ => None,
        }
    }

    /// Convenience: decode a frame reply, then `on_reply`. A reply that is not a USB MODE answer is ignored.
    pub fn on_frame_reply(
        &mut self,
        now: Instant,
        r: &crate::wishes::frame::Reply,
    ) -> Option<UsbModeRequest> {
        match decode_reply(r) {
            Ok(rep) => self.on_reply(now, &rep),
            Err(_) => None,
        }
    }

    /// No answer within 500 ms.
    pub fn on_timeout(&mut self, now: Instant) -> Option<UsbModeRequest> {
        let Some((p, _)) = self.in_flight.take() else {
            return self.pump(now);
        };
        match p {
            Pending::Read(Purpose::Start) if self.last.is_none() => {
                self.state = KeeperState::NotSupported { no_answer: true }
            }
            Pending::Read(_) => {
                self.state = KeeperState::Lost;
                self.next_poll = now + self.cfg.poll_every;
            }
            // unknown whether the unit took it: stay silent as if it did
            Pending::Switch => {
                self.we_switched = true;
                self.state = KeeperState::WaitDisconnect;
                self.disconnect_deadline = now + self.cfg.disconnect_wait;
            }
            Pending::Back => self.state = KeeperState::Done,
        }
        self.pump(now)
    }

    /// The DN2's MIDI port vanished (unplug, sleep, or the switch's re-enumeration).
    pub fn on_port_gone(&mut self, now: Instant) -> Option<UsbModeRequest> {
        self.port = Port::Gone;
        let pending = self.in_flight.take();
        self.state = match (pending, &self.state) {
            (Some((Pending::Back, _)), _) | (_, KeeperState::Done | KeeperState::Leaving) => {
                KeeperState::Done
            }
            (Some((Pending::Switch, _)), _) => {
                self.we_switched = true;
                KeeperState::WaitReconnect
            }
            (_, KeeperState::WaitDisconnect | KeeperState::WaitReconnect) => {
                KeeperState::WaitReconnect
            }
            (_, KeeperState::NotSupported { no_answer }) => KeeperState::NotSupported {
                no_answer: *no_answer,
            },
            _ => KeeperState::Lost,
        };
        self.pump(now)
    }

    /// A port named "Elektron Digitone II" is there again (the caller reopened its link).
    pub fn on_port_back(&mut self, now: Instant) -> Option<UsbModeRequest> {
        self.port = Port::Up;
        if self.quit_deadline.is_some()
            || matches!(self.state, KeeperState::Done | KeeperState::Leaving)
        {
            return self.pump(now);
        }
        if self.in_flight.is_some() {
            self.restart = true;
            return None;
        }
        self.begin_start_read(now)
    }

    /// The Mac woke from sleep: the temporary mode ended (reason 14); look and switch again.
    pub fn on_wake(&mut self, now: Instant) -> Option<UsbModeRequest> {
        if self.quit_deadline.is_some()
            || matches!(
                self.state,
                KeeperState::Done
                    | KeeperState::Leaving
                    | KeeperState::WaitDisconnect
                    | KeeperState::WaitReconnect
            )
        {
            return self.pump(now);
        }
        if self.port == Port::Gone {
            return None; // on_port_back starts the READ
        }
        if self.in_flight.is_some() {
            self.restart = true;
            return None;
        }
        self.begin_start_read(now)
    }

    /// The app quits (its own USB streams are closed): SWITCH BACK when this app switched the unit. Keep ticking
    /// until `is_done`; if the unit is mid re-enumeration it is sent once the port is back, or dropped after
    /// [`QUIT_GIVE_UP`] (the lease then ends the temporary mode).
    pub fn quit(&mut self, now: Instant) -> Option<UsbModeRequest> {
        if self.quit_deadline.is_some() {
            return self.pump(now);
        }
        self.quit_deadline = Some(now + QUIT_GIVE_UP);
        self.pump(now)
    }

    // ---- internals --------------------------------------------------------------------------------------------

    fn next_seq(&mut self) -> u16 {
        self.seq = (self.seq % 0x7FFF) + 1; // 1..=0x7FFF: bit 15 is never set
        self.seq
    }

    fn send(&mut self, p: Pending, _now: Instant) -> Option<UsbModeRequest> {
        let seq = self.next_seq();
        let req = match p {
            Pending::Read(_) => UsbModeRequest::read(seq),
            Pending::Switch => {
                UsbModeRequest::switch(seq, Mode::Overbridge, self.cfg.force, self.cfg.lease_s)
            }
            Pending::Back => UsbModeRequest::switch_back(seq),
        }
        .ok()?;
        self.in_flight = Some((p, seq));
        Some(req)
    }

    fn begin_start_read(&mut self, now: Instant) -> Option<UsbModeRequest> {
        self.state = KeeperState::Reading;
        self.send(Pending::Read(Purpose::Start), now)
    }

    fn needs_back(&self) -> bool {
        self.we_switched || self.last.as_ref().is_some_and(|a| a.flags.temporary_on())
    }

    /// What is due once nothing is in flight: the quit, or a queued restart.
    fn pump(&mut self, now: Instant) -> Option<UsbModeRequest> {
        if self.in_flight.is_some() || self.state == KeeperState::Done {
            return None;
        }
        if self.quit_deadline.is_some() {
            if !self.needs_back() {
                self.state = KeeperState::Done;
                return None;
            }
            if self.port == Port::Up
                && self.state != KeeperState::WaitDisconnect
                && self.state != KeeperState::Leaving
            {
                self.state = KeeperState::Leaving;
                return self.send(Pending::Back, now);
            }
            return None;
        }
        if self.restart && self.port == Port::Up {
            self.restart = false;
            return self.begin_start_read(now);
        }
        None
    }

    fn read_answered(
        &mut self,
        now: Instant,
        purpose: Purpose,
        reply: &UsbModeReply,
    ) -> Option<UsbModeRequest> {
        let answer = match (&reply.status, &reply.answer) {
            (Status::Ok, Some(a)) => a.clone(),
            (Status::BadArgs, _) => {
                self.state = KeeperState::NotSupported { no_answer: false };
                return None;
            }
            _ => {
                self.state = KeeperState::Lost;
                self.next_poll = now + self.cfg.poll_every;
                return None;
            }
        };
        self.last = Some(answer.clone());
        self.next_poll = now + self.cfg.poll_every;
        if answer.current_mode == Mode::Overbridge {
            self.state = KeeperState::Running;
            self.was_running = true;
            return None;
        }
        if self.quit_deadline.is_some() {
            return None;
        }
        if purpose == Purpose::Verify {
            // the accepted switch did not happen: "last result" says why
            self.state = KeeperState::Failed(answer.last_result);
            return None;
        }
        if answer.reason == Reason::EndedUsbConfigChosen && self.was_running {
            self.was_running = false;
            self.state = KeeperState::UserChoseConfig;
            return None;
        }
        self.was_running = false;
        if !answer.offers(Mode::Overbridge) {
            self.state = KeeperState::Unavailable;
            return None;
        }
        // not in mode 6 and 6 is offered (reason 14 / 15 = the temporary mode ended: switch again)
        self.state = KeeperState::Switching;
        self.send(Pending::Switch, now)
    }

    fn switch_answered(&mut self, now: Instant, reply: &UsbModeReply) -> Option<UsbModeRequest> {
        match reply.status {
            Status::Ok => {
                self.we_switched = true;
                let action = reply.answer.as_ref().map_or(1, |a| a.action);
                if action == 1 {
                    self.state = KeeperState::WaitDisconnect;
                    self.disconnect_deadline = now + self.cfg.disconnect_wait;
                } else {
                    // already in that mode: only the lease changed
                    self.state = KeeperState::Running;
                    self.was_running = true;
                    self.next_poll = now + self.cfg.poll_every;
                }
            }
            Status::Busy => {
                let r = reply.answer.as_ref().map_or(Reason::UsbBusy, |a| a.reason);
                self.state = KeeperState::Refused(r);
                self.next_poll = now + self.cfg.poll_every;
            }
            Status::BadArgs => self.state = KeeperState::Unavailable,
            Status::RemoteControlOff => {
                self.state = KeeperState::Refused(Reason::RemoteControlOff);
                self.next_poll = now + self.cfg.poll_every;
            }
            Status::Other(_) => {
                self.state = KeeperState::Lost;
                self.next_poll = now + self.cfg.poll_every;
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wishes::frame::{self, Reply};
    use crate::wishes::usbmode::{CMD_USB_MODE, tests::Fields, tests::data};

    const OFFERED: u32 = (1 << 2) | (1 << 5) | (1 << 6) | (1 << 16);

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum Firmware {
        Wishes,
        /// Accepts the switch but never drops off (last result 11).
        Stuck,
        /// Answers nothing at all.
        Stock,
        /// Answers status 2 to everything (a build without the command).
        NoCommand,
    }

    /// A simulated unit speaking command 0x57.
    struct Unit {
        mode: u8,
        saved: u8,
        offered: u32,
        busy: Reason,
        streaming: Reason,
        temporary: bool,
        last_result: u8,
        /// the unit's reason for the last mode change away from 6 (14 unplug, 15 lease, 13 USB CONFIG)
        reason_now: u8,
        /// How the simulated firmware behaves.
        firmware: Firmware,
    }

    impl Unit {
        fn new(mode: u8) -> Self {
            Unit {
                mode,
                saved: 2,
                offered: OFFERED,
                busy: Reason::None,
                streaming: Reason::None,
                temporary: mode == 6,
                last_result: 0,
                reason_now: 0,
                firmware: Firmware::Wishes,
            }
        }

        fn flags(&self) -> u8 {
            u8::from(self.temporary) | 0x10
        }

        fn answer(&self, op: u8, reason: u8, action: u8) -> Vec<u8> {
            data(&Fields {
                op,
                reason,
                action,
                current: self.mode,
                flags: self.flags(),
                saved: self.saved,
                busy: self.busy.code(),
                last: self.last_result,
                lease: if self.temporary { 10 } else { 0 },
                offered: self.offered,
            })
        }

        /// The reply to one request message, or `None` (no answer).
        fn handle(&mut self, msg: &[u8], force_seen: &mut Vec<bool>) -> Option<Reply> {
            if self.firmware == Firmware::Stock {
                return None;
            }
            let d = frame::unpack7(&msg[6..msg.len() - 1]);
            let seq = u16::from_be_bytes([d[0], d[1]]);
            assert_eq!(d[2], CMD_USB_MODE);
            let rep = |status: u8, data: Vec<u8>| {
                Some(Reply {
                    seq,
                    cmd: CMD_USB_MODE,
                    status,
                    data,
                })
            };
            if self.firmware == Firmware::NoCommand {
                return rep(2, vec![]);
            }
            match d[3] {
                0 => rep(0, self.answer(0, self.reason_now, 0)),
                1 => {
                    let (mode, force) = (d[4], d[5] & 1 != 0);
                    force_seen.push(force);
                    if self.offered & (1 << mode) == 0 {
                        return rep(2, self.answer(1, 1, 0));
                    }
                    if self.busy != Reason::None {
                        return rep(4, self.answer(1, self.busy.code(), 0));
                    }
                    if self.streaming != Reason::None && !force {
                        return rep(4, self.answer(1, self.streaming.code(), 0));
                    }
                    if mode == self.mode {
                        return rep(0, self.answer(1, 0, 0));
                    }
                    let a = self.answer(1, 0, 1); // mode before the switch
                    if self.firmware == Firmware::Stuck {
                        self.last_result = 11;
                    } else {
                        self.mode = mode;
                        self.temporary = true;
                    }
                    rep(0, a)
                }
                2 => {
                    if !self.temporary {
                        return rep(0, self.answer(2, 0, 0));
                    }
                    let a = self.answer(2, 0, 1);
                    self.mode = self.saved;
                    self.temporary = false;
                    rep(0, a)
                }
                op => panic!("unknown op {op}"),
            }
        }
    }

    /// The caller: a fake clock, the keeper, the unit, and a log of what went out.
    struct Rig {
        k: UsbModeKeeper,
        u: Unit,
        t0: Instant,
        now: Instant,
        /// (op, millis since t0) of every request sent
        sent: Vec<(u8, u128)>,
        forces: Vec<bool>,
        port_up: bool,
    }

    impl Rig {
        fn new(u: Unit) -> Self {
            Self::with(u, KeeperConfig::default())
        }

        fn with(u: Unit, cfg: KeeperConfig) -> Self {
            let t0 = Instant::now();
            Rig {
                k: UsbModeKeeper::new(cfg, t0),
                u,
                t0,
                now: t0,
                sent: vec![],
                forces: vec![],
                port_up: true,
            }
        }

        fn ms(&self) -> u128 {
            (self.now - self.t0).as_millis()
        }

        fn advance(&mut self, ms: u64) {
            self.now += Duration::from_millis(ms);
        }

        fn ops(&self) -> Vec<u8> {
            self.sent.iter().map(|s| s.0).collect()
        }

        /// Sends what the keeper returned and feeds every answer back, until nothing more goes out.
        fn run(&mut self, mut req: Option<UsbModeRequest>) {
            while let Some(r) = req {
                assert!(self.port_up, "a request was sent while the port is gone");
                assert_eq!(r.seq() & 0x8000, 0, "bit 15 set");
                self.sent.push((r.op(), self.ms()));
                let reply = self.u.handle(r.bytes(), &mut self.forces);
                req = if let Some(f) = reply {
                    self.advance(5);
                    let rep = decode_reply(&f).unwrap();
                    self.k.on_reply(self.now, &rep)
                } else {
                    self.advance(500);
                    self.k.on_timeout(self.now)
                };
            }
            // the unit accepted a switch: it drops off the bus a little later; the caller sees the port go
        }

        fn start(&mut self) {
            let r = self.k.start(self.now);
            self.run(r);
        }

        fn tick_at(&mut self, ms: u64) {
            self.advance(ms);
            let r = self.k.tick(self.now);
            self.run(r);
        }

        fn port_gone(&mut self) {
            self.port_up = false;
            let r = self.k.on_port_gone(self.now);
            self.run(r);
        }

        fn port_back(&mut self) {
            self.port_up = true;
            let r = self.k.on_port_back(self.now);
            self.run(r);
        }

        fn wake(&mut self) {
            let r = self.k.on_wake(self.now);
            self.run(r);
        }

        fn quit(&mut self) {
            let r = self.k.quit(self.now);
            self.run(r);
        }

        /// start, switch, the port goes and comes back: Running.
        fn go_running(&mut self) {
            self.start();
            self.advance(300);
            self.port_gone();
            self.advance(500);
            self.port_back();
            assert_eq!(self.k.state(), &KeeperState::Running);
        }
    }

    #[test]
    fn already_in_mode_6_sends_one_read_and_then_only_the_3s_reads() {
        let mut rig = Rig::new(Unit::new(6));
        rig.start();
        assert_eq!(rig.ops(), [0]);
        assert_eq!(rig.k.state(), &KeeperState::Running);
        assert_eq!(rig.k.message(), "DN2 in Overbridge mode");
        rig.tick_at(2900);
        assert_eq!(rig.ops(), [0], "no read before 3 s");
        rig.tick_at(200);
        assert_eq!(rig.ops(), [0, 0]);
        rig.tick_at(3005);
        assert_eq!(rig.ops(), [0, 0, 0]);
        assert!(rig.sent.iter().all(|s| s.0 == 0), "never a SWITCH");
    }

    #[test]
    fn switch_then_silence_until_the_port_is_back() {
        let mut rig = Rig::new(Unit::new(2));
        rig.start();
        assert_eq!(rig.ops(), [0, 1], "READ, then SWITCH");
        assert_eq!(rig.forces, [false], "FORCE only when asked");
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
        let n = rig.sent.len();
        rig.tick_at(1000);
        rig.tick_at(1000);
        assert_eq!(
            rig.sent.len(),
            n,
            "nothing on MIDI while the unit re-enumerates"
        );
        rig.port_gone();
        assert_eq!(rig.k.state(), &KeeperState::WaitReconnect);
        for _ in 0..5 {
            rig.tick_at(1000);
        }
        assert_eq!(rig.sent.len(), n);
        rig.port_back();
        assert_eq!(rig.ops(), [0, 1, 0], "the port is back: one READ confirms");
        assert_eq!(rig.k.state(), &KeeperState::Running);
        assert_eq!(rig.k.last_answer().unwrap().current_mode, Mode::Overbridge);
    }

    #[test]
    fn the_switch_carries_lease_10_and_mode_6() {
        let mut k = UsbModeKeeper::new(KeeperConfig::default(), Instant::now());
        let now = Instant::now();
        let first = k.start(now).unwrap();
        let rep = UsbModeReply {
            seq: first.seq(),
            status: Status::Ok,
            answer: Some(
                UsbModeAnswer::decode_data(&data(&Fields {
                    op: 0,
                    reason: 0,
                    action: 0,
                    current: 2,
                    flags: 0,
                    saved: 2,
                    busy: 0,
                    last: 0,
                    lease: 0,
                    offered: OFFERED,
                }))
                .unwrap(),
            ),
        };
        let sw = k.on_reply(now, &rep).unwrap();
        let d = frame::unpack7(&sw.bytes()[6..sw.bytes().len() - 1]);
        assert_eq!(&d[2..], &[CMD_USB_MODE, 1, 6, 0, 0, 10]);
    }

    #[test]
    fn a_refusal_names_the_reason_and_is_asked_again_on_the_next_poll() {
        let mut u = Unit::new(2);
        u.busy = Reason::ElektronTransfer;
        let mut rig = Rig::new(u);
        rig.start();
        assert_eq!(rig.ops(), [0, 1]);
        assert_eq!(
            rig.k.state(),
            &KeeperState::Refused(Reason::ElektronTransfer)
        );
        assert_eq!(rig.k.message(), "DN2 busy: Elektron Transfer running");
        rig.tick_at(2000);
        assert_eq!(rig.ops(), [0, 1]);
        rig.tick_at(1100);
        assert_eq!(rig.ops(), [0, 1, 0, 1], "READ + SWITCH again after 3 s");
        // the transfer ends: the next poll switches
        rig.u.busy = Reason::None;
        rig.tick_at(3100);
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
    }

    #[test]
    fn streaming_is_refused_with_reason_9_and_force_overrides() {
        let mut u = Unit::new(2);
        u.streaming = Reason::OverbridgeStreaming;
        let mut rig = Rig::new(u);
        rig.start();
        assert_eq!(
            rig.k.state(),
            &KeeperState::Refused(Reason::OverbridgeStreaming)
        );
        assert!(
            rig.k
                .message()
                .starts_with("DN2 busy: Overbridge streaming")
        );

        let mut u = Unit::new(2);
        u.streaming = Reason::UsbAudioStreaming;
        let mut rig = Rig::with(
            u,
            KeeperConfig {
                force: true,
                ..KeeperConfig::default()
            },
        );
        rig.start();
        assert_eq!(rig.forces, [true]);
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
    }

    #[test]
    fn no_answer_in_500ms_means_not_supported_and_the_keeper_goes_quiet() {
        let mut u = Unit::new(2);
        u.firmware = Firmware::Stock;
        let mut rig = Rig::new(u);
        rig.start();
        assert_eq!(
            rig.k.state(),
            &KeeperState::NotSupported { no_answer: true }
        );
        assert_eq!(
            rig.k.message(),
            "this firmware has no USB MODE command (Wishes 2.0 needed)"
        );
        for _ in 0..5 {
            rig.tick_at(3100);
        }
        assert_eq!(rig.ops(), [0], "one READ, nothing more");
        // a firmware flashed meanwhile: a replug asks again
        rig.u.firmware = Firmware::Wishes;
        rig.port_gone();
        rig.port_back();
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
    }

    #[test]
    fn status_2_to_the_read_is_not_supported_too() {
        let mut u = Unit::new(2);
        u.firmware = Firmware::NoCommand;
        let mut rig = Rig::new(u);
        rig.start();
        assert_eq!(
            rig.k.state(),
            &KeeperState::NotSupported { no_answer: false }
        );
        assert!(rig.k.message().contains("no USB MODE command"));
        assert!(rig.k.message().contains("Wishes 2.0"));
        rig.tick_at(10_000);
        assert_eq!(rig.ops(), [0]);
    }

    #[test]
    fn a_mode_6_that_is_not_offered_is_reported_and_never_sent() {
        let mut u = Unit::new(2);
        u.offered = (1 << 2) | (1 << 5);
        let mut rig = Rig::new(u);
        rig.start();
        assert_eq!(rig.k.state(), &KeeperState::Unavailable);
        assert_eq!(rig.ops(), [0]);
        assert!(rig.k.message().contains("USB MIDI"));
    }

    #[test]
    fn no_disconnect_within_2_5s_reads_the_last_result() {
        let mut u = Unit::new(2);
        u.firmware = Firmware::Stuck;
        let mut rig = Rig::new(u);
        rig.start();
        assert_eq!(rig.ops(), [0, 1]);
        let t_switch = rig.ms();
        rig.tick_at(2000);
        assert_eq!(rig.ops(), [0, 1], "still silent at 2 s");
        let wait = 2500 - (rig.ms() - t_switch) as u64;
        rig.tick_at(wait);
        assert_eq!(rig.ops(), [0, 1, 0], "READ at 2.5 s");
        assert_eq!(rig.k.state(), &KeeperState::Failed(Reason::UsbBusy));
        assert_eq!(rig.k.message(), "DN2 did not switch: USB busy");
        // later polls try again (the unit is free now)
        rig.u.firmware = Firmware::Wishes;
        rig.tick_at(3100);
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
    }

    #[test]
    fn a_lost_switch_reply_is_treated_as_accepted_and_nothing_is_sent() {
        // the SWITCH reply is lost
        let mut rig = Rig::new(Unit::new(2));
        let first = rig.k.start(rig.now).unwrap();
        let f = rig.u.handle(first.bytes(), &mut vec![]).unwrap();
        let sw = rig.k.on_reply(rig.now, &decode_reply(&f).unwrap()).unwrap();
        assert_eq!(sw.op(), 1);
        rig.advance(500);
        assert!(rig.k.on_timeout(rig.now).is_none());
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
        rig.advance(1000);
        assert!(rig.k.tick(rig.now).is_none());
    }

    #[test]
    fn sleep_and_wake_switch_again() {
        let mut rig = Rig::new(Unit::new(2));
        rig.go_running();
        assert_eq!(rig.ops(), [0, 1, 0]);
        // the Mac sleeps: the port goes, the temporary mode ends with reason 14
        rig.port_gone();
        assert_eq!(rig.k.state(), &KeeperState::Lost);
        rig.tick_at(10_000);
        assert_eq!(rig.ops(), [0, 1, 0], "nothing while the port is gone");
        rig.u.mode = 2;
        rig.u.temporary = false;
        rig.u.reason_now = 14;
        rig.advance(100);
        rig.wake();
        assert_eq!(
            rig.ops(),
            [0, 1, 0],
            "the port is not back yet: wake waits for it"
        );
        rig.port_back();
        assert_eq!(
            rig.ops(),
            [0, 1, 0, 0, 1],
            "READ shows reason 14, SWITCH again"
        );
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
    }

    #[test]
    fn a_wake_with_the_port_still_there_reads_and_switches() {
        let mut rig = Rig::new(Unit::new(2));
        rig.go_running();
        rig.u.mode = 2;
        rig.u.temporary = false;
        rig.u.reason_now = 14;
        rig.advance(100);
        rig.wake();
        assert_eq!(rig.ops(), [0, 1, 0, 0, 1]);
    }

    #[test]
    fn a_lease_that_ran_out_is_switched_again_by_the_next_poll() {
        let mut rig = Rig::new(Unit::new(2));
        rig.go_running();
        rig.u.mode = 2;
        rig.u.temporary = false;
        rig.u.reason_now = 15;
        rig.tick_at(3100);
        assert_eq!(rig.ops(), [0, 1, 0, 0, 1]);
    }

    #[test]
    fn usb_config_chosen_on_the_unit_is_left_alone() {
        let mut rig = Rig::new(Unit::new(2));
        rig.go_running();
        rig.u.mode = 5;
        rig.u.temporary = false;
        rig.u.reason_now = 13;
        rig.tick_at(3100);
        assert_eq!(rig.k.state(), &KeeperState::UserChoseConfig);
        assert_eq!(rig.ops(), [0, 1, 0, 0]);
        rig.tick_at(10_000);
        assert_eq!(rig.ops(), [0, 1, 0, 0], "no fight with the User");
        // a replug or wake looks again
        rig.u.reason_now = 0;
        rig.wake();
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
    }

    #[test]
    fn a_replug_while_running_switches_again() {
        let mut rig = Rig::new(Unit::new(2));
        rig.go_running();
        rig.port_gone();
        rig.u.mode = 2; // a fresh enumeration is in the saved mode
        rig.u.temporary = false;
        rig.u.reason_now = 14;
        rig.port_back();
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
        assert_eq!(rig.ops(), [0, 1, 0, 0, 1]);
    }

    #[test]
    fn quit_switches_back_and_ends() {
        let mut rig = Rig::new(Unit::new(2));
        rig.go_running();
        rig.quit();
        assert_eq!(rig.ops(), [0, 1, 0, 2]);
        assert!(rig.k.is_done());
        assert_eq!(rig.u.mode, 2);
        rig.tick_at(5000);
        assert_eq!(rig.ops(), [0, 1, 0, 2], "nothing after done");
    }

    #[test]
    fn quit_with_nothing_switched_sends_nothing() {
        let mut rig = Rig::new(Unit::new(2));
        assert!(rig.k.quit(rig.now).is_none());
        assert!(rig.k.is_done());
        let mut u = Unit::new(5);
        u.offered = 1 << 5; // 6 not offered: the keeper never switches
        let mut rig = Rig::new(u);
        rig.start();
        rig.quit();
        assert_eq!(rig.ops(), [0]);
        assert!(rig.k.is_done());
    }

    #[test]
    fn quit_in_the_middle_of_the_reenumeration_waits_for_the_port() {
        let mut rig = Rig::new(Unit::new(2));
        rig.start();
        assert_eq!(rig.k.state(), &KeeperState::WaitDisconnect);
        rig.quit();
        assert_eq!(rig.ops(), [0, 1], "nothing sent now");
        assert!(!rig.k.is_done());
        rig.port_gone();
        assert!(!rig.k.is_done());
        rig.advance(600);
        rig.port_back();
        assert_eq!(
            rig.ops(),
            [0, 1, 2],
            "SWITCH BACK right after the port is back"
        );
        assert!(rig.k.is_done());
    }

    #[test]
    fn quit_gives_up_after_5s_when_the_unit_never_returns() {
        let mut rig = Rig::new(Unit::new(2));
        rig.start();
        rig.quit();
        rig.port_gone();
        rig.tick_at(4900);
        assert!(!rig.k.is_done());
        rig.tick_at(200);
        assert!(rig.k.is_done());
        assert_eq!(rig.ops(), [0, 1]);
    }

    #[test]
    fn quit_while_the_switch_never_happened_sends_back_after_the_wait() {
        let mut u = Unit::new(2);
        u.firmware = Firmware::Stuck;
        let mut rig = Rig::new(u);
        rig.start();
        rig.quit();
        rig.tick_at(2600);
        assert_eq!(rig.ops(), [0, 1, 2]);
        assert!(rig.k.is_done());
    }

    #[test]
    fn quit_with_a_read_in_flight_sends_back_after_its_answer() {
        let mut rig = Rig::new(Unit::new(2));
        rig.go_running();
        rig.advance(3100);
        let read = rig.k.tick(rig.now).unwrap();
        assert!(rig.k.quit(rig.now).is_none(), "the READ is still out");
        let f = rig.u.handle(read.bytes(), &mut vec![]).unwrap();
        let back = rig.k.on_reply(rig.now, &decode_reply(&f).unwrap()).unwrap();
        assert_eq!(back.op(), 2);
        assert_eq!(rig.k.state(), &KeeperState::Leaving);
    }

    #[test]
    fn every_sequence_number_the_keeper_uses_has_bit_15_clear() {
        let mut k = UsbModeKeeper::new(KeeperConfig::default(), Instant::now());
        k.seq = 0x7FFE;
        for _ in 0..4 {
            let s = k.next_seq();
            assert!(s != 0 && s & 0x8000 == 0, "{s:#x}");
        }
    }

    #[test]
    fn a_stray_answer_is_ignored() {
        let mut rig = Rig::new(Unit::new(6));
        let r = rig.k.start(rig.now).unwrap();
        let stray = UsbModeReply {
            seq: r.seq().wrapping_add(7) & 0x7FFF,
            status: Status::Ok,
            answer: None,
        };
        assert!(rig.k.on_reply(rig.now, &stray).is_none());
        assert!(rig.k.waiting_for_reply());
    }
}

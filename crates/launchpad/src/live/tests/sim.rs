//! A Digitone that answers LIVE requests as the real one does (its LIVE ON
//! bits one set for all hosts), and a pump that polls the client every
//! millisecond as the Launchpad's host does (steps, mixer, follow, scale).

use super::super::Live;
use super::super::types::{CHG_MIX, CHG_STEPS, CMD_LIVE, STEPS_FALLBACK_MS};
use super::{body, reply_to};

/// The Digitone's side: the bits held, what its status says.
#[derive(Debug, Default)]
pub(super) struct Dn2 {
    pub bits: u8,
    pub proto: u8,
    pub len: usize,
    pub edit: u8,
    pub mix: u8,
    pub fad: u8,
}

impl Dn2 {
    pub fn new(proto: u8, len: usize) -> Self {
        Self {
            proto,
            len,
            ..Self::default()
        }
    }

    /// Answers `msg` when it is a LIVE request (status 0, the status after).
    pub fn answer(&mut self, d: &mut Live, msg: &[u8]) {
        let b = body(msg);
        if b[2] != CMD_LIVE {
            return;
        }
        match b.get(3) {
            Some(1) => self.bits = b.get(4).copied().unwrap_or(1),
            Some(2) => self.bits = 0,
            _ => {}
        }
        let mut st = vec![0u8; self.len.max(125)];
        st[0] = self.proto;
        st[1] = self.bits;
        st[2] = 10;
        st[119] = self.edit;
        st[120] = 4;
        st[121] = self.mix;
        st[124] = self.fad;
        st.truncate(self.len);
        reply_to(d, u16::from_be_bytes([b[0], b[1]]), CMD_LIVE, 0, &st);
    }
}

/// The host's policy on a clock: 1 ms passes, a Digitone that answers LIVE
/// requests only.
#[derive(Debug)]
pub(super) struct Sim {
    pub d: Live,
    pub dn2: Dn2,
    pub answer: bool,
    /// The pump also sends the one GRID probe of a connection.
    pub probe_grid: bool,
    page_ms: u32,
    mixer_ms: u32,
    scale_ms: u32,
    read_ms: u32,
    chg_mix: bool,
    pub follow_reads: u32,
    pub steps_pages: u32,
    /// Requests sent, by command number.
    pub by_cmd: [u32; 128],
}

impl Sim {
    pub fn new(proto: u8, len: usize, answer: bool) -> Self {
        Self {
            d: Live::new(),
            dn2: Dn2::new(proto, len),
            answer,
            probe_grid: false,
            page_ms: 1000,
            mixer_ms: 1000,
            scale_ms: 1000,
            read_ms: 1000,
            chg_mix: false,
            follow_reads: 0,
            steps_pages: 0,
            by_cmd: [0; 128],
        }
    }

    pub fn total(&self) -> u32 {
        self.by_cmd.iter().sum()
    }

    fn count(&mut self, msg: Option<Vec<u8>>) -> Option<Vec<u8>> {
        if let Some(m) = &msg {
            self.by_cmd[usize::from(body(m)[2] & 0x7F)] += 1;
        }
        msg
    }

    /// One pass at `t`.
    pub fn pass(&mut self, t: u32) {
        let polled = self.d.poll(t);
        if let Some(m) = self.count(polled)
            && self.answer
        {
            self.dn2.answer(&mut self.d, &m);
        }
        if !self.d.is_live() {
            return;
        }
        if self.probe_grid {
            let m = self.d.probe_grid(t, 0);
            self.count(m);
        }
        let chg = self.d.take_changes();
        self.chg_mix |= chg & CHG_MIX != 0;
        let due = chg & CHG_STEPS != 0
            || t.wrapping_sub(self.page_ms) >= self.d.fallback_ms(1000, STEPS_FALLBACK_MS);
        if due {
            for p in 0..2 {
                let m = self.d.steps_read(t, 4, p);
                self.steps_pages += u32::from(self.count(m).is_some());
            }
            self.page_ms = t;
        }
        if self.chg_mix || t.wrapping_sub(self.mixer_ms) >= self.d.mixer_fallback_ms(300) {
            self.chg_mix = false;
            let m = self.d.mixer_read(t);
            self.count(m);
            self.mixer_ms = t;
        }
        if !self.d.proto11() && t.wrapping_sub(self.read_ms) >= 250 {
            let m = self.d.track_read(t);
            self.follow_reads += u32::from(self.count(m).is_some());
            self.read_ms = t;
        }
        if t.wrapping_sub(self.scale_ms) >= 1000 {
            let m = self.d.scale_read(t);
            self.count(m);
            self.scale_ms = t;
        }
    }

    pub fn run(&mut self, from: u32, to: u32) {
        for t in from..to {
            self.pass(t);
        }
    }
}

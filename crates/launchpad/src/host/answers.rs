//! What the Digitone sends: answers to live-control requests (they move
//! its state and bring the pages' data), the note push (the lights), and
//! what live control now allows, told to the surface.

use super::Host;
use crate::live::Input;
use crate::live::types::STEPS_MAX;

/// The Digitone's patterns reach this many steps.
const STEPS_MAX_U8: u8 = {
    assert!(STEPS_MAX <= u8::MAX as usize);
    STEPS_MAX as u8
};

impl Host {
    /// A whole `SysEx` from the Digitone.
    pub(super) fn dn2_sysex(&mut self, msg: &[u8], now_ms: u32) {
        match self.live.input(msg) {
            Input::Reply => {
                self.take_steps(now_ms);
                self.take_session();
            }
            Input::Push(notes) => {
                self.surface.tick(now_ms);
                self.surface.on_push(&notes);
            }
            Input::Ignored => {}
        }
        self.sync_live();
    }

    /// The step modes' answers: FOLLOW's track, a page, the division, the
    /// held step's notes, the loop; and the mixer.
    fn take_steps(&mut self, now_ms: u32) {
        let (live, s) = (&mut self.live, &mut self.surface);
        s.tick(now_ms);
        if let Some(t) = live.take_active() {
            s.on_active_track(t);
        }
        if let Some(pg) = live.take_page() {
            s.on_page(&pg);
        }
        if let Some(g) = live.take_grid() {
            s.on_grid(g.track, g.grid, g.mode);
        }
        if let Some(sn) = live.take_step_notes() {
            s.on_step_notes(&sn);
        }
        if let Some((start, len)) = live.take_loop() {
            s.on_loop(start, len);
        }
        if let Some(m) = live.take_mixer() {
            s.on_mixer(&m);
        }
    }

    /// The Session page's answers, the transport's and the scale. A wish
    /// of the Digitone's own keys to start or stop the host's deck is not
    /// followed: the host's clock and tempo rules decide.
    fn take_session(&mut self) {
        let (live, s) = (&mut self.live, &mut self.surface);
        if let Some(p) = live.take_patterns() {
            s.on_patterns(&p);
        }
        if let Some(tr) = live.take_transport() {
            let _ = s.on_dn2_transport(Some(tr));
        }
        if let Some(l7) = live.take_live7() {
            let _ = s.on_live7(&l7);
        }
        if let Some(c) = live.take_chain() {
            s.on_chain(&c);
        }
        if let Some(p) = live.take_pattern() {
            s.on_pattern(&p);
        }
        if let Some(sc) = live.take_scale() {
            let root = (sc.has_root != 0).then_some(sc.root);
            s.on_dn2_scale(usize::from(sc.index), root);
        }
    }

    /// What live control is now: what a press can do, what the lights go
    /// by, whether FOLLOW can run.
    pub(super) fn sync_live(&mut self) {
        let (d, s) = (&self.live, &mut self.surface);
        let st = d.status();
        s.set_mixer_writes(d.mix_set_ok());
        let bits = (st.rec_valid != 0).then_some(st.rec_bits);
        s.set_record(d.record_ok(), bits, d.record_busy());
        s.set_step_busy(d.step_busy());
        s.set_patterns(d.patterns_ok(), d.pattern_ok());
        s.set_stage8(d.transport_ok(), d.chain_ok());
        s.set_chord_add(d.chord_ok());
        s.set_grid_ok(d.grid_ok());
        s.set_step_mute(d.mute_ok());
        s.set_step_notes(d.notes_ok());
        s.set_cue_multi(d.cue_multi_ok());
        s.set_chord_refused(d.chord_full());
        // one loop for the whole pattern, up to 128 steps; LENGTH lengthens it
        s.set_loop_unit(d.loop_ok(), STEPS_MAX_U8, d.length_ok());
        // a range plays right only when its steps divide the length
        s.set_loop_whole(true);
        s.set_peers(self.facts.peers);
        s.set_live(d.state(), d.play_ok(), d.can_read_track());
    }
}

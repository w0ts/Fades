//! Jumps while playing cross-fade: the place left keeps playing for a
//! declick time, fading out, while the new place fades in, so the sound
//! neither clicks nor drops out. Stopping, starting, and keylock or engine
//! changes still fade the deck out and back in.

use crate::{Deck, Layers, Material, Pending, SUB_BLOCK, Transport};

impl Deck {
    /// Whether what is pending is only a jump of the playing deck, to a
    /// place whose audio is there (a decoding track would hold silent).
    pub(crate) fn crossfades(&self) -> bool {
        let Some(Pending {
            jump_to: Some(target),
            then,
            keylock: None,
            ..
        }) = self.pending
        else {
            return false;
        };
        // An engine switch cross-fades too when its start is prepared: the
        // tail plays the old engine (`set_keylock_engine`).
        let moves = then == self.transport
            && self.transport != Transport::Stopped
            && self.gain > 0.0
            && (self.next_engine.is_none() || self.handover.on);
        moves
            && match &self.track {
                Some(Material::Partial(p)) => {
                    self.ready_at(|from, to| p.ready_between(from, to), SUB_BLOCK, target)
                }
                Some(_) => true,
                None => false,
            }
    }

    /// Plays ahead what the deck would play next into the tail (unheard:
    /// the playhead comes back). Returns the tail's frames.
    fn render_tail(&mut self, layers: Layers<'_>) -> usize {
        let (position, nudge, carry) = (self.position, self.nudge, self.carry);
        let (seam, read_seams, bridge) = (self.seam, self.read_seams, self.bridge);
        let deferring = self.straight_tail(true);
        let mut tail = std::mem::take(&mut self.tail);
        let frames = tail.first().map_or(0, |t| t.len());
        let mut done = 0;
        while done < frames {
            let len = SUB_BLOCK.min(frames - done);
            self.render_segment(layers, &mut tail, done..done + len);
            done += len;
        }
        self.tail = tail;
        self.fill_parked_mix_tail(layers, position);
        (self.position, self.nudge, self.carry) = (position, nudge, carry);
        (self.seam, self.read_seams, self.bridge) = (seam, read_seams, bridge);
        self.straight_tail(deferring);
        frames
    }

    /// Plays ahead what the place being left would play next into the
    /// tail, then jumps.
    pub(crate) fn start_crossfade(&mut self, layers: Layers<'_>) {
        let frames = self.render_tail(layers);
        self.land_under_tail();
        self.tail_left = frames;
    }

    /// Applies the pending jump while the tail plays the place left.
    fn land_under_tail(&mut self) {
        // The place left still sounds: the stems' share moves on from where
        // it is rather than snapping to the new place.
        let share = self.stem_share;
        self.apply_pending();
        self.stem_share = share;
    }

    /// Reverse went on or off since the last call: what the deck played in
    /// the old direction fades out under the new one, so the turn neither
    /// clicks nor drops out. Letting go of reverse returns where the track
    /// would be (slip) under that same fade: one fade, from the backwards
    /// sound straight to the place returned to. Keylock starts again where
    /// the deck plays: prepared, it plays straight until its set lands
    /// (`restart_prepared`); in place, every layer starts at once.
    pub(crate) fn finish_reverse(&mut self) {
        if !std::mem::take(&mut self.reverse_due) {
            return;
        }
        self.reverse = !self.reverse;
        self.fade_switch();
        self.reverse = !self.reverse;
        if self.tail_left == 0 {
            return;
        }
        if self.crossfades() {
            self.land_under_tail();
        }
        if self.handover.on {
            self.restart_prepared();
        }
    }

    /// The deck is about to change how it plays (keylock to straight, to a
    /// scratch): what it plays now fades out under what it plays next.
    pub(crate) fn fade_switch(&mut self) {
        if self.scratch.is_none() {
            self.render_switch_tail();
        }
    }

    /// The tempo left the range keylock holds the key in since the last
    /// block (a record slowed by hand): the stretched sound, at the tempo it
    /// had, fades out under the deck playing straight.
    pub(crate) fn finish_stretching(&mut self) {
        if !self.stretching
            || !self.keylock
            || self.reverse
            || self.scratch.is_some()
            || self.keylock_transpose(SUB_BLOCK).is_some()
        {
            return;
        }
        let tempo = std::mem::replace(&mut self.tempo, self.last_tempo);
        self.render_switch_tail();
        self.tempo = tempo;
        self.stretching = false;
    }

    /// Plays ahead what the deck plays now into the tail, to fade out under
    /// what it plays next (a jog touch asks for it before the scratch).
    pub(crate) fn render_switch_tail(&mut self) {
        if self.gain == 0.0 || self.tail_left > 0 {
            return;
        }
        if let Some(material) = self.track.clone() {
            self.tail_left = self.render_tail(material.layers());
        }
    }

    /// Mixes the tail into `segment` of `out`, the new place's share rising
    /// as the tail's falls.
    pub(crate) fn mix_tail(
        &mut self,
        out: &mut [Box<[[f32; 2]]>],
        segment: std::ops::Range<usize>,
    ) {
        let frames = self.tail.first().map_or(0, |t| t.len());
        for i in segment {
            if self.tail_left == 0 {
                return;
            }
            let k = frames - self.tail_left;
            let new = ((k + 1) as f32 * self.gain_step).min(1.0);
            for (o, tail) in out.iter_mut().zip(&self.tail) {
                let [l, r] = tail[k];
                o[i] = [
                    o[i][0] * new + l * (1.0 - new),
                    o[i][1] * new + r * (1.0 - new),
                ];
            }
            self.tail_left -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::tests::keylock;
    use crate::{Command, Deck, KeylockEngine, Track};

    const RATE: u32 = 48_000;
    const BLOCK: usize = 512;
    /// 440 Hz: 220 periods in a beat at the default 120 BPM.
    const HZ: f32 = 440.0;

    fn sine_deck(engine: Option<KeylockEngine>, tempo: f64) -> Deck {
        let frames = RATE as usize * 20;
        let samples = (0..frames)
            .flat_map(|i| {
                let v = (i as f32 * HZ * std::f32::consts::TAU / RATE as f32).sin() * 0.5;
                [v, v]
            })
            .collect();
        let mut deck = Deck::new(RATE);
        deck.handle(Command::Load(Arc::new(Track::from_stereo(RATE, samples))));
        if let Some(engine) = engine {
            deck.set_keylock_engine(keylock(&deck, engine));
            deck.handle(Command::SetKeylock(true));
        }
        deck.handle(Command::SetTempo(tempo));
        deck.handle(Command::Seek { seconds: 3.0 });
        deck.handle(Command::Play);
        deck
    }

    /// `blocks` audio blocks: the left channel.
    fn render(deck: &mut Deck, blocks: usize) -> Vec<f32> {
        let mut left = Vec::with_capacity(blocks * BLOCK);
        let mut out = vec![0.0; 2 * BLOCK];
        for _ in 0..blocks {
            deck.process(&mut out);
            left.extend(out.chunks(2).map(|f| f[0]));
        }
        left
    }

    fn max_step(x: &[f32]) -> f32 {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    /// The lowest peak over windows of one period: how deep the level dips.
    fn lowest_peak(x: &[f32]) -> f32 {
        let period = (RATE as f32 / HZ).ceil() as usize + 1;
        x.windows(period)
            .map(|w| w.iter().fold(0.0f32, |a, b| a.max(b.abs())))
            .fold(f32::MAX, f32::min)
    }

    const ENGINES: [Option<KeylockEngine>; 3] =
        [None, Some(KeylockEngine::Light), Some(KeylockEngine::Fine)];

    /// The deck's sound from 10 ms before a jump of `beats` to 100 ms after
    /// (a keylock's own latency included).
    fn around_jump(engine: Option<KeylockEngine>, tempo: f64, beats: f64) -> (Vec<f32>, Vec<f32>) {
        let mut deck = sine_deck(engine, tempo);
        let before = render(&mut deck, 94);
        deck.handle(Command::BeatJump {
            beats,
            stay_in_loop: false,
        });
        let after = render(&mut deck, 10);
        let mut around = before[before.len() - 480..].to_vec();
        around.extend(&after[..4_800]);
        (before[RATE as usize / 2..].to_vec(), around)
    }

    #[test]
    fn a_beat_jump_while_playing_neither_clicks_nor_drops_out() {
        for engine in ENGINES {
            for tempo in [1.0, 1.03] {
                // Whole beats land in phase, 1/32 beat 7/8 of a period off.
                for beats in [1.0, -4.0, 1.0 / 32.0] {
                    let (steady, around) = around_jump(engine, tempo, beats);
                    let (step, peak) = (max_step(&around), lowest_peak(&around));
                    let case = format!("{engine:?} tempo {tempo} beats {beats}");
                    let steady_step = max_step(&steady);
                    assert!(step < 1.1 * steady_step, "{case}: step {step}");
                    // The tone is at 0.5. Places out of phase (and a keylock
                    // stretch restarted) partly cancel mid-fade.
                    assert!(peak > 0.25, "{case}: dips to {peak}");
                }
            }
        }
    }

    /// A whole-beat jump of a tone with whole periods in a beat lands on the
    /// same sound: nothing may be heard. (A keylock stretch keeps the timing,
    /// not the phase, so this holds without keylock only.)
    #[test]
    fn a_jump_to_the_same_sound_is_not_heard() {
        let mut jumped = sine_deck(None, 1.0);
        let mut steady = sine_deck(None, 1.0);
        render(&mut jumped, 94);
        render(&mut steady, 94);
        jumped.handle(Command::BeatJump {
            beats: 2.0,
            stay_in_loop: false,
        });
        let a = render(&mut jumped, 10);
        let b = render(&mut steady, 10);
        let worst = a
            .iter()
            .zip(&b)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f32::max);
        assert!(worst < 0.01, "differs by {worst}");
    }
}

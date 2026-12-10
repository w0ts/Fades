//! Stems nobody hears are not rendered.
//!
//! The owner of the stems' gains (the mixer's stem strip) tells the deck
//! which stems it has silenced for good (`set_silent_stems`: gain exactly 0
//! and settled). Such a layer is parked: it reads no samples, runs no
//! resampler or stretcher and plays exact silence, which is what the strip
//! would have made of it. Parked layers keep no stretcher state, so when
//! the stem is heard again the layer starts over at the playhead, the way a
//! stem that starts later does (`fine_keylock`): Fine primes it and starts
//! it whole in the same block (it has missed nothing), Light primes it. It
//! fades in over the declick time.
//!
//! A track whose stems are being separated (`Material::Growing`) parks the
//! layers its cross-fade between the mix and the stems silences: the mix
//! once the stems have taken over here, the stems while none is ready here
//! and the mix plays alone (`growing_unheard`). They come back the same
//! way, before the cross-fade needs them. A track still being decoded
//! plays all its layers. Playing without keylock keeps no state, so a layer
//! comes back at once, exactly as it would have played.

use crate::{Deck, KeylockEngine, Layers, MAX_LAYERS, Material, STEMS, SUB_BLOCK};

impl Deck {
    /// Tells the deck which stems are silent downstream for good, set before
    /// every `process_layers` call (a cheap store). A stem that is not
    /// silent is rendered as ever.
    pub fn set_silent_stems(&mut self, silent: [bool; STEMS]) {
        self.silent = silent;
    }

    /// At the start of a render chunk: parks the layers that became silent
    /// and brings back those that are heard again. For a growing material,
    /// `ready` says whether its stems are there around the playhead for this
    /// chunk, `stays_ready` whether they still are after it.
    pub(crate) fn sync_parking(&mut self, material: &Material, ready: bool, stays_ready: bool) {
        let unheard: [bool; MAX_LAYERS] = match material {
            Material::Stems(_) => std::array::from_fn(|l| l < STEMS && self.silent[l]),
            // A stem file played from flash parks the same layers.
            Material::Streamed(s) if s.layers() == STEMS => {
                std::array::from_fn(|l| l < STEMS && self.silent[l])
            }
            Material::Growing(_) => {
                let settled = ready && stays_ready && self.stems_running();
                let (mix, stems) =
                    growing_unheard(ready, settled, self.stem_share, self.share_hold);
                std::array::from_fn(|l| match l {
                    0 => mix,
                    _ => stems || self.lagging_unheard(l),
                })
            }
            _ => [false; MAX_LAYERS],
        };
        let growing = matches!(material, Material::Growing(_));
        let layers = material.layers();
        for l in 0..layers.len() {
            let wanted = unheard[l];
            if wanted && !self.parked[l] {
                self.parked[l] = true;
                self.resumed[l] = false;
                self.waiting[l] = false;
            } else if !wanted && self.parked[l] {
                // A growing deck's stems come back one at a time, each when
                // it can start whole in this call (`fine_keylock`): four
                // waiting at once would share the call's start steps and
                // fall behind. Unheard meanwhile: the share waits for them.
                if growing && l > 0 && !self.may_resume_stem(layers.len()) {
                    continue;
                }
                self.resume_layer(layers, l);
                if growing {
                    // The cross-fade between the mix and the stems is the
                    // fade-in: the layer comes back at a share of zero.
                    self.entry_gain[l] = 1.0;
                }
                if growing && l > 0 {
                    // Unheard until all four play: a stem starts in steps
                    // (Fine) or alone in its call (Light), never in a burst.
                    self.resumed[l] = false;
                    self.start_budget = 0;
                }
            }
        }
        for parked in self.parked.iter_mut().skip(layers.len()) {
            *parked = false;
        }
    }

    /// Tells the deck whether this `process_layers` call is its turn to
    /// bring back a parked stem of a growing deck, set before every call (a
    /// cheap store; true when nobody sets it). The engine hands the turn
    /// round the channels, so stems arriving on several decks at once warm
    /// up in different blocks rather than all in one.
    pub fn set_warm_turn(&mut self, turn: bool) {
        self.warm_turn = turn;
    }

    /// Whether a parked stem of a growing deck may come back now: at once
    /// without keylock; with it, one at a time, in the deck's turn: when no
    /// layer still waits to start and this call has not brought a stem back
    /// yet (its start steps are left).
    fn may_resume_stem(&self, layers: usize) -> bool {
        let waits = self.waiting[..layers].iter().any(|&w| w);
        !self.keylock || (self.warm_turn && self.start_budget > 0 && !waits)
    }

    /// Whether stem `l` of a growing deck waits to start and has fallen
    /// behind while nobody hears the stems (share zero) and other stems
    /// wait too: several catching up at once share the call's start steps
    /// and may never get there, so it is parked and comes back on its own
    /// (`may_resume_stem`). One stem alone catches up.
    fn lagging_unheard(&self, l: usize) -> bool {
        let waiting = (1..=STEMS).filter(|&i| self.waiting[i]).count();
        self.stem_share <= 0.0 && self.waiting[l] && self.behind[l].0 > 0 && waiting > 1
    }

    /// Whether every stem of a growing deck plays: none parked, none
    /// waiting to start. The stems take over from the mix only then.
    pub(crate) fn stems_running(&self) -> bool {
        (1..=STEMS).all(|l| !self.parked[l] && !self.waiting[l])
    }

    /// The tail of a growing deck whose mix is parked: the mix's part of it
    /// is read straight from the mix at the place left (from `from`), so a
    /// jump to where no stem is ready cross-fades from the whole sound there,
    /// as when the mix was rendered all along. A few milliseconds that fade
    /// out; with keylock the stretched stems' tail carries the place's
    /// timing, and the mix read straight is in step with the playhead too.
    pub(crate) fn fill_parked_mix_tail(&mut self, layers: Layers<'_>, from: f64) {
        if !self.parked[0] || !matches!(self.track, Some(Material::Growing(_))) {
            return;
        }
        let sign = if self.reverse { -1.0 } else { 1.0 };
        let speed = sign * self.rate_ratio() * self.tempo;
        let looping = self.looping.unwrap_or_default();
        let kernel = &self.kernel;
        let Some(tail) = self.tail.first_mut() else {
            return;
        };
        let mut pos = from;
        for frame in tail.iter_mut() {
            *frame = kernel.sample(|k| layers.frame(0, k), pos, speed);
            pos = looping.wrap(pos, pos + speed);
        }
    }

    /// Brings layer `l` back: primed at the playhead, silent, fading in.
    fn resume_layer(&mut self, layers: Layers<'_>, l: usize) {
        self.parked[l] = false;
        if !self.keylock {
            return;
        }
        let fine = self.engine == KeylockEngine::Fine;
        if fine {
            self.prime_layer(layers, l, self.position);
        } else {
            self.stretchers[l].reset();
            self.warm_light(layers, l);
        }
        self.waiting[l] = fine;
        self.resumed[l] = fine;
        self.behind[l] = (0, 0.0);
        self.entry_gain[l] = 0.0;
    }

    /// Light: a stretcher primed plays nothing for its output latency, so
    /// this one is primed that much earlier and stretches (unheard) up to the
    /// playhead: its first output is the sound at the playhead. It ends up
    /// reading where the layers still playing read, so it sounds in step with
    /// them (after a tempo change those lag the playhead a little: the
    /// stretch of a stem keeps the timing of the others).
    fn warm_light(&mut self, layers: Layers<'_>, l: usize) {
        let latency = self.stretchers[l].output_latency();
        let step = self.rate_ratio();
        // Where the stretcher will have read when it has caught up: the
        // layers playing read there too.
        let playing = (0..layers.len()).find(|&i| i != l && !self.parked[i] && !self.waiting[i]);
        let lead = latency as f64 * self.tempo * step;
        let target = match playing {
            Some(i) => {
                let input = self.stretchers[l].input_latency() as f64 * step;
                self.reads[i] - input - 2.0 * lead
            }
            None => self.position - lead,
        };
        self.prime_layer(layers, l, target);
        self.stretchers[l].set_unclocked_lead(latency);
        let mut pos = self.reads[l];
        let (mut left, mut carry) = (latency, 0.0);
        while left > 0 {
            let n = left.min(SUB_BLOCK);
            let wanted = n as f64 * self.tempo + carry;
            let n_in = (wanted.floor() as usize).min(self.stretch_in[l].len() / 2);
            carry = wanted - n_in as f64;
            let (input, _) = self.stretch_in[l].as_chunks_mut::<2>();
            for frame in &mut input[..n_in] {
                *frame = self.kernel.sample(|k| layers.frame(l, k), pos, step);
                pos += step;
            }
            let silent = &mut self.prime_buf[l][..2 * n];
            self.stretchers[l].process(&self.stretch_in[l][..2 * n_in], silent);
            left -= n;
        }
        self.reads[l] = pos;
    }
}

/// Which layers of a growing material nobody hears, as `(mix, stems)`: the
/// mix once the stems have taken over for good here (`settled`: they are
/// there for this chunk and the next and all four play; the hold is over and
/// the share is whole), the stems while none is ready here (`ready`) and the
/// mix plays alone. The cross-fade (`Deck::blend_growing`) multiplies such a layer by
/// exactly zero, so parking it changes nothing heard; a layer comes back
/// before the share moves towards it.
pub(crate) fn growing_unheard(
    ready: bool,
    settled: bool,
    stem_share: f32,
    share_hold: usize,
) -> (bool, bool) {
    let mix = settled && share_hold == 0 && stem_share >= 1.0;
    let stems = !ready && stem_share <= 0.0;
    (mix, stems)
}

#[cfg(test)]
mod tests {
    use super::growing_unheard;

    #[test]
    fn nothing_ready_parks_the_stems_once_the_mix_plays_alone() {
        assert_eq!(growing_unheard(false, false, 0.0, 9), (false, true));
        assert_eq!(
            growing_unheard(false, false, 0.3, 9),
            (false, false),
            "fading"
        );
    }

    #[test]
    fn the_mix_is_parked_only_once_the_stems_took_over_for_good() {
        assert_eq!(growing_unheard(true, true, 1.0, 0), (true, false));
        assert_eq!(
            growing_unheard(true, true, 0.0, 0),
            (false, false),
            "fading in"
        );
        assert_eq!(growing_unheard(true, true, 0.0, 64), (false, false), "held");
        assert_eq!(growing_unheard(true, true, 0.99, 0), (false, false));
        assert_eq!(
            growing_unheard(true, false, 1.0, 0),
            (false, false),
            "running out after this chunk, or a stem not playing yet: the mix comes back now"
        );
    }

    #[test]
    fn stems_that_run_out_bring_the_mix_back_at_once() {
        assert_eq!(growing_unheard(false, false, 1.0, 0), (false, false));
    }
}

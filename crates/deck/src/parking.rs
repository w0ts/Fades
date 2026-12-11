//! Stems nobody hears are not rendered.
//!
//! The owner of the stems' gains (the mixer's stem strip) tells the deck
//! which stems it has silenced for good (`set_silent_stems`: gain exactly 0
//! and settled). Such a layer is parked: it reads no samples, runs no
//! resampler or stretcher and plays exact silence, which is what the strip
//! would have made of it. Parked layers keep no stretcher state, so when
//! the stem is heard again the layer starts over where the deck plays, in
//! step with the layers playing, and fades in over the declick time. With a
//! preparer it is started off the audio thread and stays silent until its
//! set lands, a few blocks later (`handover::layers_back`); in place (no
//! preparer, or a fallback) Fine primes it at the playhead and Light primes
//! it ahead and stretches up to the playhead unheard.
//!
//! A track whose stems are being separated (`Material::Growing`) parks the
//! layers its cross-fade between the mix and the stems silences: the mix
//! once the stems have taken over here, the stems while none is ready here
//! and the mix plays alone (`growing_unheard`). They come back the same
//! way, before the cross-fade needs them: the mix as soon as the stems run
//! out within a look-ahead (`RETURN_AHEAD`), so its set lands in time; the
//! stems all four together, and the cross-fade waits for them. A track
//! still being decoded plays all its layers. Playing without keylock keeps
//! no state, so a layer comes back at once, exactly as it would have
//! played.

use crate::{Deck, KeylockEngine, Layers, MAX_LAYERS, Material, STEMS, SUB_BLOCK, start};

/// Frames of look-ahead (beyond a chunk) over which a growing deck's stems
/// must stay ready for its mix to stay parked: the mix is asked back that
/// early, so a set prepared for it lands before the stems run out.
pub(crate) const RETURN_AHEAD: usize = 8 * SUB_BLOCK;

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
    /// chunk, `stays_ready` whether they still are over the look-ahead.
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
                std::array::from_fn(|l| if l == 0 { mix } else { stems })
            }
            _ => [false; MAX_LAYERS],
        };
        let growing = matches!(material, Material::Growing(_));
        let layers = material.layers();
        let mut back = 0u8;
        for l in 0..layers.len() {
            if unheard[l] && !self.parked[l] {
                self.parked[l] = true;
                // Not rendered: its stagger point goes to the others.
                self.stretchers[l].release_stagger();
            } else if !unheard[l] && self.parked[l] {
                back |= 1 << l;
            }
        }
        if back != 0 {
            // The stems run out here: the cross-fade needs the mix now.
            let urgent = u8::from(growing && !ready);
            self.bring_back(layers, back, urgent);
            if growing {
                // The cross-fade between the mix and the stems is the
                // fade-in: a layer comes back at a share of zero.
                for l in (0..layers.len()).filter(|&l| back & (1 << l) != 0) {
                    self.entry_gain[l] = 1.0;
                }
            }
        }
        for parked in self.parked.iter_mut().skip(layers.len()) {
            *parked = false;
        }
        // Parked and heard: still waiting to come back.
        let waiting = (0..MAX_LAYERS)
            .filter(|&l| self.parked[l] && !unheard[l])
            .fold(0u8, |bits, l| bits | (1 << l));
        self.drop_stale_return(waiting);
    }

    /// Brings back the parked layers `back` (bit n: layer n), those in
    /// `urgent` without waiting for a set.
    fn bring_back(&mut self, layers: Layers<'_>, back: u8, urgent: u8) {
        let each = |bits: u8| (0..layers.len()).filter(move |&l| bits & (1 << l) != 0);
        if !self.keylock || (!self.stretching && !self.awaits_jump()) {
            // Nothing stretches to keep in step with: the next start, of
            // every layer, starts them too.
            for l in each(back) {
                self.parked[l] = false;
            }
            if self.keylock {
                self.primed = None;
            }
            return;
        }
        let in_place = self.layers_back(back, urgent);
        for l in each(in_place) {
            self.resume_layer(layers, l, in_place);
        }
    }

    /// Whether every stem of a growing deck plays (none parked). The stems
    /// take over from the mix only then.
    pub(crate) fn stems_running(&self) -> bool {
        (1..=STEMS).all(|l| !self.parked[l])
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

    /// Brings layer `l` back in place, one of `coming` (bit n: layer n)
    /// coming back together: started at the playhead, fading in.
    fn resume_layer(&mut self, layers: Layers<'_>, l: usize, coming: u8) {
        self.parked[l] = false;
        if !self.keylock {
            return;
        }
        if self.engine == KeylockEngine::Fine {
            self.prime_layer(layers, l, self.position);
        } else {
            self.stretchers[l].reset();
            self.warm_light(layers, l, coming);
        }
        self.entry_gain[l] = 0.0;
    }

    /// Light: a stretcher primed plays nothing for its output latency, so
    /// this one is primed that much earlier and stretches (unheard) up to the
    /// playhead: its first output is the sound at the playhead. It ends up
    /// reading where the layers still playing (not `coming` back) read, so
    /// it sounds in step with them (after a tempo change those lag the
    /// playhead a little: the stretch of a stem keeps the timing of the
    /// others).
    fn warm_light(&mut self, layers: Layers<'_>, l: usize, coming: u8) {
        let s = &self.stretchers[l];
        let latencies = (s.input_latency(), s.output_latency());
        let playing = (0..layers.len())
            .find(|&i| coming & (1 << i) == 0 && !self.parked[i])
            .map(|i| self.reads[i]);
        let step = self.rate_ratio();
        let target = start::light_return_place(self.position, playing, latencies, self.tempo, step);
        self.restagger_layer(l);
        self.prime_layer(layers, l, target);
        self.stretchers[l].set_unclocked_lead(latencies.1);
        let reading = start::Reading {
            layers,
            layer: l,
            kernel: &self.kernel,
            step,
        };
        let buffers = (&mut self.stretch_in[l][..], &mut self.prime_buf[l][..]);
        self.reads[l] = start::warm_light(
            &mut self.stretchers[l],
            reading,
            self.reads[l],
            self.tempo,
            buffers,
        );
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

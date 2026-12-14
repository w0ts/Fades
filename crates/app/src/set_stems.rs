//! A set's stems on its playback: the stems that came under a track
//! while it played (separated live when the set was recorded) are put
//! under the same track again, whole, from the track's finished stems.

use std::sync::Arc;

use fades_engine::{GrowingStems, STEMS, StemBlock, Stems, Track};

/// `stems` under `mix` (the very track a deck plays), every block ready:
/// a stem shorter than the mix is made up with silence, a longer one is
/// cut. `None` when the stems are of another rate than the mix.
pub fn grown(mix: &Arc<Track>, stems: &Stems) -> Option<Arc<GrowingStems>> {
    let rate = mix.sample_rate();
    if stems.0.iter().any(|s| s.sample_rate() != rate) {
        return None;
    }
    let growing = GrowingStems::new(Arc::clone(mix));
    for b in 0..growing.blocks() {
        let frames = growing.block_frames(b);
        let block = StemBlock::new(std::array::from_fn::<_, STEMS, _>(|s| {
            let samples = stems.0[s].samples();
            let mut out = vec![0.0; 2 * frames.len()];
            let from = (2 * frames.start).min(samples.len());
            let to = (2 * frames.end).min(samples.len());
            out[..to - from].copy_from_slice(&samples[from..to]);
            out.into_boxed_slice()
        }));
        if !growing.publish(b, Arc::new(block)) {
            return None;
        }
    }
    Some(Arc::new(growing))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(rate: u32, frames: usize, level: f32) -> Track {
        Track::from_stereo(rate, vec![level; 2 * frames])
    }

    #[test]
    fn stems_grow_whole_under_their_mix_and_are_fitted_to_its_length() {
        let mix = Arc::new(track(44_100, 100_000, 0.5));
        let stems = Stems(std::array::from_fn(|s| {
            track(44_100, 90_000 + 20_000 * (s % 2), 0.25)
        }));
        let growing = grown(&mix, &stems).expect("the same rate");
        assert!(growing.is_complete());
        assert!(Arc::ptr_eq(growing.mix_arc(), &mix));
        let short = growing.stem(0).unwrap();
        assert_eq!(short.len(), 2 * 100_000);
        assert!((short[2 * 89_999] - 0.25).abs() < 1e-3);
        assert_eq!(short[2 * 90_000], 0.0, "silence past a short stem");
        assert_eq!(growing.stem(1).unwrap().len(), 2 * 100_000);
    }

    #[test]
    fn stems_of_another_rate_do_not_grow() {
        let mix = Arc::new(track(44_100, 1_000, 0.5));
        let stems = Stems(std::array::from_fn(|_| track(48_000, 1_000, 0.25)));
        assert!(grown(&mix, &stems).is_none());
    }
}

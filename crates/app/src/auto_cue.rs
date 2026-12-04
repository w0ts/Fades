pub const LEVELS_DB: [i32; 8] = [-36, -42, -48, -54, -60, -66, -72, -78];
pub const DEFAULT_LEVEL_DB: i32 = -60;

const STEPS_PER_S: u32 = 150;

pub fn position(samples: &[f32], sample_rate: u32, level_db: i32) -> Option<f64> {
    first_sound(samples, level_db).map(|hit| cue_at(hit, sample_rate))
}

/// The first frame of interleaved stereo `samples` at `level_db` or louder.
pub fn first_sound(samples: &[f32], level_db: i32) -> Option<usize> {
    let threshold = 10f32.powf(level_db as f32 / 20.0);
    let (frames, _) = samples.as_chunks::<2>();
    frames
        .iter()
        .position(|[l, r]| l.abs().max(r.abs()) >= threshold)
}

/// Where the cue goes for sound starting at frame `hit`: on the step
/// before it, in seconds.
pub fn cue_at(hit: usize, sample_rate: u32) -> f64 {
    let step = (sample_rate / STEPS_PER_S).max(1) as usize;
    (hit - hit % step) as f64 / f64::from(sample_rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 44_100;

    fn track(silent: usize, level: f32) -> Vec<f32> {
        let mut s = vec![0.0; 2 * silent];
        s.extend([0.0, level, 0.5, 0.5]);
        s
    }

    #[test]
    fn the_cue_lands_where_the_sound_starts_on_a_step() {
        let at = position(&track(1000, 0.01), RATE, -60).unwrap();
        assert!((at - 882.0 / f64::from(RATE)).abs() < 1e-9);
        assert_eq!(position(&track(0, 0.01), RATE, -60), Some(0.0));
    }

    #[test]
    fn quieter_than_the_level_is_silence() {
        let at = position(&track(300, 0.000_5), RATE, -60).unwrap();
        assert!((at - 294.0 / f64::from(RATE)).abs() < 1e-9);
        assert_eq!(position(&vec![0.0; 2000], RATE, -60), None);
    }
}

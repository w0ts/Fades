//! The windows the beat model reads: [`WINDOW`] frames each, overlapping by
//! [`BORDER`] frames on either side, whose edges are thrown away (the model
//! is not trained on them). The last window is moved back to end with the
//! track. Where two windows overlap, the earlier one's values are kept.

use super::features::BANDS;

/// Frames in one window (30 s).
pub const WINDOW: usize = 1500;
/// Frames dropped at either edge of a window's output.
pub const BORDER: usize = 6;
/// The value of a frame no window covered (a logit: no beat).
const UNCOVERED: f32 = -1000.0;

/// The model's output for a whole track: one logit per frame for "a beat
/// here" and one for "a downbeat here" (positive: more likely than not).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Activations {
    pub beat: Vec<f32>,
    pub downbeat: Vec<f32>,
}

/// The first frame of each window for a spectrogram of `frames` frames
/// (negative: the window starts before the track, on silence).
pub fn starts(frames: usize) -> Vec<isize> {
    let step = WINDOW - 2 * BORDER;
    let border = BORDER as isize;
    let mut starts: Vec<isize> = (-border..frames as isize - border).step_by(step).collect();
    if frames > step
        && let Some(last) = starts.last_mut()
    {
        *last = frames as isize - (WINDOW - BORDER) as isize;
    }
    starts
}

/// The window from `start`: [`WINDOW`] frames of [`BANDS`] values, silence
/// (zeros) where it reaches outside the track.
pub fn input(spect: &[[f32; BANDS]], start: isize) -> Vec<f32> {
    let mut out = vec![0.0; WINDOW * BANDS];
    for (row, frame) in out.as_chunks_mut::<BANDS>().0.iter_mut().zip(start..) {
        if let Some(values) = usize::try_from(frame).ok().and_then(|f| spect.get(f)) {
            row.copy_from_slice(values);
        }
    }
    out
}

/// The whole track's activations from the outputs of the windows at
/// `starts` (each output [`WINDOW`] values of beat and downbeat logits).
pub fn assemble(frames: usize, starts: &[isize], outputs: &[(Vec<f32>, Vec<f32>)]) -> Activations {
    let mut act = Activations {
        beat: vec![UNCOVERED; frames],
        downbeat: vec![UNCOVERED; frames],
    };
    // Later windows first, so that earlier ones overwrite where they overlap.
    for (&start, (beat, downbeat)) in starts.iter().zip(outputs).rev() {
        for i in BORDER..WINDOW - BORDER {
            let Some(f) = usize::try_from(start + i as isize)
                .ok()
                .filter(|&f| f < frames)
            else {
                continue;
            };
            act.beat[f] = beat[i];
            act.downbeat[f] = downbeat[i];
        }
    }
    act
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_overlap_by_twice_the_border_and_the_last_ends_with_the_track() {
        assert_eq!(starts(100), vec![-6]);
        assert_eq!(starts(3000), vec![-6, 1482, 1506]);
        assert_eq!(starts(1488), vec![-6]);
        assert_eq!(starts(1489), vec![-6, -5]);
        assert_eq!(starts(0), Vec::<isize>::new());
    }

    #[test]
    fn a_window_is_silent_outside_the_track() {
        let spect: Vec<[f32; BANDS]> = (0..10).map(|f| [f as f32 + 1.0; BANDS]).collect();
        let w = input(&spect, -2);
        assert_eq!(w.len(), WINDOW * BANDS);
        assert_eq!(w[0], 0.0);
        assert_eq!(w[BANDS], 0.0);
        assert_eq!(w[2 * BANDS], 1.0);
        assert_eq!(w[11 * BANDS], 10.0);
        assert_eq!(w[12 * BANDS], 0.0);
    }

    #[test]
    fn every_frame_comes_from_the_earliest_window_covering_it() {
        let frames = 3000;
        let starts = starts(frames);
        // Each window's output is its own number, so the source can be read.
        let outputs: Vec<(Vec<f32>, Vec<f32>)> = (0..starts.len())
            .map(|k| (vec![k as f32; WINDOW], vec![-(k as f32); WINDOW]))
            .collect();
        let act = assemble(frames, &starts, &outputs);
        assert_eq!(act.beat.len(), frames);
        assert!(act.beat[..1488].iter().all(|&v| v.abs() < f32::EPSILON));
        assert!(
            act.beat[1488..2976]
                .iter()
                .all(|&v| (v - 1.0).abs() < f32::EPSILON)
        );
        assert!(
            act.beat[2976..]
                .iter()
                .all(|&v| (v - 2.0).abs() < f32::EPSILON)
        );
        assert!(
            act.downbeat[1500..1512]
                .iter()
                .all(|&v| (v + 1.0).abs() < f32::EPSILON)
        );
    }
}

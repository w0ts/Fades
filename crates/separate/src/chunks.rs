use std::ops::Range;

pub const SEGMENT: usize = 343_980;
pub const OVERLAP: usize = SEGMENT / 4;
const STRIDE: usize = SEGMENT - OVERLAP;

pub fn segments(total: usize) -> Vec<Range<usize>> {
    let count = total.div_ceil(STRIDE).max(1);
    (0..count)
        .map(|i| {
            let start = i * STRIDE;
            start..(start + SEGMENT).min(total)
        })
        .collect()
}

pub fn weight(i: usize) -> f32 {
    let ramp = |k: usize| k as f32 / (OVERLAP - 1) as f32;
    if i < OVERLAP {
        ramp(i)
    } else if i >= SEGMENT - OVERLAP {
        ramp(SEGMENT - 1 - i)
    } else {
        1.0
    }
}

/// The windows (of `count`) that cover `frame`: one, or two where they
/// overlap.
pub fn covering(frame: usize, count: usize) -> Range<usize> {
    let last = count.saturating_sub(1);
    let first = (frame + 1)
        .saturating_sub(SEGMENT)
        .div_ceil(STRIDE)
        .min(last);
    first..(frame / STRIDE).min(last) + 1
}

/// Whether every frame of `frames` is final: all windows over it are done.
pub fn is_final(done: &[bool], frames: Range<usize>) -> bool {
    if frames.is_empty() || done.is_empty() {
        return true;
    }
    let first = covering(frames.start, done.len()).start;
    let last = covering(frames.end - 1, done.len()).end;
    done[first..last].iter().all(|&d| d)
}

/// The window to separate next. With a playhead (in frames), the first
/// window not done from the playhead on, so the stems at the playhead come
/// first and the rest follows in order; the part before it last. Without a
/// playhead, in order from the start.
pub fn next_window(done: &[bool], playhead: Option<usize>) -> Option<usize> {
    let from = playhead.map_or(0, |p| covering(p, done.len()).start);
    let missing = |range: Range<usize>| range.into_iter().find(|&k| !done[k]);
    missing(from.min(done.len())..done.len()).or_else(|| missing(0..from.min(done.len())))
}

/// The first frame from `from` on that is not final (`total` when the rest
/// is).
pub fn first_unready(done: &[bool], from: usize, total: usize) -> usize {
    if from >= total {
        return total;
    }
    let first = covering(from, done.len()).start;
    (first..done.len())
        .find(|&k| !done[k])
        .map_or(total, |k| (k * STRIDE).max(from))
}

#[derive(Debug)]
pub struct OverlapAdd {
    channels: usize,
    tracks: Vec<Vec<f32>>,
    weights: Vec<f32>,
}

impl OverlapAdd {
    pub fn new(tracks: usize, channels: usize, frames: usize) -> Self {
        Self {
            channels,
            tracks: vec![vec![0.0; frames * channels]; tracks],
            weights: vec![0.0; frames],
        }
    }

    pub fn add(&mut self, segment: &Range<usize>, output: impl Fn(usize, usize, usize) -> f32) {
        for i in 0..segment.len() {
            let w = weight(i);
            let frame = segment.start + i;
            self.weights[frame] += w;
            for (t, track) in self.tracks.iter_mut().enumerate() {
                for c in 0..self.channels {
                    track[frame * self.channels + c] += output(t, c, i) * w;
                }
            }
        }
    }

    /// The finished value of one sample, as `finish` gives it, once every
    /// window over `frame` is added.
    pub fn value(&self, track: usize, frame: usize, channel: usize) -> f32 {
        let w = self.weights[frame].max(1e-8);
        self.tracks[track][frame * self.channels + channel] / w
    }

    pub fn finish(mut self) -> Vec<Vec<f32>> {
        for track in &mut self.tracks {
            for (frame, w) in self.weights.iter().enumerate() {
                let w = w.max(1e-8);
                for c in 0..self.channels {
                    track[frame * self.channels + c] /= w;
                }
            }
        }
        self.tracks
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segments_overlap_by_a_quarter_and_cover_the_track() {
        assert_eq!(segments(1_000), vec![0..1_000]);
        assert_eq!(segments(0), vec![0..0]);
        let s = segments(3 * SEGMENT);
        assert_eq!(s[0], 0..SEGMENT);
        assert_eq!(s[1].start, SEGMENT - OVERLAP);
        assert_eq!(s.last().unwrap().end, 3 * SEGMENT);
        assert_eq!(s.len(), (3 * SEGMENT).div_ceil(SEGMENT - OVERLAP));
    }

    #[test]
    fn the_window_fades_in_and_out_linearly() {
        assert!(weight(0).abs() < f32::EPSILON);
        assert!((weight(OVERLAP - 1) - 1.0).abs() < 1e-6);
        assert!((weight(SEGMENT / 2) - 1.0).abs() < f32::EPSILON);
        assert!(weight(SEGMENT - 1).abs() < f32::EPSILON);
        let mid = weight(OVERLAP / 2);
        assert!((mid - 0.5).abs() < 1e-3, "{mid}");
    }

    #[test]
    fn a_frame_is_covered_by_one_window_or_two_where_they_overlap() {
        assert_eq!(covering(0, 3), 0..1);
        assert_eq!(covering(STRIDE - 1, 3), 0..1);
        assert_eq!(covering(STRIDE, 3), 0..2, "start of the overlap");
        assert_eq!(covering(SEGMENT - 1, 3), 0..2, "end of the overlap");
        assert_eq!(covering(SEGMENT, 3), 1..2);
        assert_eq!(covering(10 * SEGMENT, 3), 2..3, "past the last window");
        assert_eq!(covering(5, 1), 0..1);
        for f in [0, STRIDE - 1, STRIDE, SEGMENT - 1, SEGMENT, 2 * STRIDE + 7] {
            let segs = segments(3 * SEGMENT);
            let want: Vec<usize> = (0..segs.len()).filter(|&k| segs[k].contains(&f)).collect();
            assert_eq!(
                covering(f, segs.len()).collect::<Vec<_>>(),
                want,
                "frame {f}"
            );
        }
    }

    #[test]
    fn a_frame_is_final_once_every_window_over_it_is_done() {
        let done = [true, false, true];
        assert!(is_final(&done, 0..STRIDE));
        assert!(!is_final(&done, 0..STRIDE + 1), "needs window 1 too");
        assert!(is_final(
            &done,
            2 * STRIDE + OVERLAP..2 * STRIDE + OVERLAP + 10
        ));
        assert!(!is_final(&done, 2 * STRIDE..2 * STRIDE + 1));
        assert!(is_final(&done, 5..5));
    }

    #[test]
    fn separation_starts_at_the_playhead_and_fills_the_gaps_last() {
        let mut done = vec![false; 6];
        assert_eq!(next_window(&done, None), Some(0));
        assert_eq!(next_window(&done, Some(3 * STRIDE + OVERLAP + 5)), Some(3));
        assert_eq!(
            next_window(&done, Some(3 * STRIDE + 5)),
            Some(2),
            "in the overlap"
        );
        done[3] = true;
        done[4] = true;
        done[5] = true;
        assert_eq!(next_window(&done, Some(3 * STRIDE + OVERLAP + 5)), Some(0));
        assert_eq!(next_window(&[true; 4], Some(0)), None);
        assert_eq!(next_window(&[], None), None);
    }

    #[test]
    fn the_ready_part_ends_at_the_first_window_missing() {
        let total = 6 * STRIDE;
        let done = [true, true, false, true, false, false];
        assert_eq!(first_unready(&done, 0, total), 2 * STRIDE);
        assert_eq!(first_unready(&done, STRIDE + 3, total), 2 * STRIDE);
        assert_eq!(first_unready(&done, 2 * STRIDE + 3, total), 2 * STRIDE + 3);
        assert_eq!(first_unready(&[true; 6], 10, total), total);
        assert_eq!(first_unready(&done, total + 5, total), total);
    }

    #[test]
    fn an_identity_model_gives_the_input_back() {
        let frames = 2 * SEGMENT + 1_234;
        let input: Vec<f32> = (0..2 * frames).map(|i| ((i % 97) as f32) / 97.0).collect();
        let mut sum = OverlapAdd::new(2, 2, frames);
        for seg in segments(frames) {
            sum.add(&seg, |t, c, i| {
                input[(seg.start + i) * 2 + c] * if t == 0 { 1.0 } else { 0.5 }
            });
        }
        let out = sum.finish();
        for f in 1..frames {
            for c in 0..2 {
                let x = input[f * 2 + c];
                assert!((out[0][f * 2 + c] - x).abs() < 1e-4, "frame {f}");
                assert!((out[1][f * 2 + c] - 0.5 * x).abs() < 1e-4);
            }
        }
    }
}

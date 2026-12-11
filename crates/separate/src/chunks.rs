use std::ops::Range;

/// The model's hop between spectrum frames: a window of `segment` samples
/// has `segment.div_ceil(HOP)` of them.
const HOP: usize = 1024;

/// The size of the model's window, and everything that follows from it. A
/// separation runs on one of `LONG` and `SHORT`, chosen by
/// `quality::Quality`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Geometry {
    /// Samples of one window (the model's fixed input length).
    pub segment: usize,
}

impl Geometry {
    /// Samples shared by two neighbouring windows.
    pub const fn overlap(self) -> usize {
        self.segment / 4
    }

    /// Samples between the starts of two neighbouring windows.
    pub const fn stride(self) -> usize {
        self.segment - self.overlap()
    }

    /// Spectrum frames of one window (the model's second input).
    pub const fn frames(self) -> usize {
        self.segment.div_ceil(HOP)
    }

    pub fn segments(self, total: usize) -> Vec<Range<usize>> {
        let (segment, stride) = (self.segment, self.stride());
        let count = total.div_ceil(stride).max(1);
        (0..count)
            .map(|i| {
                let start = i * stride;
                start..(start + segment).min(total)
            })
            .collect()
    }

    pub fn weight(self, i: usize) -> f32 {
        ramp_weight(self.segment, self.overlap(), self.overlap(), i)
    }

    /// The windows (of `count`) that cover `frame`: one, or two where they
    /// overlap.
    pub fn covering(self, frame: usize, count: usize) -> Range<usize> {
        let last = count.saturating_sub(1);
        let first = (frame + 1)
            .saturating_sub(self.segment)
            .div_ceil(self.stride())
            .min(last);
        first..(frame / self.stride()).min(last) + 1
    }

    /// Whether every frame of `frames` is final: all windows over it are done.
    pub fn is_final(self, done: &[bool], frames: Range<usize>) -> bool {
        if frames.is_empty() || done.is_empty() {
            return true;
        }
        let first = self.covering(frames.start, done.len()).start;
        let last = self.covering(frames.end - 1, done.len()).end;
        done[first..last].iter().all(|&d| d)
    }

    /// The window to separate next. With a playhead (in frames), the first
    /// window not done from the playhead on, so the stems at the playhead
    /// come first and the rest follows in order; the part before it last.
    /// Without a playhead, in order from the start.
    pub fn next_window(self, done: &[bool], playhead: Option<usize>) -> Option<usize> {
        let from = playhead.map_or(0, |p| self.covering(p, done.len()).start);
        let missing = |range: Range<usize>| range.into_iter().find(|&k| !done[k]);
        missing(from.min(done.len())..done.len()).or_else(|| missing(0..from.min(done.len())))
    }

    /// The first frame from `from` on that is not final (`total` when the
    /// rest is).
    pub fn first_unready(self, done: &[bool], from: usize, total: usize) -> usize {
        if from >= total {
            return total;
        }
        let first = self.covering(from, done.len()).start;
        (first..done.len())
            .find(|&k| !done[k])
            .map_or(total, |k| (k * self.stride()).max(from))
    }
}

/// The weight at sample `i` of a window of `segment` samples that fades in
/// linearly over its first `fade_in` samples and out over its last
/// `fade_out`: where two windows share `n` samples, the one's fade out and
/// the other's fade in, both `n` long, add up to one.
pub fn ramp_weight(segment: usize, fade_in: usize, fade_out: usize, i: usize) -> f32 {
    let ramp = |k: usize, len: usize| {
        if len < 2 {
            1.0
        } else {
            k as f32 / (len - 1) as f32
        }
    };
    if i < fade_in {
        ramp(i, fade_in)
    } else if i >= segment - fade_out {
        ramp(segment - 1 - i, fade_out)
    } else {
        1.0
    }
}

/// The 7.8 s window of the long model, the one computers use.
pub const LONG: Geometry = Geometry { segment: 343_980 };
/// The 3.9 s window of the short model, for iOS devices with little memory
/// (`quality::Quality`): the long one peaks near 1.7 GB, this one near 1.2.
pub const SHORT: Geometry = Geometry { segment: 171_990 };

/// The long window's size and overlap.
pub const SEGMENT: usize = LONG.segment;
pub const OVERLAP: usize = LONG.overlap();

/// The long window's segments of `total` frames.
pub fn segments(total: usize) -> Vec<Range<usize>> {
    LONG.segments(total)
}

/// The long window's weight at sample `i`.
pub fn weight(i: usize) -> f32 {
    LONG.weight(i)
}

#[cfg(test)]
const STRIDE: usize = LONG.stride();

#[cfg(test)]
pub fn covering(frame: usize, count: usize) -> Range<usize> {
    LONG.covering(frame, count)
}

#[cfg(test)]
pub fn is_final(done: &[bool], frames: Range<usize>) -> bool {
    LONG.is_final(done, frames)
}

#[cfg(test)]
pub fn next_window(done: &[bool], playhead: Option<usize>) -> Option<usize> {
    LONG.next_window(done, playhead)
}

#[cfg(test)]
pub fn first_unready(done: &[bool], from: usize, total: usize) -> usize {
    LONG.first_unready(done, from, total)
}

/// Frames of one page of the sum.
const PAGE: usize = 65_536;

#[derive(Debug)]
enum Page {
    /// No window has added to it yet (it holds zeros).
    Empty,
    Live(PageData),
    /// Its frames are final and were handed on: the memory is back.
    Released,
}

/// One page: the weighted sums of `tracks` x `channels` and the weights,
/// for `PAGE` frames (fewer in the last page).
#[derive(Debug)]
struct PageData {
    frames: usize,
    sums: Vec<f32>,
    weights: Vec<f32>,
}

/// The cross-faded sum of the windows' outputs. It is held in pages that
/// are allocated when a window first adds to them and given back by
/// `release` once the frames on them were handed on, so a long track never
/// holds its whole sum at once (the values are the same as with one buffer
/// the length of the track: each sample gets the same additions in the
/// same order).
#[derive(Debug)]
pub struct OverlapAdd {
    geometry: Geometry,
    tracks: usize,
    channels: usize,
    frames: usize,
    pages: Vec<Page>,
    /// Frames handed on, as sorted, separate ranges.
    handed: Vec<Range<usize>>,
}

impl OverlapAdd {
    pub fn new(tracks: usize, channels: usize, frames: usize) -> Self {
        Self::with_geometry(LONG, tracks, channels, frames)
    }

    pub fn with_geometry(
        geometry: Geometry,
        tracks: usize,
        channels: usize,
        frames: usize,
    ) -> Self {
        Self {
            geometry,
            tracks,
            channels,
            frames,
            pages: (0..frames.div_ceil(PAGE)).map(|_| Page::Empty).collect(),
            handed: Vec::new(),
        }
    }

    fn page_frames(&self, p: usize) -> usize {
        PAGE.min(self.frames - p * PAGE)
    }

    pub fn add(&mut self, segment: &Range<usize>, output: impl Fn(usize, usize, usize) -> f32) {
        let geometry = self.geometry;
        self.add_weighted(segment, |i| geometry.weight(i), output);
    }

    /// [`Self::add`] with the window's own weights (`weight(i)` at its
    /// sample `i`), for windows whose neighbours do not all overlap them by
    /// the geometry's quarter (`plan::Plan`).
    pub fn add_weighted(
        &mut self,
        segment: &Range<usize>,
        weight: impl Fn(usize) -> f32,
        output: impl Fn(usize, usize, usize) -> f32,
    ) {
        let channels = self.channels;
        self.add_runs(segment, weight, |sums, t, i, weights| {
            for (k, (frame, w)) in sums.chunks_exact_mut(channels).zip(weights).enumerate() {
                for (c, sum) in frame.iter_mut().enumerate() {
                    *sum += output(t, c, i + k) * w;
                }
            }
        });
    }

    /// [`Self::add_weighted`] of an output laid out `[track][channel][len]`
    /// (`planar`), bit for bit, read as slices so the loops become vector
    /// code.
    pub fn add_planar(
        &mut self,
        segment: &Range<usize>,
        weight: impl Fn(usize) -> f32,
        planar: &[f32],
        len: usize,
    ) {
        let channels = self.channels;
        assert!(planar.len() >= self.tracks * channels * len && segment.len() <= len);
        self.add_runs(segment, weight, |sums, t, i, weights| {
            let output = |c: usize| {
                let start = (t * channels + c) * len + i;
                &planar[start..start + weights.len()]
            };
            if channels == 2 {
                // Stereo, both channels in one pass.
                let (frames, _) = sums.as_chunks_mut::<2>();
                for (([l, r], w), (x, y)) in frames
                    .iter_mut()
                    .zip(weights)
                    .zip(output(0).iter().zip(output(1)))
                {
                    *l += x * w;
                    *r += y * w;
                }
                return;
            }
            for c in 0..channels {
                for ((frame, w), x) in sums.chunks_exact_mut(channels).zip(weights).zip(output(c)) {
                    frame[c] += x * w;
                }
            }
        });
    }

    /// The window's samples page by page: on each page, the weights of the
    /// run of samples on it first, then `add_track(sums, track, i,
    /// weights)` for each track, `sums` the track's sums of the run's
    /// frames (`[frame][channel]`), `i` the run's first sample. Every sum
    /// gets the one product it got sample by sample.
    fn add_runs(
        &mut self,
        segment: &Range<usize>,
        weight: impl Fn(usize) -> f32,
        mut add_track: impl FnMut(&mut [f32], usize, usize, &[f32]),
    ) {
        let (tracks, channels) = (self.tracks, self.channels);
        let mut weights = Vec::with_capacity(PAGE.min(segment.len()));
        let mut i = 0;
        while i < segment.len() {
            let frame = segment.start + i;
            let p = frame / PAGE;
            let run = (segment.len() - i).min((p + 1) * PAGE - frame);
            if matches!(self.pages[p], Page::Empty) {
                let frames = self.page_frames(p);
                self.pages[p] = Page::Live(PageData {
                    frames,
                    sums: vec![0.0; tracks * channels * frames],
                    weights: vec![0.0; frames],
                });
            }
            // A page handed on already: nothing will read its frames.
            if let Page::Live(page) = &mut self.pages[p] {
                weights.clear();
                weights.extend((i..i + run).map(&weight));
                let first = frame - p * PAGE;
                for (sum, w) in page.weights[first..first + run].iter_mut().zip(&weights) {
                    *sum += w;
                }
                for t in 0..tracks {
                    let start = (t * page.frames + first) * channels;
                    add_track(
                        &mut page.sums[start..start + run * channels],
                        t,
                        i,
                        &weights,
                    );
                }
            }
            i += run;
        }
    }

    /// The finished value of one sample, as `finish` gives it, once every
    /// window over `frame` is added (and before its page is released).
    pub fn value(&self, track: usize, frame: usize, channel: usize) -> f32 {
        let p = frame / PAGE;
        match &self.pages[p] {
            Page::Live(page) => {
                let f = frame - p * PAGE;
                let w = page.weights[f].max(1e-8);
                page.sums[(track * page.frames + f) * self.channels + channel] / w
            }
            Page::Empty => 0.0,
            Page::Released => {
                debug_assert!(false, "frame {frame} was read after its page was released");
                0.0
            }
        }
    }

    /// Says that the frames in `frames` were handed on and are not read
    /// again: each page lying wholly inside what was handed on gives its
    /// memory back. The frames just inside a loose end of what was handed
    /// on stay (`margin`: how far a neighbour's reading reaches into them).
    pub fn release(&mut self, frames: Range<usize>, margin: usize) {
        let end = frames.end.min(self.frames);
        if frames.start >= end {
            return;
        }
        let mut merged = Vec::with_capacity(self.handed.len() + 1);
        let mut new = frames.start..end;
        for r in self.handed.drain(..) {
            if r.end < new.start || r.start > new.end {
                merged.push(r);
            } else {
                new = new.start.min(r.start)..new.end.max(r.end);
            }
        }
        merged.push(new.clone());
        merged.sort_by_key(|r| r.start);
        self.handed = merged;
        let lo = if new.start == 0 {
            0
        } else {
            new.start + margin
        };
        let first = lo.div_ceil(PAGE);
        let last = if new.end == self.frames {
            self.pages.len()
        } else {
            new.end.saturating_sub(margin) / PAGE
        };
        for page in self.pages.iter_mut().take(last).skip(first) {
            *page = Page::Released;
        }
    }

    /// Bytes the sum holds now.
    pub fn bytes(&self) -> usize {
        self.pages
            .iter()
            .map(|p| match p {
                Page::Live(d) => 4 * (d.sums.len() + d.weights.len()),
                _ => 0,
            })
            .sum()
    }

    pub fn finish(self) -> Vec<Vec<f32>> {
        (0..self.tracks)
            .map(|t| {
                let mut out = Vec::with_capacity(self.frames * self.channels);
                for frame in 0..self.frames {
                    for c in 0..self.channels {
                        out.push(self.value(t, frame, c));
                    }
                }
                out
            })
            .collect()
    }
}

#[cfg(test)]
mod reference;

#[cfg(test)]
mod tests {
    use super::*;

    /// Both windows overlap by a quarter. The short one was measured with
    /// less (3/4 and 1/2 of it): its stems then differ from today's by no
    /// more than they do when the same audio starts one second later (SNR
    /// 14 to 24 dB, below the 25 dB wanted), so it stays.
    #[test]
    fn the_overlap_of_both_windows_is_a_quarter_as_ever() {
        assert_eq!(LONG.overlap(), 85_995, "the desktop's, bit for bit");
        assert_eq!(LONG.stride(), 257_985);
        assert_eq!(SHORT.overlap(), 42_997);
        assert_eq!(SHORT.stride(), 128_993);
    }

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

    #[test]
    fn the_short_window_has_its_own_sizes() {
        assert_eq!(SHORT.segment, 171_990);
        assert_eq!(SHORT.frames(), 168);
        assert_eq!(LONG.frames(), 336);
        assert_eq!(SHORT.overlap(), 42_997);
        assert_eq!(SHORT.stride(), 171_990 - 42_997);
    }

    #[test]
    fn both_windows_cover_every_sample_and_cross_fade_to_one() {
        for g in [LONG, SHORT] {
            for total in [1, g.segment, g.segment + 1, 5 * g.stride() + 17] {
                let segs = g.segments(total);
                assert_eq!(segs.len(), total.div_ceil(g.stride()).max(1));
                assert_eq!(segs[0].start, 0);
                assert_eq!(segs.last().unwrap().end, total);
                let mut sum = OverlapAdd::with_geometry(g, 1, 1, total);
                for seg in &segs {
                    sum.add(seg, |_, _, _| 1.0);
                }
                let out = sum.finish();
                assert!(
                    out[0].iter().skip(1).all(|v| (v - 1.0).abs() < 1e-5),
                    "{g:?} {total}"
                );
            }
        }
    }

    #[test]
    fn both_windows_know_which_windows_cover_a_frame() {
        for g in [LONG, SHORT] {
            let segs = g.segments(4 * g.segment);
            for f in [
                0,
                g.stride() - 1,
                g.stride(),
                g.segment - 1,
                g.segment,
                3 * g.stride() + 7,
            ] {
                let want: Vec<usize> = (0..segs.len()).filter(|&k| segs[k].contains(&f)).collect();
                assert_eq!(
                    g.covering(f, segs.len()).collect::<Vec<_>>(),
                    want,
                    "{g:?} {f}"
                );
            }
            assert!((g.weight(g.overlap() - 1) - 1.0).abs() < 1e-6);
            assert!(g.weight(0).abs() < f32::EPSILON);
            let done = [true, false, true, true];
            assert_eq!(g.next_window(&done, None), Some(1));
            assert_eq!(g.first_unready(&done, 0, 4 * g.stride()), g.stride());
            assert!(!g.is_final(&done, 0..g.stride() + 1));
        }
    }
}

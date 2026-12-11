//! The add as it was first written, one sample at a time over every track
//! and channel: kept as the reference the page-by-page adds must match bit
//! for bit.

use std::ops::Range;

use super::{OverlapAdd, PAGE, Page, PageData, SHORT, ramp_weight};

fn add_weighted(
    sum: &mut OverlapAdd,
    segment: &Range<usize>,
    weight: impl Fn(usize) -> f32,
    output: impl Fn(usize, usize, usize) -> f32,
) {
    let (tracks, channels) = (sum.tracks, sum.channels);
    for i in 0..segment.len() {
        let w = weight(i);
        let frame = segment.start + i;
        let p = frame / PAGE;
        if matches!(sum.pages[p], Page::Empty) {
            let frames = sum.page_frames(p);
            sum.pages[p] = Page::Live(PageData {
                frames,
                sums: vec![0.0; tracks * channels * frames],
                weights: vec![0.0; frames],
            });
        }
        let Page::Live(page) = &mut sum.pages[p] else {
            continue;
        };
        let f = frame - p * PAGE;
        page.weights[f] += w;
        for t in 0..tracks {
            for c in 0..channels {
                page.sums[(t * page.frames + f) * channels + c] += output(t, c, i) * w;
            }
        }
    }
}

/// A small xorshift, so the tests need no random crate.
fn noise(seed: &mut u64) -> f32 {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed >> 40) as f32 / (1u64 << 23) as f32 - 1.0
}

/// Every page's sums and weights, as bits (released and empty pages apart).
fn pages(sum: &OverlapAdd) -> Vec<Option<(Vec<u32>, Vec<u32>)>> {
    let bits = |x: &[f32]| x.iter().map(|v| v.to_bits()).collect();
    sum.pages
        .iter()
        .map(|p| match p {
            Page::Live(d) => Some((bits(&d.sums), bits(&d.weights))),
            Page::Empty => None,
            Page::Released => Some((Vec::new(), Vec::new())),
        })
        .collect()
}

#[test]
fn the_page_by_page_adds_are_the_reference_bit_for_bit() {
    let segment = SHORT.segment;
    let mut seed = 0x9e37_79b9_7f4a_7c15;
    for channels in [2, 3] {
        let tracks = 4;
        let frames = 3 * segment + 777;
        let planar: Vec<f32> = (0..tracks * channels * segment)
            .map(|_| noise(&mut seed))
            .collect();
        let output = |t: usize, c: usize, i: usize| planar[(t * channels + c) * segment + i];
        let mut want = OverlapAdd::with_geometry(SHORT, tracks, channels, frames);
        let mut closure = OverlapAdd::with_geometry(SHORT, tracks, channels, frames);
        let mut sliced = OverlapAdd::with_geometry(SHORT, tracks, channels, frames);
        // Windows out of order, with their own fades, one cut short by the
        // end of the track, one over a page already handed on.
        let windows: [(Range<usize>, usize, usize); 4] = [
            (100_000..100_000 + segment, 1_000, 50_000),
            (frames - 1_234..frames, 42_997, 42_997),
            (0..segment, 42_997, 7),
            (150_000..150_000 + segment, 3, 42_997),
        ];
        for (n, (seg, fade_in, fade_out)) in windows.into_iter().enumerate() {
            if n == 3 {
                for sum in [&mut want, &mut closure, &mut sliced] {
                    sum.release(0..PAGE * 3, 0);
                }
            }
            let weight = |i: usize| ramp_weight(segment, fade_in, fade_out, i);
            add_weighted(&mut want, &seg, weight, output);
            closure.add_weighted(&seg, weight, output);
            sliced.add_planar(&seg, weight, &planar, segment);
        }
        assert_eq!(pages(&closure), pages(&want), "{channels} channels");
        assert_eq!(pages(&sliced), pages(&want), "{channels} channels, sliced");
    }
}

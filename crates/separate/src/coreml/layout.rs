//! How a Core ML array lays its numbers out, in safe code: the strides it
//! reports, half floats, and the copy into the row-major order the rest of
//! the separation reads (`ffi` only hands over what the array holds).

/// The strides of a row-major array of `shape`.
pub fn row_major(shape: &[usize]) -> Vec<usize> {
    let mut strides = vec![1; shape.len()];
    for i in (0..shape.len().saturating_sub(1)).rev() {
        strides[i] = strides[i + 1] * shape[i + 1].max(1);
    }
    strides
}

/// The elements an array of `shape` with `strides` spans in memory (the
/// largest offset it reaches, plus one); 0 for an empty array.
pub fn span(shape: &[usize], strides: &[usize]) -> usize {
    if shape.contains(&0) {
        return 0;
    }
    1 + shape
        .iter()
        .zip(strides)
        .map(|(n, s)| (n - 1) * s)
        .sum::<usize>()
}

/// How many trailing dimensions, from the end, lie back to back in memory
/// (each stride the product of the shape after it; a dimension of 1 never
/// breaks a run): the dimensions before the returned index are walked one by
/// one, those from it on are one contiguous run of the returned length.
fn contiguous_tail(shape: &[usize], strides: &[usize]) -> (usize, usize) {
    let mut run = 1;
    let mut first = shape.len();
    while first > 0 {
        let (n, s) = (shape[first - 1], strides[first - 1]);
        if n != 1 && s != run {
            break;
        }
        run *= n;
        first -= 1;
    }
    (first, run)
}

/// The elements of an array of `shape` with `strides`, in row-major order,
/// from `data` (the array's memory), in place of what `out` held (its
/// memory is kept); `convert` turns each contiguous run of stored elements
/// into floats, appended to `out`.
fn gather_runs<T>(
    shape: &[usize],
    strides: &[usize],
    data: &[T],
    out: &mut Vec<f32>,
    convert: impl Fn(&[T], &mut Vec<f32>),
) {
    let total: usize = shape.iter().product();
    out.clear();
    out.reserve(total);
    if total == 0 {
        return;
    }
    let (outer, run) = contiguous_tail(shape, strides);
    let mut index = vec![0usize; outer];
    while out.len() < total {
        let offset: usize = index.iter().zip(strides).map(|(i, s)| i * s).sum();
        convert(&data[offset..offset + run], out);
        for d in (0..outer).rev() {
            index[d] += 1;
            if index[d] < shape[d] {
                break;
            }
            index[d] = 0;
        }
    }
}

/// The floats of an array of `shape` with `strides` over `data`, in
/// row-major order.
#[cfg(test)]
pub fn gather_f32(shape: &[usize], strides: &[usize], data: &[f32]) -> Vec<f32> {
    let mut out = Vec::new();
    gather_f32_into(shape, strides, data, &mut out);
    out
}

/// [`gather_f32`] into `out` (its memory kept).
pub fn gather_f32_into(shape: &[usize], strides: &[usize], data: &[f32], out: &mut Vec<f32>) {
    gather_runs(shape, strides, data, out, |run, out| {
        out.extend_from_slice(run);
    });
}

/// The half floats (bits) of an array of `shape` with `strides` over `data`,
/// as floats in row-major order.
#[cfg(test)]
pub fn gather_half(shape: &[usize], strides: &[usize], data: &[u16]) -> Vec<f32> {
    let mut out = Vec::new();
    gather_half_into(shape, strides, data, &mut out);
    out
}

/// [`gather_half`] into `out` (its memory kept).
pub fn gather_half_into(shape: &[usize], strides: &[usize], data: &[u16], out: &mut Vec<f32>) {
    gather_runs(shape, strides, data, out, |run, out| {
        out.extend(run.iter().map(|&bits| half_to_f32(bits)));
    });
}

/// An IEEE 754 half float's bits as a float, without branches (so a loop
/// over a slice becomes vector code): the exponent and fraction shifted into
/// place and scaled by 2^112 (which also turns subnormals into floats,
/// exactly); infinity and NaN (exponent 31) are set apart. Every NaN gives
/// `f32::NAN`.
pub fn half_to_f32(bits: u16) -> f32 {
    const SCALE: f32 = f32::from_bits(0x7780_0000); // 2^112
    let magnitude = u32::from(bits & 0x7fff);
    let sign = u32::from(bits & 0x8000) << 16;
    let scaled = (f32::from_bits(magnitude << 13) * SCALE).to_bits();
    let finite = if magnitude == 0x7c00 {
        f32::INFINITY.to_bits()
    } else {
        scaled
    };
    let signed = f32::from_bits(if magnitude > 0x7c00 { 0 } else { finite | sign });
    if magnitude > 0x7c00 { f32::NAN } else { signed }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn row_major_strides() {
        assert_eq!(row_major(&[1, 2, 3]), vec![6, 3, 1]);
        assert_eq!(row_major(&[5]), vec![1]);
    }

    #[test]
    fn the_span_reaches_the_last_element() {
        assert_eq!(span(&[1, 2, 3], &[6, 3, 1]), 6);
        assert_eq!(span(&[2, 3], &[4, 1]), 7, "rows padded to 4");
        assert_eq!(span(&[0, 3], &[3, 1]), 0);
    }

    /// The element-by-element copy this module started with, kept as the
    /// reference the fast ones must match bit for bit.
    fn gather_reference(
        shape: &[usize],
        strides: &[usize],
        read: impl Fn(usize) -> f32,
    ) -> Vec<f32> {
        let total: usize = shape.iter().product();
        let mut out = Vec::with_capacity(total);
        let mut index = vec![0usize; shape.len()];
        for _ in 0..total {
            out.push(read(index.iter().zip(strides).map(|(i, s)| i * s).sum()));
            for d in (0..shape.len()).rev() {
                index[d] += 1;
                if index[d] < shape[d] {
                    break;
                }
                index[d] = 0;
            }
        }
        out
    }

    /// The scalar half conversion this module started with.
    fn half_reference(bits: u16) -> f32 {
        let sign = if bits & 0x8000 == 0 { 1.0 } else { -1.0 };
        let exponent = i32::from((bits >> 10) & 0x1f);
        let fraction = f32::from(bits & 0x3ff);
        match exponent {
            0 => sign * fraction * 2f32.powi(-24),
            0x1f if fraction == 0.0 => sign * f32::INFINITY,
            0x1f => f32::NAN,
            e => sign * (1.0 + fraction / 1024.0) * 2f32.powi(e - 15),
        }
    }

    /// A small xorshift, so the tests need no random crate.
    fn noise(seed: &mut u64) -> u64 {
        *seed ^= *seed << 13;
        *seed ^= *seed >> 7;
        *seed ^= *seed << 17;
        *seed
    }

    #[test]
    fn a_padded_array_is_copied_in_row_order() {
        let memory = [1.0, 2.0, 3.0, -1.0, 4.0, 5.0, 6.0];
        let got = gather_f32(&[2, 3], &[4, 1], &memory);
        assert_eq!(got, vec![1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        assert_eq!(gather_f32(&[0, 3], &[3, 1], &[]).len(), 0);
    }

    #[test]
    fn every_half_float_matches_the_scalar_reference_bit_for_bit() {
        for bits in 0..=u16::MAX {
            let (got, want) = (half_to_f32(bits), half_reference(bits));
            if want.is_nan() {
                assert_eq!(got.to_bits(), f32::NAN.to_bits(), "NaN {bits:#06x}");
            } else {
                assert_eq!(got.to_bits(), want.to_bits(), "{bits:#06x}");
            }
        }
    }

    #[test]
    fn the_fast_gather_matches_the_reference_on_the_real_shapes_and_padding() {
        let mut seed = 0x9e37_79b9_7f4a_7c15;
        // Short-model shapes (a quarter of the frames keeps the test quick),
        // contiguous, then padded rows and a transposed layout.
        let cases: [(Vec<usize>, Vec<usize>); 5] = [
            (vec![1, 4, 4, 2048, 168], row_major(&[1, 4, 4, 2048, 168])),
            (vec![1, 4, 2, 17_199], row_major(&[1, 4, 2, 17_199])),
            (vec![1, 4, 2, 100], vec![1024, 256, 128, 1]),
            (vec![2, 3, 5], vec![1, 2, 6]),
            (vec![3, 1, 4, 1], vec![8, 99, 2, 7]),
        ];
        for (shape, strides) in cases {
            let memory: Vec<u16> = (0..span(&shape, &strides))
                .map(|i| match i % 11 {
                    // subnormals, zeros, infinities, NaNs of any payload
                    0 => (noise(&mut seed) as u16) & 0x83ff,
                    1 => 0x0000,
                    2 => 0x8000,
                    3 => 0x7c00,
                    4 => 0xfc00,
                    5 => 0x7c00 | (noise(&mut seed) as u16 & 0x83ff) | 1,
                    _ => noise(&mut seed) as u16,
                })
                .collect();
            let got = gather_half(&shape, &strides, &memory);
            let want = gather_reference(&shape, &strides, |o| half_reference(memory[o]));
            assert_eq!(got.len(), want.len());
            for (g, w) in got.iter().zip(&want) {
                if w.is_nan() {
                    assert_eq!(g.to_bits(), f32::NAN.to_bits());
                } else {
                    assert_eq!(g.to_bits(), w.to_bits());
                }
            }
            let floats: Vec<f32> = memory.iter().map(|&b| half_reference(b)).collect();
            let got = gather_f32(&shape, &strides, &floats);
            let want = gather_reference(&shape, &strides, |o| floats[o]);
            assert!(
                got.iter()
                    .zip(&want)
                    .all(|(g, w)| g.to_bits() == w.to_bits())
            );
        }
    }

    #[test]
    fn half_floats_are_read() {
        assert_eq!(half_to_f32(0x3c00), 1.0);
        assert_eq!(half_to_f32(0xc000), -2.0);
        assert_eq!(half_to_f32(0x0000), 0.0);
        assert_eq!(half_to_f32(0x3555), 0.333_251_95);
        assert_eq!(half_to_f32(0x0001), 2f32.powi(-24), "smallest subnormal");
        assert_eq!(half_to_f32(0x7c00), f32::INFINITY);
        assert!(half_to_f32(0x7e00).is_nan());
    }
}

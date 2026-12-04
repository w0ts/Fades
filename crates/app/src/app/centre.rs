//! Centring a row of known width in a wider span.

/// The space to add at `at` so that a row `width` wide is centred in
/// `left..right`; none when the row would start left of `at`.
pub(crate) fn centred_gap((left, right): (f32, f32), width: f32, at: f32) -> f32 {
    ((left + right - width) / 2.0 - at).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_is_centred_in_its_span() {
        assert_eq!(centred_gap((0.0, 1000.0), 400.0, 100.0), 200.0);
        let gap = centred_gap((0.0, 1000.0), 400.0, 72.0);
        assert_eq!(72.0 + gap + 200.0, 500.0, "its middle is the span's");
    }

    #[test]
    fn a_row_too_wide_to_centre_starts_where_it_is() {
        assert_eq!(centred_gap((0.0, 1000.0), 900.0, 100.0), 0.0);
    }
}

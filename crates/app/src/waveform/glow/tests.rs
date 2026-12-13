use super::*;

const ORANGE: Color32 = Color32::from_rgb(0xFD, 0x6C, 0x38);
const TEAL: Color32 = Color32::from_rgb(0x00, 0xFF, 0xAC);
const MAGENTA: Color32 = Color32::from_rgb(0xD2, 0x32, 0xF4);

const FULL: Reference = Reference {
    peak: 1.0,
    balance: 0.0,
};

/// How far `to` is from `from` round the hue circle, either way.
fn turn(from: f32, to: f32) -> f32 {
    let d = (to - from).rem_euclid(1.0);
    if d > 0.5 { d - 1.0 } else { d }
}

#[test]
fn quiet_columns_are_darker_and_greyer_than_loud_ones() {
    let quiet = shade(TEAL, 0.1);
    assert_eq!(shade(TEAL, 1.0), TEAL, "a full level keeps the colour");
    assert!(hsv(quiet).2 < hsv(TEAL).2);
    assert!(hsv(quiet).1 < hsv(TEAL).1);
    assert!(turn(hsv(TEAL).0, hsv(quiet).0).abs() < 0.01, "the same hue");
    assert!(intensity(0.1, FULL) < intensity(0.9, FULL));
    assert_eq!(intensity(0.3, Reference::default()), 1.0, "no loudest yet");
}

#[test]
fn the_hue_leans_at_most_25_degrees_and_both_ways() {
    for colour in [ORANGE, TEAL, MAGENTA] {
        let h = hsv(colour).0;
        let up = turn(h, hsv(tint(colour, 1.0)).0);
        let down = turn(h, hsv(tint(colour, -1.0)).0);
        assert!(up.abs() <= LEAN + 0.01 && down.abs() <= LEAN + 0.01);
        assert!(up.abs() > 0.5 * LEAN, "{colour:?}: leans enough to see");
        assert!(up * down < 0.0, "higher and lower lean apart");
        assert_eq!(tint(colour, 0.0), colour);
    }
    // A higher sound turns orange toward yellow and magenta toward violet.
    assert!(hsv(tint(ORANGE, 1.0)).0 > hsv(ORANGE).0);
    assert!(hsv(tint(MAGENTA, 1.0)).0 < hsv(MAGENTA).0);
}

#[test]
fn a_column_leans_from_the_tracks_usual_balance() {
    let usual = Reference {
        peak: 1.0,
        balance: 0.5,
    };
    assert_eq!(lean(Some(0.5), usual), 0.0);
    assert!(lean(Some(2.0), usual) > 0.0);
    assert!(lean(Some(-1.0), usual) < 0.0);
    assert_eq!(lean(None, usual), 0.0, "no bands: no lean");
    assert!(balance([1.0, 0.0, 0.0]) < balance([0.0, 1.0, 1.0]));
    assert_eq!(balance([0.0; 3]), None);
}

#[test]
fn the_reference_is_the_loudest_level_and_the_balance_of_the_loud_parts() {
    let low = [1.0, 0.2, 0.1];
    let high = [0.1, 1.0, 1.0];
    let r = Reference::of([(0.9, low), (0.01, high), (0.0, [0.0; 3])].into_iter());
    assert_eq!(r.peak, 0.9);
    assert!(
        (r.balance - balance(low).unwrap()).abs() < 0.1,
        "the quiet column hardly counts: {r:?}"
    );
    assert_eq!(Reference::of(std::iter::empty()), Reference::default());
    assert_eq!(r.louder(0.5), r);
    assert_eq!(r.louder(1.2).peak, 1.2);
}

#[test]
fn the_centre_line_is_lighter_than_the_peaks_in_the_same_hue() {
    for colour in [ORANGE, TEAL, MAGENTA] {
        for level in [0.2, 1.0] {
            let (centre, edge) = colours(colour, (level, None), FULL);
            assert!(hsv(centre).2 > hsv(edge).2, "{colour:?} at {level}");
            assert!(turn(hsv(colour).0, hsv(edge).0).abs() < 0.01);
        }
        let (loud, _) = colours(colour, (1.0, None), FULL);
        let (quiet, _) = colours(colour, (0.1, None), FULL);
        assert!(hsv(loud).2 > hsv(quiet).2, "louder is brighter");
    }
}

#[test]
fn a_muted_lanes_grey_stays_grey_and_see_through() {
    // A muted or turned-down lane is drawn in a see-through grey first.
    let grey = Color32::from_gray(140).gamma_multiply(0.5);
    let (centre, edge) = colours(grey, (0.8, Some(3.0)), FULL);
    for c in [centre, edge] {
        let [r, g, b, a] = c.to_array();
        assert_eq!((r, g), (g, b), "no hue: {c:?}");
        assert_eq!(a, grey.a(), "as see-through as it was");
        assert!(r <= a, "a valid premultiplied colour: {c:?}");
    }
    let half_way = grey.lerp_to_gamma(TEAL, 0.5);
    let (centre, _) = colours(half_way, (1.0, None), FULL);
    assert!(hsv(centre).1 < hsv(TEAL).1, "turned down: greyer");
}

// ---- Offline pictures (opt-in: FADES_STEMWAVE_OUT=<dir>, and
// FADES_STEMWAVE_STEMS=<a copy of a stem file> for the real stems) ----

mod pictures;

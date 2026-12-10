use fades_engine::DeckState;

pub const DEFAULT_WARNING_S: f64 = 30.0;
const OVERLAY_TOGGLE_S: f64 = 0.7;

/// The track end warnings the user picks from, in seconds; 0 is off.
pub const WARNING_CHOICES_S: [f64; 5] = [0.0, 30.0, 60.0, 90.0, 120.0];

/// A stored warning time as one of the choices: 0 or less is off; any
/// other time asked for a warning and gets the nearest one (a tie takes the
/// longer, past 2 min is 2 min). A value that is not a number gets the
/// default.
pub fn snap_warning_s(warning_s: f64) -> f64 {
    if warning_s.is_nan() {
        return DEFAULT_WARNING_S;
    }
    if warning_s <= 0.0 {
        return 0.0;
    }
    WARNING_CHOICES_S[1..]
        .iter()
        .copied()
        .min_by(|a, b| {
            let (da, db) = ((a - warning_s).abs(), (b - warning_s).abs());
            da.total_cmp(&db).then(b.total_cmp(a))
        })
        .unwrap_or(DEFAULT_WARNING_S)
}

/// The name of a warning choice.
pub fn warning_label(warning_s: f64) -> &'static str {
    match snap_warning_s(warning_s) {
        w if w <= 0.0 => "Off",
        w if w <= 30.0 => "30 s",
        w if w <= 60.0 => "1 min",
        w if w <= 90.0 => "90 s",
        _ => "2 min",
    }
}

pub fn warning(state: &DeckState, warning_s: f64) -> bool {
    state.loaded && state.playing && state.duration_s - state.position_s < warning_s
}

/// How far into its track a deck is, 0 to 1: empty with no track, never
/// past the ends (a position over the length, or before the start, is
/// clamped).
pub fn progress(state: &DeckState) -> f32 {
    if !state.loaded || state.duration_s.is_nan() || state.duration_s <= 0.0 {
        return 0.0;
    }
    (state.position_s / state.duration_s).clamp(0.0, 1.0) as f32
}

/// Whether a deck's warning is in its lit phase: the warning is active and
/// the time spent in its window (the window less the time left) is in a lit
/// tick of the overlay's rhythm. Pure, so a button can follow the deck's own
/// blinking without holding its start time.
pub fn flash_on(state: &DeckState, warning_s: f64) -> bool {
    warning(state, warning_s) && overlay_on(warning_s - (state.duration_s - state.position_s))
}

pub fn overlay_on(since_s: f64) -> bool {
    let ticks = (since_s / OVERLAY_TOGGLE_S).floor();
    ticks >= 2.0 && ticks % 2.0 == 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stored_warning_snaps_to_a_choice() {
        for (stored, snapped) in [
            (0.0, 0.0),
            (-0.0, 0.0),
            (-5.0, 0.0),
            (f64::NEG_INFINITY, 0.0),
            (1.0, 30.0),
            (15.0, 30.0),
            (29.0, 30.0),
            (30.0, 30.0),
            (44.9, 30.0),
            (45.0, 60.0),
            (60.0, 60.0),
            (75.0, 90.0),
            (90.0, 90.0),
            (104.0, 90.0),
            (105.0, 120.0),
            (119.0, 120.0),
            (120.0, 120.0),
            (600.0, 120.0),
            (f64::INFINITY, 120.0),
            (f64::NAN, DEFAULT_WARNING_S),
        ] {
            assert_eq!(
                snap_warning_s(stored).to_bits(),
                f64::to_bits(snapped),
                "{stored} -> {snapped}"
            );
        }
        for choice in WARNING_CHOICES_S {
            assert_eq!(snap_warning_s(choice).to_bits(), choice.to_bits());
        }
        assert!(WARNING_CHOICES_S.contains(&DEFAULT_WARNING_S));
    }

    #[test]
    fn each_warning_choice_has_its_name() {
        let names = WARNING_CHOICES_S.map(warning_label);
        assert_eq!(names, ["Off", "30 s", "1 min", "90 s", "2 min"]);
        assert_eq!(warning_label(52.0), "1 min", "an old value shows snapped");
    }

    #[test]
    fn warns_in_the_last_seconds_while_playing() {
        let state = DeckState {
            loaded: true,
            playing: true,
            duration_s: 300.0,
            position_s: 275.0,
            ..DeckState::default()
        };
        assert!(warning(&state, 30.0));
        assert!(!warning(&state, 20.0));
        assert!(!warning(
            &DeckState {
                playing: false,
                ..state
            },
            30.0
        ));
    }

    fn deck(loaded: bool, playing: bool, position_s: f64) -> DeckState {
        DeckState {
            loaded,
            playing,
            duration_s: 200.0,
            position_s,
            ..DeckState::default()
        }
    }

    #[test]
    fn progress_is_the_share_of_the_track_played() {
        assert_eq!(progress(&deck(false, false, 100.0)), 0.0, "no track");
        assert_eq!(progress(&deck(true, false, 0.0)), 0.0);
        assert_eq!(progress(&deck(true, true, 50.0)), 0.25);
        assert_eq!(progress(&deck(true, false, 200.0)), 1.0);
        assert_eq!(progress(&deck(true, true, 230.0)), 1.0, "over the length");
        assert_eq!(progress(&deck(true, true, -3.0)), 0.0, "before the start");
        let empty = DeckState {
            duration_s: 0.0,
            ..deck(true, true, 5.0)
        };
        assert_eq!(progress(&empty), 0.0, "no length");
    }

    #[test]
    fn the_flash_follows_the_overlay_rhythm_inside_the_window_only() {
        // Window 30 s: it opens at 170 s; lit from 1.4 s in (171.4 s).
        assert!(!flash_on(&deck(true, true, 100.0), 30.0), "before it");
        assert!(!flash_on(&deck(true, true, 169.9), 30.0), "edge, outside");
        assert!(
            !flash_on(&deck(true, true, 171.0), 30.0),
            "first ticks dark"
        );
        assert!(flash_on(&deck(true, true, 171.5), 30.0), "first lit tick");
        assert!(!flash_on(&deck(true, true, 172.2), 30.0), "dark tick");
        assert!(flash_on(&deck(true, true, 172.9), 30.0), "lit again");
        assert!(!flash_on(&deck(true, false, 171.5), 30.0), "paused");
        assert!(!flash_on(&deck(false, true, 171.5), 30.0), "no track");
        assert!(!flash_on(&deck(true, true, 171.5), 0.0), "warning off");
    }

    #[test]
    fn overlay_blinks_from_the_second_tick() {
        assert!(!overlay_on(0.5) && !overlay_on(1.0));
        assert!(overlay_on(1.5) && !overlay_on(2.2) && overlay_on(2.9));
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! Where each of the Digitone II's stereo pairs goes in the deck: one of
//! the four stems, the deck without a stem, or the headphones. The pairs
//! are T1..T16, the three effect returns and the input, side by side from
//! channel 2 on. Pure and real-time safe: a table of 20 entries, and the
//! plan the audio thread sums the buses with, made without allocating.

/// Stereo pairs that can be routed: 16 tracks, DELAY, REVERB, CHORUS, IN.
pub const PAIRS: usize = 20;
/// The first pair's left channel (T1); pair `p` is `FIRST_LEFT + 2 p`.
pub const FIRST_LEFT: usize = 2;
pub const TRACKS: usize = 16;
pub const DELAY: usize = 16;
pub const REVERB: usize = 17;
pub const CHORUS: usize = 18;
/// The box's input; on a box running Wishes, its cue mix.
pub const IN: usize = 19;
/// Tracks per stem by default: 1-4, 5-8, 9-12, 13-16.
const DEFAULT_GROUP: usize = 4;

/// One pair's place in the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
pub enum Route {
    #[default]
    Stem1,
    Stem2,
    Stem3,
    Stem4,
    /// In the deck's sound, under no stem control (where the effect
    /// returns have always played).
    Main,
    /// Out of the deck, into the headphones.
    Headphones,
}

impl Route {
    pub const ALL: [Self; 6] = [
        Self::Stem1,
        Self::Stem2,
        Self::Stem3,
        Self::Stem4,
        Self::Main,
        Self::Headphones,
    ];

    /// The stem (0..4), for a stem.
    pub fn stem(self) -> Option<usize> {
        match self {
            Self::Stem1 => Some(0),
            Self::Stem2 => Some(1),
            Self::Stem3 => Some(2),
            Self::Stem4 => Some(3),
            Self::Main | Self::Headphones => None,
        }
    }

    /// The name it is saved under.
    pub fn key(self) -> &'static str {
        match self {
            Self::Stem1 => "stem1",
            Self::Stem2 => "stem2",
            Self::Stem3 => "stem3",
            Self::Stem4 => "stem4",
            Self::Main => "main",
            Self::Headphones => "headphones",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|r| r.key() == key)
    }
}

/// Every pair's route, by pair.
pub type Routes = [Route; PAIRS];

/// The pair's name, as the box writes it.
pub fn pair_name(p: usize) -> &'static str {
    const NAMES: [&str; PAIRS] = [
        "T1", "T2", "T3", "T4", "T5", "T6", "T7", "T8", "T9", "T10", "T11", "T12", "T13", "T14",
        "T15", "T16", "DELAY", "REVERB", "CHORUS", "IN",
    ];
    NAMES.get(p).copied().unwrap_or("")
}

/// Pair `p`'s left channel.
pub const fn pair_left(p: usize) -> usize {
    FIRST_LEFT + 2 * p
}

/// The routes that sound as the deck always did: T1-4 on stem 1 … T13-16
/// on stem 4, the effect returns and the input in the deck under no stem.
pub fn default_routes() -> Routes {
    std::array::from_fn(|p| match p {
        t if t < TRACKS => Route::ALL[t / DEFAULT_GROUP],
        _ => Route::Main,
    })
}

/// On a box running Wishes the input pair is its cue mix: always the
/// headphones, whatever was saved.
pub fn locked(mut routes: Routes, in_locked: bool) -> Routes {
    if in_locked {
        routes[IN] = Route::Headphones;
    }
    routes
}

/// Whether something leaves the deck's sound for the headphones, so the
/// box's own main (which holds it) cannot be played as it is. The locked
/// input never was in the main.
pub fn leaves_main(routes: &Routes, in_locked: bool) -> bool {
    routes
        .iter()
        .enumerate()
        .any(|(p, r)| *r == Route::Headphones && !(p == IN && in_locked))
}

/// The buses a plan sums into: the four stems, the deck without a stem,
/// the headphones.
pub const STEM_BUSES: usize = 4;
pub const PLAN_MAIN: usize = STEM_BUSES;
pub const PLAN_CUE: usize = STEM_BUSES + 1;
pub const PLAN_BUSES: usize = STEM_BUSES + 2;

/// The left channels each bus sums, in pair order (the order the sum is
/// made in: the same order gives the same bits).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    lefts: [[u8; PAIRS]; PLAN_BUSES],
    len: [u8; PLAN_BUSES],
}

impl Plan {
    /// The plan for one block. `cued`: the track the box cues, out of every
    /// bus (the headphones hear it through the cue mix). `input_heard`:
    /// whether the input pair plays at all (a locked input carries the cue
    /// mix only while the box says so).
    pub fn new(routes: &Routes, cued: Option<usize>, input_heard: bool) -> Self {
        let mut plan = Self {
            lefts: [[0; PAIRS]; PLAN_BUSES],
            len: [0; PLAN_BUSES],
        };
        for (p, route) in routes.iter().enumerate() {
            if Some(p) == cued || (p == IN && !input_heard) {
                continue;
            }
            let bus = match route.stem() {
                Some(s) => s,
                None if *route == Route::Main => PLAN_MAIN,
                None => PLAN_CUE,
            };
            let n = usize::from(plan.len[bus]);
            plan.lefts[bus][n] = pair_left(p) as u8;
            plan.len[bus] += 1;
        }
        plan
    }

    /// The left channels bus `bus` sums.
    pub fn lefts(&self, bus: usize) -> impl Iterator<Item = usize> + '_ {
        self.lefts[bus][..usize::from(self.len[bus])]
            .iter()
            .map(|l| usize::from(*l))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_default_the_tracks_go_four_by_four_and_the_rest_under_no_stem() {
        let r = default_routes();
        assert_eq!(r[0], Route::Stem1);
        assert_eq!(r[3], Route::Stem1);
        assert_eq!(r[4], Route::Stem2);
        assert_eq!(r[11], Route::Stem3);
        assert_eq!(r[15], Route::Stem4);
        for p in [DELAY, REVERB, CHORUS, IN] {
            assert_eq!(r[p], Route::Main, "{}", pair_name(p));
        }
        assert_eq!(pair_left(DELAY), 34);
        assert_eq!(pair_left(IN), 40);
        assert_eq!(pair_name(IN), "IN");
    }

    #[test]
    fn the_default_plan_sums_what_the_deck_always_summed() {
        let plan = Plan::new(&default_routes(), None, false);
        let lefts = |b| plan.lefts(b).collect::<Vec<_>>();
        assert_eq!(lefts(0), [2, 4, 6, 8]);
        assert_eq!(lefts(3), [26, 28, 30, 32]);
        assert_eq!(lefts(PLAN_MAIN), [34, 36, 38]);
        assert_eq!(lefts(PLAN_CUE), Vec::<usize>::new());
    }

    #[test]
    fn a_pair_sent_to_the_headphones_leaves_its_stem_and_the_main() {
        let mut routes = default_routes();
        routes[5] = Route::Headphones;
        let plan = Plan::new(&routes, None, true);
        assert_eq!(plan.lefts(1).collect::<Vec<_>>(), [10, 14, 16]);
        assert_eq!(plan.lefts(PLAN_CUE).collect::<Vec<_>>(), [12]);
        assert!(leaves_main(&routes, false));
        assert!(!leaves_main(&default_routes(), false));
    }

    #[test]
    fn on_wishes_the_input_is_the_cue_and_never_leaves_the_main() {
        let routes = locked(default_routes(), true);
        assert_eq!(routes[IN], Route::Headphones);
        assert!(!leaves_main(&routes, true));
        assert_eq!(locked(default_routes(), false)[IN], Route::Main);
        let heard = Plan::new(&routes, Some(2), true);
        assert_eq!(heard.lefts(PLAN_CUE).collect::<Vec<_>>(), [40]);
        assert_eq!(
            heard.lefts(0).collect::<Vec<_>>(),
            [2, 4, 8],
            "the cued track leaves"
        );
        let silent = Plan::new(&routes, None, false);
        assert_eq!(silent.lefts(PLAN_CUE).count(), 0);
    }

    #[test]
    fn routes_are_saved_by_name() {
        for r in Route::ALL {
            assert_eq!(Route::from_key(r.key()), Some(r));
        }
        assert_eq!(Route::from_key("nowhere"), None);
    }
}

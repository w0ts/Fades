//! Turning the test's limits into what the rest of the app reads. Nothing
//! the person chose is overwritten: the settings keep their own values, the
//! limits come from [`Effective`] (the person's override, else the test),
//! and the pure rules here say what each one does.

use fades_capability::{Capability, Choice, Effective, Limits, Setup, StemModel, Store, Stream};
use fades_separate::{Preference, Quality};

use crate::prefs::Settings;

/// What the app is now, to tell whether a result applies: `stream` is the
/// audio stream playing (`None`: no audio device).
pub fn setup_now(settings: &Settings, stream: Option<Stream>) -> Setup {
    // The model the person's own choice gives, the test's limits left out:
    // the result is for that window, whatever the limits then chose.
    let quality = chosen_quality(settings.limits.stem_model);
    Setup {
        device: super::this_device(),
        quality: super::window_of(quality),
        app_version: env!("CARGO_PKG_VERSION").to_owned(),
        backend: None,
        stream,
    }
}

/// The result that applies now, and the limits it gives.
pub fn tested(store: &Store, setup: &Setup) -> Option<(Capability, Limits)> {
    let env = fades_capability::Env {
        limited_memory: crate::memory::limited(),
    };
    store
        .applying(setup)
        .map(|c| (c.clone(), fades_capability::limits(c, env)))
}

/// The limits in force.
pub fn effective(settings: &Settings, tested: Option<&Limits>) -> Effective {
    Effective::of(&settings.limits, tested)
}

/// The preference that asks for `model`; `Auto` (the memory rule) for none.
fn preference_of(model: Option<StemModel>) -> Preference {
    match model {
        Some(StemModel::Short) => Preference::Fast,
        Some(StemModel::Long) => Preference::Best,
        Some(StemModel::Off) | None => Preference::Auto,
    }
}

/// The preference the separations run on: the limit's model when the test or
/// the person asks for one, else the memory rule (`Preference::Auto`).
/// The keylock quality a build can play: Light where the Fine engine is
/// left out (`fine` false), whatever was chosen or measured.
pub fn built(
    quality: fades_capability::KeylockQuality,
    fine: bool,
) -> fades_capability::KeylockQuality {
    if fine {
        quality
    } else {
        fades_capability::KeylockQuality::Light
    }
}

pub fn stems_preference(effective: Effective) -> Preference {
    preference_of(effective.stem_model)
}

/// The quality `effective` gives where `resolve` turns a preference into one.
pub fn quality_by(effective: Effective, resolve: impl Fn(Preference) -> Quality) -> Quality {
    resolve(stems_preference(effective))
}

/// THE quality every separation uses (jobs, live stems, Generate Stems, the
/// model download): the Performance page's choice. Manual wins, Auto is the
/// model the device test measured, never tested the memory rule; computers
/// always use the long one.
pub fn effective_quality(effective: Effective) -> Quality {
    quality_by(effective, fades_separate::resolve)
}

/// The quality the person's own choice gives before any result is read: the
/// window a test is run in and a result is matched to.
pub fn chosen_quality(choice: Choice<StemModel>) -> Quality {
    let model = match choice {
        Choice::Manual(model) => Some(model),
        Choice::Auto => None,
    };
    fades_separate::resolve(preference_of(model))
}

/// The model a quality is, as the Performance page names it.
pub fn model_of(quality: Quality) -> StemModel {
    match quality {
        Quality::Long => StemModel::Long,
        Quality::Short => StemModel::Short,
    }
}

/// The Stem Quality radios: each is a value of the one setting.
pub const STEM_QUALITY_CHOICES: [(Choice<StemModel>, &str); 3] = [
    (Choice::Auto, "Auto"),
    (Choice::Manual(StemModel::Short), "Fast"),
    (Choice::Manual(StemModel::Long), "Best"),
];

/// The decks shown, and the count the person chose that the limit holds
/// back: `shown` is `Settings::deck_count`, `wanted` the person's own count
/// while it is capped, `max` the limit. The screen has two or four decks, so
/// a limit under four shows two.
pub fn capped_decks(shown: usize, wanted: Option<usize>, max: u8) -> (usize, Option<usize>) {
    let cap = if max >= 4 { 4 } else { 2 };
    if shown > cap {
        return (cap, Some(wanted.map_or(shown, |w| w.max(shown))));
    }
    match wanted {
        Some(w) if w > shown && w <= cap => (w, None),
        Some(w) if w <= shown => (shown, None),
        other => (shown, other),
    }
}

/// What decides whether a deck's stopped track is separated in the
/// background (the offline job: the way Generate Stems separates, slower
/// than the music but needing no live speed).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Idle {
    /// The setting and the Stems feature are on, live stems do not run for
    /// this deck (over the limit, or off), and the model is downloaded and
    /// stems run on this system (`Idle::wanted`).
    pub wanted: bool,
    /// The deck holds a plain library track, loaded and not playing, with no
    /// stems made for it and no job queued.
    pub track_needs_stems: bool,
    /// No deck plays (the audio has the processor) and the system allows
    /// enough memory to start.
    pub quiet: bool,
}

impl Idle {
    /// Whether the separation is wanted for this deck at all.
    pub fn wanted(enabled: bool, live_off: bool, can_separate: bool) -> bool {
        enabled && live_off && can_separate
    }

    /// Whether a background separation may be queued now: no stem job runs
    /// or waits (offline jobs go one at a time, and live ones first) and no
    /// memory refusal still holds (`memory::separation_may_retry`).
    pub fn free_to_separate(stem_busy: bool, memory_allows: bool) -> bool {
        !stem_busy && memory_allows
    }

    pub fn starts(self) -> bool {
        self.wanted && self.track_needs_stems && self.quiet
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_capability::{Choice, KeylockQuality, LimitChoices};

    #[test]
    fn a_build_without_the_fine_engine_plays_light() {
        assert_eq!(built(KeylockQuality::Fine, true), KeylockQuality::Fine);
        assert_eq!(built(KeylockQuality::Fine, false), KeylockQuality::Light);
        assert_eq!(built(KeylockQuality::Light, false), KeylockQuality::Light);
    }

    #[test]
    fn a_limit_under_four_shows_two_decks_and_remembers_the_choice() {
        assert_eq!(capped_decks(4, None, 2), (2, Some(4)));
        assert_eq!(capped_decks(4, None, 1), (2, Some(4)));
        assert_eq!(capped_decks(4, None, 4), (4, None));
        assert_eq!(capped_decks(2, None, 2), (2, None));
        // Still capped: the choice stays.
        assert_eq!(capped_decks(2, Some(4), 2), (2, Some(4)));
        // The limit goes: the decks come back.
        assert_eq!(capped_decks(2, Some(4), 4), (4, None));
        // The person raised it again while capped.
        assert_eq!(capped_decks(4, Some(4), 2), (2, Some(4)));
        // The person went to two on their own while no limit holds.
        assert_eq!(capped_decks(4, Some(2), 4), (4, None));
    }

    fn on_a_phone(memory: u64) -> impl Fn(Preference) -> Quality {
        move |p| fades_separate::choose(p, memory)
    }

    const GIB: u64 = 1 << 30;

    /// What the Performance page's Quality tile names for `choice` and the
    /// test's model, by its own definition.
    fn page_model(choice: Choice<StemModel>, tested: Option<StemModel>, memory: u64) -> StemModel {
        match (choice, tested) {
            (Choice::Manual(m), _) | (Choice::Auto, Some(m)) => m,
            (Choice::Auto, None) if memory >= fades_separate::BEST_MIN_MEMORY => StemModel::Long,
            (Choice::Auto, None) => StemModel::Short,
        }
    }

    #[test]
    fn the_page_and_the_stem_jobs_use_the_same_model() {
        let tested = |m| {
            Some(Limits {
                max_decks: 4,
                live_stems_decks: 4,
                stem_model: m,
                keylock: None,
                light: fades_capability::Allowed {
                    max_decks: 4,
                    live_stems_decks: 4,
                    stem_model: m,
                },
                fine: None,
                reasons: Vec::new(),
            })
        };
        let cases = [
            (Choice::Auto, None),
            (Choice::Auto, Some(StemModel::Short)),
            (Choice::Auto, Some(StemModel::Long)),
            (Choice::Manual(StemModel::Short), None),
            (Choice::Manual(StemModel::Long), None),
            (Choice::Manual(StemModel::Short), Some(StemModel::Long)),
            (Choice::Manual(StemModel::Long), Some(StemModel::Short)),
        ];
        for memory in [4 * GIB, 16 * GIB] {
            for (choice, model) in cases {
                let limits = LimitChoices {
                    stem_model: choice,
                    ..LimitChoices::default()
                };
                let limits_tested = model.and_then(&tested);
                let e = Effective::of(&limits, limits_tested.as_ref());
                let used = quality_by(e, on_a_phone(memory));
                assert_eq!(
                    model_of(used),
                    page_model(choice, model, memory),
                    "{choice:?} tested {model:?} on {} GiB",
                    memory / GIB
                );
            }
        }
    }

    #[test]
    fn the_stems_page_and_the_performance_page_edit_the_same_setting() {
        // The Stems page's radios are values of `limits.stem_model`, the
        // field the Performance page's select edits: one picked on either is
        // what the other shows and what the jobs use.
        let radios = STEM_QUALITY_CHOICES;
        assert_eq!(radios[0].0, Choice::Auto);
        assert_eq!(radios[1].0, Choice::Manual(StemModel::Short));
        assert_eq!(radios[2].0, Choice::Manual(StemModel::Long));
        let mut s = Settings::default();
        for (choice, _) in radios {
            s.limits.stem_model = choice;
            let e = effective(&s, None);
            let model = quality_by(e, on_a_phone(4 * GIB));
            let expected = match choice {
                Choice::Manual(StemModel::Long) => Quality::Long,
                _ => Quality::Short,
            };
            assert_eq!(model, expected, "{choice:?}");
            assert_eq!(s.limits.stem_model, choice, "the page reads the same field");
        }
    }

    #[test]
    fn computers_use_the_long_model_whatever_the_page_holds() {
        if cfg!(target_os = "ios") {
            return;
        }
        for model in [StemModel::Short, StemModel::Long] {
            let e = Effective {
                stem_model: Some(model),
                ..Effective::default()
            };
            assert_eq!(effective_quality(e), Quality::Long);
            assert_eq!(chosen_quality(Choice::Manual(model)), Quality::Long);
        }
        assert_eq!(effective_quality(Effective::default()), Quality::Long);
    }

    #[test]
    fn the_model_limit_picks_the_preference_and_none_leaves_the_memory_rule() {
        let mut e = Effective::default();
        assert_eq!(stems_preference(e), Preference::Auto);
        e.stem_model = Some(StemModel::Short);
        assert_eq!(stems_preference(e), Preference::Fast);
        e.stem_model = Some(StemModel::Long);
        assert_eq!(stems_preference(e), Preference::Best);
    }

    #[test]
    fn the_effective_limits_come_from_the_settings_over_the_test() {
        let mut s = Settings::default();
        let tested = Limits {
            max_decks: 2,
            live_stems_decks: 0,
            stem_model: StemModel::Off,
            keylock: Some(KeylockQuality::Fine),
            light: fades_capability::Allowed {
                max_decks: 2,
                live_stems_decks: 0,
                stem_model: StemModel::Off,
            },
            fine: None,
            reasons: Vec::new(),
        };
        let e = effective(&s, Some(&tested));
        assert_eq!((e.max_decks, e.live_stems_decks), (2, 0));
        assert_eq!(
            e.keylock,
            KeylockQuality::Fine,
            "Auto: what the test picked"
        );
        assert_eq!(effective(&s, None).keylock, KeylockQuality::Light);
        s.limits.keylock = Choice::Manual(KeylockQuality::Light);
        assert_eq!(effective(&s, Some(&tested)).keylock, KeylockQuality::Light);
        s.limits = LimitChoices::default();
        s.limits = LimitChoices {
            max_decks: Choice::Manual(4),
            ..LimitChoices::default()
        };
        let e = effective(&s, Some(&tested));
        assert_eq!(
            (e.max_decks, e.live_stems_decks),
            (4, 0),
            "only that one is the person's"
        );
        assert!(
            effective(&Settings::default(), None).stems_fit(3),
            "untested: nothing limited"
        );
    }

    #[test]
    fn a_stopped_track_is_separated_only_where_live_stems_do_not_run() {
        let all = Idle {
            wanted: Idle::wanted(true, true, true),
            track_needs_stems: true,
            quiet: true,
        };
        assert!(all.starts());
        assert!(
            !Idle::free_to_separate(true, true),
            "one runs: the next waits"
        );
        assert!(!Idle::free_to_separate(false, false), "memory refused");
        assert!(Idle::free_to_separate(false, true));
        assert!(!Idle::wanted(true, false, true), "live stems do it");
        assert!(!Idle::wanted(false, true, true), "the setting is off");
        assert!(
            !Idle::wanted(true, true, false),
            "never downloads the model"
        );
        assert!(
            !Idle {
                quiet: false,
                ..all
            }
            .starts(),
            "a deck plays"
        );
        assert!(
            !Idle {
                track_needs_stems: false,
                ..all
            }
            .starts()
        );
    }
}

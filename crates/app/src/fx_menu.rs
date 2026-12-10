//! The FX row's right-click panel (the app's top bar opens it too), in the
//! columns of the mixer's: whether the FX row shows, 2 or 4 FX units, what
//! the row's left side holds, and the mode of each FX unit. The settings it
//! changes are the ones Preferences keeps; a unit's mode changes the way a
//! controller's mode button changes it.

use eframe::egui::Ui;
use fades_engine::{Command, FX_UNITS, FxMode};

use crate::features::Feature;
use crate::fx_view::{FxView, mode_name};
use crate::menu_columns::{self, Choice, Column};
use crate::mixer_menu;
use crate::prefs::Settings;
use crate::toolkit::Icon;

/// The caption of each unit's column.
const UNIT_CAPTIONS: [&str; FX_UNITS] = ["FX 1", "FX 2", "FX 3", "FX 4"];

/// One choice of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    /// A choice of the mixer's panel: the FX row, 2 or 4 FX units.
    Shared(mixer_menu::Entry),
    /// What the FX row's left side holds: FX unit 1, or the loop recorder.
    Left { recorder: bool },
    /// Unit `unit`'s mode.
    Mode { unit: usize, mode: FxMode },
}

/// What the panel offers.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Offer {
    /// How many FX units there are (this panel and the mixer's).
    pub units: usize,
    /// Whether the loop recorder feature is on.
    pub loop_recorder: bool,
    /// The modes a unit can take.
    pub modes: &'static [FxMode],
}

/// The panel's columns, left to right: their captions and entries.
pub(crate) fn columns(offer: Offer) -> Vec<(&'static str, Vec<Entry>)> {
    use mixer_menu::Entry::{FxRow, FxUnits};
    let mut out = vec![
        ("Show", vec![Entry::Shared(FxRow)]),
        (
            "FX units",
            vec![Entry::Shared(FxUnits(2)), Entry::Shared(FxUnits(4))],
        ),
    ];
    if offer.loop_recorder {
        out.push((
            "Left side",
            vec![
                Entry::Left { recorder: false },
                Entry::Left { recorder: true },
            ],
        ));
    }
    for (unit, &caption) in UNIT_CAPTIONS
        .iter()
        .enumerate()
        .take(offer.units.min(FX_UNITS))
    {
        let modes = offer.modes.iter().map(|&mode| Entry::Mode { unit, mode });
        out.push((caption, modes.collect()));
    }
    out
}

impl Entry {
    /// Its button, lit by the settings `s` and the units' `modes`.
    pub(crate) fn choice(self, s: &Settings, modes: [FxMode; FX_UNITS]) -> Choice {
        let pick = |icon, label: &'static str, on| Choice {
            icon,
            label: label.into(),
            on,
            keeps_open: false,
            hint: None,
        };
        match self {
            Self::Shared(entry) => entry.choice(s),
            Self::Left { recorder: false } => {
                pick(Icon::OneUnit, "FX unit 1", !s.global_left_loop_recorder)
            }
            Self::Left { recorder: true } => {
                pick(Icon::Record, "Loop recorder", s.global_left_loop_recorder)
            }
            Self::Mode { unit, mode } => pick(
                mode_icon(mode),
                mode_name(mode),
                modes.get(unit) == Some(&mode),
            ),
        }
    }

    /// What a click does: a setting changes, or the unit takes the mode.
    pub(crate) fn apply(self, s: &mut Settings, fx: &mut FxView, out: &mut Vec<Command>) {
        match self {
            Self::Shared(entry) => entry.apply(s),
            Self::Left { recorder } => s.global_left_loop_recorder = recorder,
            Self::Mode { unit, mode } => fx.set_mode(unit, mode, out),
        }
    }
}

fn mode_icon(mode: FxMode) -> Icon {
    match mode {
        FxMode::Group => Icon::Bands,
        FxMode::Single => Icon::Sliders,
        FxMode::DrumMachine => Icon::Pads,
    }
}

/// The panel: its columns side by side; a click changes `s`, or a unit's
/// mode in `fx` (its commands go to `out`).
pub(crate) fn panel(ui: &mut Ui, s: &mut Settings, fx: &mut FxView, out: &mut Vec<Command>) {
    let entries = columns(Offer {
        units: s.fx_units,
        loop_recorder: s.features.on(Feature::LoopRecorder),
        modes: fx.mode_choices(),
    });
    let modes = fx.modes();
    let shown: Vec<Column> = entries
        .iter()
        .map(|(caption, list)| Column {
            caption,
            choices: list.iter().map(|e| e.choice(s, modes)).collect(),
        })
        .collect();
    if let Some((c, i)) = menu_columns::show(ui, &shown) {
        entries[c].1[i].apply(s, fx, out);
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use fades_engine::FxCommand;

    use super::*;

    const ALL_MODES: &[FxMode] = &[FxMode::Group, FxMode::Single, FxMode::DrumMachine];

    fn offer(units: usize, loop_recorder: bool) -> Offer {
        Offer {
            units,
            loop_recorder,
            modes: ALL_MODES,
        }
    }

    fn captions(offer: Offer) -> Vec<&'static str> {
        columns(offer).into_iter().map(|(c, _)| c).collect()
    }

    #[test]
    fn a_column_per_unit_and_the_left_side_only_with_the_loop_recorder() {
        assert_eq!(
            captions(offer(2, false)),
            ["Show", "FX units", "FX 1", "FX 2"]
        );
        assert_eq!(
            captions(offer(4, true)),
            [
                "Show",
                "FX units",
                "Left side",
                "FX 1",
                "FX 2",
                "FX 3",
                "FX 4"
            ]
        );
        let two_modes = Offer {
            modes: &ALL_MODES[..2],
            ..offer(2, false)
        };
        let units = columns(two_modes);
        assert_eq!(
            units[3].1,
            [
                Entry::Mode {
                    unit: 1,
                    mode: FxMode::Group
                },
                Entry::Mode {
                    unit: 1,
                    mode: FxMode::Single
                },
            ],
            "no drum machine unless offered"
        );
    }

    #[test]
    fn every_choice_of_a_column_and_of_the_settings_has_an_icon_of_its_own() {
        let s = Settings::default();
        let modes = [FxMode::Group; FX_UNITS];
        let cols = columns(offer(2, true));
        // The settings' columns and one unit's: no icon twice.
        let choices: Vec<Choice> = cols[..4]
            .iter()
            .flat_map(|(_, list)| list.iter().map(|e| e.choice(&s, modes)))
            .collect();
        let icons: HashSet<Icon> = choices.iter().map(|c| c.icon).collect();
        assert_eq!(icons.len(), choices.len());
        let labels: HashSet<&str> = choices.iter().map(|c| c.label.as_ref()).collect();
        assert_eq!(labels.len(), choices.len());
    }

    #[test]
    fn the_settings_choices_light_and_apply() {
        let mut s = Settings::default();
        let mut fx = FxView::new(48_000, crate::kits::KitLibrary::none());
        let mut out = Vec::new();
        let modes = fx.modes();
        let four = Entry::Shared(mixer_menu::Entry::FxUnits(4));
        four.apply(&mut s, &mut fx, &mut out);
        assert_eq!(s.fx_units, 4);
        assert!(four.choice(&s, modes).on);
        assert!(!four.choice(&s, modes).keeps_open, "a choice closes");
        let row = Entry::Shared(mixer_menu::Entry::FxRow);
        let shown = s.show_fx;
        row.apply(&mut s, &mut fx, &mut out);
        assert_eq!(s.show_fx, !shown);
        assert!(row.choice(&s, modes).keeps_open, "a switch keeps it open");
        let recorder = Entry::Left { recorder: true };
        let unit = Entry::Left { recorder: false };
        assert!(unit.choice(&s, modes).on && !recorder.choice(&s, modes).on);
        recorder.apply(&mut s, &mut fx, &mut out);
        assert!(s.global_left_loop_recorder);
        assert!(recorder.choice(&s, modes).on && !unit.choice(&s, modes).on);
        assert!(out.is_empty(), "settings only");
    }

    #[test]
    fn a_mode_choice_sets_that_unit_s_mode_alone() {
        let mut s = Settings::default();
        let mut fx = FxView::new(48_000, crate::kits::KitLibrary::none());
        let mut out = Vec::new();
        let single = Entry::Mode {
            unit: 1,
            mode: FxMode::Single,
        };
        assert!(!single.choice(&s, fx.modes()).on);
        single.apply(&mut s, &mut fx, &mut out);
        assert_eq!(fx.modes()[1], FxMode::Single);
        assert_eq!(fx.modes()[0], FxMode::Group, "the other units keep theirs");
        assert!(single.choice(&s, fx.modes()).on);
        assert!(
            out.iter()
                .any(|c| matches!(c, Command::Fx(FxCommand::SetMode(1, FxMode::Single)))),
            "the engine follows"
        );
        assert!(!single.choice(&s, fx.modes()).keeps_open);
    }
}

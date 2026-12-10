//! The mixer's right-click panel: the mixer's layout choices of
//! Preferences at once, in columns side by side, one button with an icon
//! per choice, no submenus. It changes the same settings as Preferences,
//! and they are saved the same way.

use eframe::egui::{self, Ui};
use fades_engine::MixerFx;

use crate::menu_columns::{self, Choice, Column};
use crate::prefs::Settings;
use crate::select::select;
use crate::toolkit::Icon;

/// One choice of the panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Entry {
    /// Shows or hides the crossfader (Preferences, Mixer).
    Crossfader,
    /// Shows or hides the FX row (Preferences, panels).
    FxRow,
    /// This many FX units: each channel's FX buttons and the FX row
    /// (this panel and the FX row's).
    FxUnits(usize),
}

/// A column: its caption and its choices.
pub(crate) struct Group {
    pub caption: &'static str,
    pub entries: &'static [Entry],
}

/// The panel's columns, left to right: the crossfader first.
pub(crate) const COLUMNS: [Group; 2] = [
    Group {
        caption: "Show",
        entries: &[Entry::Crossfader, Entry::FxRow],
    },
    Group {
        caption: "FX units",
        entries: &[Entry::FxUnits(2), Entry::FxUnits(4)],
    },
];

impl Entry {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Crossfader => "Crossfader",
            Self::FxRow => "FX row",
            Self::FxUnits(4) => "4 FX units",
            Self::FxUnits(_) => "2 FX units",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Self::Crossfader => Icon::Crossfader,
            Self::FxRow => Icon::Wand,
            Self::FxUnits(4) => Icon::FourUnits,
            Self::FxUnits(_) => Icon::TwoUnits,
        }
    }

    /// A switch leaves the panel open; a choice closes it.
    fn keeps_open(self) -> bool {
        !matches!(self, Self::FxUnits(_))
    }

    /// Whether the entry is on (a switch) or the one picked (a choice).
    pub(crate) fn is_on(self, s: &Settings) -> bool {
        match self {
            Self::Crossfader => s.show_crossfader,
            Self::FxRow => s.show_fx,
            Self::FxUnits(units) => s.fx_units == units,
        }
    }

    /// What a click does: a switch turns over, a choice is taken.
    pub(crate) fn apply(self, s: &mut Settings) {
        match self {
            Self::Crossfader => s.show_crossfader = !s.show_crossfader,
            Self::FxRow => s.show_fx = !s.show_fx,
            Self::FxUnits(units) => s.fx_units = units,
        }
    }

    /// The longer text of a short entry.
    fn hint(self) -> Option<&'static str> {
        match self {
            Self::Crossfader => Some("Hidden, it still works from controllers and mappings."),
            Self::FxRow | Self::FxUnits(_) => None,
        }
    }

    /// Its button in a panel, lit by `s`.
    pub(crate) fn choice(self, s: &Settings) -> Choice {
        Choice {
            icon: self.icon(),
            label: self.label().into(),
            on: self.is_on(s),
            keeps_open: self.keeps_open(),
            hint: self.hint(),
        }
    }
}

/// The panel's columns side by side, a line between them; a click changes
/// `s`.
pub(crate) fn panel(ui: &mut Ui, s: &mut Settings) {
    let columns: Vec<Column> = COLUMNS
        .iter()
        .map(|g| Column {
            caption: g.caption,
            choices: g.entries.iter().map(|e| e.choice(s)).collect(),
        })
        .collect();
    if let Some((c, i)) = menu_columns::show(ui, &columns) {
        COLUMNS[c].entries[i].apply(s);
    }
    ui.separator();
    mixer_fx_slots(ui, s);
}

/// The effect each channel's FX button 1 to 4 switches on.
fn mixer_fx_slots(ui: &mut Ui, s: &mut Settings) {
    ui.label(crate::i18n::tr("Mixer FX"));
    egui::Grid::new("mixer-menu-fx-slots")
        .num_columns(2)
        .show(ui, |ui| {
            for (n, slot) in s.mixer_fx_slots.iter_mut().enumerate() {
                ui.label(format!("{} {}", crate::i18n::tr("Slot"), n + 1));
                select(("mixer-menu-fx-slot", n), slot.name()).options(
                    ui,
                    slot,
                    MixerFx::ALL.map(|fx| (fx, fx.name())),
                );
                ui.end_row();
            }
        });
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn all_entries() -> Vec<Entry> {
        COLUMNS
            .iter()
            .flat_map(|g| g.entries.iter().copied())
            .collect()
    }

    #[test]
    fn the_crossfader_comes_first_and_every_entry_has_an_icon_of_its_own() {
        assert_eq!(COLUMNS[0].entries[0], Entry::Crossfader);
        let entries = all_entries();
        let icons: HashSet<Icon> = entries.iter().map(|e| e.icon()).collect();
        assert_eq!(icons.len(), entries.len());
        let labels: HashSet<&str> = entries.iter().map(|e| e.label()).collect();
        assert_eq!(labels.len(), entries.len());
    }

    #[test]
    fn the_crossfader_switch_turns_the_setting_over_and_keeps_the_panel_open() {
        let mut s = Settings::default();
        assert!(Entry::Crossfader.is_on(&s), "shown by default");
        Entry::Crossfader.apply(&mut s);
        assert!(!s.show_crossfader);
        assert!(!Entry::Crossfader.is_on(&s));
        Entry::Crossfader.apply(&mut s);
        assert!(s.show_crossfader);
        assert!(Entry::Crossfader.keeps_open());
    }

    #[test]
    fn the_fx_row_switch_turns_the_setting_over_and_keeps_the_panel_open() {
        let mut s = Settings::default();
        let before = s.show_fx;
        assert_eq!(Entry::FxRow.is_on(&s), before);
        Entry::FxRow.apply(&mut s);
        assert_eq!(s.show_fx, !before);
        assert!(Entry::FxRow.keeps_open());
    }

    #[test]
    fn an_fx_units_choice_lights_alone_and_closes_the_panel() {
        let mut s = Settings::default();
        Entry::FxUnits(4).apply(&mut s);
        assert_eq!(s.fx_units, 4);
        assert!(Entry::FxUnits(4).is_on(&s));
        assert!(!Entry::FxUnits(2).is_on(&s));
        Entry::FxUnits(4).apply(&mut s);
        assert_eq!(s.fx_units, 4, "a choice, not a switch");
        assert!(!Entry::FxUnits(2).keeps_open());
    }
}

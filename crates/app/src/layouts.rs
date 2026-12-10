use fades_engine::{DECKS, EffectKind, FX_SLOTS, FX_UNITS, FxRouting};
use serde::{Deserialize, Serialize};

use crate::deck_view::{DeckParts, DeckSize};
use crate::prefs::Settings;
use crate::status::DeckType;

/// What a layout keeps of the screen. The waveform's look is global, not
/// part of a layout: fields for it in layouts saved by earlier versions are
/// read past. Nor are the FX units' modes, a global setting
/// (`Settings::fx_panel_mode`): the `fx_modes` earlier versions saved are
/// read past too.
///
/// The FX units' routing and kits are `None` in a layout saved without
/// them: loading it leaves the units as they are, and its next update fills
/// them in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
#[allow(clippy::struct_excessive_bools)]
pub struct ScreenLayout {
    pub deck_count: usize,
    pub deck_sizes: [DeckSize; DECKS],
    pub deck_parts: [DeckParts; DECKS],
    pub show_fx: bool,
    pub fx_units: usize,
    pub global_left_loop_recorder: bool,
    pub show_crossfader: bool,
    pub show_favorites: bool,
    pub show_preview_player: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx_routing: Option<[FxRouting; FX_UNITS]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fx_kits: Option<[String; FX_UNITS]>,
}

impl Default for ScreenLayout {
    fn default() -> Self {
        Self::of(&Settings::default())
    }
}

impl ScreenLayout {
    pub fn of(s: &Settings) -> Self {
        Self {
            deck_count: s.deck_count,
            deck_sizes: s.deck_sizes,
            deck_parts: s.deck_parts,
            show_fx: s.show_fx,
            fx_units: s.fx_units,
            global_left_loop_recorder: s.global_left_loop_recorder,
            show_crossfader: s.show_crossfader,
            show_favorites: s.show_favorites,
            show_preview_player: s.show_preview_player,
            fx_routing: Some(s.fx_routing),
            fx_kits: Some(s.fx_pattern_kits.clone()),
        }
    }

    /// Puts the layout into `s`; the FX units' parts it does not hold
    /// stay as they are.
    pub fn apply_to(&self, s: &mut Settings) {
        s.deck_count = self.deck_count;
        s.deck_sizes = self.deck_sizes;
        s.deck_parts = self.deck_parts;
        s.show_fx = self.show_fx;
        s.fx_units = self.fx_units;
        s.global_left_loop_recorder = self.global_left_loop_recorder;
        s.show_crossfader = self.show_crossfader;
        s.show_favorites = self.show_favorites;
        s.show_preview_player = self.show_preview_player;
        if let Some(routing) = self.fx_routing {
            s.fx_routing = routing;
        }
        if let Some(kits) = &self.fx_kits {
            s.fx_pattern_kits.clone_from(kits);
        }
    }
}

/// The FX units' effects, slot by slot.
pub type UnitEffects = [[EffectKind; FX_SLOTS]; FX_UNITS];

/// The effects are `None` in a layout saved without them: loading it
/// leaves the units' effects as they are.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeckSetup {
    pub sample_sets: [Option<i64>; DECKS],
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effects: Option<UnitEffects>,
}

impl Default for DeckSetup {
    fn default() -> Self {
        Self {
            sample_sets: [None; DECKS],
            effects: None,
        }
    }
}

pub fn set_to_load(deck_type: DeckType, wanted: Option<i64>, loaded: Option<i64>) -> Option<i64> {
    wanted.filter(|&id| deck_type == DeckType::Sample && loaded != Some(id))
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedLayout {
    pub name: String,
    pub layout: ScreenLayout,
    #[serde(default)]
    pub setup: DeckSetup,
}

/// The decks a layout shows, by letter. What a deck is (track, sample, live
/// input, DVS) is not part of a layout.
pub fn deck_summary(saved: &SavedLayout) -> String {
    (0..saved.layout.deck_count.min(DECKS))
        .map(|d| fades_control::deck_letter(d).to_string())
        .collect::<Vec<_>>()
        .join(" · ")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    Empty,
    Taken,
}

impl NameError {
    pub fn message(self) -> &'static str {
        match self {
            Self::Empty => "Type a name.",
            Self::Taken => "A layout with this name already exists.",
        }
    }
}

pub fn check_name(
    list: &[SavedLayout],
    name: &str,
    except: Option<usize>,
) -> Result<String, NameError> {
    let name = name.trim();
    if name.is_empty() {
        return Err(NameError::Empty);
    }
    let lower = name.to_lowercase();
    if list
        .iter()
        .enumerate()
        .any(|(i, l)| Some(i) != except && l.name.to_lowercase() == lower)
    {
        return Err(NameError::Taken);
    }
    Ok(name.to_owned())
}

pub fn add(
    list: &mut Vec<SavedLayout>,
    name: &str,
    layout: ScreenLayout,
    setup: DeckSetup,
) -> Result<usize, NameError> {
    let name = check_name(list, name, None)?;
    list.push(SavedLayout {
        name,
        layout,
        setup,
    });
    Ok(list.len() - 1)
}

pub fn rename(list: &mut [SavedLayout], index: usize, name: &str) -> Result<(), NameError> {
    let name = check_name(list, name, Some(index))?;
    if let Some(l) = list.get_mut(index) {
        l.name = name;
    }
    Ok(())
}

pub fn remove(list: &mut Vec<SavedLayout>, name: &str) {
    list.retain(|l| l.name != name);
}

pub fn move_by(list: &mut [SavedLayout], index: usize, delta: isize) -> usize {
    let Some(to) = index
        .checked_add_signed(delta)
        .filter(|&to| to < list.len() && index < list.len())
    else {
        return index;
    };
    list.swap(index, to);
    to
}

/// The layout after `active` among `count` saved ones: the first when none
/// is on screen, the first again after the last; none when nothing is saved.
fn next(active: Option<usize>, count: usize) -> Option<usize> {
    (count > 0).then(|| active.map_or(0, |i| (i + 1) % count))
}

pub fn active(list: &[SavedLayout], screen: &ScreenLayout, setup: &DeckSetup) -> Option<usize> {
    list.iter()
        .position(|l| l.layout == *screen && l.setup == *setup)
}

/// A saved layout as the screen showed it once loaded, which can differ a
/// little from what was saved (a layout from an earlier version, a kit an
/// FX unit keeps). Kept with the settings, so that after a restart Tab goes
/// on from it and auto save still updates it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Loaded {
    pub name: String,
    pub screen: ScreenLayout,
    pub setup: DeckSetup,
}

fn position(list: &[SavedLayout], name: &str) -> Option<usize> {
    list.iter().position(|l| l.name == name)
}

/// The saved layout the picker shows: the one on screen, else the one
/// loaded last while nothing has changed since; none: an unsaved layout.
pub fn shown(
    list: &[SavedLayout],
    screen: &ScreenLayout,
    setup: &DeckSetup,
    loaded: Option<&Loaded>,
) -> Option<usize> {
    active(list, screen, setup).or_else(|| {
        loaded
            .filter(|l| l.screen == *screen && l.setup == *setup)
            .and_then(|l| position(list, &l.name))
    })
}

/// The layout Tab loads, in the picker's order: the one after the layout
/// shown, else after the one loaded last, else the first; the first again
/// after the last; none when nothing is saved.
pub fn next_layout(
    list: &[SavedLayout],
    shown: Option<usize>,
    last: Option<&str>,
) -> Option<usize> {
    let current = shown.or_else(|| last.and_then(|name| position(list, name)));
    next(current, list.len())
}

/// The saved layout to update with the screen before layout `to` loads:
/// with auto save on, the one loaded last when the screen has changed
/// since, unless it is `to` itself (loading it again goes back to it).
/// None: nothing is saved, as for a screen never loaded from a layout.
pub fn save_before_switch<'a>(
    auto_save: bool,
    loaded: Option<&'a Loaded>,
    changed: bool,
    to: &str,
) -> Option<&'a str> {
    loaded
        .map(|l| l.name.as_str())
        .filter(|&name| auto_save && changed && name != to)
}

/// Saves `screen` and `setup` into the layout named `name`, as its Update
/// button does; false when no layout has that name any more.
pub fn update(
    list: &mut [SavedLayout],
    name: &str,
    screen: ScreenLayout,
    setup: DeckSetup,
) -> bool {
    let Some(i) = position(list, name) else {
        return false;
    };
    list[i].layout = screen;
    list[i].setup = setup;
    true
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_next_layout_goes_round() {
        assert_eq!(super::next(None, 0), None, "nothing saved");
        assert_eq!(super::next(None, 2), Some(0), "none on screen: the first");
        assert_eq!(super::next(Some(0), 2), Some(1));
        assert_eq!(
            super::next(Some(1), 2),
            Some(0),
            "after the last, the first"
        );
    }

    use super::*;
    use fades_engine::FxMode;

    fn four_decks() -> ScreenLayout {
        ScreenLayout {
            deck_count: 4,
            ..ScreenLayout::default()
        }
    }

    #[test]
    fn a_layout_with_removed_effects_loads_with_the_kept_ones() {
        let units = [r#"["Echo", "GlassReverb", "BeatChopper"]"#; FX_UNITS].join(", ");
        let text = format!(r#"{{"effects": [{units}]}}"#);
        let setup: DeckSetup = serde_json::from_str(&text).expect("an older layout loads");
        for unit in setup.effects.unwrap() {
            assert_eq!(
                unit,
                [EffectKind::Delay, EffectKind::Reverb, EffectKind::None]
            );
        }
        let units = [r#"["RisingEcho", "ReverseGrain", "MacroGrainSweep"]"#; FX_UNITS].join(", ");
        let text = format!(r#"{{"effects": [{units}]}}"#);
        let setup: DeckSetup = serde_json::from_str(&text).expect("an older layout loads");
        assert_eq!(setup.effects, Some([[EffectKind::None; 3]; FX_UNITS]));
    }

    /// `four_decks` as a layout saved before layouts held the FX units.
    fn without_units() -> ScreenLayout {
        ScreenLayout {
            fx_routing: None,
            fx_kits: None,
            ..four_decks()
        }
    }

    #[test]
    fn a_layout_saved_without_the_fx_units_leaves_them_as_they_are() {
        let old: SavedLayout =
            serde_json::from_str(r#"{"name": "Old", "layout": {"deck_count": 4}}"#).unwrap();
        assert_eq!(old.layout, without_units());
        assert_eq!(old.setup.effects, None);
        let mut s = Settings::default();
        s.fx_routing[0] = FxRouting::Send;
        s.fx_pattern_kits[2] = "kit".into();
        let before = s.clone();
        old.layout.apply_to(&mut s);
        assert_eq!(s.deck_count, 4);
        assert_eq!(
            (s.fx_routing, s.fx_pattern_kits),
            (before.fx_routing, before.fx_pattern_kits)
        );
        // Written again, it still holds none of them.
        let text = serde_json::to_string(&old).unwrap();
        assert!(!text.contains("fx_modes") && !text.contains("effects"));
    }

    #[test]
    fn a_layout_with_the_fx_units_reads_them_as_earlier_versions_wrote_them() {
        let text = r#"{"name": "2", "layout": {"fx_modes": ["Single", "Group", "Group", "Group"],
            "fx_routing": ["Send", "Insert", "Insert", "Insert"], "fx_kits": ["a", "", "", ""]},
            "setup": {"effects": [["Delay", "None", "None"], ["None", "Gater", "None"],
            ["None", "None", "None"], ["None", "None", "None"]]}}"#;
        let saved: SavedLayout = serde_json::from_str(text).unwrap();
        let mut s = Settings::default();
        saved.layout.apply_to(&mut s);
        assert_eq!(
            s.fx_panel_mode,
            [FxMode::Group; FX_UNITS],
            "the modes read past"
        );
        assert_eq!(s.fx_routing[0], FxRouting::Send);
        assert_eq!(s.fx_pattern_kits[0], "a");
        let effects = saved.setup.effects.expect("the effects");
        assert_eq!(effects[1][1], EffectKind::Gater);
        let back: SavedLayout =
            serde_json::from_str(&serde_json::to_string(&saved).unwrap()).unwrap();
        assert_eq!(back, saved);
        assert!(!serde_json::to_string(&saved).unwrap().contains("fx_modes"));
    }

    #[test]
    fn a_layout_round_trips_through_the_settings() {
        let mut s = Settings::default();
        let layout = ScreenLayout {
            deck_sizes: [DeckSize::Micro; DECKS],
            show_crossfader: false,
            ..four_decks()
        };
        layout.apply_to(&mut s);
        assert_eq!(ScreenLayout::of(&s), layout);
        assert_eq!(
            s.eq_model,
            Settings::default().eq_model,
            "the rest untouched"
        );
    }

    #[test]
    fn layouts_saved_with_the_waveforms_look_leave_it_alone() {
        let old: ScreenLayout = serde_json::from_str(
            r#"{"deck_count": 4, "wave_mode": "FullSpectrogram",
                "overview_wave_mode": "Stems", "wave_palette": "Fire",
                "wave_custom": [[1, 2, 3], [4, 5, 6], [7, 8, 9]]}"#,
        )
        .unwrap();
        assert_eq!(old, without_units());
        let mut s = Settings {
            wave_palette: crate::waveform::WavePalette::Ice,
            ..Settings::default()
        };
        let before = s.clone();
        old.apply_to(&mut s);
        assert_eq!(s.deck_count, 4);
        assert_eq!(
            (
                s.wave_mode,
                s.overview_wave_mode,
                s.wave_palette,
                s.wave_custom
            ),
            (
                before.wave_mode,
                before.overview_wave_mode,
                before.wave_palette,
                before.wave_custom
            ),
            "the waveform's look is global"
        );
    }

    #[test]
    fn switching_saves_the_layout_left_only_when_asked_and_changed() {
        let two = Loaded {
            name: "2".into(),
            screen: ScreenLayout::default(),
            setup: DeckSetup::default(),
        };
        assert_eq!(save_before_switch(true, Some(&two), true, "4"), Some("2"));
        assert_eq!(
            save_before_switch(false, Some(&two), true, "4"),
            None,
            "off"
        );
        assert_eq!(
            save_before_switch(true, Some(&two), false, "4"),
            None,
            "unchanged"
        );
        assert_eq!(
            save_before_switch(true, None, true, "4"),
            None,
            "never loaded from a layout"
        );
        assert_eq!(
            save_before_switch(true, Some(&two), true, "2"),
            None,
            "loading it again goes back to it"
        );
    }

    #[test]
    fn updating_goes_by_name() {
        let mut list = two_and_four();
        assert!(update(&mut list, "2", four_decks(), DeckSetup::default()));
        assert_eq!(list[0].layout, four_decks());
        assert!(!update(
            &mut list,
            "gone",
            ScreenLayout::default(),
            DeckSetup::default()
        ));
        assert_eq!(list[1].layout, four_decks(), "the others stay");
    }

    #[test]
    fn names_must_be_new_and_not_blank() {
        let mut list = Vec::new();
        assert_eq!(
            add(&mut list, "  Club  ", four_decks(), DeckSetup::default()),
            Ok(0)
        );
        assert_eq!(list[0].name, "Club");
        assert_eq!(
            add(&mut list, "club", four_decks(), DeckSetup::default()),
            Err(NameError::Taken)
        );
        assert_eq!(
            add(&mut list, "   ", four_decks(), DeckSetup::default()),
            Err(NameError::Empty)
        );
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn renaming_may_keep_the_same_name() {
        let mut list = Vec::new();
        add(&mut list, "Club", four_decks(), DeckSetup::default()).unwrap();
        add(
            &mut list,
            "Home",
            ScreenLayout::default(),
            DeckSetup::default(),
        )
        .unwrap();
        assert_eq!(rename(&mut list, 0, "CLUB"), Ok(()));
        assert_eq!(list[0].name, "CLUB");
        assert_eq!(rename(&mut list, 0, "home"), Err(NameError::Taken));
    }

    #[test]
    fn deleting_goes_by_name() {
        let mut list = Vec::new();
        for name in ["A", "B"] {
            add(
                &mut list,
                name,
                ScreenLayout::default(),
                DeckSetup::default(),
            )
            .unwrap();
        }
        move_by(&mut list, 0, 1);
        remove(&mut list, "A");
        remove(&mut list, "missing");
        let names: Vec<&str> = list.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["B"]);
    }

    #[test]
    fn layouts_move_within_the_list() {
        let mut list = Vec::new();
        for name in ["A", "B", "C"] {
            add(
                &mut list,
                name,
                ScreenLayout::default(),
                DeckSetup::default(),
            )
            .unwrap();
        }
        assert_eq!(move_by(&mut list, 0, -1), 0);
        assert_eq!(move_by(&mut list, 0, 1), 1);
        assert_eq!(move_by(&mut list, 2, 1), 2);
        let names: Vec<&str> = list.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["B", "A", "C"]);
    }

    fn two_and_four() -> Vec<SavedLayout> {
        let mut list = Vec::new();
        add(
            &mut list,
            "2",
            ScreenLayout::default(),
            DeckSetup::default(),
        )
        .unwrap();
        add(&mut list, "4", four_decks(), DeckSetup::default()).unwrap();
        list
    }

    #[test]
    fn tab_goes_round_the_saved_layouts_in_order() {
        let list = two_and_four();
        assert_eq!(next_layout(&[], None, Some("2")), None, "nothing saved");
        assert_eq!(
            next_layout(&list, None, None),
            Some(0),
            "unsaved: the first"
        );
        assert_eq!(next_layout(&list, Some(0), None), Some(1));
        assert_eq!(next_layout(&list, Some(1), Some("4")), Some(0));
        assert_eq!(
            next_layout(&list, None, Some("2")),
            Some(1),
            "unsaved: after the one loaded last"
        );
        assert_eq!(
            next_layout(&list, None, Some("deleted")),
            Some(0),
            "the one loaded last is gone: the first"
        );
    }

    #[test]
    fn a_loaded_layout_stays_shown_until_the_screen_changes() {
        let list = two_and_four();
        let setup = DeckSetup::default();
        // Loaded, it differs a little: an FX unit kept its kit.
        let mut as_loaded = four_decks();
        as_loaded.fx_kits.as_mut().unwrap()[0] = "kept".into();
        let loaded = Loaded {
            name: "4".into(),
            screen: as_loaded.clone(),
            setup: setup.clone(),
        };
        assert_eq!(shown(&list, &as_loaded, &setup, None), None);
        assert_eq!(shown(&list, &as_loaded, &setup, Some(&loaded)), Some(1));
        let changed = ScreenLayout {
            show_fx: false,
            ..as_loaded
        };
        assert_eq!(shown(&list, &changed, &setup, Some(&loaded)), None);
        assert_eq!(
            shown(&list, &ScreenLayout::default(), &setup, Some(&loaded)),
            Some(0),
            "a layout on screen wins"
        );
        let renamed = Loaded {
            name: "gone".into(),
            ..loaded
        };
        assert_eq!(shown(&list, &renamed.screen, &setup, Some(&renamed)), None);
    }

    #[test]
    fn the_active_layout_is_the_one_on_screen() {
        let mut list = Vec::new();
        add(
            &mut list,
            "Two",
            ScreenLayout::default(),
            DeckSetup::default(),
        )
        .unwrap();
        add(&mut list, "Four", four_decks(), DeckSetup::default()).unwrap();
        let setup = DeckSetup::default();
        assert_eq!(active(&list, &four_decks(), &setup), Some(1));
        let other = ScreenLayout {
            show_fx: false,
            ..four_decks()
        };
        assert_eq!(active(&list, &other, &setup), None);
        let mut other_set = setup.clone();
        other_set.sample_sets[3] = Some(7);
        assert_eq!(active(&list, &four_decks(), &other_set), None);
    }

    #[test]
    fn the_summary_names_the_decks_shown() {
        let setup = DeckSetup::default();
        let two = SavedLayout {
            name: "Two".into(),
            layout: ScreenLayout::default(),
            setup: setup.clone(),
        };
        assert_eq!(deck_summary(&two), "A · B");
        let four = SavedLayout {
            layout: four_decks(),
            ..two
        };
        assert_eq!(deck_summary(&four), "A · B · C · D");
    }

    #[test]
    fn a_sample_deck_loads_the_layouts_set_once() {
        assert_eq!(set_to_load(DeckType::Sample, Some(7), None), Some(7));
        assert_eq!(set_to_load(DeckType::Sample, Some(7), Some(3)), Some(7));
        assert_eq!(set_to_load(DeckType::Sample, Some(7), Some(7)), None);
        assert_eq!(set_to_load(DeckType::Track, Some(7), None), None);
        assert_eq!(set_to_load(DeckType::Sample, None, Some(3)), None);
    }
}

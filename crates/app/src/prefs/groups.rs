//! The Preferences pages: each gathers a few sections under one title, and
//! shows only the sections whose feature is on.

use crate::features::Features;
use crate::i18n::tr;

use super::Section;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Features,
    Audio,
    Decks,
    Layouts,
    Mixer,
    Effects,
    Library,
    Sync,
    Controllers,
    Recording,
    Interface,
}

impl Page {
    pub const ALL: [Self; 11] = [
        Self::Features,
        Self::Audio,
        Self::Decks,
        Self::Layouts,
        Self::Mixer,
        Self::Effects,
        Self::Library,
        Self::Sync,
        Self::Controllers,
        Self::Recording,
        Self::Interface,
    ];

    pub fn title(self) -> &'static str {
        tr(match self {
            Self::Features => "Features",
            Self::Audio => "Audio",
            Self::Decks => "Decks",
            Self::Layouts => "Layouts",
            Self::Mixer => "Mixer",
            Self::Effects => "Effects",
            Self::Library => "Library",
            Self::Sync => "Sync",
            Self::Controllers => "Controllers",
            Self::Recording => "Recording and Streaming",
            Self::Interface => "Interface",
        })
    }

    /// Every section of the page, in order.
    pub fn sections(self) -> &'static [Section] {
        match self {
            Self::Features => &[],
            Self::Audio => &[
                Section::AudioSetup,
                Section::OutputRouting,
                Section::InputRouting,
            ],
            Self::Decks => &[Section::Transport, Section::Loading, Section::DecksLayout],
            Self::Layouts => &[Section::Layouts],
            Self::Mixer => &[Section::Mixer, Section::SampleDecks, Section::DrumMachine],
            Self::Effects => &[Section::Effects],
            Self::Library => &[
                Section::BrowserDetails,
                Section::FileManagement,
                Section::AnalyzeOptions,
                Section::Next,
                Section::Tagging,
            ],
            Self::Sync => &[Section::ExternalSync],
            Self::Controllers => &[Section::ControllerManager, Section::Native],
            Self::Recording => &[
                Section::MixRecorder,
                Section::LoopRecorder,
                Section::Streaming,
                Section::Broadcasting,
            ],
            Self::Interface => &[Section::GlobalSettings],
        }
    }

    /// The page a section is on.
    pub fn of(section: Section) -> Self {
        Self::ALL
            .into_iter()
            .find(|p| p.sections().contains(&section))
            .unwrap_or(Self::Interface)
    }

    /// The sections drawn one under the other: none of a feature switched
    /// off. A native controller's settings are drawn inside the Controller
    /// Manager, under the controller chosen.
    pub fn visible(self, native: Option<&'static str>, features: &Features) -> Vec<Section> {
        self.searchable(native, features)
            .into_iter()
            .filter(|&s| s != Section::Native)
            .collect()
    }

    /// The sections search looks in: the controller's only while one is
    /// chosen, and none of a feature switched off.
    pub fn searchable(self, native: Option<&'static str>, features: &Features) -> Vec<Section> {
        self.sections()
            .iter()
            .copied()
            .filter(|&s| shown(s, native, features))
            .collect()
    }

    /// The pages in the list: the Features page always, the others while
    /// they have a section to show.
    pub fn shown(native: Option<&'static str>, features: &Features) -> Vec<Self> {
        Self::ALL
            .into_iter()
            .filter(|&p| p == Self::Features || !p.visible(native, features).is_empty())
            .collect()
    }
}

/// Whether a section is shown. On macOS the app's Help menu holds the
/// global actions, so their section is not shown there.
pub fn shown(section: Section, native: Option<&'static str>, features: &Features) -> bool {
    (native.is_some() || section != Section::Native)
        && features.shows(section)
        && !(cfg!(target_os = "macos") && section == Section::GlobalSettings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::features::Feature;

    #[test]
    fn every_section_is_on_exactly_one_page() {
        for section in Section::ALL {
            let pages = Page::ALL
                .iter()
                .filter(|p| p.sections().contains(&section))
                .count();
            assert_eq!(pages, 1, "{section:?}");
        }
        assert_eq!(Page::of(Section::Mixer), Page::Mixer);
        assert_eq!(Page::of(Section::Effects), Page::Effects);
        assert_eq!(Page::of(Section::Layouts), Page::Layouts);
    }

    #[test]
    fn the_layouts_have_their_own_page_after_the_decks() {
        let pages = Page::shown(None, &Features::default());
        let decks = pages.iter().position(|&p| p == Page::Decks);
        assert_eq!(decks.map(|d| pages[d + 1]), Some(Page::Layouts));
        assert!(!Page::Decks.sections().contains(&Section::Layouts));
    }

    #[test]
    fn the_global_actions_are_in_the_menu_on_macos_and_on_a_page_elsewhere() {
        let shown = Page::shown(None, &Features::default()).contains(&Page::Interface);
        assert_eq!(shown, !cfg!(target_os = "macos"));
    }

    #[test]
    fn a_page_whose_sections_are_all_off_leaves_the_list() {
        let all = Features::default();
        assert!(Page::shown(None, &all).contains(&Page::Sync));
        let off = all.with(Feature::ExternalSync, false);
        assert!(!Page::shown(None, &off).contains(&Page::Sync));
        assert!(Page::shown(None, &off).contains(&Page::Features));
    }

    #[test]
    fn switched_off_sections_leave_their_page() {
        let off = Features::default().with(Feature::DrumMachine, false);
        assert_eq!(
            Page::Mixer.visible(None, &off),
            [Section::Mixer, Section::SampleDecks]
        );
    }

    #[test]
    fn the_controller_settings_are_searched_while_one_is_chosen() {
        let x1 = Some(fades_control::kontrol::x1mk2::NAME);
        let all = Features::default();
        assert_eq!(
            Page::Controllers.searchable(None, &all),
            [Section::ControllerManager]
        );
        assert_eq!(
            Page::Controllers.searchable(x1, &all),
            [Section::ControllerManager, Section::Native]
        );
        assert_eq!(
            Page::Controllers.visible(x1, &all),
            [Section::ControllerManager],
            "drawn under the controller chosen"
        );
    }
}

//! The Preferences pages: each gathers a few sections under one title, and
//! shows only the sections whose feature is on.

use crate::features::Features;
use crate::i18n::tr;

use super::Section;

/// A page of Preferences. Which page is open is not saved: Preferences
/// open on the Audio page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// What holds for the whole app on this device.
    General,
    Audio,
    Decks,
    Layouts,
    /// The sample decks.
    Sampler,
    /// The drum machine.
    DrumMachine,
    Effects,
    Library,
    Next,
    /// What this device can do: the device test and the limits it sets.
    Performance,
    Sync,
    /// Wi-Fi sync between this person's own devices: not the clock sync of
    /// the page before.
    FadesSync,
    Controllers,
    /// The add-ons' own settings: only while one is plugged in.
    Addon,
    /// The DVS decks: only while the DVS feature is on.
    Dvs,
}

impl Page {
    pub const ALL: [Self; 15] = [
        Self::General,
        Self::Audio,
        Self::Decks,
        Self::Layouts,
        Self::Sampler,
        Self::DrumMachine,
        Self::Effects,
        Self::Library,
        Self::Next,
        Self::Performance,
        Self::Sync,
        Self::FadesSync,
        Self::Controllers,
        Self::Addon,
        Self::Dvs,
    ];

    /// The page's title; the add-ons' page is named after the add-on.
    pub fn title(self) -> String {
        let fixed = match self {
            Self::General => "General",
            Self::Audio => "Audio",
            Self::Decks => "Decks",
            Self::Layouts => "Layouts",
            Self::Sampler => "Sampler",
            Self::DrumMachine => "Drum Machine",
            Self::Effects => "Mixer and FX",
            Self::Library => "Library",
            Self::Next => "Next",
            Self::Performance => "Performance",
            Self::Sync => "Link & MIDI Sync",
            Self::FadesSync => "Sync & Share",
            Self::Controllers => "Controllers",
            Self::Dvs => "DVS",
            Self::Addon => {
                return crate::addon::settings_title().unwrap_or_else(|| tr("Add-on").to_owned());
            }
        };
        tr(fixed).to_owned()
    }

    /// Every section of the page, in order.
    pub fn sections(self) -> &'static [Section] {
        match self {
            Self::General => &[Section::Features, Section::General, Section::MixRecorder],
            Self::Audio => &[
                Section::AudioSetup,
                Section::OutputRouting,
                Section::InputRouting,
            ],
            Self::Decks => &[Section::Transport, Section::Loading],
            Self::Layouts => &[Section::Layouts],
            Self::Sampler => &[Section::SampleDecks],
            Self::DrumMachine => &[Section::DrumMachine],
            Self::Effects => &[Section::Mixer, Section::Effects, Section::LoopRecorder],
            Self::Library => &[
                Section::BrowserDetails,
                Section::FileManagement,
                Section::Analysis,
                Section::Tagging,
                Section::Backup,
            ],
            Self::Next => &[Section::Next],
            Self::Performance => &[Section::Performance],
            Self::Sync => &[Section::ExternalSync],
            Self::FadesSync => &[Section::FadesSync, Section::FadesShare],
            Self::Controllers => &[Section::ControllerManager, Section::Native],
            Self::Addon => &[Section::Addon, Section::Updates],
            Self::Dvs => &[Section::Dvs],
        }
    }

    /// The page a section is on.
    pub fn of(section: Section) -> Self {
        Self::ALL
            .into_iter()
            .find(|p| p.sections().contains(&section))
            .unwrap_or(Self::General)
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

    /// The pages in the list, while they have a section to show. General
    /// comes first, the rest by title; the add-on's page sits above Fades
    /// Sync.
    pub fn shown(native: Option<&'static str>, features: &Features) -> Vec<Self> {
        let mut pages: Vec<Self> = Self::ALL
            .into_iter()
            .filter(|&p| !p.visible(native, features).is_empty())
            .collect();
        let rank = |p: Self| match p {
            Self::General => 0,
            _ => 1,
        };
        // The add-on's page sits directly above Fades Sync.
        let by = |p: Self| match p {
            Self::Addon => (Self::FadesSync.title().to_lowercase(), 0),
            _ => (p.title().to_lowercase(), 1),
        };
        pages.sort_by_cached_key(|&p| (rank(p), by(p)));
        pages
    }
}

/// Whether a section is shown. On macOS the app's Help menu holds the
/// global actions, so their section is not shown there.
pub fn shown(section: Section, native: Option<&'static str>, features: &Features) -> bool {
    shown_with(
        section,
        native,
        features,
        crate::addon::present(),
        cfg!(target_os = "ios"),
    )
}

/// Whether a section has no page on a phone or tablet: the layouts are set
/// up on a computer (saved ones stay in the settings and keep working).
fn hidden_on_mobile(section: Section, mobile: bool) -> bool {
    mobile && section == Section::Layouts
}

/// [`shown`], told whether an add-on is plugged in: the sections only an
/// add-on fills (its updates, its own settings) are not shown without one,
/// and `mobile` hides what a phone or tablet has no page for.
fn shown_with(
    section: Section,
    native: Option<&'static str>,
    features: &Features,
    addon: bool,
    mobile: bool,
) -> bool {
    !hidden_on_mobile(section, mobile)
        && (native.is_some() || section != Section::Native)
        && (addon || !matches!(section, Section::Updates | Section::Addon))
        && features.shows(section)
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
        assert_eq!(Page::of(Section::Mixer), Page::Effects);
        assert_eq!(Page::of(Section::Effects), Page::Effects);
        assert_eq!(Page::of(Section::Layouts), Page::Layouts);
    }

    #[test]
    fn performance_is_a_page_of_its_own_with_the_device_test() {
        assert_eq!(Page::of(Section::Performance), Page::Performance);
        assert_eq!(Page::Performance.title(), "Performance");
        assert!(Page::shown(None, &Features::default()).contains(&Page::Performance));
        assert!(shown_with(
            Section::Performance,
            None,
            &Features::default(),
            false,
            true
        ));
    }

    #[test]
    fn the_layouts_have_their_own_page_apart_from_the_decks() {
        assert!(Page::shown(None, &Features::default()).contains(&Page::Layouts));
        assert!(!Page::Decks.sections().contains(&Section::Layouts));
    }

    #[test]
    fn the_global_actions_are_in_the_general_section() {
        // No section of their own: they sit under General's rows.
        crate::addon::unregister_all();
        let sections = Page::General.visible(None, &Features::default());
        assert!(sections.contains(&Section::General));
        assert_eq!(Page::of(Section::General), Page::General);
    }

    #[test]
    fn the_pages_are_sorted_with_general_first() {
        crate::addon::unregister_all();
        let pages = Page::shown(None, &Features::default());
        assert_eq!(pages[0], Page::General);
        assert_eq!(Page::of(Section::Features), Page::General);
        assert_eq!(Page::Sync.title(), "Link & MIDI Sync");
        let titles: Vec<String> = pages[1..]
            .iter()
            .map(|p| p.title().to_lowercase())
            .collect();
        let mut sorted = titles.clone();
        sorted.sort();
        assert_eq!(titles, sorted, "the rest by title");
        assert!(titles.contains(&"sync & share".to_owned()));
    }

    #[test]
    fn next_has_its_own_page_and_library_keeps_the_library() {
        assert_eq!(Page::of(Section::Next), Page::Next);
        assert_eq!(Page::of(Section::Updates), Page::Addon);
        assert_eq!(Page::of(Section::Addon), Page::Addon);
        assert_eq!(
            Page::Library.sections(),
            [
                Section::BrowserDetails,
                Section::FileManagement,
                Section::Analysis,
                Section::Tagging,
                Section::Backup,
            ]
        );
        assert_eq!(Page::of(Section::Analysis), Page::Library);
    }

    #[test]
    fn an_addons_sections_show_only_with_an_addon() {
        let all = Features::default();
        for section in [Section::Updates, Section::Addon] {
            assert!(
                !shown_with(section, None, &all, false, false),
                "{section:?}"
            );
            assert!(shown_with(section, None, &all, true, false), "{section:?}");
        }
        assert!(shown_with(Section::Next, None, &all, false, false));
    }

    #[test]
    fn the_layouts_page_is_on_the_desktop_list_and_not_on_the_mobile_one() {
        let all = Features::default();
        assert!(shown_with(Section::Layouts, None, &all, false, false));
        assert!(!shown_with(Section::Layouts, None, &all, false, true));
        assert!(shown_with(Section::Mixer, None, &all, false, true));
        assert!(Page::shown(None, &all).contains(&Page::Layouts) != cfg!(target_os = "ios"));
    }

    struct Probe;

    impl crate::addon::Addon for Probe {
        fn name(&self) -> String {
            "Probe Plus".into()
        }
    }

    #[test]
    fn the_addon_page_is_listed_only_while_an_addon_is_plugged_in() {
        crate::addon::unregister_all();
        let all = Features::default();
        let alone = Page::shown(None, &all);
        assert!(!alone.contains(&Page::Addon), "the public build has none");
        assert!(alone.contains(&Page::Next));
        crate::addon::register(vec![Box::new(Probe)]);
        let with = Page::shown(None, &all);
        let title = Page::Addon.title();
        crate::addon::unregister_all();
        let at = with.iter().position(|&p| p == Page::Addon).unwrap();
        assert_eq!(with[at + 1], Page::FadesSync, "directly above Fades Sync");
        assert_eq!(title, "Probe Plus", "named after the add-on");
    }

    struct Short;

    impl crate::addon::Addon for Short {
        fn name(&self) -> String {
            "Long Name Plus".into()
        }

        fn settings_title(&self) -> String {
            "Plus".into()
        }
    }

    #[test]
    fn an_addon_may_title_its_page_shorter_than_its_name() {
        crate::addon::unregister_all();
        crate::addon::register(vec![Box::new(Short)]);
        let title = Page::Addon.title();
        crate::addon::unregister_all();
        assert_eq!(title, "Plus");
    }

    #[test]
    fn a_page_whose_sections_are_all_off_leaves_the_list() {
        let all = Features::default();
        assert!(Page::shown(None, &all).contains(&Page::DrumMachine));
        let off = all.with(Feature::DrumMachine, false);
        assert!(!Page::shown(None, &off).contains(&Page::DrumMachine));
        assert!(Page::shown(None, &off).contains(&Page::General));
    }

    #[test]
    fn fades_sync_has_a_page_of_its_own_apart_from_the_clock_sync() {
        // Wi-Fi sync (sending and receiving included) belongs to no feature,
        // so its page never leaves the list, on a computer or a tablet; the
        // Sync page (clock sync) goes with its feature.
        let off = Features::default().with(Feature::ExternalSync, false);
        for mobile in [false, true] {
            let shown = Page::FadesSync
                .sections()
                .iter()
                .all(|&s| shown_with(s, None, &off, false, mobile));
            assert!(shown, "mobile={mobile}");
        }
        let pages = Page::shown(None, &off);
        assert!(pages.contains(&Page::FadesSync));
        assert!(!pages.contains(&Page::Sync));
        assert!(
            Page::FadesSync
                .visible(None, &off)
                .contains(&Section::FadesSync)
        );
        assert_eq!(
            Page::Sync.visible(None, &Features::default()),
            [Section::ExternalSync]
        );
        assert_eq!(Page::of(Section::FadesSync), Page::FadesSync);
        assert_eq!(Page::FadesSync.title(), "Sync & Share");
        assert_eq!(Page::of(Section::FadesShare), Page::FadesSync);
    }

    #[test]
    fn switched_off_sections_leave_their_page() {
        let off = Features::default().with(Feature::DrumMachine, false);
        assert_eq!(Page::Sampler.visible(None, &off), [Section::SampleDecks]);
        assert_eq!(Page::DrumMachine.visible(None, &off), []);
        assert!(!Page::shown(None, &off).contains(&Page::DrumMachine));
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

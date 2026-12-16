use eframe::egui::{self, Response, Shape, Ui};

use super::Section;
use crate::i18n::tr;

#[derive(Debug, Clone, Default)]
struct Pass {
    words: Vec<String>,
    /// The settings drawn: each title and the more words it is found by.
    collected: Option<Vec<(String, String)>>,
    target: Option<String>,
}

fn pass_id() -> egui::Id {
    egui::Id::unique("prefs-search-pass")
}

fn with_pass<R>(ui: &Ui, f: impl FnOnce(&mut Pass) -> R) -> R {
    ui.ctx()
        .data_mut(|d| f(d.get_temp_mut_or_default::<Pass>(pass_id())))
}

/// Whether the page is drawn now only to collect its words (unseen, onto a
/// copy of the settings): dialogs and other effects wait for the real draw.
pub(super) fn collecting(ui: &Ui) -> bool {
    with_pass(ui, |p| p.collected.is_some())
}

pub(super) fn matches(text: &str, words: &[String]) -> bool {
    let text = text.to_lowercase();
    !words.is_empty() && words.iter().all(|w| text.contains(w.as_str()))
}

pub(super) fn words(query: &str) -> Vec<String> {
    query.split_whitespace().map(str::to_lowercase).collect()
}

/// A setting titled `text`, found by its title and by `also` (more words,
/// not shown).
fn setting(ui: &mut Ui, text: &str, also: &str, add: impl FnOnce(&mut Ui) -> Response) -> Response {
    let behind = ui.painter().add(Shape::Noop);
    let response = add(ui);
    let (lit, chosen) = with_pass(ui, |p| {
        if let Some(seen) = &mut p.collected
            && !text.is_empty()
        {
            seen.push((text.to_owned(), also.to_owned()));
        }
        let chosen = p.target.as_deref() == Some(text);
        if chosen {
            p.target = None;
        }
        (matches(&found_by(text, also), &p.words), chosen)
    });
    if lit {
        let t = crate::theme::get(ui.ctx());
        ui.painter().set(
            behind,
            Shape::rect_filled(
                response.rect.expand(2.0),
                0.0,
                t.accent.gamma_multiply(0.35),
            ),
        );
    }
    if chosen {
        response.scroll_to_me(Some(egui::Align::Center));
    }
    response
}

/// What a setting is found by: its title and its more words.
fn found_by(text: &str, also: &str) -> String {
    format!("{text} {also}")
}

pub fn title(ui: &mut Ui, text: &str) -> Response {
    title_with(ui, text, "")
}

/// A title found by `also` too.
pub fn title_with(ui: &mut Ui, text: &str, also: &str) -> Response {
    let text = tr(text);
    setting(ui, text, also, |ui| ui.label(text))
}

/// A title found by `also` too, that a narrow row never breaks inside: it
/// goes to the next line whole.
pub fn title_whole(ui: &mut Ui, text: &str, also: &str) -> Response {
    let text = tr(text);
    setting(ui, text, also, |ui| ui.add(egui::Label::new(text).extend()))
}

pub fn heading(ui: &mut Ui, text: &str) -> Response {
    let text = tr(text);
    setting(ui, text, "", |ui| crate::toolkit::text::heading(ui, text))
}

/// A section's title in a page: larger, spaced out and in the mode blue,
/// with a blue line under it, so the sections stand apart.
pub(super) fn section_title(ui: &mut Ui, text: &str) -> Response {
    let text = tr(text);
    setting(ui, text, "", |ui| {
        crate::toolkit::text::section_title(ui, text)
    })
}

pub fn check(ui: &mut Ui, value: &mut bool, text: &str) -> Response {
    check_with(ui, value, text, "")
}

/// A check box found by `also` too.
pub fn check_with(ui: &mut Ui, value: &mut bool, text: &str, also: &str) -> Response {
    let text = tr(text);
    setting(ui, text, also, |ui| crate::widgets::check(ui, value, text))
}

/// The switch at the top of the Audio page: Internal or External mixing.
pub(super) fn mixing_mode(ui: &mut Ui, external: &mut bool) -> Response {
    use crate::toolkit::tabs::{Tab, tabs};
    let strip = [
        Tab::new(false, "Internal").hint("The audio signals are mixed with the internal mixer."),
        Tab::new(true, "External").hint(
            "The audio signals are sent to the audio interface connected to the external mixer.",
        ),
    ];
    setting(ui, "Mixing Mode", "", |ui| {
        ui.scope(|ui| tabs(ui, &strip, external)).response
    })
}

pub(super) fn radio<T: PartialEq>(ui: &mut Ui, current: &mut T, value: T, text: &str) -> Response {
    let text = tr(text);
    setting(ui, text, "", |ui| {
        crate::widgets::radio(ui, current, value, text)
    })
}

/// One setting of the index: its section, its title and its more words.
pub(super) type Indexed = (Section, String, String);

#[derive(Debug, Default)]
pub(super) struct Search {
    pub query: String,
    pub index: Option<Vec<Indexed>>,
}

impl Search {
    pub fn results(
        &self,
        native: Option<&'static str>,
        features: &crate::features::Features,
    ) -> Vec<(Section, String)> {
        let words = words(&self.query);
        let shown = |s: Section| super::groups::shown(s, native, features);
        let pages = Section::ALL
            .into_iter()
            .filter(|&s| shown(s))
            .filter(|p| matches(p.title_for(native), &words))
            .map(|p| (p, p.title_for(native).to_owned()));
        let titles = self
            .index
            .iter()
            .flatten()
            .filter(|(p, t, also)| matches(&found_by(t, also), &words) && shown(*p))
            .map(|(p, t, _)| (*p, t.clone()));
        let mut out: Vec<(Section, String)> = Vec::new();
        for r in pages.chain(titles) {
            if !out.contains(&r) {
                out.push(r);
            }
        }
        out
    }

    pub fn begin(&self, ui: &Ui) {
        let words = words(&self.query);
        with_pass(ui, |p| p.words = words);
    }

    pub fn target(ui: &Ui, title: String) {
        Self::target_in(ui.ctx(), title);
    }

    /// Scrolls to the setting titled `title` the next time it is drawn.
    pub fn target_in(ctx: &egui::Context, title: String) {
        ctx.data_mut(|d| d.get_temp_mut_or_default::<Pass>(pass_id()).target = Some(title));
    }

    /// The titles of the settings `draw` draws.
    #[cfg(test)]
    pub fn collect(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) -> Vec<String> {
        Self::collect_words(ui, draw)
            .into_iter()
            .map(|(title, _)| title)
            .collect()
    }

    /// The settings `draw` draws: each title and its more words.
    pub fn collect_words(ui: &mut Ui, draw: impl FnOnce(&mut Ui)) -> Vec<(String, String)> {
        with_pass(ui, |p| p.collected = Some(Vec::new()));
        draw(ui);
        with_pass(ui, |p| p.collected.take()).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_word_must_appear() {
        let w = words("JOG  tens");
        assert!(matches("Jogwheel tension (S4 MK3)", &w));
        assert!(!matches("Jog spin sensitivity", &w));
        assert!(!matches("anything", &[]), "an empty query lights nothing");
    }

    #[test]
    fn results_list_pages_then_titles_once() {
        let s = Search {
            query: "mixer".into(),
            index: Some(vec![
                (Section::Mixer, "Crossfader curve".into(), String::new()),
                (Section::General, "Show mixer".into(), String::new()),
                (Section::General, "Show mixer".into(), String::new()),
            ]),
        };
        assert_eq!(
            s.results(
                Some("Kontrol S4 MK3"),
                &crate::features::Features::default()
            ),
            [
                (Section::Mixer, "Mixer".to_owned()),
                (Section::General, "Show mixer".to_owned())
            ]
        );
    }

    #[test]
    fn a_setting_is_found_by_its_more_words_and_listed_by_its_title() {
        let s = Search {
            query: "vinyl".into(),
            index: Some(vec![(
                Section::Features,
                crate::features::Feature::Timecode.label().into(),
                "DVS digital vinyl".into(),
            )]),
        };
        assert_eq!(
            s.results(None, &crate::features::Features::default()),
            [(
                Section::Features,
                crate::features::Feature::Timecode.label().to_owned()
            )]
        );
    }

    #[test]
    fn the_hidden_controller_page_is_not_found() {
        let s = Search {
            query: "kontrol".into(),
            index: Some(vec![(
                Section::Native,
                "Kontrol jog mode".into(),
                String::new(),
            )]),
        };
        assert_eq!(
            s.results(
                Some("Kontrol S4 MK3"),
                &crate::features::Features::default()
            ),
            [
                (Section::Native, "Kontrol S4 MK3".to_owned()),
                (Section::Native, "Kontrol jog mode".to_owned())
            ]
        );
        assert_eq!(s.results(None, &crate::features::Features::default()), []);
    }
}

//! The browser's side of retagging: lookups on the selection or the whole
//! collection, the tracks waiting for one, and keeping each answer as it comes,
//! so a run that stops loses nothing. The Tagging page draws it all
//! (`retag_page`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use eframe::egui;
use fades_library::retag::catalogue::TrackCatalogue;
use fades_library::retag::client::{DiscogsClient, Transport};
use fades_library::retag::credits::known_artists;
use fades_library::retag::limiter::{Clock, SystemClock};
use fades_library::retag::release::Query;
use fades_library::retag::run::{Event, Outcome, Setup};
use fades_library::retag::store::{self, Answer, Stored, Tried};

use super::Browser;
use crate::activity::Level;
use crate::i18n::tr;
use crate::retag::RetagSettings;
use crate::retag::fill::TrackFill;
use crate::retag::http::{Http, user_agent};
use crate::retag::jobs::Job;
use crate::retag::secrets::{DISCOGS_TOKEN, Secrets};
use crate::toolkit::popup::{self, Answer as PopupAnswer, Popup};

/// What a single track's lookup found, for its own little window.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Report {
    pub title: String,
    pub body: String,
    /// Not sure which release: offer the review.
    pub review: bool,
}

/// The retagging state of the browser.
pub(crate) struct Retag {
    pub settings: RetagSettings,
    pub secrets: Secrets,
    pub transport: Arc<dyn Transport>,
    pub clock: Arc<dyn Clock>,
    pub(super) job: Option<Job>,
    /// The tracks of the running lookup not answered yet.
    pub(super) running: Vec<i64>,
    /// Tracks asked for while a lookup runs: the next run takes them.
    pub(super) queued: Vec<(i64, Query)>,
    /// The new files looked up by themselves.
    pub(super) new: super::retag_new::NewFiles,
    /// The Tagging page shows in place of the track list.
    pub(super) page: bool,
    /// The page's tab, kept while the page is left.
    pub(super) tab: super::retag_page::TaggingTab,
    /// Preferences ▸ Tagging was asked for from the page.
    prefs_asked: bool,
    pub(super) again: bool,
    /// The line under the buttons: the run's progress, or the summary.
    pub(super) status: String,
    /// How fast the running lookup may ask.
    pub(super) rate: String,
    counts: Option<Counts>,
    pub(super) report: Option<Report>,
    pub(super) review: Option<super::retag_review::Review>,
    pub(super) fill: Option<Vec<TrackFill>>,
}

/// The stored answers, counted for the page.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Counts {
    /// What the answers are, in a line.
    pub line: String,
    /// Tracks waiting for a review.
    pub review: usize,
    /// Tracks with an artist and a title that Discogs has not answered yet.
    pub unanswered: usize,
}

impl Default for Retag {
    fn default() -> Self {
        Self {
            settings: RetagSettings::default(),
            secrets: Secrets::beside_settings(),
            transport: Arc::new(Http::default()),
            clock: Arc::new(SystemClock::default()),
            job: None,
            running: Vec::new(),
            queued: Vec::new(),
            new: super::retag_new::NewFiles::default(),
            page: false,
            tab: super::retag_page::TaggingTab::default(),
            prefs_asked: false,
            again: false,
            status: String::new(),
            rate: String::new(),
            counts: None,
            report: None,
            review: None,
            fill: None,
        }
    }
}

impl std::fmt::Debug for Retag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Retag")
            .field("running", &self.job.is_some())
            .finish_non_exhaustive()
    }
}

/// A menu entry of the track list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Menu {
    LookUp,
    Fill,
    Page,
}

/// Where the menu leaves its choice for the browser to pick up.
fn menu_choice() -> egui::Id {
    egui::Id::unique("retag-menu-choice")
}

/// What a Tagging entry of the track list does, in full.
pub(super) fn hint(menu: Menu) -> &'static str {
    match menu {
        Menu::LookUp => "Look Up on Discogs: ask Discogs about these tracks again",
        Menu::Fill => {
            "Fill the empty fields of these tracks from what the lookups found. Shows what will change first"
        }
        Menu::Page => "The Tagging page: lookups of the whole collection, the review and the fill",
    }
}

/// A Tagging entry of the track list was picked: the choice is acted on
/// later in the frame.
pub(super) fn choose(ctx: &egui::Context, menu: Menu) {
    ctx.data_mut(|d| d.insert_temp(menu_choice(), menu));
}

/// The add-on's catalogue as the Tagging page names it: its name, or a plain
/// word for answers it gave when it is no longer there.
pub(super) fn catalogue_name(catalogue: Option<&dyn TrackCatalogue>) -> String {
    catalogue.map_or_else(|| tr("another catalogue").to_owned(), TrackCatalogue::name)
}

/// The summary of the stored answers; `catalogue` names the add-on's catalogue.
pub(super) fn summary(counts: &HashMap<Answer, usize>, review: usize, catalogue: &str) -> String {
    let found_in = format!("{} {catalogue}", tr("found on"));
    let parts: Vec<String> = [
        (Answer::Matched, tr("matched")),
        (Answer::Review, tr("to review")),
        (Answer::Catalogue, found_in.as_str()),
        (Answer::NotFound, tr("not on Discogs")),
        (Answer::Skipped, tr("skipped")),
        (Answer::Error, tr("failed (retried next time)")),
    ]
    .into_iter()
    .filter_map(|(answer, label)| {
        let n = if answer == Answer::Review {
            review
        } else {
            counts.get(&answer).copied().unwrap_or(0)
        };
        (n > 0).then(|| format!("{n} {label}"))
    })
    .collect();
    if parts.is_empty() {
        tr("No track looked up yet.").to_owned()
    } else {
        parts.join(" · ")
    }
}

/// The queue once `add` joins it: a track the running lookup or the queue
/// holds already is not asked twice.
pub(super) fn enqueue(
    queued: &[(i64, Query)],
    running: &[i64],
    add: Vec<(i64, Query)>,
) -> Vec<(i64, Query)> {
    add.into_iter()
        .fold(queued.to_vec(), |mut out, (id, query)| {
            if !running.contains(&id) && out.iter().all(|(o, _)| *o != id) {
                out.push((id, query));
            }
            out
        })
}

/// The tracks waiting for a lookup, in the order they will be asked: the
/// running lookup's unanswered ones, then the queue.
pub(super) fn waiting(running: &[i64], queued: &[(i64, Query)]) -> Vec<i64> {
    running
        .iter()
        .copied()
        .chain(queued.iter().map(|(id, _)| *id))
        .collect()
}

/// What one track's answer says, for its report.
pub(super) fn report(name: &str, stored: &Stored, catalogue: &str) -> Report {
    let say = |title: &str, body: String, review| Report {
        title: title.to_owned(),
        body: format!("{name}\n\n{body}"),
        review,
    };
    match (stored.answer, &stored.found) {
        (Answer::Matched, Some(found)) => {
            let r = &found.record;
            let styles = if r.styles.is_empty() {
                &r.genres
            } else {
                &r.styles
            };
            let year = r
                .original_year
                .or(r.year)
                .map_or_else(String::new, |y| y.to_string());
            say(
                "Found on Discogs",
                format!(
                    "{} — {} {}\n{}  {year}\n\n{}",
                    found.details.title,
                    r.label,
                    r.catno,
                    styles.join(", "),
                    tr("Fill the tags from Tagging ▸ Fill Tags."),
                ),
                false,
            )
        }
        (Answer::Review, _) => say(
            "Not sure which release",
            tr("Discogs has releases for it, but none is a sure match. Pick one now?").to_owned(),
            true,
        ),
        (Answer::Catalogue, _) => say(
            &format!("{} {catalogue}", tr("Found on")),
            format!(
                "{} {catalogue} {}",
                tr("Discogs was not sure of a release, but"),
                tr(
                    "knows the track: its label and release date fill the tags from Tagging ▸ Fill Tags."
                ),
            ),
            false,
        ),
        (Answer::NotFound, _) => say(
            "Not on Discogs",
            tr("Discogs has nothing for this artist and title.").to_owned(),
            false,
        ),
        _ => say("Discogs lookup failed", stored.error.clone(), false),
    }
}

impl Browser {
    pub(super) fn retag_from_menu(&mut self, menu: Menu) {
        match menu {
            Menu::LookUp => {
                let ids = self.resolve_selection();
                self.look_up(&ids);
            }
            Menu::Fill => {
                let ids: HashSet<i64> = self.resolve_selection().into_iter().collect();
                self.open_fill(Some(&ids));
            }
            Menu::Page => self.open_tagging_page(),
        }
    }

    /// Shows the Tagging page in place of the track list, with the review
    /// open when matches wait for one.
    pub(crate) fn open_tagging_page(&mut self) {
        self.addon_page = None;
        self.close_editor_page();
        self.suggestions.open = false;
        self.dupes.page = false;
        self.list_page = None;
        self.retag.page = true;
        if self.retag.review.is_none() && self.retag.fill.is_none() {
            self.load_review();
        }
    }

    /// The add-on's catalogue, when there is one (asked each time: an add-on may hide).
    pub(super) fn catalogue() -> Option<std::sync::Arc<dyn TrackCatalogue>> {
        crate::addon::track_catalogue()
    }

    /// The add-on's catalogue's name, as the page shows it.
    pub(super) fn catalogue_name() -> String {
        catalogue_name(Self::catalogue().as_deref())
    }

    /// The tracks waiting for a lookup, as the page lists them.
    pub(crate) fn retag_waiting(&self) -> Vec<i64> {
        waiting(&self.retag.running, &self.retag.queued)
    }

    /// The page's link to Preferences ▸ Tagging was clicked.
    pub(super) fn ask_tagging_prefs(&mut self) {
        self.retag.prefs_asked = true;
    }

    /// Whether Preferences ▸ Tagging was asked for since the last call.
    pub fn take_tagging_prefs(&mut self) -> bool {
        std::mem::take(&mut self.retag.prefs_asked)
    }

    /// Look these tracks up again, even when they have an answer. While a
    /// lookup runs they wait for it on the Tagging page.
    pub(crate) fn look_up(&mut self, ids: &[i64]) {
        let todo: Vec<(i64, Query)> = ids
            .iter()
            .filter(|&&id| id >= 0)
            .filter_map(|&id| Some((id, store::query_of(&*self.row_or_library(id)?)?)))
            .collect();
        if todo.is_empty() {
            crate::toast::info(tr(
                "Discogs needs the tracks' artist and title, from the tags or an \"Artist - Title\" file name.",
            ));
            return;
        }
        if self.retag.job.is_some() {
            self.note_waiting(&todo, true);
            self.retag.queued = enqueue(&self.retag.queued, &self.retag.running, todo);
            crate::toast::info(format!(
                "{} {} {}",
                tr("A lookup is running: on the Tagging page,"),
                self.retag_waiting().len(),
                tr("tracks wait for it."),
            ));
            return;
        }
        self.start_lookup(todo, true);
    }

    /// The library rows of the collections ticked in the library: what
    /// Tagging looks up, counts and fills.
    pub(crate) fn active_collection_rows(&self) -> Vec<fades_library::TrackRow> {
        let members = self.collections.members.as_ref();
        self.rows
            .iter()
            .filter(|r| members.is_none_or(|m| m.contains(&r.id)))
            .cloned()
            .collect()
    }

    /// The active collections' tracks without an answer (every one of them
    /// with "Look up again").
    pub(super) fn look_up_pending(&mut self) {
        let again = self.retag.again;
        let ready = Self::catalogue().is_some_and(|c| c.ready());
        let lookups = self.with_lib_value(|lib| lib.lookups()).unwrap_or_default();
        let rows = ready.then(|| {
            self.with_lib_value(|lib| lib.catalogue_rows())
                .unwrap_or_default()
        });
        let todo = store::pending(
            &self.active_collection_rows(),
            &lookups,
            rows.as_ref(),
            again,
        );
        if todo.is_empty() {
            crate::toast::info(tr(
                "Every track with an artist and a title already has an answer from Discogs. Tick \"Look up again\" to ask anyway.",
            ));
            return;
        }
        self.start_lookup(todo, again);
        // Only a lookup asked for one track from its menu is reported.
        if let Some(job) = &mut self.retag.job {
            job.single = None;
        }
    }

    pub(super) fn start_lookup(&mut self, todo: Vec<(i64, Query)>, again: bool) {
        self.say_why_the_catalogue_waits();
        let token = self.retag.secrets.get(DISCOGS_TOKEN);
        let setup = Setup {
            exact: self.retag.settings.exact_dates,
            region: self.retag.settings.region(),
            catalogue: Self::catalogue().filter(|c| c.ready()),
            catalogue_again: again,
            user_agent: user_agent(),
            known: known_artists(self.rows.iter().map(|r| r.artist.as_str())),
            catalogue_rows: self
                .with_lib_value(|lib| lib.catalogue_rows())
                .unwrap_or_default(),
            transport: Arc::clone(&self.retag.transport),
            clock: Arc::clone(&self.retag.clock),
            token,
        };
        self.retag.rate = if DiscogsClient::per_minute_for(&setup.token) > 25 {
            tr("60 a minute (token)").to_owned()
        } else {
            tr("25 a minute — add a token in Preferences for 60").to_owned()
        };
        self.retag.status = format!(
            "{} {} {}, {}…",
            tr("Looking up"),
            todo.len(),
            tr("tracks"),
            self.retag.rate,
        );
        self.activity.push(Level::Info, self.retag.status.clone());
        self.note_waiting(&todo, again);
        self.retag.running = todo.iter().map(|(id, _)| *id).collect();
        self.retag.job = Some(Job::start(todo, setup, self.ctx.clone()));
    }

    /// The add-on's catalogue is there but not ready: says what it needs, as the lookup
    /// starts without it.
    fn say_why_the_catalogue_waits(&mut self) {
        let note = Self::catalogue()
            .filter(|c| !c.ready())
            .and_then(|c| c.not_ready_note());
        if let Some(note) = note {
            self.activity.push(Level::Info, note.clone());
            crate::toast::info(note);
        }
    }

    /// Notes the tracks `todo` in the library until they are answered, so an
    /// app closed in the middle goes on with them.
    fn note_waiting(&mut self, todo: &[(i64, Query)], again: bool) {
        let ids: Vec<i64> = todo.iter().map(|(id, _)| *id).collect();
        Self::report(self.with_lib(|lib| lib.lookups_wait(&ids, again)));
    }

    /// Once after the start: looks up again the tracks that waited when the
    /// app closed.
    fn resume_lookups(&mut self) {
        if self.lookups_resumed || self.ctx.is_none() {
            return;
        }
        self.lookups_resumed = true;
        let waiting = match self.with_lib_value(|lib| lib.lookups_waiting()) {
            Ok(waiting) => waiting,
            Err(e) => {
                log::warn!("lookup: what waited cannot be read: {e}");
                return;
            }
        };
        let again = waiting.iter().any(|&(_, again)| again);
        let todo: Vec<(i64, Query)> = waiting
            .iter()
            .filter_map(|&(id, _)| Some((id, store::query_of(&*self.row_or_library(id)?)?)))
            .collect();
        // A track that cannot be asked about any more (no artist or title) waits no more.
        let gone: Vec<i64> = waiting
            .iter()
            .map(|&(id, _)| id)
            .filter(|id| todo.iter().all(|(t, _)| t != id))
            .collect();
        Self::report(self.with_lib(|lib| lib.lookups_ended(&gone)));
        if !todo.is_empty() {
            self.start_lookup(todo, again);
        }
    }

    /// Stops the running lookup after its current track; the queue goes too,
    /// for good.
    pub(crate) fn stop_lookup(&mut self) {
        Self::report(self.with_lib(fades_library::Library::lookups_stopped));
        self.retag.queued.clear();
        if let Some(job) = &self.retag.job {
            job.stop();
        }
    }

    /// Keeps what the running lookup found since the last frame.
    pub fn collect_retag(&mut self) {
        if self.retag.job.is_none() {
            self.resume_lookups();
        }
        self.start_new_lookup();
        let Some(job) = &mut self.retag.job else {
            return;
        };
        let (events, running) = job.poll();
        let single = job.single;
        if let Some(ctx) = &self.ctx
            && running
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
        let mut finished = !running;
        for event in events {
            finished |= matches!(event, Event::Finished(_));
            self.keep(event);
        }
        if finished {
            self.retag.job = None;
            // The run is over: the tracks it left without an answer wait no more.
            let left = std::mem::take(&mut self.retag.running);
            Self::report(self.with_lib(|lib| lib.lookups_ended(&left)));
            self.retag.counts = None;
            if let Some(id) = single
                && let Ok(Some(stored)) = self.with_lib_value(|lib| lib.lookup_of(id))
            {
                let name = Self::catalogue_name();
                self.retag.report = Some(report(&self.track_label(id), &stored, &name));
            }
            self.fill_new();
            let next = std::mem::take(&mut self.retag.queued);
            if !next.is_empty() {
                self.start_lookup(next, true);
            }
        }
    }

    fn keep(&mut self, event: Event) {
        let result = match event {
            Event::Looked(stored) => {
                self.retag.counts = None;
                self.retag.running.retain(|&id| id != stored.track_id);
                self.with_lib(|lib| {
                    lib.save_lookup(&stored)?;
                    lib.lookups_ended(&[stored.track_id])
                })
            }
            Event::Catalogue { track_id, details } => self.with_lib(|lib| match details {
                Some(d) => lib.save_catalogue_search(track_id, &d),
                None => lib.note_catalogue_tried(track_id, Tried::NoMatch),
            }),
            Event::Settled(id) => self.with_lib(|lib| match lib.lookup_of(id)? {
                Some(s) if s.answer == Answer::Review => {
                    lib.save_lookup(&s.with_answer(Answer::Catalogue))
                }
                _ => Ok(()),
            }),
            Event::Progress { done, total, what } => {
                if !what.is_empty() {
                    self.retag.status = format!("{done} / {total}  {what}");
                }
                Ok(())
            }
            Event::Failed(message) => {
                self.activity.push(Level::Error, message.clone());
                crate::toast::error(message);
                Ok(())
            }
            Event::Finished(outcome) => {
                self.finished(&outcome);
                Ok(())
            }
        };
        Self::report(result);
    }

    fn finished(&mut self, outcome: &Outcome) {
        let name = Self::catalogue_name();
        self.retag.status = if outcome.catalogue_left > 0 {
            format!(
                "{} {name} {} {} {}",
                tr("Done."),
                tr("was asked about its share for this run;"),
                outcome.catalogue_left,
                tr(
                    "more track(s) wait. Press Look up again later (tomorrow is safest) to ask about them."
                ),
            )
        } else {
            String::new()
        };
        let line = summary(
            &outcome.answers,
            outcome.answers.get(&Answer::Review).copied().unwrap_or(0),
            &name,
        );
        self.activity
            .push(Level::Info, format!("{} {line}", tr("Discogs lookup:")));
    }

    /// The stored answers counted: their summary, how many tracks wait for
    /// a review and how many Discogs has not answered yet.
    pub(super) fn retag_counts(&mut self) -> Counts {
        if let Some(cached) = &self.retag.counts {
            return cached.clone();
        }
        let lookups = self.with_lib_value(|lib| lib.lookups()).unwrap_or_default();
        let rows = self
            .with_lib_value(|lib| lib.catalogue_rows())
            .unwrap_or_default();
        let review = store::review_ids(&lookups, &rows).len();
        let counted = Counts {
            line: summary(&store::counts(&lookups), review, &Self::catalogue_name()),
            review,
            unanswered: store::pending(
                &self.active_collection_rows(),
                &lookups,
                None::<&HashMap<i64, store::CatalogueRow>>,
                false,
            )
            .len(),
        };
        self.retag.counts = Some(counted.clone());
        counted
    }

    /// The menu's choice, the review's requests and a single track's report.
    pub(super) fn retag_windows(&mut self, ctx: &egui::Context) {
        if let Some(menu) = ctx.data_mut(|d| {
            let menu = d.get_temp::<Menu>(menu_choice());
            d.remove::<Menu>(menu_choice());
            menu
        }) {
            self.retag_from_menu(menu);
        }
        self.review_requests();
        self.report_window(ctx);
    }

    fn report_window(&mut self, ctx: &egui::Context) {
        let Some(report) = self.retag.report.clone() else {
            return;
        };
        let popup = Popup::new("retag-report", &report.title);
        let popup = if report.review {
            popup.cancel("Cancel").primary("Review")
        } else {
            popup.primary("Close")
        };
        let Some(answer) = popup.show(ctx, |ui| popup::lead(ui, &report.body)).answer else {
            return;
        };
        self.retag.report = None;
        if report.review && answer == PopupAnswer::Primary {
            self.open_review();
        }
    }

    pub(super) fn retag_changed(&mut self) {
        self.retag.counts = None;
    }
}

#[cfg(test)]
impl Browser {
    /// Lookups through `transport`, with the keys of `folder`.
    pub(crate) fn retag_offline(
        &mut self,
        transport: Arc<dyn Transport>,
        folder: std::path::PathBuf,
    ) {
        self.retag.transport = transport;
        self.retag.secrets = Secrets::in_folder(folder);
    }

    pub(crate) fn retag_running(&self) -> bool {
        self.retag.job.is_some()
    }

    pub(crate) fn retag_report(&self) -> Option<&str> {
        self.retag.report.as_ref().map(|r| r.title.as_str())
    }

    pub(crate) fn tagging_page_shown(&self) -> bool {
        self.retag.page
    }

    /// The tracks the review lists, in its order.
    pub(crate) fn retag_review_tracks(&self) -> Option<Vec<i64>> {
        self.retag
            .review
            .as_ref()
            .map(|r| r.items.iter().map(|i| i.track_id).collect())
    }

    /// How many tracks the fill shown on the page would change.
    pub(crate) fn retag_fill_shown(&self) -> Option<usize> {
        self.retag.fill.as_ref().map(Vec::len)
    }

    pub(crate) fn set_text_for_tests(
        &mut self,
        id: i64,
        field: fades_library::TextField,
        value: &str,
    ) {
        let saved = self.with_lib(|lib| lib.set_text(id, field, value));
        Self::report(saved);
        self.refresh_track(id);
    }

    /// As a fresh start: the lookup gone, and what waited not asked again yet.
    #[cfg(test)]
    pub(crate) fn restart_lookups_for_tests(&mut self) {
        self.retag.job = None;
        self.retag.running.clear();
        self.retag.queued.clear();
        self.lookups_resumed = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_summary_names_only_what_there_is() {
        let counts: HashMap<Answer, usize> = [(Answer::Matched, 3), (Answer::Error, 1)].into();
        assert_eq!(
            summary(&counts, 2, "Elsewhere"),
            "3 matched · 2 to review · 1 failed (retried next time)"
        );
        assert_eq!(
            summary(&HashMap::new(), 0, "Elsewhere"),
            "No track looked up yet."
        );
        let found: HashMap<Answer, usize> = [(Answer::Catalogue, 2)].into();
        assert_eq!(summary(&found, 0, "Elsewhere"), "2 found on Elsewhere");
    }

    #[test]
    fn a_track_waits_once_for_its_lookup() {
        let q = |t: &str| Query::new("A", t);
        let queued = vec![(3, q("c"))];
        let next = enqueue(
            &queued,
            &[1, 2],
            vec![(2, q("b")), (3, q("c")), (4, q("d"))],
        );
        let ids: Vec<i64> = next.iter().map(|(id, _)| *id).collect();
        assert_eq!(ids, [3, 4], "2 runs already, 3 is queued already");
        assert_eq!(queued.len(), 1, "the queue given is left as it was");
        assert_eq!(waiting(&[1, 2], &next), [1, 2, 3, 4], "the run first");
        assert_eq!(waiting(&[], &[]), Vec::<i64>::new());
    }

    #[test]
    fn a_doubtful_answer_offers_the_review() {
        let stored = Stored {
            track_id: 1,
            answer: Answer::Review,
            confidence: None,
            found: None,
            candidates: Vec::new(),
            error: String::new(),
            looked_up_at: 0.0,
        };
        let r = report("A - B", &stored, "Elsewhere");
        assert!(r.review && r.body.starts_with("A - B"));
        let found = report(
            "A - B",
            &stored.clone().with_answer(Answer::Catalogue),
            "Elsewhere",
        );
        assert_eq!(found.title, "Found on Elsewhere");
        let failed = report(
            "A - B",
            &stored.clone().with_answer(Answer::Error),
            "Elsewhere",
        );
        assert_eq!(failed.title, "Discogs lookup failed");
    }
}

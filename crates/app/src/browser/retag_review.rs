//! The review, on the Tagging page: tracks with no sure match, surest first.
//! The user picks the release the track is on (its tracklist shows where the
//! track would be), takes the add-on's catalogue's guess, or says it is none of
//! them.

use crate::toolkit::Space;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::sync::Arc;

use eframe::egui::{self, ScrollArea};
use fades_library::retag::catalogue::TrackDetails;
use fades_library::retag::client::DiscogsClient;
use fades_library::retag::discogs::{Candidate, tracklist};
use fades_library::retag::limiter::Limiter;
use fades_library::retag::lookup::Catalog;
use fades_library::retag::lookup::{Lookup, accept};
use fades_library::retag::release::{Query, ReleaseMatch, score_release};
use fades_library::retag::store::{self, Answer, Stored};
use serde_json::Value;

use super::Browser;
use crate::i18n::tr;
use crate::retag::http::user_agent;
use crate::retag::jobs::Fetch;
use crate::retag::secrets::DISCOGS_TOKEN;
use crate::toolkit::{self, page, popup};
use crate::widgets;

/// The width of the list of tracks to review, beside its releases.
const LIST_WIDTH: f32 = 300.0;

/// One track waiting for the user's word.
#[derive(Debug, Clone)]
pub(crate) struct Item {
    pub track_id: i64,
    pub name: String,
    query: Option<Query>,
    confidence: Option<f64>,
    candidates: Vec<Candidate>,
    guess: Option<TrackDetails>,
    /// The database left it for review (not only a guess).
    in_review: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Choice {
    Release(usize),
    Guess,
}

type Answered<T> = Fetch<Result<T, String>>;

pub(crate) struct Review {
    pub items: Vec<Item>,
    current: usize,
    chosen: Option<Choice>,
    /// The track the user picked on the chosen release's tracklist; none, the
    /// best match.
    picked: Option<String>,
    releases: HashMap<i64, Result<Value, String>>,
    fetching: Option<(i64, Answered<Value>)>,
    accepting: Option<(i64, Answered<Lookup>)>,
}

impl std::fmt::Debug for Review {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Review")
            .field("items", &self.items.len())
            .finish_non_exhaustive()
    }
}

impl Review {
    fn item(&self) -> Option<&Item> {
        self.items.get(self.current)
    }

    fn candidate(&self) -> Option<&Candidate> {
        match self.chosen? {
            Choice::Release(i) => self.item()?.candidates.get(i),
            Choice::Guess => None,
        }
    }

    /// The current track is decided: the next one comes up.
    fn done_with_current(&mut self) {
        if self.current < self.items.len() {
            self.items.remove(self.current);
        }
        self.current = self.current.min(self.items.len().saturating_sub(1));
        self.choose(self.first_choice());
    }

    /// A release (or the guess) chosen: its best match until a track is picked.
    fn choose(&mut self, choice: Option<Choice>) {
        self.chosen = choice;
        self.picked = None;
    }

    fn first_choice(&self) -> Option<Choice> {
        let item = self.item()?;
        if item.candidates.is_empty() {
            item.guess.as_ref().map(|_| Choice::Guess)
        } else {
            Some(Choice::Release(0))
        }
    }
}

/// The tracks to review, surest first: the database's doubtful matches, and the
/// tracks the catalogue found but was not sure of (unless the database matched them).
pub(crate) fn items(
    lookups: &HashMap<i64, Stored>,
    guesses: &HashMap<i64, TrackDetails>,
    name: impl Fn(i64) -> Option<(String, Option<Query>)>,
) -> Vec<Item> {
    let mut items: Vec<Item> = lookups
        .values()
        .filter(|s| s.answer == Answer::Review)
        .map(|s| (s.track_id, Some(s)))
        .chain(
            guesses
                .keys()
                .filter(|id| {
                    lookups
                        .get(id)
                        .is_none_or(|s| !matches!(s.answer, Answer::Review | Answer::Matched))
                })
                .map(|id| (*id, None)),
        )
        .filter_map(|(id, stored)| {
            let (name, query) = name(id)?;
            Some(Item {
                track_id: id,
                name,
                query,
                confidence: stored.and_then(|s| s.confidence),
                candidates: stored.map_or_default(|s| s.candidates.clone()),
                guess: guesses.get(&id).cloned(),
                in_review: stored.is_some(),
            })
        })
        .collect();
    items.sort_by(|a, b| {
        b.confidence
            .unwrap_or(0.0)
            .total_cmp(&a.confidence.unwrap_or(0.0))
            .then_with(|| a.name.cmp(&b.name))
    });
    items
}

fn candidate_line(c: &Candidate) -> String {
    let year = c.year.map_or_else(String::new, |y| y.to_string());
    [
        c.title.as_str(),
        &year,
        &c.label,
        &c.catno,
        &c.format,
        &c.country,
    ]
    .into_iter()
    .filter(|p| !p.is_empty())
    .collect::<Vec<_>>()
    .join(" · ")
}

fn guess_line(g: &TrackDetails, catalogue: &str) -> String {
    format!(
        "{catalogue}: {} — {} ({}, {})",
        g.artist, g.title, g.album, g.release_date
    )
}

impl Browser {
    fn discogs_client(&self) -> DiscogsClient {
        let token = self.retag.secrets.get(DISCOGS_TOKEN);
        let limiter = Limiter::new(
            DiscogsClient::per_minute_for(&token),
            Arc::clone(&self.retag.clock),
        );
        DiscogsClient::new(
            &token,
            &user_agent(),
            Arc::clone(&self.retag.transport),
            Arc::new(limiter),
            Arc::default(),
        )
    }

    /// Shows the review on the Tagging page; says so when nothing waits.
    pub(super) fn open_review(&mut self) {
        if !self.load_review() {
            crate::toast::info(tr("Nothing is waiting for a review."));
            return;
        }
        self.retag.tab = super::retag_page::TaggingTab::Review;
        self.open_tagging_page();
    }

    /// Lists the tracks to review; `false` when there is none.
    pub(super) fn load_review(&mut self) -> bool {
        let lookups = self.with_lib_value(|lib| lib.lookups()).unwrap_or_default();
        let rows = self
            .with_lib_value(|lib| lib.catalogue_rows())
            .unwrap_or_default();
        let guesses: HashMap<i64, TrackDetails> = rows
            .iter()
            .filter_map(|(id, r)| r.guess().map(|g| (*id, g.clone())))
            .collect();
        let found = items(&lookups, &guesses, |id| {
            let row = self.row_or_library(id)?;
            Some((self.track_label(id), store::query_of(&row)))
        });
        if found.is_empty() {
            return false;
        }
        let mut review = Review {
            items: found,
            current: 0,
            chosen: None,
            picked: None,
            releases: HashMap::new(),
            fetching: None,
            accepting: None,
        };
        review.chosen = review.first_choice();
        self.retag.review = Some(review);
        true
    }

    /// The review's requests answered since the last frame, and the
    /// tracklist of the release chosen; every frame, so a release picked
    /// is kept even when the page is left.
    pub(super) fn review_requests(&mut self) {
        if self.retag.review.is_some() {
            self.review_accepted();
            self.review_fetches();
        }
    }

    /// Fetches the chosen release for the tracklist, one at a time. The
    /// client (its key read from disk) is made only to start a fetch, not
    /// every frame.
    fn review_fetches(&mut self) {
        let Some(review) = &mut self.retag.review else {
            return;
        };
        if let Some((id, fetch)) = &review.fetching {
            match fetch.poll() {
                Ok(None) => return,
                Ok(Some(answer)) => {
                    review.releases.insert(*id, answer);
                }
                Err(()) => {
                    review
                        .releases
                        .insert(*id, Err(tr("the request died").to_owned()));
                }
            }
            review.fetching = None;
        }
        let Some(id) = review
            .candidate()
            .map(|c| c.release_id)
            .filter(|id| !review.releases.contains_key(id))
        else {
            return;
        };
        let mut client = self.discogs_client();
        let ctx = self.ctx.clone();
        let fetch = Fetch::start(ctx, move || client.release(id).map_err(|e| e.to_string()));
        if let Some(review) = &mut self.retag.review {
            review.fetching = Some((id, fetch));
        }
    }

    /// Keeps the release the user picked once it has been fetched.
    fn review_accepted(&mut self) {
        let Some(review) = &mut self.retag.review else {
            return;
        };
        let Some((id, fetch)) = &review.accepting else {
            return;
        };
        let id = *id;
        let answer = match fetch.poll() {
            Ok(None) => return,
            Ok(Some(answer)) => answer,
            Err(()) => Err(tr("the request died").to_owned()),
        };
        review.accepting = None;
        match answer {
            Ok(lookup) => {
                if review.item().is_some_and(|i| i.track_id == id) {
                    review.done_with_current();
                }
                let stored = Stored::from_lookup(id, &lookup, store::now());
                let saved = self.with_lib(|lib| lib.save_lookup(&stored));
                Self::report(saved);
                self.retag_changed();
            }
            Err(e) => crate::toast::error(format!("{} {e}", tr("Could not fetch that release:"))),
        }
    }

    fn use_choice(&mut self) {
        let client = self.discogs_client();
        let ctx = self.ctx.clone();
        let Some(review) = &mut self.retag.review else {
            return;
        };
        let (Some(item), Some(choice)) = (review.item().cloned(), review.chosen) else {
            return;
        };
        match choice {
            Choice::Guess => {
                let id = item.track_id;
                let skip = item.in_review && !item.candidates.is_empty();
                review.done_with_current();
                let saved = self.with_lib(|lib| {
                    lib.accept_catalogue_guess(id)?;
                    if skip {
                        lib.skip_lookup(id)?;
                    }
                    Ok(())
                });
                Self::report(saved);
                self.retag_changed();
            }
            Choice::Release(i) => {
                let (Some(query), Some(chosen)) = (item.query, item.candidates.get(i).cloned())
                else {
                    crate::toast::error(tr("This track is no longer in the library."));
                    return;
                };
                let mut client = client;
                let picked = review.picked.clone();
                let fetch = Fetch::start(ctx, move || {
                    accept(&mut client, &query, &chosen, picked.as_deref())
                        .map_err(|e| e.to_string())
                });
                review.accepting = Some((item.track_id, fetch));
            }
        }
    }

    fn none_of_these(&mut self) {
        let Some(review) = &mut self.retag.review else {
            return;
        };
        let Some(item) = review.item().cloned() else {
            return;
        };
        review.done_with_current();
        let saved = self.with_lib(|lib| {
            if item.guess.is_some() {
                lib.reject_catalogue_guess(item.track_id)?;
            }
            if !item.candidates.is_empty() {
                lib.skip_lookup(item.track_id)?;
            }
            Ok(())
        });
        Self::report(saved);
        self.retag_changed();
    }

    /// The review on the Tagging page: the buttons that decide the track
    /// chosen, then the tracks, its releases and the tracklist.
    pub(super) fn review_section(&mut self, ui: &mut egui::Ui) {
        let (mut use_it, mut none) = (false, false);
        let Some(review) = &mut self.retag.review else {
            return;
        };
        let catalogue = super::retag::catalogue_name(crate::addon::track_catalogue().as_deref());
        let busy = review.accepting.is_some();
        page::toolbar(
            ui,
            |ui| {
                crate::toolkit::text::caption(
                    ui,
                    &format!("{} {}", review.items.len(), tr("tracks to review")),
                );
                ui.add_space(Space::L);
                none = ui
                    .add_enabled(
                        !busy && review.item().is_some(),
                        toolkit::Button::new("None of These"),
                    )
                    .clicked();
                let text = match (busy, review.chosen) {
                    (true, _) => tr("Fetching…").to_owned(),
                    (false, Some(Choice::Guess)) => {
                        format!("{} {catalogue}{}", tr("Use"), tr("'s Track"))
                    }
                    _ => tr("Use This Release").to_owned(),
                };
                use_it = ui
                    .add_enabled(
                        !busy && review.chosen.is_some(),
                        toolkit::Button::new(&text).role(toolkit::Role::Primary),
                    )
                    .clicked();
            },
            |_| {},
        );
        review_contents(ui, review, &catalogue);
        if use_it {
            self.use_choice();
        }
        if none {
            self.none_of_these();
        }
    }
}

fn review_contents(ui: &mut egui::Ui, review: &mut Review, catalogue: &str) {
    let guesses = review.items.iter().any(|i| i.guess.is_some());
    let mut note = tr("These tracks have no sure match. Pick the release the track is on, or say it is none of them. The tracklist below shows where the track would be on the selected release.").to_owned();
    if guesses {
        note.push(' ');
        let _ = write!(
            note,
            "{} {catalogue} {}",
            tr("Where"),
            tr(
                "found a track but was not sure of it, its guess is listed too: use it only if it is the same recording."
            ),
        );
    }
    popup::hint(ui, &note);
    ui.add_space(Space::S);
    if review.items.is_empty() {
        ui.label(tr("All reviewed."));
        return;
    }
    let height = (ui.available_height() - 8.0).max(120.0);
    ui.horizontal_top(|ui| {
        ui.vertical(|ui| {
            ui.set_width(LIST_WIDTH);
            ScrollArea::vertical()
                .id_salt("review-tracks")
                .max_height(height)
                .show(ui, |ui| {
                    for i in 0..review.items.len() {
                        let item = &review.items[i];
                        let sure = item
                            .confidence
                            .map_or_else(String::new, |c| format!("  {:.0}%", c * 100.0));
                        if ui
                            .selectable_label(i == review.current, format!("{}{sure}", item.name))
                            .clicked()
                        {
                            review.current = i;
                            review.choose(review.first_choice());
                        }
                    }
                });
        });
        widgets::divider(ui, height);
        ui.vertical(|ui| {
            ScrollArea::vertical()
                .id_salt("review-candidates")
                .max_height(height)
                .show(ui, |ui| {
                    candidates(ui, review, catalogue);
                    ui.add_space(Space::L);
                    details(ui, review);
                });
        });
    });
}

fn candidates(ui: &mut egui::Ui, review: &mut Review, catalogue: &str) {
    let Some(item) = review.item().cloned() else {
        return;
    };
    for (i, c) in item.candidates.iter().enumerate() {
        let line = format!("{:.0}%  {}", c.score * 100.0, candidate_line(c));
        if ui
            .selectable_label(review.chosen == Some(Choice::Release(i)), line)
            .clicked()
        {
            review.choose(Some(Choice::Release(i)));
        }
    }
    if let Some(guess) = &item.guess
        && ui
            .selectable_label(
                review.chosen == Some(Choice::Guess),
                guess_line(guess, catalogue),
            )
            .clicked()
    {
        review.choose(Some(Choice::Guess));
    }
}

fn details(ui: &mut egui::Ui, review: &mut Review) {
    let (Some(item), Some(c)) = (review.item(), review.candidate()) else {
        return;
    };
    ui.hyperlink_to(
        tr("Data provided by Discogs."),
        format!("https://www.discogs.com/release/{}", c.release_id),
    )
    .on_hover_text(tr("Opens this release on discogs.com"));
    match review.releases.get(&c.release_id) {
        None => {
            popup::hint(ui, "Fetching the tracklist…");
        }
        Some(Err(e)) => {
            ui.label(format!("{} {e}", tr("Could not fetch the tracklist:")));
        }
        Some(Ok(release)) => {
            let found = item
                .query
                .as_ref()
                .map_or_default(|q| score_release(q, release));
            if let Some(at) = tracklist_rows(ui, &found, release, review.picked.as_deref()) {
                review.picked = Some(at);
            }
        }
    }
}

/// The release's tracklist, the track the match is marked; a click on a row
/// says that is the track (its position is returned). `picked`: the track
/// picked before, marked instead of the best match.
fn tracklist_rows(
    ui: &mut egui::Ui,
    found: &ReleaseMatch,
    release: &Value,
    picked: Option<&str>,
) -> Option<String> {
    let mut clicked = None;
    egui::Grid::new("review-tracklist")
        .striped(true)
        .show(ui, |ui| {
            for row in tracklist(found, release) {
                let marked = picked.map_or(row.is_match, |at| at == row.position);
                ui.label(if marked { "▶" } else { "" });
                ui.label(&row.position);
                let title = if row.artists.is_empty() {
                    row.title.clone()
                } else {
                    format!("{} — {}", row.artists, row.title)
                };
                let hit = ui
                    .label(title)
                    .interact(egui::Sense::click())
                    .on_hover_text(tr("Click if this is the track"));
                ui.label(&row.duration);
                ui.end_row();
                if hit.clicked() {
                    clicked = Some(row.position.clone());
                }
            }
        });
    clicked
}

#[cfg(test)]
impl Browser {
    /// The review's "None of These" on the track it shows.
    pub(crate) fn review_none_of_these(&mut self) {
        self.none_of_these();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stored(id: i64, answer: Answer, confidence: f64) -> Stored {
        Stored {
            track_id: id,
            answer,
            confidence: Some(confidence),
            found: None,
            candidates: vec![Candidate::default()],
            error: String::new(),
            looked_up_at: 0.0,
        }
    }

    #[test]
    fn the_surest_come_first_and_guesses_of_matched_tracks_stay_out() {
        let lookups: HashMap<i64, Stored> = [
            (1, stored(1, Answer::Review, 0.4)),
            (2, stored(2, Answer::Review, 0.7)),
            (3, stored(3, Answer::Matched, 0.9)),
        ]
        .into();
        let guess = TrackDetails::default();
        let guesses: HashMap<i64, TrackDetails> = [(3, guess.clone()), (4, guess)].into();
        let listed = items(&lookups, &guesses, |id| Some((format!("t{id}"), None)));
        let ids: Vec<i64> = listed.iter().map(|i| i.track_id).collect();
        assert_eq!(ids, [2, 1, 4]);
        assert!(!listed[2].in_review && listed[2].guess.is_some());
    }

    #[test]
    fn a_decided_track_makes_way_for_the_next() {
        let lookups: HashMap<i64, Stored> = [
            (1, stored(1, Answer::Review, 0.4)),
            (2, stored(2, Answer::Review, 0.7)),
        ]
        .into();
        let mut review = Review {
            items: items(&lookups, &HashMap::new(), |id| {
                Some((format!("t{id}"), None))
            }),
            current: 1,
            chosen: None,
            picked: None,
            releases: HashMap::new(),
            fetching: None,
            accepting: None,
        };
        review.done_with_current();
        assert_eq!((review.items.len(), review.current), (1, 0));
        assert_eq!(review.chosen, Some(Choice::Release(0)));
        review.done_with_current();
        assert!(review.items.is_empty() && review.chosen.is_none());
    }
}

//! Preferences ▸ Library ▸ Tagging: the Discogs token (kept encrypted beside the
//! settings, never in the settings file), and which found value fills which field.
//! An add-on's own settings (its catalogue's keys among them) are on its own page.

use crate::toolkit::text;
use crate::toolkit::{Space, Width};
use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, Ui};
use fades_library::retag::client::DiscogsClient;
use fades_library::retag::fields::{Field, sources_for};
use fades_library::retag::limiter::{Limiter, SystemClock};
use fades_library::retag::regions::Region;
use fades_library::retag::sources::GenreOrder;

use super::Settings;
use super::search;
use crate::i18n::tr;
use crate::retag::http::{Http, user_agent};
use crate::retag::secrets::{DISCOGS_TOKEN, Secrets};
use crate::retag::settings::{field_name, genre_order_name, region_name, source_name};
use crate::select::select;

const TOKEN_PAGE: &str = "https://www.discogs.com/settings/developers";

type Status = Arc<Mutex<String>>;

/// The key fields as typed, and what saving or testing them said.
#[derive(Clone, Default)]
struct Form {
    loaded: bool,
    token: String,
    token_status: Status,
}

fn say(status: &Status, text: impl Into<String>) {
    *status.lock().unwrap_or_else(PoisonError::into_inner) = text.into();
}

fn read(status: &Status) -> String {
    status
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone()
}

/// Runs `work` on its own thread; what it says lands in `status`.
fn in_background(ui: &Ui, status: &Status, work: impl FnOnce() -> String + Send + 'static) {
    let (status, ctx) = (Arc::clone(status), ui.ctx().clone());
    say(&status, tr("Asking…"));
    let spawned = std::thread::Builder::new()
        .name("retag-test".into())
        .spawn(move || {
            say(&status, work());
            ctx.request_repaint();
        });
    if let Err(e) = spawned {
        log::warn!("cannot start the test: {e}");
    }
}

/// The sections drawn here: Tagging (the others have nothing to draw).
pub(super) fn page(ui: &mut Ui, s: &mut Settings, section: super::Section) {
    if section == super::Section::Tagging {
        tagging(ui, s);
    }
}

fn tagging(ui: &mut Ui, s: &mut Settings) {
    let id = egui::Id::unique("prefs-retag-form");
    let mut form: Form = ui.data_mut(|d| d.get_temp(id)).unwrap_or_default();
    let secrets = Secrets::beside_settings();
    if !form.loaded {
        form.token = secrets.get(DISCOGS_TOKEN);
        form.loaded = true;
    }
    discogs_account(ui, &mut form, &secrets);
    ui.add_space(Space::XL);
    let catalogue = crate::addon::track_catalogue().map(|c| c.name());
    filling(ui, s, catalogue.as_deref());
    ui.data_mut(|d| d.insert_temp(id, form));
}

fn save_token(form: &Form, secrets: &Secrets) -> bool {
    let token = form.token.trim();
    if token == secrets.get(DISCOGS_TOKEN) {
        return true;
    }
    match secrets.set(DISCOGS_TOKEN, token) {
        Ok(()) => {
            say(
                &form.token_status,
                tr(if token.is_empty() {
                    "Token removed."
                } else {
                    "Saved."
                }),
            );
            true
        }
        Err(e) => {
            say(&form.token_status, format!("{} {e}", tr("Not saved:")));
            false
        }
    }
}

fn discogs_account(ui: &mut Ui, form: &mut Form, secrets: &Secrets) {
    search::heading(ui, "Discogs account");
    text::note(
        ui,
        tr(
            "Looking tracks up works without a token at 25 requests a minute (about 6 seconds a track). A personal access token raises that to 60. Create one, free, on Discogs ▸ Settings ▸ Developers. It is kept encrypted, not in the settings file.",
        ),
    );
    ui.hyperlink_to(tr("Discogs ▸ Settings ▸ Developers"), TOKEN_PAGE);
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(&mut form.token)
                .password(true)
                .hint_text(tr("Personal access token"))
                .desired_width(Width::LONG),
        );
        if field.lost_focus() {
            save_token(form, secrets);
        }
        let test = ui
            .button(tr("Test"))
            .on_hover_text(tr("Ask Discogs whose token this is."));
        if test.clicked() && save_token(form, secrets) {
            let token = form.token.trim().to_owned();
            if token.is_empty() {
                say(
                    &form.token_status,
                    tr("No token: lookups run at 25 a minute."),
                );
            } else {
                in_background(ui, &form.token_status, move || check_token(&token));
            }
        }
    });
    text::note(ui, read(&form.token_status));
}

fn check_token(token: &str) -> String {
    let clock = Arc::new(SystemClock::default());
    let limiter = Arc::new(Limiter::new(DiscogsClient::per_minute_for(token), clock));
    let mut client = DiscogsClient::new(
        token,
        &user_agent(),
        Arc::new(Http::default()),
        limiter,
        Arc::default(),
    );
    match client.check() {
        Ok(user) => format!(
            "{} {user}, {}",
            tr("Works — signed in as"),
            tr("60 lookups a minute.")
        ),
        Err(e) => format!("{} {e}", tr("Discogs said no:")),
    }
}

fn filling(ui: &mut Ui, s: &mut Settings, catalogue: Option<&str>) {
    search::heading(ui, "Filling the library");
    text::note(
        ui,
        tr(
            "Which value goes into which field when you fill your tracks (browser ▸ Tagging ▸ Fill Tags). Only empty fields are ever filled; nothing you typed is overwritten.",
        ),
    );
    let mapping = s.retag.mapping();
    egui::Grid::new("retag-mapping")
        .num_columns(2)
        .spacing(Space::FORM)
        .show(ui, |ui| {
            for field in Field::ALL {
                search::title(ui, field_name(field));
                let mut current = mapping.get(field);
                let shown = current.map_or_else(|| tr("— leave alone —"), |c| tr(source_name(c)));
                let options = std::iter::once((None, tr("— leave alone —")))
                    .chain(sources_for(field).map(|src| (Some(src), tr(source_name(src)))));
                if select(("retag-map", field.key()), shown)
                    .options(ui, &mut current, options)
                    .changed()
                {
                    s.retag.set_source(field, current);
                }
                ui.end_row();
            }
        });
    search::check(ui, &mut s.retag.replace_placeholder_dates, "Treat a January 1st release date (2024/1/1) as missing")
        .on_hover_text(tr("Most taggers write a year they know as YYYY/1/1. With this on, such a date is replaced by the real one when Discogs has it."));
    search::check(ui, &mut s.retag.exact_dates, "Fetch exact release dates (one more request per track)")
        .on_hover_text(tr("Most tracks are decided by the search alone, which gives the release year but not the day: the date filled is then YYYY/1/1. With this on, every release is fetched for its exact date and the track is checked on its tracklist: about twice as many requests, so lookups take twice as long."));
    if let Some(name) = catalogue {
        genre_order(ui, s, name);
    }
    ui.horizontal(|ui| {
        search::title(ui, "When a record has several releases, prefer:");
        let mut region = s.retag.region();
        let response = select("retag-region", tr(region_name(region)))
            .options(ui, &mut region, Region::ALL.map(|r| (r, tr(region_name(r)))))
            .on_hover_text(tr("Among releases that match equally well: digital first, then CD, then vinyl, and within a format, this region's release, then a worldwide one. It decides the label and catalog number you get."));
        if response.changed() {
            region.key().clone_into(&mut s.retag.region);
        }
    });
}

/// Where genre and style come from, and what the add-on's catalogue `name`
/// fills: shown only when an add-on brings one.
fn genre_order(ui: &mut Ui, s: &mut Settings, name: &str) {
    ui.horizontal(|ui| {
        search::title(ui, "Genre and style from:");
        let mut order = s.retag.genre_order();
        if select("retag-genres", genre_order_name(order, name))
            .options(
                ui,
                &mut order,
                GenreOrder::ALL.map(|o| (o, genre_order_name(o, name))),
            )
            .changed()
        {
            order.key().clone_into(&mut s.retag.genre_sources);
        }
    });
    text::note(
        ui,
        format!(
            "{} {name} {}",
            tr(
                "Every other field takes its value from whichever source has one: Discogs first, then"
            ),
            tr("(its release date, and its label only when Discogs has none)."),
        ),
    );
}

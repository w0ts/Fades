//! Preferences ▸ Library ▸ Tagging: the Discogs token and the Spotify key (kept
//! encrypted beside the settings, never in the settings file), and which found
//! value fills which field.

use std::sync::{Arc, Mutex, PoisonError};

use eframe::egui::{self, RichText, Ui};
use fades_library::retag::client::DiscogsClient;
use fades_library::retag::fields::{Field, sources_for};
use fades_library::retag::limiter::{Limiter, SystemClock};
use fades_library::retag::regions::Region;
use fades_library::retag::sources::GenreOrder;
use fades_library::retag::spotify_client::api_token;

use super::Settings;
use super::search;
use crate::i18n::tr;
use crate::retag::http::{Http, user_agent};
use crate::retag::secrets::{DISCOGS_TOKEN, SPOTIFY_SECRET, Secrets};
use crate::retag::settings::{field_name, genre_order_name, region_name, source_name};
use crate::select::select;

const TOKEN_PAGE: &str = "https://www.discogs.com/settings/developers";
const DASHBOARD: &str = "https://developer.spotify.com/dashboard";

type Status = Arc<Mutex<String>>;

/// The key fields as typed, and what saving or testing them said.
#[derive(Clone, Default)]
struct Form {
    loaded: bool,
    token: String,
    spotify_id: String,
    spotify_secret: String,
    token_status: Status,
    spotify_status: Status,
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
        form.spotify_id = secrets.spotify_client_id();
        form.spotify_secret = secrets.get(SPOTIFY_SECRET);
        form.loaded = true;
    }
    discogs_account(ui, &mut form, &secrets);
    ui.add_space(12.0);
    filling(ui, s);
    ui.add_space(12.0);
    spotify(ui, &mut form, &secrets);
    ui.data_mut(|d| d.insert_temp(id, form));
    crate::addon::settings_rows(ui);
}

fn note(ui: &mut Ui, text: &str) {
    ui.label(RichText::new(tr(text)).weak());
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
    note(
        ui,
        "Looking tracks up works without a token at 25 requests a minute (about 6 seconds a track). A personal access token raises that to 60. Create one, free, on Discogs ▸ Settings ▸ Developers. It is kept encrypted, not in the settings file.",
    );
    ui.hyperlink_to(tr("Discogs ▸ Settings ▸ Developers"), TOKEN_PAGE);
    ui.horizontal(|ui| {
        let field = ui.add(
            egui::TextEdit::singleline(&mut form.token)
                .password(true)
                .hint_text(tr("Personal access token"))
                .desired_width(320.0),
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
    ui.label(RichText::new(read(&form.token_status)).weak());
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

fn filling(ui: &mut Ui, s: &mut Settings) {
    search::heading(ui, "Filling the library");
    note(
        ui,
        "Which value goes into which field when you fill your tracks (browser ▸ Tagging ▸ Fill Tags). Only empty fields are ever filled; nothing you typed is overwritten.",
    );
    let mapping = s.retag.mapping();
    egui::Grid::new("retag-mapping")
        .num_columns(2)
        .spacing([12.0, 6.0])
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
    ui.horizontal(|ui| {
        search::title(ui, "Genre and style from:");
        let mut order = s.retag.genre_order();
        if select("retag-genres", tr(genre_order_name(order)))
            .options(
                ui,
                &mut order,
                GenreOrder::ALL.map(|o| (o, tr(genre_order_name(o)))),
            )
            .changed()
        {
            order.key().clone_into(&mut s.retag.genre_sources);
        }
    });
    note(
        ui,
        "Every other field takes its value from whichever source has one: Discogs first, then Spotify (its release date, and its label, read from the album's ℗ line, so only when Discogs has none). Spotify gives no genres to an app like this one today: a Spotify genre source falls through to Discogs, and Spotify only fills nothing.",
    );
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

fn save_spotify(form: &Form, secrets: &Secrets) {
    if let Err(e) = secrets.set_spotify_client_id(&form.spotify_id) {
        say(
            &form.spotify_status,
            format!("{} {e}", tr("Client ID not saved:")),
        );
    }
    let secret = form.spotify_secret.trim();
    if secret != secrets.get(SPOTIFY_SECRET)
        && let Err(e) = secrets.set(SPOTIFY_SECRET, secret)
    {
        say(
            &form.spotify_status,
            format!("{} {e}", tr("Secret not saved:")),
        );
    }
}

fn spotify(ui: &mut Ui, form: &mut Form, secrets: &Secrets) {
    search::heading(ui, "Spotify");
    note(
        ui,
        "Optional. With a Spotify developer app's Client ID and secret, lookups also ask Spotify about the tracks Discogs could not settle (album, release date, track number, ISRC, label). Make one at developer.spotify.com ▸ Dashboard ▸ Create app, with \"Web API\" ticked. The secret is kept encrypted, not in the settings file.",
    );
    ui.hyperlink_to(tr("developer.spotify.com ▸ Dashboard"), DASHBOARD);
    let mut leave = false;
    egui::Grid::new("retag-spotify")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            search::title(ui, "Client ID");
            leave |= ui
                .add(
                    egui::TextEdit::singleline(&mut form.spotify_id)
                        .hint_text(tr("Client ID"))
                        .desired_width(320.0),
                )
                .lost_focus();
            ui.end_row();
            search::title(ui, "Client secret");
            leave |= ui
                .add(
                    egui::TextEdit::singleline(&mut form.spotify_secret)
                        .password(true)
                        .hint_text(tr("Client secret"))
                        .desired_width(320.0),
                )
                .lost_focus();
            ui.end_row();
        });
    if leave {
        save_spotify(form, secrets);
    }
    if ui.button(tr("Test")).clicked() {
        save_spotify(form, secrets);
        let (id, secret) = (
            form.spotify_id.trim().to_owned(),
            form.spotify_secret.trim().to_owned(),
        );
        if id.is_empty() || secret.is_empty() {
            say(
                &form.spotify_status,
                tr("Enter both the Client ID and the secret."),
            );
        } else {
            in_background(ui, &form.spotify_status, move || {
                match api_token(&Http::default(), &id, &secret, &user_agent()) {
                    Ok(_) => tr("Works: Spotify accepted the key.").to_owned(),
                    Err(e) => e.to_string(),
                }
            });
        }
    }
    ui.label(RichText::new(read(&form.spotify_status)).weak());
}

//! Playing over a set (overdub): while a set plays, what the User touches
//! is theirs (`takeover`), recorded by a recorder of its own beside the
//! playback, and kept as a take of the set when the playback stops. A
//! control goes back to the set when given back; a deck at the set's next
//! load on it. The takes are listed with the playback: each can be muted
//! or deleted.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use fades_engine::journal::{self, Origin, codec, replay};
use fades_engine::takeover::{Key, Mask};
use fades_engine::{Command, CommandSender, DECKS};

use crate::App;
use crate::deck_view::DeckPlay;
use crate::i18n::tr;
use crate::set_file::{self, TrackEntry};
use crate::set_play::Timed;
use crate::set_takes::{self, Take};
use crate::toolkit::popup::{Answer, Popup};

/// The recorder of what the User plays over a set.
#[derive(Debug)]
pub(crate) struct Overdub {
    recorder: journal::Recorder,
    part: PathBuf,
    /// The set's frame a control was first taken at (the TAKE time).
    pub(super) first_take: Option<u64>,
}

impl Overdub {
    /// Starts recording beside a playback of the set at `set`; `None`
    /// (logged) when it cannot: the playback goes on, with no take.
    pub(super) fn start(sender: &CommandSender, set: &Path) -> Option<Self> {
        let part = set.with_extension("take.part");
        let file = match std::fs::File::create(&part) {
            Ok(f) => f,
            Err(e) => {
                log::warn!("overdub: {}: {e}", part.display());
                return None;
            }
        };
        let sink = Box::new(std::io::BufWriter::new(file));
        match journal::Recorder::start_with(sender, sink, None) {
            Ok(recorder) => Some(Self {
                recorder,
                part,
                first_take: None,
            }),
            Err(e) => {
                log::warn!("overdub: not recorded: {e}");
                drop(std::fs::remove_file(&part));
                None
            }
        }
    }
}

/// An overdub stopped, its take written once the recorder let go.
#[derive(Debug)]
pub(crate) struct Closing {
    recorder: journal::Recorder,
    part: PathBuf,
    set: PathBuf,
    steps: Vec<Timed>,
    lane_start: u64,
    /// The set's frame the playback stopped at.
    end: u64,
    added: Vec<TrackEntry>,
}

/// A control's name, as the take list shows it.
pub(crate) fn key_name(key: Key) -> String {
    let letter = |d: usize| char::from(b'A' + u8::try_from(d).unwrap_or(0));
    match key {
        Key::Deck(d) => format!("{} {}", tr("Deck"), letter(d)),
        Key::Stems(d) => format!("{} {}", tr("Stems"), letter(d)),
        Key::SampleDeck(d) => format!("{} {}", tr("Sample deck"), letter(d)),
        Key::Fader(c) => format!("{} {}", tr("Fader"), letter(c)),
        Key::Gain(c) => format!("{} {}", tr("Gain"), letter(c)),
        Key::Eq(c, band) => format!("{} {band:?} {}", tr("EQ"), letter(c)),
        Key::Filter(c) => format!("{} {}", tr("Filter"), letter(c)),
        Key::ChannelFx(c) => format!("{} {}", tr("Channel FX"), letter(c)),
        Key::Cue(c) => format!("{} {}", tr("Cue"), letter(c)),
        Key::Balance(c) => format!("{} {}", tr("Balance"), letter(c)),
        Key::Mute(c) => format!("{} {}", tr("Mute"), letter(c)),
        Key::Assign(c) => format!("{} {}", tr("Crossfader side"), letter(c)),
        Key::Crossfader => tr("Crossfader").to_owned(),
        Key::MasterVolume => tr("Master volume").to_owned(),
        Key::MasterBalance => tr("Master balance").to_owned(),
        Key::CueMix => tr("Cue mix").to_owned(),
        Key::CueVolume => tr("Cue volume").to_owned(),
        Key::Dynamics => tr("Dynamics").to_owned(),
        Key::FxUnit(u) => format!("{} {}", tr("FX"), u + 1),
        Key::Clock => tr("Clock").to_owned(),
    }
}

impl App {
    /// The controls taken over while a set plays.
    pub(crate) fn set_takeover(&self) -> Option<Arc<Mask>> {
        self.set.playback.as_ref().map(|p| Arc::clone(&p.mask))
    }

    /// The controls taken now, in order.
    pub(crate) fn taken_keys(&self) -> Vec<Key> {
        self.set.playback.as_ref().map_or_else(Vec::new, |p| {
            Key::all()
                .into_iter()
                .filter(|&k| p.mask.taken(k))
                .collect()
        })
    }

    /// How deck `deck` stands while a set plays.
    pub(crate) fn deck_play(&self, deck: usize) -> DeckPlay {
        match &self.set.playback {
            None => DeckPlay::Own,
            Some(p) if p.mask.taken(Key::Deck(deck)) => DeckPlay::Taken,
            Some(_) => DeckPlay::Played,
        }
    }

    /// The seconds since the User first took a control over (`None`
    /// while nothing is taken).
    pub(crate) fn take_seconds(&mut self) -> Option<f64> {
        let p = self.set.playback.as_mut()?;
        let played = p.marks.played();
        let overdub = p.overdub.as_mut()?;
        if !p.mask.any() {
            return None;
        }
        let first = *overdub.first_take.get_or_insert(played);
        Some(played.saturating_sub(first) as f64 / f64::from(p.rate.max(1)))
    }

    /// Takes deck `deck` over at once (its TAKE button): a record on it
    /// goes on from where the set has the deck.
    pub(crate) fn take_deck(&mut self, deck: usize) {
        if deck < DECKS && self.set_playing() {
            self.send_now(vec![Command::Take(Key::Deck(deck))]);
        }
    }

    /// Gives `key` back to the set: it gets the set's value again at once.
    /// A deck goes back at the set's next load on it, where nothing is cut.
    pub(crate) fn give_back(&mut self, key: Key) {
        let Some(p) = &self.set.playback else {
            return;
        };
        if !p.mask.taken(key) || matches!(key, Key::Deck(_)) {
            return;
        }
        let frame = p.marks.played();
        let rate = p.rate;
        let mut commands = vec![Command::GiveBack(key)];
        let back = set_takes::resend(&p.moves, key, frame)
            .into_iter()
            .chain(set_takes::resend(&p.outside, key, frame));
        commands.extend(back.filter_map(|m| replay::command(&m.event, rate)));
        for c in &commands {
            if let Command::Mixer(m) = c {
                self.mixer.reflect(m);
            }
        }
        self.send_now(commands);
    }

    /// Gives every control taken back (the decks at their next load).
    pub(crate) fn give_back_all(&mut self) {
        for key in self.taken_keys() {
            self.give_back(key);
        }
    }

    /// Sends `commands` as the app's own, past the playback's hold.
    fn send_now(&mut self, commands: Vec<Command>) {
        self.flush();
        if let Ok(engine) = &mut self.engine
            && !engine
                .controller()
                .command_sender()
                .send_all_from(Origin::App, commands)
        {
            crate::toast::warning(tr("The audio engine is busy: try again."));
        }
    }

    /// The note of a track the User loads on `deck` over a set: its number
    /// in the set, the set's tracks first.
    pub(super) fn overdub_note_for_load(&mut self, deck: usize) -> u64 {
        let Some(id) = self
            .decks
            .get(deck)
            .and_then(crate::deck_view::DeckView::track_id)
        else {
            return 0;
        };
        let browser = &mut self.browser;
        let Some(p) = &mut self.set.playback else {
            return 0;
        };
        p.added
            .note_track(id, || super::set_recording::track_entry(browser, id))
    }

    /// The playback stops: its overdub's recorder is asked to stop, and the
    /// take is written once it let go.
    pub(super) fn close_overdub(&mut self, playback: &mut super::set_playback::Playback) {
        let Some(mut overdub) = playback.overdub.take() else {
            return;
        };
        if let Err(e) = overdub.recorder.request_stop() {
            log::warn!("overdub: the stop waits: {e}");
        }
        self.set.closing = Some(Closing {
            recorder: overdub.recorder,
            part: overdub.part,
            set: playback.path.clone(),
            steps: std::mem::take(&mut playback.steps),
            lane_start: playback.marks.start_frame(),
            end: playback.marks.played(),
            added: playback.added.added(),
        });
    }

    /// Whether a take is still being written.
    #[cfg(test)]
    pub(crate) fn take_closing(&self) -> bool {
        self.set.closing.is_some()
    }

    /// Writes the take of a stopped overdub into its set.
    pub(super) fn poll_closing_take(&mut self) {
        if !self
            .set
            .closing
            .as_ref()
            .is_some_and(|c| c.recorder.finished())
        {
            return;
        }
        let Some(closing) = self.set.closing.take() else {
            return;
        };
        let Closing {
            recorder,
            part,
            set,
            steps,
            lane_start,
            end,
            added,
        } = closing;
        let start = recorder.join().start;
        let kept = keep_take(
            &Kept {
                part: &part,
                set: &set,
                steps: &steps,
                lane_start,
                end,
                added: &added,
            },
            start,
        );
        drop(std::fs::remove_file(&part));
        match kept {
            Ok(Some(id)) => {
                crate::toast::info(format!("{} {id}", tr("Kept as take")));
                self.refresh_set_listing();
            }
            Ok(None) => {}
            Err(e) => crate::toast::error(format!("{} {e}", tr("Cannot keep the take:"))),
        }
    }

    /// Mutes or unmutes take `id` of the set at `path` (heard from the
    /// set's next playback).
    pub(crate) fn mute_take(&mut self, path: &Path, id: u32, muted: bool) {
        self.edit_takes(path, |takes| {
            for t in takes.iter_mut().filter(|t| t.id == id) {
                t.muted = muted;
            }
        });
    }

    /// Deletes take `id` of the set at `path`.
    pub(crate) fn delete_take(&mut self, path: &Path, id: u32) {
        self.edit_takes(path, |takes| takes.retain(|t| t.id != id));
    }

    fn edit_takes(&mut self, path: &Path, edit: impl FnOnce(&mut Vec<Take>)) {
        let result = set_file::read(path).and_then(|mut set| {
            edit(&mut set.takes);
            if let Some(p) = self.set.playback.as_mut().filter(|p| p.path == path) {
                p.takes.clone_from(&set.takes);
            }
            set_file::write(path, &set)
        });
        if let Err(e) = result {
            crate::toast::error(format!("{} {e}", tr("Cannot change the takes:")));
        }
    }

    /// The takes of the set playing, and the controls taken now, with what
    /// can be done to them.
    pub(crate) fn takes_popup(&mut self, ctx: &egui::Context) {
        if !self.set.takes_open {
            return;
        }
        let Some(p) = &self.set.playback else {
            self.set.takes_open = false;
            return;
        };
        let path = p.path.clone();
        let rate = f64::from(p.rate.max(1));
        let takes: Vec<(u32, bool, String)> = p
            .takes
            .iter()
            .map(|t| {
                let (from, to) = t.span();
                let names: Vec<String> = t.keys().into_iter().map(key_name).collect();
                let text = format!(
                    "{} {} · {} - {} · {}",
                    tr("Take"),
                    t.id,
                    super::recording::clock_text(from as f64 / rate),
                    super::recording::clock_text(to as f64 / rate),
                    names.join(", ")
                );
                (t.id, t.muted, text)
            })
            .collect();
        let taken = self.taken_keys();
        let t = crate::theme::get(ctx);
        let mut act: Vec<TakeAct> = Vec::new();
        let shown = Popup::new("set-takes", "Takes")
            .extra("Give back all")
            .cancel("Close")
            .show(ctx, |ui| {
                crate::toolkit::popup::lead(ui, tr("Taken now"));
                if taken.is_empty() {
                    crate::toolkit::ink::label(
                        ui,
                        tr("Nothing: the set plays every control."),
                        crate::toolkit::ink::Ink::Dim,
                    );
                }
                for key in &taken {
                    ui.horizontal(|ui| {
                        crate::toolkit::ink::label(
                            ui,
                            key_name(*key),
                            crate::toolkit::ink::Ink::Text,
                        );
                        let deck = matches!(key, Key::Deck(_));
                        let label = if deck {
                            tr("Back at next load")
                        } else {
                            tr("Give back")
                        };
                        if crate::widgets::toggle(ui, label, false, t.mix).clicked() && !deck {
                            act.push(TakeAct::GiveBack(*key));
                        }
                    });
                }
                crate::toolkit::popup::lead(ui, tr("Takes (heard from the next playback)"));
                for (id, muted, text) in &takes {
                    ui.horizontal(|ui| {
                        crate::toolkit::ink::label(
                            ui,
                            text.as_str(),
                            crate::toolkit::ink::Ink::Text,
                        );
                        if crate::widgets::toggle(ui, tr("Mute"), *muted, t.mix).clicked() {
                            act.push(TakeAct::Mute(*id, !muted));
                        }
                        if crate::widgets::toggle(ui, tr("Delete"), false, t.danger).clicked() {
                            act.push(TakeAct::Delete(*id));
                        }
                    });
                }
            });
        match shown.answer {
            Some(Answer::Extra(0)) => self.give_back_all(),
            Some(_) => self.set.takes_open = false,
            None => {}
        }
        for a in act {
            match a {
                TakeAct::GiveBack(key) => self.give_back(key),
                TakeAct::Mute(id, muted) => self.mute_take(&path, id, muted),
                TakeAct::Delete(id) => self.delete_take(&path, id),
            }
        }
    }
}

enum TakeAct {
    GiveBack(Key),
    Mute(u32, bool),
    Delete(u32),
}

/// Makes the overdub's recording a take and adds it to its set; the
/// take's number, or `None` when nothing was taken.
/// What a stopped overdub keeps, its recorder done.
struct Kept<'a> {
    part: &'a Path,
    set: &'a Path,
    steps: &'a [Timed],
    lane_start: u64,
    end: u64,
    added: &'a [TrackEntry],
}

fn keep_take(closing: &Kept<'_>, start: Option<u64>) -> std::io::Result<Option<u32>> {
    let bytes = std::fs::read(closing.part)?;
    let stream = codec::read_stream(&bytes);
    let offset = start
        .unwrap_or(closing.lane_start)
        .saturating_sub(closing.lane_start);
    let Some(mut take) = set_takes::take_from(
        &stream.moves,
        &stream.outside,
        offset,
        closing.steps,
        closing.end,
    ) else {
        return Ok(None);
    };
    let mut set = set_file::read(closing.set)?;
    take.id = set.takes.iter().map(|t| t.id).max().unwrap_or(0) + 1;
    set_file::name_at(fades_library::clock::LocalTime::now())
        .trim_start_matches("Set ")
        .clone_into(&mut take.made);
    set.header.tracks.extend(closing.added.iter().cloned());
    let id = take.id;
    set.takes.push(take);
    set_file::write(closing.set, &set)?;
    Ok(Some(id))
}

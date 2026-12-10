//! Send and accept, the sender's side: "Send to…" on a playlist or a mapping
//! table opens a popup that lists the nearby receivers (devices with
//! Receive on, found with Bonjour), says what is being sent, and sends one
//! offer to the receiver chosen. The offer is served once, to that device
//! alone, after its person pressed Accept (see `fades_wifisync::offers`).
//!
//! The popup's state and texts are here (pure, tested); the screen is
//! `app/wifi_popups.rs`.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fades_library::Library;
use fades_library::clock::LocalTime;
use fades_library::transfer_lists::{Direction, info_line};
use fades_wifisync::discovery::Found;
use fades_wifisync::{Client, Fingerprint, Kind, OutState, Peer, Pins, RawOffer, Scope, StopFlag};

use super::audio::size_text;
use super::rules::group_digits;
use super::tablet::Job;
use super::transport::{Finder, Transport};
use super::{WifiSync, WifiSyncSettings};
use crate::i18n::tr;

/// What is being sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum What {
    /// A playlist, by its share key.
    Playlist(String),
    /// A mapping table, by its item key.
    Mapping(String),
}

/// What the popup tells about the thing before anything is sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Summary {
    pub kind: Kind,
    pub title: String,
    /// Tracks that go (playlists), 1 for a mapping.
    pub count: u64,
    /// Tracks of the playlist that have no identity yet and stay behind.
    pub waiting: u64,
    pub bytes: u64,
    pub audio: bool,
    /// Why it cannot be sent, if it cannot.
    pub problem: Option<String>,
}

/// The one sentence that says the other person keeps what is sent.
pub(crate) const KEEPS_A_COPY: &str = "The other person keeps a copy: you cannot take it back, and sharing audio can be a licence matter. That is your decision.";

/// "Warm-up: 24 tracks, 180 MB, audio files included."
pub(crate) fn summary_text(s: &Summary) -> String {
    match s.kind {
        Kind::Playlists => {
            let mut text = format!(
                "{}: {} {}, {}, {}.",
                s.title,
                group_digits(usize::try_from(s.count).unwrap_or(usize::MAX)),
                tr(if s.count == 1 { "track" } else { "tracks" }),
                size_text(s.bytes),
                tr("audio files included")
            );
            if s.waiting > 0 {
                text.push(' ');
                text.push_str(&group_digits(usize::try_from(s.waiting).unwrap_or(0)));
                text.push(' ');
                text.push_str(tr(
                    "more are not identified yet and stay behind until they are.",
                ));
            }
            text
        }
        Kind::Mapping => format!("{}: {}.", s.title, tr("one controller mapping")),
    }
}

/// Where the offer stands, for the popup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Status {
    /// Nothing sent yet: pick a receiver.
    Choose,
    /// The offer is on its way to the named device.
    Offering(String),
    /// Delivered: waiting for the other person's answer.
    Waiting(String),
    /// Waiting, and a request was refused here for this reason (a deck is playing).
    Held(String),
    /// Accepted: the other device is copying.
    Accepted(String),
    Declined(String),
    Done(String),
    Failed(String),
    Expired,
    Cancelled,
}

impl Status {
    /// Whether the offer can still be cancelled.
    pub fn live(&self) -> bool {
        matches!(
            self,
            Self::Offering(_) | Self::Waiting(_) | Self::Held(_) | Self::Accepted(_)
        )
    }
}

/// The plain words of a status.
pub(crate) fn status_text(status: &Status) -> String {
    let with = |text: &str, name: &str| format!("{} {name}", tr(text));
    match status {
        Status::Choose => tr("Choose the device to send to.").to_owned(),
        Status::Offering(name) => format!("{} {name}…", tr("Sending the offer to")),
        Status::Waiting(name) => format!("{} {name}…", tr("Waiting for the answer of")),
        Status::Held(reason) => format!(
            "{} {}",
            tr("Accepted, but it waits here:"),
            tr_or_text(reason)
        ),
        Status::Accepted(name) => format!("{} {name}…", tr("Accepted. Copying to")),
        Status::Declined(name) => with("Declined by", name),
        Status::Done(name) => format!("{} {name}.", tr("Done: it is on")),
        Status::Failed(why) => format!("{} {why}", tr("It did not work:")),
        Status::Expired => {
            tr("Nobody answered in ten minutes, so the offer was closed.").to_owned()
        }
        Status::Cancelled => tr("The offer was cancelled.").to_owned(),
    }
}

fn tr_or_text(text: &str) -> String {
    tr(text).to_owned()
}

/// What the screen draws of an open "Send to…".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SendView {
    pub summary: Summary,
    /// The receivers seen now (name, fingerprint).
    pub receivers: Vec<(String, Fingerprint)>,
    pub status: Status,
    /// Bonjour is off in this build: nothing can be found.
    pub finding: bool,
}

#[derive(Debug)]
pub(super) struct Popup {
    what: What,
    summary: Summary,
    /// The offer made, and the name of the device it was made to.
    sent: Option<(u64, String)>,
    /// The playlist offered (its node id), when it is one of this library.
    node: Option<i64>,
    /// The playlist was made for this offer alone (a "Share…" of tracks): it
    /// goes when the offer ends.
    temp: bool,
}

/// An offer made from here whose end is waited for: when it is done, its
/// tracks are noted in "Sent"; when it ends, a playlist made for it goes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SentRecord {
    offer: u64,
    to: String,
    node: i64,
    temp: bool,
}

struct Finding {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl std::fmt::Debug for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Finding(..)")
    }
}

type Delivery = Arc<Mutex<Option<Result<(), String>>>>;

#[derive(Debug, Default)]
pub(super) struct Sender {
    pub(super) popup: Option<Popup>,
    finding: Option<Finding>,
    found: Arc<Mutex<Vec<Found>>>,
    job: Option<(JoinHandle<()>, StopFlag)>,
    delivered: Delivery,
    /// The mapping tables under a live offer (item keys): the app keeps their
    /// copies fit to share ready.
    pub(super) mappings: Vec<(u64, String)>,
    /// The playlist offers whose end is waited for.
    pub(super) records: Vec<SentRecord>,
}

impl Sender {
    /// The open popup's offer `id` went to the device `to`.
    fn sent_to(&mut self, id: u64, to: String) {
        let Some(popup) = self.popup.as_mut() else {
            return;
        };
        popup.sent = Some((id, to.clone()));
        if let Some(node) = popup.node {
            self.records.push(SentRecord {
                offer: id,
                to,
                node,
                temp: popup.temp,
            });
        }
    }

    fn stop_finding(&mut self) {
        if let Some(mut finding) = self.finding.take() {
            finding.stop.store(true, Ordering::Relaxed);
            if let Some(thread) = finding.thread.take() {
                let _ = thread.join();
            }
        }
    }

    pub(super) fn shutdown(&mut self) {
        self.stop_finding();
        if let Some((thread, stop)) = self.job.take() {
            stop.stop();
            let _ = thread.join();
        }
    }
}

fn find_loop(finder: &Finder, stop: &AtomicBool, found: &Mutex<Vec<Found>>) {
    while !stop.load(Ordering::Relaxed) {
        if let Some(seen) = finder.next(Duration::from_millis(300)) {
            let mut list = found.lock().unwrap_or_else(PoisonError::into_inner);
            list.retain(|f| f.fingerprint_prefix != seen.fingerprint_prefix);
            list.push(seen);
        }
    }
}

/// Tells the sender what became of its offer, without waiting for it: a
/// short thread of its own, ended by the answer or by a failed connection.
pub(super) fn answer_in_background(job: &Job, peer: Peer, token: String, answer: &str, why: &str) {
    let client = job.client(StopFlag::new());
    let (answer, why) = (answer.to_owned(), why.to_owned());
    let spawned = std::thread::Builder::new()
        .name("wifisync-answer".into())
        .spawn(move || {
            if let Err(e) = client.answer(&peer, &token, &answer, &why) {
                log::debug!("wifi sync: the answer was not delivered: {e}");
            }
        });
    if let Err(e) = spawned {
        log::warn!("wifi sync: cannot answer: {e}");
    }
}

/// Notes a finished offer in "Sent" and removes the playlist made for it.
/// `true` when the library changed.
fn settle_sent(lib: &mut Library, record: &SentRecord, done: bool, at: LocalTime) -> bool {
    let mut changed = false;
    if done {
        let info = info_line(Direction::Sent, &record.to, at, "Wi-Fi");
        match lib
            .node_tracks(record.node)
            .and_then(|tracks| lib.record_transfer(Direction::Sent, &tracks, &info))
        {
            Ok(_) => changed = true,
            Err(e) => log::warn!("wifi sync: cannot note what was sent: {e}"),
        }
    }
    if record.temp {
        match lib.delete_node(record.node) {
            Ok(()) => changed = true,
            Err(e) => log::warn!("wifi sync: cannot remove the list made for the offer: {e}"),
        }
    }
    changed
}

impl WifiSync {
    /// "Send to…" on a playlist of this library (its node id).
    pub fn begin_send_playlist(&mut self, node_id: i64) {
        let read = self.with_library(|lib| {
            let key = lib.sharable_key_of(node_id).ok().flatten()?;
            let all = lib.sharable_playlists().ok()?;
            let playlist = all.into_iter().find(|p| p.key == key)?;
            let keys = std::slice::from_ref(&key);
            let totals = lib.shared_totals(keys).ok()?;
            let bytes = lib.shared_audio_bytes(keys).unwrap_or_default();
            Some((key, playlist.name, totals, bytes))
        });
        let summary_of = |name: String, tracks: usize, identified: usize, bytes: u64| Summary {
            kind: Kind::Playlists,
            title: name,
            count: identified as u64,
            waiting: tracks.saturating_sub(identified) as u64,
            bytes,
            audio: true,
            problem: (identified == 0).then(|| {
                tr("Nothing in it can be sent yet: its tracks are not identified.").to_owned()
            }),
        };
        let (what, summary) = match read.flatten() {
            Some((key, name, totals, bytes)) => (
                What::Playlist(key),
                summary_of(name, totals.tracks, totals.identified, bytes),
            ),
            None => (
                What::Playlist(String::new()),
                Summary {
                    kind: Kind::Playlists,
                    title: String::new(),
                    count: 0,
                    waiting: 0,
                    bytes: 0,
                    audio: true,
                    problem: Some(
                        tr("Only your own playlists can be sent, not folders, smart lists or hidden lists.")
                            .to_owned(),
                    ),
                },
            ),
        };
        self.open_popup(what, summary);
        if let Some(popup) = self.sender.popup.as_mut() {
            popup.node = Some(node_id);
        }
    }

    /// "Share…" on tracks: like [`Self::begin_send_playlist`] on the playlist
    /// made for them, which goes when the offer ends.
    pub fn begin_send_tracks(&mut self, node_id: i64) {
        self.begin_send_playlist(node_id);
        if let Some(popup) = self.sender.popup.as_mut() {
            popup.temp = true;
        }
    }

    /// "Send to…" on a mapping table: `refused` says why it cannot be sent
    /// (it holds something personal), if it cannot.
    pub fn begin_send_mapping(&mut self, key: &str, label: &str, refused: Option<String>) {
        let summary = Summary {
            kind: Kind::Mapping,
            title: label.to_owned(),
            count: 1,
            waiting: 0,
            bytes: 0,
            audio: false,
            problem: refused.map(|why| format!("{} {why}", tr("It cannot be sent:"))),
        };
        self.open_popup(What::Mapping(key.to_owned()), summary);
    }

    fn open_popup(&mut self, what: What, summary: Summary) {
        self.sender.stop_finding();
        self.sender
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
        if self.config.bonjour && summary.problem.is_none() {
            match Transport::Lan.find() {
                Ok(finder) => {
                    let stop = Arc::new(AtomicBool::new(false));
                    let (flag, found) = (Arc::clone(&stop), Arc::clone(&self.sender.found));
                    let thread = std::thread::Builder::new()
                        .name("wifisync-find".into())
                        .spawn(move || find_loop(&finder, &flag, &found))
                        .ok();
                    self.sender.finding = Some(Finding { stop, thread });
                }
                Err(e) => log::warn!("wifi sync: cannot look for receivers: {e}"),
            }
        }
        *self
            .sender
            .delivered
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = None;
        self.sender.popup = Some(Popup {
            what,
            summary,
            sent: None,
            node: None,
            temp: false,
        });
    }

    /// The popup is closed. A offer nobody answered yet is cancelled; one
    /// that is being copied goes on.
    pub fn close_send(&mut self) {
        let Some(popup) = self.sender.popup.take() else {
            return;
        };
        if let Some((id, _)) = popup.sent {
            let waiting = self
                .outgoing
                .views(Instant::now())
                .iter()
                .any(|v| v.id == id && v.state == OutState::Waiting);
            if waiting {
                self.outgoing.cancel(id);
            }
        }
        self.sender.stop_finding();
    }

    /// Cancels the offer made from the open popup.
    pub fn cancel_offer(&mut self) {
        if let Some((id, _)) = self.sender.popup.as_ref().and_then(|p| p.sent.clone()) {
            self.outgoing.cancel(id);
        }
    }

    /// What the open popup shows.
    pub fn send_view(&self) -> Option<SendView> {
        let popup = self.sender.popup.as_ref()?;
        let me = self
            .store
            .identity
            .as_ref()
            .map(fades_wifisync::Identity::fingerprint);
        let mut receivers: Vec<(String, Fingerprint)> = self
            .sender
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .filter_map(|f| Some((f.name.clone(), f.fingerprint()?)))
            .filter(|(_, fp)| Some(*fp) != me)
            .collect();
        receivers.sort_by_key(|r| r.0.to_lowercase());
        Some(SendView {
            summary: popup.summary.clone(),
            receivers,
            status: self.send_status(popup),
            finding: self.config.bonjour,
        })
    }

    fn send_status(&self, popup: &Popup) -> Status {
        let Some((id, to)) = &popup.sent else {
            return Status::Choose;
        };
        let delivered = self
            .sender
            .delivered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(Err(why)) = delivered {
            return Status::Failed(why);
        }
        let Some(view) = self
            .outgoing
            .views(Instant::now())
            .into_iter()
            .find(|v| v.id == *id)
        else {
            return Status::Cancelled;
        };
        match view.state {
            OutState::Waiting if delivered.is_none() => Status::Offering(to.clone()),
            OutState::Waiting => Status::Waiting(to.clone()),
            OutState::Accepted => match view.busy {
                Some(reason) => Status::Held(reason),
                None => Status::Accepted(to.clone()),
            },
            OutState::Declined => Status::Declined(to.clone()),
            OutState::Done => Status::Done(to.clone()),
            OutState::Failed(why) => Status::Failed(why),
            OutState::Cancelled => Status::Cancelled,
            OutState::Expired => Status::Expired,
        }
    }

    /// Sends the offer of the open popup to the receiver with this fingerprint.
    pub fn send_to(
        &mut self,
        settings: &WifiSyncSettings,
        receiver: &Fingerprint,
    ) -> Result<(), String> {
        let popup = self
            .sender
            .popup
            .as_ref()
            .ok_or_else(|| tr("Nothing is open to send.").to_owned())?;
        if popup.sent.is_some() {
            return Err(tr("An offer is made already.").to_owned());
        }
        if let Some(why) = &popup.summary.problem {
            return Err(why.clone());
        }
        let (what, summary) = (popup.what.clone(), popup.summary.clone());
        let found = self
            .sender
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .iter()
            .find(|f| f.fingerprint() == Some(*receiver))
            .cloned()
            .ok_or_else(|| tr("That device is not on this network any more.").to_owned())?;
        let address = found
            .addresses
            .first()
            .ok_or_else(|| tr("That device is not on this network any more.").to_owned())?
            .to_string();
        let scope = match &what {
            What::Playlist(key) if !key.is_empty() => Scope::Playlists(vec![key.clone()]),
            What::Playlist(_) => return Err(tr("This cannot be sent.").to_owned()),
            What::Mapping(key) => Scope::Mapping(key.clone()),
        };
        let raw = |token: &str, port: u16| RawOffer {
            token: token.to_owned(),
            kind: scope.kind().as_str().to_owned(),
            title: summary.title.clone(),
            count: summary.count,
            bytes: summary.bytes,
            audio: summary.audio,
            port,
        };
        let name = self.name_for(settings);
        if self.host.is_none() {
            self.start_host(&name);
        }
        let port = self
            .host
            .as_ref()
            .map(super::host::Host::port)
            .ok_or_else(|| {
                self.error
                    .clone()
                    .unwrap_or_else(|| tr("Cannot listen.").to_owned())
            })?;
        if self
            .sender
            .job
            .as_ref()
            .is_some_and(|(t, _)| !t.is_finished())
        {
            return Err(tr("The last offer is still being delivered.").to_owned());
        }
        let identity = self.store.identity()?;
        let (id, token) = self.outgoing.add(scope.clone(), *receiver, Instant::now());
        let offer = raw(&token, port);
        if let Scope::Mapping(key) = &scope {
            self.sender.mappings.push((id, key.clone()));
            // The copy made fit to share is published again at the next frame.
            self.things.refreshed = None;
        }
        let peer = Peer {
            host: address,
            port: found.port,
            fingerprint: *receiver,
        };
        let stop = StopFlag::new();
        let client = Client::new(identity, Pins::new(), &name, stop.clone());
        let delivered = Arc::clone(&self.sender.delivered);
        *delivered.lock().unwrap_or_else(PoisonError::into_inner) = None;
        let (outgoing, to_token) = (self.outgoing.clone(), token.clone());
        let thread = std::thread::Builder::new()
            .name("wifisync-offer".into())
            .spawn(move || {
                let result = client
                    .offer(&peer, &to_token, port, &offer)
                    .map_err(|e| super::rules::describe(&e, false).message);
                if result.is_err() {
                    outgoing.cancel(id);
                }
                *delivered.lock().unwrap_or_else(PoisonError::into_inner) = Some(result);
            })
            .map_err(|e| e.to_string())?;
        self.sender.job = Some((thread, stop));
        self.sender.sent_to(id, found.name);
        Ok(())
    }

    /// Once a frame: an offer of playlist tracks that ended is settled. When
    /// it was done, its tracks are noted in "Sent" (to whom, when, over
    /// Wi-Fi); a playlist made for the offer alone goes either way. `true`
    /// when the library's lists changed.
    pub(super) fn follow_sent(&mut self) -> bool {
        if self.sender.records.is_empty() {
            return false;
        }
        let views = self.outgoing.views(Instant::now());
        let (ended, waiting): (Vec<SentRecord>, Vec<SentRecord>) =
            std::mem::take(&mut self.sender.records)
                .into_iter()
                .partition(|r| {
                    views
                        .iter()
                        .find(|v| v.id == r.offer)
                        .is_none_or(|v| !matches!(v.state, OutState::Waiting | OutState::Accepted))
                });
        self.sender.records = waiting;
        let mut changed = false;
        for record in ended {
            let done = views
                .iter()
                .any(|v| v.id == record.offer && v.state == OutState::Done);
            let at = LocalTime::now();
            changed |= self
                .with_library(|lib| settle_sent(lib, &record, done, at))
                .unwrap_or(false);
        }
        changed
    }

    /// The mapping tables under a live offer, whose copies must be ready to serve.
    pub fn offered_mappings(&mut self) -> std::collections::BTreeSet<String> {
        let live: Vec<u64> = self
            .outgoing
            .views(Instant::now())
            .into_iter()
            .filter(|v| matches!(v.state, OutState::Waiting | OutState::Accepted))
            .map(|v| v.id)
            .collect();
        self.sender.mappings.retain(|(id, _)| live.contains(id));
        self.sender
            .mappings
            .iter()
            .map(|(_, k)| k.clone())
            .collect()
    }

    /// For tests: a receiver Bonjour would have found.
    #[cfg(test)]
    pub fn see_receiver(&mut self, found: Found) {
        self.sender
            .found
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(found);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playlist() -> Summary {
        Summary {
            kind: Kind::Playlists,
            title: "Warm-up".into(),
            count: 24,
            waiting: 0,
            bytes: 180_000_000,
            audio: true,
            problem: None,
        }
    }

    #[test]
    fn the_popup_says_what_is_sent_and_that_the_other_person_keeps_a_copy() {
        let text = summary_text(&playlist());
        assert!(text.starts_with("Warm-up: 24 tracks, "), "{text}");
        assert!(text.contains("audio files included"), "{text}");
        assert!(KEEPS_A_COPY.contains("keeps a copy"));
        let waiting = Summary {
            waiting: 3,
            ..playlist()
        };
        assert!(summary_text(&waiting).contains("3 more are not identified yet"));
        let mapping = Summary {
            kind: Kind::Mapping,
            title: "Pad (midi)".into(),
            ..playlist()
        };
        assert_eq!(
            summary_text(&mapping),
            "Pad (midi): one controller mapping."
        );
    }

    #[test]
    fn every_status_has_plain_words_and_only_a_running_offer_can_be_cancelled() {
        for status in [
            Status::Choose,
            Status::Offering("Mac".into()),
            Status::Waiting("Mac".into()),
            Status::Held("A deck is playing here.".into()),
            Status::Accepted("Mac".into()),
            Status::Declined("Mac".into()),
            Status::Done("Mac".into()),
            Status::Failed("no controller of that name".into()),
            Status::Expired,
            Status::Cancelled,
        ] {
            assert_ne!(status_text(&status), "");
        }
        assert!(status_text(&Status::Declined("Mac".into())).contains("Declined by Mac"));
        assert!(
            status_text(&Status::Held("A deck is playing on this computer".into()))
                .contains("deck is playing")
        );
        assert!(Status::Waiting("x".into()).live() && Status::Accepted("x".into()).live());
        assert!(!Status::Declined("x".into()).live() && !Status::Done("x".into()).live());
        assert!(!Status::Choose.live() && !Status::Expired.live());
    }
}

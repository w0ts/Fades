//! Send and accept, the receiver's side: while "Receive from other people"
//! is on (and its timer has not run out), offers from other Fades devices
//! wait in the inbox. The person answers each with Accept, Decline or Block
//! this device. Nothing is read from the sender, and no audio or table is
//! fetched, before Accept; Decline leaves no trace but a blocked device.
//!
//! After Accept the offer is taken with the one-time token (playlists: the
//! rows, then the audio when the offer said so; a mapping: the table, which
//! the app puts in as an unused table, with the Accept press as the consent
//! to import). Then the sender is told how it went.

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fades_wifisync::{Fingerprint, Incoming, Kind, Peer};

use super::audio::{self, Space, size_text};
use super::fetch::FetchJob;
use super::hasher::HashProgress;
use super::rules::group_digits;
use super::send::answer_in_background;
use super::things::ReceiveJob;
use super::{WifiSync, WifiSyncSettings, keep, timer};
use crate::i18n::tr;
use crate::storage::layout::Layout;

/// Which part of an accepted offer is being taken.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Stage {
    /// The playlists' rows; `pulled` is the count of finished pulls when it began.
    Rows { pulled: u64 },
    /// The rows are in; the audio waits until this device's own tracks have
    /// their identity, so audio that is here already is not copied again.
    /// `passes`: the identity worker's finished passes when the rows came in.
    Identifying { since: Instant, passes: usize },
    /// The audio files.
    Audio { fetched: u64 },
    /// The mapping table (the things worker ends it).
    Mapping,
}

/// The longest the audio of an accepted offer waits for this device's own
/// tracks to be identified; then it is planned with what is known. (The
/// offer itself lasts ten minutes from when it was made.)
const IDENTIFY_WAIT: Duration = Duration::from_secs(120);

/// Whether the audio of an accepted offer may be planned now: the identity
/// worker finished a pass after the rows came in (it had `passes_at`
/// then), or no worker runs, or it waits for a deck that plays, or the wait
/// is over.
fn identities_ready(progress: Option<HashProgress>, passes_at: usize, waited: Duration) -> bool {
    waited >= IDENTIFY_WAIT || progress.is_none_or(|p| p.paused || p.passes > passes_at)
}

/// The offer being taken now.
#[derive(Debug, Clone)]
pub(super) struct Receiving {
    token: String,
    peer: Peer,
    name: String,
    audio: bool,
    stage: Stage,
    /// The folder its audio is filed in (a collection's folder for
    /// receiving); `None` keeps it in staging.
    into: Option<PathBuf>,
    /// The music folder chosen, when one is.
    layout: Option<Layout>,
}

/// Where an accepted offer's music goes: the collection picked, and its
/// folder for received music.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Into {
    pub collection: String,
    pub folder: PathBuf,
    /// The music folder chosen, when one is: files are kept in it by their
    /// tags.
    pub layout: Option<Layout>,
}

/// One waiting offer, as the popup shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct IncomingView {
    pub id: u64,
    pub from: Fingerprint,
    pub from_name: String,
    /// "Sam wants to send you "Warm-up" (24 tracks, 180 MB, with audio)".
    pub text: String,
}

/// The sentence of an offer. Every text in it was cleaned and limited when
/// the offer came in.
pub(crate) fn incoming_text(offer: &Incoming) -> String {
    let what = match offer.kind {
        Kind::Playlists => format!(
            "{} {}, {}{}",
            group_digits(usize::try_from(offer.count).unwrap_or(usize::MAX)),
            tr(if offer.count == 1 { "track" } else { "tracks" }),
            size_text(offer.bytes),
            if offer.audio {
                format!(", {}", tr("with audio"))
            } else {
                String::new()
            }
        ),
        Kind::Mapping => tr("a controller mapping").to_owned(),
    };
    format!(
        "{} {} \"{}\" ({what})",
        offer.from_name,
        tr("wants to send you"),
        offer.title
    )
}

/// What the Receive part of the page shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReceiveView {
    /// What is left of the timer; `None` when Receive is off.
    pub left: Option<std::time::Duration>,
    pub hours: u8,
    /// A listener is up for offers.
    pub listening: bool,
    /// Announced on the network.
    pub announced: bool,
    /// Said when the time ran out.
    pub notice: Option<String>,
    pub blocked: Vec<(Fingerprint, String)>,
}

impl WifiSync {
    /// Follows the Receive switch and its timer once a frame: the inbox is
    /// on only while time is left. `true` when the time just ran out (the
    /// app turns the switch off and says so).
    pub(super) fn follow_receive(&mut self, settings: &WifiSyncSettings, now_secs: u64) -> bool {
        let left = timer::remaining(settings.receive_until, now_secs);
        let ran_out = timer::expired(settings.receive_until, now_secs);
        if ran_out {
            self.receive_notice = Some(tr(timer::expired_text(settings.receive_hours)).to_owned());
        } else if left.is_some() {
            self.receive_notice = None;
        }
        self.receive_left = left;
        self.receive_hours = timer::hours_or_default(settings.receive_hours);
        self.inbox.set_enabled(left.is_some());
        ran_out
    }

    /// The collection picked for each sender (fingerprint, hex).
    pub fn share_collections(&self) -> BTreeMap<String, String> {
        self.store.collections.clone()
    }

    /// The collection picked the last time `from` sent something.
    pub fn last_collection(&self, from: &Fingerprint) -> Option<&str> {
        self.store
            .collections
            .get(&from.to_hex())
            .map(String::as_str)
    }

    pub fn incoming(&self) -> Vec<IncomingView> {
        self.inbox
            .pending(Instant::now())
            .iter()
            .map(|o| IncomingView {
                id: o.id,
                from: o.from,
                from_name: o.from_name.clone(),
                text: incoming_text(o),
            })
            .collect()
    }

    pub fn receive_view(&self) -> ReceiveView {
        ReceiveView {
            left: self.receive_left,
            hours: self.receive_hours,
            listening: self.host.is_some() && self.receive_left.is_some(),
            announced: self
                .host
                .as_ref()
                .is_some_and(super::host::Host::announced_receiver),
            notice: self.receive_notice.clone(),
            blocked: self.inbox.blocked(),
        }
    }

    /// Accept: the offer is taken now, with its one-time token. Its music
    /// goes `into` a collection (remembered for that sender); `None` keeps
    /// it in staging.
    pub fn accept_offer(
        &mut self,
        settings: &WifiSyncSettings,
        id: u64,
        into: Option<Into>,
    ) -> Result<(), String> {
        if self.tablet.busy() || self.things.busy() || self.receiving.is_some() {
            return Err(tr("Another transfer is running. Accept when it is done.").to_owned());
        }
        let root = self.config.audio_dir.clone();
        if self
            .inbox
            .pending(Instant::now())
            .iter()
            .all(|o| o.id != id)
        {
            return Err(tr("That offer is not there any more.").to_owned());
        }
        let mut job = self.job(settings)?;
        let Some(offer) = self.inbox.take(id) else {
            return Err(tr("That offer is not there any more.").to_owned());
        };
        let peer = Peer {
            host: offer.host.clone(),
            port: offer.port,
            fingerprint: offer.from,
        };
        // The sender is pinned for this transfer: its certificate must be the
        // one that made the offer.
        let hex = offer.from.to_hex();
        if let Some(into) = &into {
            self.store
                .collections
                .insert(hex.clone(), into.collection.clone());
        }
        self.store.computers.add(offer.from, &offer.from_name);
        self.store.givers.insert(hex.clone());
        self.store
            .addresses
            .insert(hex, format!("{}:{}", offer.host, offer.port));
        self.keep_dirty = true;
        self.save_if_changed();
        // What arrives is matched against this device's own audio by
        // identity: the worker that gives the tracks theirs starts now, so
        // the audio waits for it even when the rows come in at once.
        self.follow_hasher();
        job.computers.add(offer.from, &offer.from_name);
        job.givers.insert(offer.from.to_hex());
        job.token = Some(offer.token.clone());
        let name = offer.from_name.clone();
        let started = match offer.kind {
            Kind::Playlists => {
                job.ends_offer = !offer.audio;
                if offer.audio && root.is_none() {
                    Err(tr("This device has no place to keep audio.").to_owned())
                } else {
                    let pulled = self.tablet.state().pulled;
                    self.tablet
                        .pull(job.clone(), peer.clone())
                        .map(|()| Stage::Rows { pulled })
                }
            }
            Kind::Mapping => self
                .things
                .spawn(ReceiveJob {
                    base: job.clone(),
                    peer: peer.clone(),
                    giver_name: name.clone(),
                })
                .map(|()| Stage::Mapping),
        };
        match started {
            Ok(stage) => {
                self.receiving = Some(Receiving {
                    token: offer.token,
                    peer,
                    name,
                    audio: offer.audio,
                    stage,
                    layout: into.as_ref().and_then(|i| i.layout.clone()),
                    into: into.map(|i| i.folder),
                });
                Ok(())
            }
            Err(why) => {
                answer_in_background(&job, peer, offer.token, "failed", &why);
                Err(why)
            }
        }
    }

    /// Decline: nothing is taken and nothing is kept. The sender is told.
    pub fn decline_offer(&mut self, settings: &WifiSyncSettings, id: u64) {
        let Some(offer) = self.inbox.take(id) else {
            return;
        };
        self.tell_declined(settings, &offer);
    }

    /// Block this device: its offer is declined, and from now on whatever it
    /// sends is dropped before anything is shown. The list is kept.
    pub fn block_sender(&mut self, settings: &WifiSyncSettings, id: u64) {
        let Some(offer) = self.inbox.take(id) else {
            return;
        };
        self.inbox.block(offer.from, &offer.from_name);
        self.tell_declined(settings, &offer);
        self.sync_blocked();
    }

    pub fn unblock(&mut self, fingerprint: &Fingerprint) {
        self.inbox.unblock(fingerprint);
        self.sync_blocked();
    }

    fn tell_declined(&mut self, settings: &WifiSyncSettings, offer: &Incoming) {
        let Ok(job) = self.job(settings) else {
            return;
        };
        let peer = Peer {
            host: offer.host.clone(),
            port: offer.port,
            fingerprint: offer.from,
        };
        answer_in_background(&job, peer, offer.token.clone(), "decline", "");
    }

    /// The blocked list goes to the file when it changed.
    pub(super) fn sync_blocked(&mut self) {
        let blocked = self.inbox.blocked();
        if blocked != self.store.blocked {
            self.store.blocked = blocked;
            self.save_if_changed();
        }
    }

    /// Moves an accepted offer along when a step ended: the rows are
    /// in, so the audio comes next; whatever ended last tells the sender.
    pub(super) fn follow_receiving(&mut self, settings: &WifiSyncSettings, now: Instant) {
        let Some(mut receiving) = self.receiving.take() else {
            return;
        };
        let state = self.tablet.state();
        let failed = matches!(state.phase, super::Phase::Failed(_));
        let next = match receiving.stage.clone() {
            Stage::Rows { pulled } if state.pulled != pulled => {
                if !receiving.audio {
                    None
                } else if self.tracks_missing_identity() {
                    Some(Stage::Identifying {
                        since: now,
                        passes: self.hashing().map_or(0, |p| p.passes),
                    })
                } else {
                    self.start_received_audio(settings, &receiving, state.fetched)
                }
            }
            Stage::Identifying { since, passes }
                if identities_ready(
                    self.hashing(),
                    passes,
                    now.saturating_duration_since(since),
                ) =>
            {
                self.start_received_audio(settings, &receiving, state.fetched)
            }
            Stage::Rows { .. } if failed && !self.tablet.busy() => None,
            Stage::Audio { fetched } if state.fetched != fetched => None,
            Stage::Mapping if !self.things.busy() => None,
            keep_going => Some(keep_going),
        };
        if let Some(stage) = next {
            receiving.stage = stage;
            self.receiving = Some(receiving);
        }
    }

    /// Some track of this device has no identity yet. (A library that cannot
    /// be read counts as none: planning the audio then says so.)
    fn tracks_missing_identity(&self) -> bool {
        self.with_library(|lib| {
            lib.tracks_missing_uid(0, 1)
                .is_ok_and(|ids| !ids.is_empty())
        })
        .unwrap_or(false)
    }

    /// The rows of an accepted playlist offer are in: brings the audio of
    /// all of it, with the room checked first. `None` when nothing is to be
    /// copied (it is here already, or it cannot be): the sender is told.
    fn start_received_audio(
        &mut self,
        settings: &WifiSyncSettings,
        receiving: &Receiving,
        fetched: u64,
    ) -> Option<Stage> {
        let end = |this: &mut Self, answer: &str, why: &str| {
            if let Ok(job) = this.job(settings) {
                answer_in_background(
                    &job,
                    receiving.peer.clone(),
                    receiving.token.clone(),
                    answer,
                    why,
                );
            }
            None
        };
        let device = receiving.peer.fingerprint.to_hex();
        let Some(root) = self.config.audio_dir.clone() else {
            return end(
                self,
                "failed",
                tr("This device has no place to keep audio."),
            );
        };
        let Some(plan) = self.with_library(|lib| keep::plan_kept(lib, &device)) else {
            return end(self, "failed", tr("The library cannot be read."));
        };
        if plan.items.is_empty() {
            // Everything is here already: nothing to copy, and it is done.
            return end(self, "done", "");
        }
        let dir = root.join(audio::giver_folder(&receiving.name));
        let free = (self.config.free_space)(audio::existing_ancestor(&dir));
        if let Space::Short { free, needed } = audio::check_space(free, plan.bytes) {
            return end(self, "failed", &audio::short_text(free, needed));
        }
        let mut base = match self.job(settings) {
            Ok(job) => job,
            Err(why) => return end(self, "failed", &why),
        };
        base.computers
            .add(receiving.peer.fingerprint, &receiving.name);
        base.givers.insert(device.clone());
        base.token = Some(receiving.token.clone());
        base.ends_offer = true;
        let job = FetchJob {
            base,
            items: plan.items,
            dir,
            received: receiving.into.clone(),
            layout: receiving.layout.clone(),
            name: receiving.name.clone(),
            received_from: Some(device),
        };
        match self.tablet.fetch(job, receiving.peer.clone()) {
            Ok(()) => Some(Stage::Audio { fetched }),
            Err(why) => end(self, "failed", &why),
        }
    }
}

#[cfg(test)]
mod tests {
    use fades_wifisync::Fingerprint;

    use super::*;

    fn offer(kind: Kind, audio: bool) -> Incoming {
        Incoming {
            id: 1,
            from: Fingerprint::from_bytes([1; 32]),
            from_name: "Sam".into(),
            host: "10.0.0.2".into(),
            port: 4000,
            token: "t".repeat(64),
            kind,
            title: "Warm-up".into(),
            count: 24,
            bytes: 180_000_000,
            audio,
            at: Instant::now(),
        }
    }

    #[test]
    fn the_audio_waits_for_a_pass_of_the_identity_worker_that_ends_after_the_rows() {
        let at = |passes, paused| {
            Some(HashProgress {
                paused,
                passes,
                ..HashProgress::default()
            })
        };
        let soon = Duration::from_secs(1);
        assert!(
            !identities_ready(at(0, false), 0, soon),
            "first pass running"
        );
        assert!(
            !identities_ready(at(3, false), 3, soon),
            "a pass that began before"
        );
        assert!(
            identities_ready(at(1, false), 0, soon),
            "a pass ended since"
        );
        assert!(identities_ready(at(4, false), 3, soon));
        assert!(
            identities_ready(None, 0, soon),
            "no worker: nothing to wait for"
        );
        assert!(
            identities_ready(at(0, true), 0, soon),
            "a deck plays: no wait"
        );
        assert!(
            identities_ready(at(0, false), 0, IDENTIFY_WAIT),
            "waited long enough"
        );
    }

    #[test]
    fn the_popup_sentence_names_the_sender_the_thing_its_size_and_the_audio() {
        let text = incoming_text(&offer(Kind::Playlists, true));
        assert!(
            text.starts_with("Sam wants to send you \"Warm-up\" (24 tracks, "),
            "{text}"
        );
        assert!(text.ends_with(", with audio)"), "{text}");
        assert!(!incoming_text(&offer(Kind::Playlists, false)).contains("with audio"));
        let mapping = incoming_text(&offer(Kind::Mapping, false));
        assert_eq!(
            mapping,
            "Sam wants to send you \"Warm-up\" (a controller mapping)"
        );
    }
}

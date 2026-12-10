//! Send and accept: one person offers something to another, who accepts.
//!
//! Nothing here is a standing grant. The **sender** keeps an [`Outgoing`]
//! registry: every offer has a random one-time token, a scope (the playlists
//! or the one mapping put in it, nothing else) and ten minutes to live. The
//! server answers a connection that presents a valid token and nothing else
//! (the same `not_found` for an unknown, expired, declined, used or foreign
//! token). The **receiver** keeps an [`Inbox`]: off until the person turns it
//! on, with a bounded queue of untrusted offers, a rate limit per sender
//! fingerprint and a list of blocked fingerprints. Nothing is read or stored
//! before the person presses Accept.

use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use rand::RngCore;

use crate::hex;
use crate::identity::Fingerprint;

/// How long an offer lives, on both sides.
pub const OFFER_LIFETIME: Duration = Duration::from_secs(600);
/// Offers waiting for an answer at the receiver; more are refused.
pub const MAX_PENDING: usize = 4;
/// Offers one sender may make in [`RATE_WINDOW`].
pub const RATE_LIMIT: usize = 3;
pub const RATE_WINDOW: Duration = Duration::from_secs(60);
/// The longest text of an offer that is shown, in characters.
pub const MAX_TEXT: usize = 100;
/// Offers (and answers kept for the status line) at the sender.
const MAX_OUTGOING: usize = 16;

/// What an offer is made of. New kinds (kits, sets) are added here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Playlists,
    Mapping,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playlists => "playlists",
            Self::Mapping => "mapping",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text {
            "playlists" => Some(Self::Playlists),
            "mapping" => Some(Self::Mapping),
            _ => None,
        }
    }
}

/// What a sender serves for one offer, and nothing more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// The keys of the playlists put in the offer.
    Playlists(Vec<String>),
    /// The name of the one mapping table.
    Mapping(String),
}

impl Scope {
    pub fn kind(&self) -> Kind {
        match self {
            Self::Playlists(_) => Kind::Playlists,
            Self::Mapping(_) => Kind::Mapping,
        }
    }

    /// The playlist keys the scope reaches (none for a mapping).
    pub fn playlists(&self) -> &[String] {
        match self {
            Self::Playlists(keys) => keys,
            Self::Mapping(_) => &[],
        }
    }

    /// Whether the mapping `name` is the one in this scope.
    pub fn allows_mapping(&self, name: &str) -> bool {
        matches!(self, Self::Mapping(own) if own == name)
    }
}

/// A new one-time token: 256 random bits as hex.
pub fn new_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    hex::encode(&bytes)
}

fn valid_token(token: &str) -> bool {
    token.len() == 64 && token.bytes().all(|c| c.is_ascii_hexdigit())
}

/// Text from the other side made fit to show: no control or invisible
/// formatting characters, one space between words, at most [`MAX_TEXT`]
/// characters.
pub fn clean_text(text: &str) -> String {
    let visible: String = text
        .chars()
        .map(|c| {
            if c.is_whitespace() || c.is_control() {
                ' '
            } else {
                c
            }
        })
        .filter(|c| {
            !matches!(c,
                '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2060}'..='\u{2064}'
                | '\u{2066}'..='\u{2069}' | '\u{FEFF}' | '\u{FFF9}'..='\u{FFFB}')
        })
        .collect();
    let joined = visible.split_whitespace().collect::<Vec<_>>().join(" ");
    joined.chars().take(MAX_TEXT).collect()
}

// The sender.

/// Where an offer stands, at the sender.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutState {
    /// Offered; the other person has not answered.
    Waiting,
    /// Accepted: the other device is taking it.
    Accepted,
    Declined,
    Done,
    /// The other device could not use it (the reason it gave, cleaned).
    Failed(String),
    Cancelled,
    Expired,
}

impl OutState {
    fn live(&self) -> bool {
        matches!(self, Self::Waiting | Self::Accepted)
    }
}

#[derive(Debug, Clone)]
struct OutEntry {
    id: u64,
    token: String,
    scope: Scope,
    /// The receiver the offer was made to: only it may answer.
    to: Fingerprint,
    at: Instant,
    state: OutState,
    /// Said while a request was refused (a deck is playing here).
    busy: Option<String>,
}

/// The sender's side of one offer, for the screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutView {
    pub id: u64,
    pub kind: Kind,
    pub to: Fingerprint,
    pub state: OutState,
    pub busy: Option<String>,
}

#[derive(Debug, Default)]
struct OutInner {
    entries: VecDeque<OutEntry>,
    next: u64,
}

/// The offers this device made, shared between the server and the app.
#[derive(Debug, Clone, Default)]
pub struct Outgoing(Arc<Mutex<OutInner>>);

impl Outgoing {
    pub fn new() -> Self {
        Self::default()
    }

    fn inner(&self) -> MutexGuard<'_, OutInner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Makes an offer to the device with fingerprint `to`; returns its id and
    /// the one-time token.
    pub fn add(&self, scope: Scope, to: Fingerprint, now: Instant) -> (u64, String) {
        let mut inner = self.inner();
        while inner.entries.len() >= MAX_OUTGOING {
            // The oldest finished one goes first; a live one only when all are.
            let at = inner
                .entries
                .iter()
                .position(|e| !e.state.live())
                .unwrap_or(0);
            inner.entries.remove(at);
        }
        inner.next += 1;
        let (id, token) = (inner.next, new_token());
        inner.entries.push_back(OutEntry {
            id,
            token: token.clone(),
            scope,
            to,
            at: now,
            state: OutState::Waiting,
            busy: None,
        });
        (id, token)
    }

    fn expire_in(inner: &mut OutInner, now: Instant) {
        for e in &mut inner.entries {
            if e.state.live() && now.saturating_duration_since(e.at) >= OFFER_LIFETIME {
                e.state = OutState::Expired;
            }
        }
    }

    /// Marks offers that ran out of time.
    pub fn expire(&self, now: Instant) {
        Self::expire_in(&mut self.inner(), now);
    }

    /// The scope a connection with this token may reach, when the token is
    /// valid now and `peer` is the device it was made to. Every other case
    /// is `None`, which the server answers the same way.
    pub fn scope_for(&self, token: &str, peer: &Fingerprint, now: Instant) -> Option<Scope> {
        let mut inner = self.inner();
        Self::expire_in(&mut inner, now);
        inner
            .entries
            .iter()
            .find(|e| e.token == token && e.to == *peer && e.state.live())
            .map(|e| e.scope.clone())
    }

    /// The receiver's answer: `accept`, `decline`, `done` or `failed`.
    /// `false` when the token is not valid for this peer now.
    pub fn answer(
        &self,
        token: &str,
        peer: &Fingerprint,
        answer: &str,
        reason: &str,
        now: Instant,
    ) -> bool {
        let mut inner = self.inner();
        Self::expire_in(&mut inner, now);
        let Some(e) = inner
            .entries
            .iter_mut()
            .find(|e| e.token == token && e.to == *peer && e.state.live())
        else {
            return false;
        };
        match answer {
            "accept" => e.state = OutState::Accepted,
            "decline" => e.state = OutState::Declined,
            "done" => e.state = OutState::Done,
            "failed" => e.state = OutState::Failed(clean_text(reason)),
            _ => return false,
        }
        e.busy = None;
        true
    }

    /// A request on this offer was refused for a reason worth telling.
    pub fn note_busy(&self, token: &str, reason: &str) {
        if let Some(e) = self.inner().entries.iter_mut().find(|e| e.token == token) {
            e.busy = Some(reason.to_owned());
        }
    }

    /// The sender cancels: the token stops working at once.
    pub fn cancel(&self, id: u64) {
        if let Some(e) = self
            .inner()
            .entries
            .iter_mut()
            .find(|e| e.id == id && e.state.live())
        {
            e.state = OutState::Cancelled;
        }
    }

    /// Drops an offer from the list (the screen's "Close").
    pub fn remove(&self, id: u64) {
        self.inner()
            .entries
            .retain(|e| e.id != id || e.state.live());
    }

    /// Whether an offer is waiting or being taken: the server must run.
    pub fn any_live(&self, now: Instant) -> bool {
        let mut inner = self.inner();
        Self::expire_in(&mut inner, now);
        inner.entries.iter().any(|e| e.state.live())
    }

    pub fn views(&self, now: Instant) -> Vec<OutView> {
        let mut inner = self.inner();
        Self::expire_in(&mut inner, now);
        inner
            .entries
            .iter()
            .map(|e| OutView {
                id: e.id,
                kind: e.scope.kind(),
                to: e.to,
                state: e.state.clone(),
                busy: e.busy.clone(),
            })
            .collect()
    }
}

// The receiver.

/// An offer that came in, with everything shown already made safe.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Incoming {
    pub id: u64,
    pub from: Fingerprint,
    pub from_name: String,
    /// Where the sender is, from the connection (never from the message).
    pub host: String,
    pub port: u16,
    pub token: String,
    pub kind: Kind,
    pub title: String,
    pub count: u64,
    pub bytes: u64,
    pub audio: bool,
    pub at: Instant,
}

/// What an offer says, as it came (untrusted).
#[derive(Debug, Clone, Default)]
pub struct RawOffer {
    pub token: String,
    pub kind: String,
    pub title: String,
    pub count: u64,
    pub bytes: u64,
    pub audio: bool,
    pub port: u16,
}

/// Why an offer was not taken into the queue. The sender is told only that
/// it was declined, so a refusal gives nothing away.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reject {
    Off,
    Blocked,
    Rate,
    Full,
    Invalid,
}

#[derive(Debug, Default)]
struct InInner {
    enabled: bool,
    blocked: BTreeMap<Fingerprint, String>,
    pending: Vec<Incoming>,
    recent: BTreeMap<Fingerprint, Vec<Instant>>,
    next: u64,
}

/// The offers other people make to this device, shared between the server
/// (which fills it) and the app (which shows and answers). Off by default.
#[derive(Debug, Clone, Default)]
pub struct Inbox(Arc<Mutex<InInner>>);

impl Inbox {
    pub fn new() -> Self {
        Self::default()
    }

    fn inner(&self) -> MutexGuard<'_, InInner> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn set_enabled(&self, on: bool) {
        let mut inner = self.inner();
        inner.enabled = on;
        if !on {
            inner.pending.clear();
        }
    }

    pub fn enabled(&self) -> bool {
        self.inner().enabled
    }

    /// Takes in an offer from `from` seen at `host`. Nothing is read from
    /// the sender but this message; every text is cleaned and limited.
    pub fn offer(
        &self,
        from: Fingerprint,
        from_name: &str,
        host: &str,
        raw: &RawOffer,
        now: Instant,
    ) -> Result<(), Reject> {
        let mut inner = self.inner();
        if !inner.enabled {
            return Err(Reject::Off);
        }
        if inner.blocked.contains_key(&from) {
            return Err(Reject::Blocked);
        }
        inner
            .pending
            .retain(|o| now.saturating_duration_since(o.at) < OFFER_LIFETIME);
        let kind = Kind::parse(&raw.kind).ok_or(Reject::Invalid)?;
        let title = clean_text(&raw.title);
        if !valid_token(&raw.token) || title.is_empty() || raw.port == 0 || host.is_empty() {
            return Err(Reject::Invalid);
        }
        let times = inner.recent.entry(from).or_default();
        times.retain(|t| now.saturating_duration_since(*t) < RATE_WINDOW);
        if times.len() >= RATE_LIMIT {
            return Err(Reject::Rate);
        }
        times.push(now);
        let same = |o: &Incoming| {
            o.from == from
                && (o.token == raw.token
                    || (o.kind == kind && o.title == title && o.count == raw.count))
        };
        if inner.pending.iter().any(same) {
            // A duplicate is dropped quietly.
            return Ok(());
        }
        if inner.pending.len() >= MAX_PENDING {
            return Err(Reject::Full);
        }
        inner.next += 1;
        let id = inner.next;
        let name = clean_text(from_name);
        inner.pending.push(Incoming {
            id,
            from,
            from_name: if name.is_empty() {
                "A Fades device".to_owned()
            } else {
                name
            },
            host: host.to_owned(),
            port: raw.port,
            token: raw.token.clone(),
            kind,
            title,
            count: raw.count,
            bytes: raw.bytes,
            audio: raw.audio,
            at: now,
        });
        Ok(())
    }

    /// The offers waiting for an answer (the expired ones are dropped).
    pub fn pending(&self, now: Instant) -> Vec<Incoming> {
        let mut inner = self.inner();
        inner
            .pending
            .retain(|o| now.saturating_duration_since(o.at) < OFFER_LIFETIME);
        inner.pending.clone()
    }

    /// Takes an offer out of the queue to answer it.
    pub fn take(&self, id: u64) -> Option<Incoming> {
        let mut inner = self.inner();
        let at = inner.pending.iter().position(|o| o.id == id)?;
        Some(inner.pending.remove(at))
    }

    /// Blocks a device: what it has waiting goes, and it is dropped from now on.
    pub fn block(&self, fingerprint: Fingerprint, name: &str) {
        let mut inner = self.inner();
        inner.pending.retain(|o| o.from != fingerprint);
        inner.blocked.insert(fingerprint, clean_text(name));
    }

    pub fn unblock(&self, fingerprint: &Fingerprint) {
        self.inner().blocked.remove(fingerprint);
    }

    pub fn blocked(&self) -> Vec<(Fingerprint, String)> {
        self.inner()
            .blocked
            .iter()
            .map(|(f, n)| (*f, n.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fp(n: u8) -> Fingerprint {
        Fingerprint::from_bytes([n; 32])
    }

    fn raw(title: &str) -> RawOffer {
        RawOffer {
            token: new_token(),
            kind: "playlists".into(),
            title: title.into(),
            count: 24,
            bytes: 180_000_000,
            audio: true,
            port: 4000,
        }
    }

    fn on() -> Inbox {
        let inbox = Inbox::new();
        inbox.set_enabled(true);
        inbox
    }

    #[test]
    fn text_from_the_other_side_is_made_safe_and_short() {
        assert_eq!(clean_text("  A\u{0}B\n\tC\u{202E}D  "), "A B CD");
        assert_eq!(clean_text("\u{200B}\u{FEFF}"), "");
        assert_eq!(clean_text(&"x".repeat(500)).chars().count(), MAX_TEXT);
    }

    #[test]
    fn the_inbox_is_off_until_it_is_turned_on() {
        let inbox = Inbox::new();
        let now = Instant::now();
        assert_eq!(
            inbox.offer(fp(1), "A", "10.0.0.2", &raw("x"), now),
            Err(Reject::Off)
        );
        inbox.set_enabled(true);
        assert_eq!(inbox.offer(fp(1), "A", "10.0.0.2", &raw("x"), now), Ok(()));
        inbox.set_enabled(false);
        assert!(
            inbox.pending(now).is_empty(),
            "turning it off drops the queue"
        );
    }

    #[test]
    fn offers_are_cleaned_limited_deduplicated_and_expire() {
        let inbox = on();
        let now = Instant::now();
        let mut first = raw("Warm\u{0}-up");
        first.token = "zz".into();
        assert_eq!(
            inbox.offer(fp(1), "A", "10.0.0.2", &first, now),
            Err(Reject::Invalid),
            "a token that is not 64 hex digits"
        );
        let one = raw("Warm\u{0}-up");
        assert_eq!(
            inbox.offer(fp(1), "Sam\u{202E}", "10.0.0.2", &one, now),
            Ok(())
        );
        // The same offer again (same token, or same content) is dropped quietly.
        assert_eq!(inbox.offer(fp(1), "Sam", "10.0.0.2", &one, now), Ok(()));
        assert_eq!(
            inbox.offer(fp(1), "Sam", "10.0.0.2", &raw("Warm -up"), now),
            Ok(())
        );
        let pending = inbox.pending(now);
        assert_eq!(pending.len(), 1);
        assert_eq!(pending[0].title, "Warm -up");
        assert_eq!(pending[0].from_name, "Sam");
        let later = now + OFFER_LIFETIME;
        assert!(
            inbox.pending(later).is_empty(),
            "ten minutes and it is gone"
        );
    }

    #[test]
    fn a_few_offers_wait_and_a_sender_is_rate_limited() {
        let inbox = on();
        let now = Instant::now();
        for n in 0..MAX_PENDING {
            let from = fp(u8::try_from(n).unwrap() + 1);
            assert_eq!(
                inbox.offer(from, "A", "h", &raw(&format!("p{n}")), now),
                Ok(())
            );
        }
        assert_eq!(
            inbox.offer(fp(9), "A", "h", &raw("more"), now),
            Err(Reject::Full)
        );
        let busy = on();
        for n in 0..RATE_LIMIT {
            assert_eq!(
                busy.offer(fp(1), "A", "h", &raw(&format!("q{n}")), now),
                Ok(())
            );
        }
        assert_eq!(
            busy.offer(fp(1), "A", "h", &raw("q9"), now),
            Err(Reject::Rate)
        );
        let after = now + RATE_WINDOW;
        assert_eq!(busy.offer(fp(1), "A", "h", &raw("q9"), after), Ok(()));
    }

    #[test]
    fn a_blocked_device_never_reaches_the_queue_until_unblocked() {
        let inbox = on();
        let now = Instant::now();
        assert_eq!(inbox.offer(fp(1), "Sam", "h", &raw("a"), now), Ok(()));
        inbox.block(fp(1), "Sam");
        assert!(inbox.pending(now).is_empty(), "what it had waiting goes");
        assert_eq!(
            inbox.offer(fp(1), "Sam", "h", &raw("b"), now),
            Err(Reject::Blocked)
        );
        assert_eq!(inbox.blocked(), vec![(fp(1), "Sam".to_owned())]);
        inbox.unblock(&fp(1));
        assert_eq!(inbox.offer(fp(1), "Sam", "h", &raw("c"), now), Ok(()));
    }

    #[test]
    fn an_offer_token_serves_its_receiver_until_the_end_and_never_again() {
        let out = Outgoing::new();
        let now = Instant::now();
        let scope = Scope::Playlists(vec!["k".into()]);
        let (id, token) = out.add(scope.clone(), fp(2), now);
        assert_eq!(out.scope_for(&token, &fp(2), now), Some(scope));
        assert_eq!(out.scope_for(&token, &fp(3), now), None, "another device");
        assert_eq!(
            out.scope_for(&new_token(), &fp(2), now),
            None,
            "another token"
        );
        assert!(!out.answer(&token, &fp(3), "accept", "", now));
        assert!(out.answer(&token, &fp(2), "accept", "", now));
        assert!(
            out.answer(&token, &fp(2), "accept", "", now),
            "a cut connection reconnects"
        );
        assert!(out.any_live(now));
        assert!(out.answer(&token, &fp(2), "done", "", now));
        assert_eq!(out.scope_for(&token, &fp(2), now), None, "used");
        assert!(!out.any_live(now));
        assert_eq!(out.views(now)[0].state, OutState::Done);
        out.remove(id);
        assert_eq!(out.views(now), []);
    }

    #[test]
    fn declined_cancelled_and_expired_offers_give_nothing() {
        let out = Outgoing::new();
        let now = Instant::now();
        let (_, declined) = out.add(Scope::Mapping("m".into()), fp(2), now);
        assert!(out.answer(&declined, &fp(2), "decline", "", now));
        assert_eq!(out.scope_for(&declined, &fp(2), now), None);
        let (id, cancelled) = out.add(Scope::Mapping("m".into()), fp(2), now);
        out.cancel(id);
        assert_eq!(out.scope_for(&cancelled, &fp(2), now), None);
        let (_, old) = out.add(Scope::Mapping("m".into()), fp(2), now);
        let later = now + OFFER_LIFETIME;
        assert_eq!(out.scope_for(&old, &fp(2), later), None);
        assert!(
            out.views(later)
                .iter()
                .any(|v| v.state == OutState::Expired)
        );
        let (_, failing) = out.add(Scope::Mapping("m".into()), fp(2), later);
        assert!(out.answer(&failing, &fp(2), "failed", "no\u{0} controller", later));
        assert!(
            out.views(later)
                .iter()
                .any(|v| v.state == OutState::Failed("no controller".into()))
        );
        assert!(!out.answer(&failing, &fp(2), "bogus", "", later));
    }

    #[test]
    fn a_scope_reaches_only_what_was_put_in_it() {
        let playlists = Scope::Playlists(vec!["a".into(), "b".into()]);
        assert_eq!(playlists.playlists(), ["a", "b"]);
        assert!(!playlists.allows_mapping("a"));
        let mapping = Scope::Mapping("Table".into());
        assert_eq!(mapping.playlists(), Vec::<String>::new());
        assert!(mapping.allows_mapping("Table") && !mapping.allows_mapping("Other"));
    }
}

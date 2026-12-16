//! What the Fades Sync page says, in plain words, as pure functions so they
//! are tested here and the page only draws them.

use std::time::{Duration, SystemTime};

use fades_syncdata::{ImportPlan, IntakeReport, Progress};

use super::DeviceView;
use super::peers::Link;
use crate::i18n::tr;
use crate::wifi_sync::rules::{ago, group_digits};

/// Where the choice of what to sync stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Choice {
    /// Not made yet: nothing syncs.
    #[default]
    Unchosen,
    /// Made, and syncing switched off.
    Off,
    /// Made, and syncing on.
    On,
}

/// What the banner at the top of the page sums up.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Facts {
    /// Devices listed, and how many of them are connected now.
    pub devices: usize,
    pub connected: usize,
    /// How many of the listed devices are paused.
    pub paused: usize,
    /// Where the choice of what to sync stands.
    pub choice: Choice,
    /// A round runs.
    pub round: bool,
    /// Audio files here and in all, while some are coming.
    pub files: Option<(usize, usize)>,
    /// A sync waits for the person's answer to a question.
    pub asking: bool,
    /// Fades Sync could not start.
    pub error: Option<String>,
}

/// The banner: the state of the whole of Fades Sync in one line.
pub(crate) fn banner(f: &Facts) -> String {
    if let Some(error) = &f.error {
        return format!("{} {error}", tr("Not syncing:"));
    }
    if f.devices == 0 {
        return tr("Not syncing yet. Add a device below.").to_owned();
    }
    if f.choice != Choice::On {
        return tr("Sync is off.").to_owned();
    }
    if f.paused == f.devices {
        return tr("Paused. Resume a device below.").to_owned();
    }
    if f.asking {
        return tr("Waiting for your answer to a question.").to_owned();
    }
    if let Some((have, total)) = f.files {
        return format!(
            "{} {} {} {} {}",
            tr("Syncing…"),
            group_digits(have),
            tr("of"),
            group_digits(total),
            tr("files")
        );
    }
    if f.round {
        return tr("Syncing…").to_owned();
    }
    match f.connected {
        0 => tr("Waiting for your devices to connect.").to_owned(),
        1 => format!("{} · 1 {}", tr("Up to date"), tr("device connected")),
        n => format!(
            "{} · {} {}",
            tr("Up to date"),
            group_digits(n),
            tr("devices connected")
        ),
    }
}

/// How a device is connected, in a word or two.
pub(crate) fn connection(d: &DeviceView) -> &'static str {
    connection_at(d, SystemTime::now())
}

/// A device seen this recently is being reconnected to, not gone: a short
/// drop (a screen that locked, a route change) heals within seconds.
const RECENTLY_SEEN: Duration = Duration::from_secs(30);

/// `connection` at a given time (pure, for tests): a device that was seen
/// under `RECENTLY_SEEN` ago and is offline reads "Reconnecting…".
pub(crate) fn connection_at(d: &DeviceView, now: SystemTime) -> &'static str {
    if d.paused {
        return tr("Paused");
    }
    match d.state.link {
        Link::Local => tr("Local network"),
        Link::Direct => tr("Direct"),
        Link::Relay => tr("Relay"),
        Link::Offline => match d.state.last_seen {
            Some(at) if now.duration_since(at).is_ok_and(|age| age < RECENTLY_SEEN) => {
                tr("Reconnecting…")
            }
            _ => tr("Not connected"),
        },
    }
}

/// What a device is doing: its audio coming (`audio`), a round running with
/// it (`syncing`), up to date and since when, or when it was last seen.
pub(crate) fn device_line(
    d: &DeviceView,
    chosen: bool,
    audio: Option<&str>,
    syncing: bool,
    now: SystemTime,
) -> String {
    let since = |at: SystemTime| ago(now.duration_since(at).unwrap_or_default());
    if d.paused {
        return tr("Paused: nothing is exchanged.").to_owned();
    }
    if !chosen {
        return tr("Not syncing.").to_owned();
    }
    if let Some(line) = audio {
        return line.to_owned();
    }
    // A round is running: not up to date, whatever the last one said.
    if syncing && d.state.link != Link::Offline {
        return tr("Connected, syncing…").to_owned();
    }
    match (d.state.link, d.state.up_to_date, d.state.synced_at) {
        (Link::Offline, ..) => match d.state.last_seen {
            Some(at) => format!("{} {}", tr("Last seen"), since(at)),
            None => tr("Not seen yet").to_owned(),
        },
        (_, true, Some(at)) => format!("{}, {}", tr("Up to date"), since(at)),
        (_, true, None) => tr("Up to date").to_owned(),
        (_, false, _) => tr("Connected, syncing…").to_owned(),
    }
}

/// What a guest's card says of the sharing, both ways: the playlists this
/// library shares with it and those it shares here, or that nothing is
/// shared either way yet.
pub(crate) fn guest_line(d: &DeviceView) -> String {
    if d.paused {
        return tr("Paused: nothing is shared.").to_owned();
    }
    let name = super::device_shares::short_name(&shown_name(&d.name, &d.id));
    let ours = d.guest.as_ref().map_or(0, |g| g.shares.len());
    let theirs = d.theirs.iter().filter(|t| t.accepted == Some(true)).count();
    let count = |n: usize| match n {
        1 => format!("1 {}", tr("playlist")),
        n => format!("{} {}", group_digits(n), tr("playlists")),
    };
    match (ours, theirs) {
        (0, 0) => tr("Nothing is shared with this device yet.").to_owned(),
        (n, 0) => format!("{} {}", tr("You share"), count(n)),
        (0, n) => format!("{name} {} {}", tr("shares"), count(n)),
        (o, t) => format!(
            "{} {} · {name} {} {}",
            tr("You share"),
            count(o),
            tr("shares"),
            count(t)
        ),
    }
}

/// A device's name, or the start of its ID while it has none.
pub(crate) fn shown_name(name: &str, id: &str) -> String {
    if name.is_empty() {
        id.chars().take(7).collect()
    } else {
        name.to_owned()
    }
}

/// What a round is doing.
pub(crate) fn progress(p: &Progress) -> String {
    match p {
        Progress::Exporting => tr("Writing this library's changes…").to_owned(),
        Progress::Exported { lines } => {
            format!("{} {}", group_digits(*lines), tr("changes written"))
        }
        Progress::Waiting { .. } => tr("Exchanging with the other devices…").to_owned(),
        Progress::Importing => tr("Taking in the other devices' changes…").to_owned(),
        Progress::Imported {
            changed, issues, ..
        } => {
            let left_out = if *issues > 0 {
                format!(", {} {}", group_digits(*issues), tr("files left out"))
            } else {
                String::new()
            };
            format!(
                "{} {}{left_out}",
                group_digits(*changed),
                tr("changes taken in")
            )
        }
        Progress::NeedsConfirm(_) => tr("Waiting for your answer").to_owned(),
        Progress::SettingsApplied { changes } => {
            format!("{} {}", group_digits(*changes), tr("settings taken in"))
        }
        Progress::Done => tr("Done").to_owned(),
        Progress::Failed(why) => format!("{} {why}", tr("Not finished:")),
    }
}

/// The question before an import that would remove a lot. `copies`: this
/// device keeps a copy of the library first.
pub(crate) fn plan_question(plan: &ImportPlan, friend: &str, copies: bool) -> String {
    if plan.friend.is_some() {
        return format!(
            "{friend} {} {} {}. {}",
            tr("removed"),
            group_digits(plan.would_remove.entries_removed),
            tr("playlist entries"),
            tr("Remove them here too?")
        );
    }
    let fx = &plan.would_remove;
    let mut parts = Vec::new();
    for (n, what) in [
        (fx.tracks_removed, "tracks"),
        (fx.nodes_removed, "playlists and folders"),
        (fx.entries_removed, "playlist entries"),
        (fx.plays_removed, "history plays"),
    ] {
        if n > 0 {
            parts.push(format!("{} {}", group_digits(n), tr(what)));
        }
    }
    let ask = if copies {
        tr("A copy of this library is kept first. Remove them here too?")
    } else {
        tr("Remove them here too?")
    };
    format!(
        "{} {} ({} {}). {ask}",
        tr("Your other devices removed"),
        parts.join(", "),
        group_digits(plan.rows_before),
        tr("rows in this library now"),
    )
}

/// What the log says of one round's intake from a guest.
pub(crate) fn intake_lines(report: &IntakeReport, name: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = |count: usize, what: &str| {
        if count > 0 {
            out.push(format!("{name}: {} {}", group_digits(count), tr(what)));
        }
    };
    line(report.changes, "changes taken");
    line(report.tracks, "new tracks");
    line(report.linked, "audio files added");
    line(report.dropped, "changes refused");
    out
}

/// "<name> wants to connect" (the short ID while it gave no name).
pub(crate) fn request_title(request: &super::pending::Request) -> String {
    let short = request.id.short_text();
    let who = if request.name.is_empty() {
        format!("{} {short}", tr("Device"))
    } else {
        format!("{} ({short})", request.name)
    };
    format!("{who} {}", tr("wants to connect"))
}

/// The question about a device that asked to connect.
pub(crate) fn request_question(request: &super::pending::Request) -> String {
    let what = if request.said == Some(super::guests::Role::Someone) {
        "It lists this device as someone else's, so it can only be someone else's here. It gets nothing until you tick the playlists to share with it."
    } else {
        "Choose what it is. One of your own devices gets what you tick for it on its card. Someone else's gets nothing until you tick the playlists to share with it. It gets nothing until you accept."
    };
    format!("{}. {}", request_title(request), tr(what))
}

/// The words of the button that accepts a device in `role`.
pub(crate) fn accept_label(role: super::guests::Role) -> &'static str {
    match role {
        super::guests::Role::Me => "Accept as my own device",
        super::guests::Role::Someone => "Accept as someone else's",
    }
}

/// What a card says when the roles differ (see `roles`): `here` is the
/// role picked on this device, `name` the other one's.
pub(crate) fn roles_differ(here: super::guests::Role, name: &str) -> String {
    let says = match here {
        super::guests::Role::Me => {
            "lists this device as someone else's. Only the playlists it shares come, after you accept them."
        }
        super::guests::Role::Someone => {
            "lists this device as its own. Nothing of its library comes."
        }
    };
    format!("{} {name} {}", tr("Roles differ:"), tr(says))
}

#[cfg(test)]
mod tests {

    use fades_syncdata::project::Effects;

    use super::*;
    use crate::sync_host::peers::DeviceState;

    fn device(link: Link, last_seen: Option<SystemTime>, paused: bool) -> DeviceView {
        DeviceView {
            id: String::new(),
            name: "Studio Mac".into(),
            paused,
            address: String::new(),
            state: DeviceState {
                link,
                last_seen,
                up_to_date: true,
                ..DeviceState::default()
            },
            why: Vec::new(),
            guest: None,
            theirs: Vec::new(),
            roles_differ: None,
        }
    }

    #[test]
    fn a_device_says_how_it_is_connected_and_what_it_does() {
        let now = SystemTime::UNIX_EPOCH + Duration::from_secs(10_000);
        let then = now - Duration::from_secs(120);
        let relay = device(Link::Relay, Some(now), false);
        assert_eq!(connection(&relay), "Relay");
        assert_eq!(
            connection(&device(Link::Local, None, false)),
            "Local network"
        );
        assert_eq!(connection(&device(Link::Direct, None, false)), "Direct");
        assert_eq!(
            connection(&device(Link::Offline, None, false)),
            "Not connected"
        );
        assert_eq!(connection(&device(Link::Local, None, true)), "Paused");
        let just = now - Duration::from_secs(5);
        assert_eq!(
            connection_at(&device(Link::Offline, Some(just), false), now),
            "Reconnecting…"
        );
        assert_eq!(
            connection_at(
                &device(Link::Offline, Some(now - Duration::from_secs(31)), false),
                now
            ),
            "Not connected"
        );
        let mut synced = relay.clone();
        synced.state.synced_at = Some(then);
        assert_eq!(
            device_line(&synced, true, None, false, now),
            "Up to date, 2 min ago"
        );
        assert_eq!(
            device_line(&synced, true, Some("Receiving audio 12 of 340"), false, now),
            "Receiving audio 12 of 340"
        );
        assert!(device_line(&synced, false, None, false, now).starts_with("Not syncing"));
        assert_eq!(
            device_line(&synced, true, None, true, now),
            "Connected, syncing…",
            "a running round beats the last one's up to date"
        );
        let old = now - Duration::from_secs(600);
        assert_eq!(
            device_line(
                &device(Link::Offline, Some(old), false),
                true,
                None,
                false,
                now
            ),
            "Last seen 10 min ago"
        );
        assert_eq!(
            device_line(&device(Link::Offline, None, false), true, None, false, now),
            "Not seen yet"
        );
        assert!(
            device_line(&device(Link::Local, None, true), true, None, false, now)
                .starts_with("Paused")
        );
        assert_eq!(shown_name("", "ABCDEFGHIJ"), "ABCDEFG");
        assert_eq!(shown_name("iPad", "ABCDEFGHIJ"), "iPad");
    }

    #[test]
    fn the_banner_says_where_things_stand() {
        let base = Facts {
            devices: 1,
            connected: 1,
            choice: Choice::On,
            ..Facts::default()
        };
        assert_eq!(banner(&base), "Up to date · 1 device connected");
        let two = Facts {
            devices: 3,
            connected: 2,
            ..base.clone()
        };
        assert_eq!(banner(&two), "Up to date · 2 devices connected");
        let files = Facts {
            files: Some((12, 340)),
            round: true,
            ..base.clone()
        };
        assert_eq!(banner(&files), "Syncing… 12 of 340 files");
        let round = Facts {
            round: true,
            ..base.clone()
        };
        assert_eq!(banner(&round), "Syncing…");
        let none = Facts {
            devices: 0,
            ..base.clone()
        };
        assert_eq!(banner(&none), "Not syncing yet. Add a device below.");
        let unchosen = Facts {
            choice: Choice::Unchosen,
            ..base.clone()
        };
        assert_eq!(banner(&unchosen), "Sync is off.");
        let off = Facts {
            choice: Choice::Off,
            ..base.clone()
        };
        assert_eq!(banner(&off), "Sync is off.");
        let away = Facts {
            connected: 0,
            ..base.clone()
        };
        assert_eq!(banner(&away), "Waiting for your devices to connect.");
        let paused = Facts {
            paused: 1,
            ..base.clone()
        };
        assert_eq!(banner(&paused), "Paused. Resume a device below.");
        let broken = Facts {
            error: Some("no port".into()),
            ..base
        };
        assert_eq!(banner(&broken), "Not syncing: no port");
    }

    #[test]
    fn the_question_names_what_would_go() {
        let plan = ImportPlan {
            rows_before: 3000,
            would_remove: Effects {
                tracks_removed: 250,
                entries_removed: 12,
                ..Effects::default()
            },
            reason: String::new(),
            friend: None,
        };
        let text = plan_question(&plan, "", true);
        assert!(text.contains("A copy of this library"), "{text}");
        let none = plan_question(&plan, "", false);
        assert!(!none.contains("copy"), "{none}");
        assert!(none.ends_with("Remove them here too?"), "{none}");
        assert!(text.contains("250 tracks, 12 playlist entries"), "{text}");
        assert!(text.contains("3,000 rows"), "{text}");
        assert!(!text.contains("history"), "{text}");
    }

    #[test]
    fn a_request_names_the_device_and_its_short_id() {
        let id = fades_bep::DeviceId::from_bytes([3; 32]);
        let mut request = crate::sync_host::pending::Request {
            id,
            name: "iPad".into(),
            address: String::new(),
            at: SystemTime::UNIX_EPOCH,
            said: None,
        };
        let text = request_question(&request);
        assert!(text.contains("Choose what it is"), "{text}");
        let someone = crate::sync_host::pending::Request {
            said: Some(crate::sync_host::guests::Role::Someone),
            ..request.clone()
        };
        assert!(
            request_question(&someone).contains("can only be someone else's"),
            "the other side's choice is said"
        );
        assert!(
            text.starts_with(&format!("iPad ({}) wants to connect.", id.short_text())),
            "{text}"
        );
        request.name.clear();
        assert!(
            request_question(&request).starts_with(&format!("Device {} wants", id.short_text()))
        );
    }

    #[test]
    fn a_guest_card_says_what_is_shared() {
        use crate::sync_host::guests::{Access, Guest, Share};
        let mut d = device(Link::Local, None, false);
        let mut guest = Guest::default();
        d.guest = Some(guest.clone());
        assert_eq!(guest_line(&d), "Nothing is shared with this device yet.");
        let share = |l: &str| Share {
            since: 0,
            list: l.into(),
            access: Access::Read,
        };
        let theirs = |accepted| crate::sync_host::offers::Theirs {
            list: "v".into(),
            since: 0,
            name: "vari bpm".into(),
            accepted,
        };
        // Only what it shares here, as on Salim's card.
        d.theirs = vec![theirs(Some(true)), theirs(None)];
        assert_eq!(guest_line(&d), "Studio Mac shares 1 playlist");
        guest.shares = vec![share("a")];
        d.guest = Some(guest.clone());
        assert_eq!(
            guest_line(&d),
            "You share 1 playlist · Studio Mac shares 1 playlist"
        );
        d.theirs.clear();
        guest.shares = vec![share("a"), share("b")];
        d.guest = Some(guest);
        assert_eq!(guest_line(&d), "You share 2 playlists");
        d.paused = true;
        assert!(guest_line(&d).starts_with("Paused"));
    }

    #[test]
    fn progress_reads_plainly() {
        assert_eq!(
            progress(&Progress::Imported {
                files: 2,
                changed: 1200,
                issues: 1
            }),
            "1,200 changes taken in, 1 files left out"
        );
        assert!(progress(&Progress::Failed("cut".into())).ends_with("cut"));
    }
}

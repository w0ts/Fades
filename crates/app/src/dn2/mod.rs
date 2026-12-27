//! An Overbridge box as a deck: offered while one is on USB in its
//! Overbridge mode (or a Digitone II's MIDI port is there: Fades may switch
//! a Wishes box to that mode), its audio taken over USB by Fades itself.
//! Its main is the channel's sound. A Digitone II also has its four track
//! groups as stems and follows the master clock (the deck's play starts it
//! on the next bar, pause stops it), or leads it as the master deck
//! (`master`); when it runs Wishes, its cue mix plays in the headphones.
//!
//! An FM-1 comes in as an audio input: it has stems too, mixed by itself as
//! the deck's routes say (`fm1_matrix`), and follows the master clock through
//! its MIDI port (`fm1_line`).
//!
//! The `Watch` lists the boxes on USB; a `Session` per deck (a thread)
//! keeps a Wishes box in its Overbridge mode, opens the deck's box and
//! builds the engine's deck. A Digitone II's sound comes through the Wishes
//! daemon Fades runs (`dn2d_link`), every other box's through Fades' own
//! USB stream (`fades_dn2::usb::BoxStream`): `path_for`. One deck per box.
//! On macOS every supported box is offered; on Windows only the Digitone
//! II, through dn2d and the maker's driver (`plays_here`); on Linux nothing
//! is ever offered.

use fades_dn2::usb::BoxId;
use fades_engine::{Command, DECKS, DeckCommand};

use crate::i18n::tr;

pub mod box_settings;
#[cfg(any(target_os = "macos", windows))]
mod dn2d_link;
#[cfg(any(target_os = "macos", windows))]
pub mod editor;
pub mod editor_rules;
#[cfg(any(target_os = "macos", windows))]
pub mod firmware;
#[cfg(any(target_os = "macos", windows))]
mod fm1_files;
#[cfg(any(target_os = "macos", windows))]
mod fm1_line;
pub mod fm1_matrix;
#[cfg(any(target_os = "macos", windows, test))]
mod fm1_setup;
#[cfg(any(target_os = "macos", windows))]
mod fm1_snapshot;
#[cfg(any(target_os = "macos", windows, test))]
mod fm1_ticks;
#[cfg(all(test, target_os = "macos"))]
mod follow_bench_tests;
pub mod line;
pub mod master;
#[cfg(any(target_os = "macos", windows))]
mod name_ask;
#[cfg(any(target_os = "macos", windows, test))]
pub mod phase_log;
#[cfg(any(target_os = "macos", windows))]
mod port;
#[cfg(any(target_os = "macos", windows))]
pub mod recall_dn2d;
pub mod remembered;
#[cfg(any(target_os = "macos", windows))]
mod session;
pub mod snapshot_job;
#[cfg(any(target_os = "macos", windows, test))]
pub mod watch_log;

use snapshot_job::Work;

#[cfg(any(target_os = "macos", windows, test))]
/// Whether a MIDI port's name is a DN2's ("Elektron Digitone II", maybe
/// with a port number).
pub fn is_dn2_port(name: &str) -> bool {
    name.contains("Digitone II")
}

#[cfg(any(target_os = "macos", windows, test))]
/// The boxes a deck may play: those on USB, and a Digitone II not on USB
/// yet while its MIDI port is there (`dn2_port`; Fades switches a Wishes
/// box to its Overbridge mode, a stock one waits for its owner to).
pub fn offered_boxes(on_usb: Vec<BoxId>, dn2_port: bool) -> Vec<BoxId> {
    let mut boxes = on_usb;
    if dn2_port && !boxes.iter().any(BoxId::is_digitone_ii) {
        boxes.push(BoxId::digitone_ii());
    }
    boxes
}

/// The box's name in the picker; when another listed box is the same
/// model, the last four characters of its serial tell them apart.
pub fn box_label(id: &BoxId, boxes: &[BoxId], known: Option<&str>) -> String {
    let twin = boxes
        .iter()
        .any(|b| b.usb_pid == id.usb_pid && b.serial != id.serial);
    let name = remembered::display_name(id, known);
    if !twin || id.serial.is_empty() {
        return name;
    }
    let tail: String = {
        let chars: Vec<char> = id.serial.chars().collect();
        chars[chars.len().saturating_sub(4)..].iter().collect()
    };
    format!("{name} · {tail}")
}

#[cfg(any(target_os = "macos", windows, test))]
/// Deck `d`'s box, when the watch knows it better: a box chosen before it
/// was on USB (no serial) takes the serial of the one that came.
fn known(chosen: &BoxId, boxes: &[BoxId]) -> Option<BoxId> {
    if !chosen.serial.is_empty() {
        return None;
    }
    boxes
        .iter()
        .find(|b| !b.serial.is_empty() && chosen.matches(b))
        .cloned()
}

/// What becomes of a command for deck `d` when the deck is a DN2 deck: its
/// play, pause and toggle start and stop the DN2 (`playing` follows);
/// anything else for the deck passes as it is (it finds no track there).
pub fn translate(command: Command, dn2: [bool; DECKS], playing: &mut [bool; DECKS]) -> Command {
    let Command::Deck(d, deck_command) = &command else {
        return command;
    };
    let d = *d;
    if d >= DECKS || !dn2[d] {
        return command;
    }
    let on = match deck_command {
        DeckCommand::Play => true,
        DeckCommand::Pause => false,
        DeckCommand::TogglePlay => !playing[d],
        _ => return command,
    };
    playing[d] = on;
    Command::Dn2Play(d, on)
}

/// What the deck shows about its DN2.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Link {
    #[default]
    Off,
    /// Switching the DN2's mode, opening the box's audio.
    #[cfg(any(target_os = "macos", windows, test))]
    Starting(String),
    /// Its sound comes in.
    Playing,
    /// Something is in the way, in plain words.
    #[cfg(any(target_os = "macos", windows, test))]
    Trouble(String),
}

/// Who says which stem an FM-1's sources go to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Routing {
    /// The FM-1's own setting.
    #[default]
    OnBox,
    /// The deck (`fm1_matrix`), while the FM-1 lets it.
    #[cfg(any(target_os = "macos", windows))]
    InFades,
}

/// How a deck's box's sound reaches Fades.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Path {
    /// Through the Wishes daemon Fades runs on a thread of its own, as the
    /// Wishes app and plugin do: a Digitone II.
    Dn2d,
    /// Fades' own USB stream: every other Overbridge box.
    Usb,
    /// An ordinary audio input of the computer: an FM-1.
    Input,
}

/// The path of the box `id`'s sound.
pub fn path_for(id: &BoxId) -> Path {
    if id.is_digitone_ii() {
        Path::Dn2d
    } else if id.is_fm1() {
        Path::Input
    } else {
        Path::Usb
    }
}

#[cfg(any(target_os = "macos", windows))]
/// Whether this system streams a box over Fades' own USB path (macOS):
/// elsewhere only the boxes dn2d reaches (a Digitone II) can play.
pub const OWN_USB: bool = cfg!(target_os = "macos");

#[cfg(any(target_os = "macos", windows, test))]
/// Whether a deck may play the box `id` on a system with (`own_usb`) or
/// without Fades' own USB stream: there any box but those on that path.
pub fn plays_here(id: &BoxId, own_usb: bool) -> bool {
    own_usb || path_for(id) != Path::Usb
}

#[cfg(any(target_os = "macos", windows, test))]
/// What the deck says while another program holds its DN2 (it plays it
/// here by itself once that program lets it go).
pub fn held_by(holder: &str) -> Link {
    Link::Trouble(tr("{holder} holds the DN2: quit it to play it here").replace("{holder}", holder))
}

/// What a deck's view knows of the DN2s.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DeckDn2 {
    /// The deck's DN2, while it is a DN2 deck.
    pub look: Option<Look>,
    /// A DN2 is plugged in: the layout panel offers the DN2 deck type.
    pub offered: bool,
}

/// What a DN2 deck's view shows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Look {
    pub link: Link,
    pub playing: bool,
    /// The box's name once its audio is open; empty until then.
    pub name: String,
    /// The deck's box, and every box plugged in (the deck's picker shows
    /// when there are several).
    pub chosen: Option<BoxId>,
    pub boxes: Vec<BoxId>,
    /// The boxes plugged in were looked at (`boxes` is no guess).
    pub listed: bool,
    /// The boxes' own names, once read (`remembered::display_name`).
    pub device_names: remembered::Names,
    /// The box runs Wishes: its input pair is its cue mix.
    pub wishes: bool,
    /// Where an FM-1's sources are routed.
    pub routing: Routing,
    /// The box's settings (the app's, `App::poll_dn2`).
    pub settings: box_settings::BoxSettings,
    /// What the box's sound waits for before it is heard, while the
    /// engine's deck runs (`App::poll_dn2`).
    pub latency: Option<box_settings::LatencyParts>,
    /// The box's device type for its snapshots, once Fades knows what it
    /// runs.
    pub device_type: Option<String>,
    /// The deck's box for its snapshots, once Fades knows what it runs
    /// (the library's `Runtime::deck_box`).
    pub deck_box: Option<crate::snapshots::rules::DeckBox>,
    /// The deck's snapshot work.
    pub snapshot: Work,
    /// The snapshot last loaded onto the box, while it is the box's
    /// project.
    pub loaded: Option<String>,
}

/// A DN2 deck's title: the snapshot loaded onto its box after the box's
/// device type ("Wishes · Set A"), else the box's own name (`known`, read
/// from it), else its name once its audio is open, else the box chosen,
/// else the deck type.
pub fn deck_title(
    loaded: Option<&str>,
    device_type: Option<&str>,
    name: &str,
    chosen: Option<&BoxId>,
    known: Option<&str>,
) -> String {
    let own = known.map(str::trim).filter(|n| !n.is_empty());
    let shown = own.or((!name.is_empty()).then_some(name));
    let chosen_name = chosen.map(|c| remembered::display_name(c, known));
    let box_name = device_type
        .filter(|t| !t.is_empty())
        .or(shown)
        .or(chosen_name.as_deref());
    if let Some(snapshot) = loaded.filter(|s| !s.is_empty()) {
        match box_name {
            Some(b) => format!("{b} · {snapshot}"),
            None => snapshot.to_string(),
        }
    } else if let Some(shown) = shown {
        shown.to_string()
    } else if let Some(chosen) = chosen_name {
        chosen
    } else {
        tr("Overbridge").to_string()
    }
}

impl Look {
    /// Whether a snapshot can be saved now: the box plays and has them,
    /// what it runs is known, no snapshot work runs.
    pub fn can_save(&self) -> bool {
        self.link == Link::Playing && self.device_type.is_some() && !self.snapshot.busy()
    }

    /// The box's snapshots have not been tried (every box but the
    /// Digitone II).
    pub fn untried(&self) -> bool {
        self.chosen
            .as_ref()
            .is_some_and(|c| crate::snapshots::rules::untried(c.usb_pid))
    }
}

impl Look {
    /// What the deck is to a snapshot carried over it: without its box
    /// plugged in, then while the box is asked what it runs, then its box.
    pub fn drop_deck(&self) -> crate::snapshots::rules::DropDeck {
        use crate::snapshots::rules::DropDeck;
        let plugged = self
            .chosen
            .as_ref()
            .is_some_and(|c| self.boxes.iter().any(|b| c.matches(b)));
        match &self.deck_box {
            _ if !plugged => DropDeck::NoBox,
            None if self.lacks_snapshots() => DropDeck::NoSnapshots,
            None => DropDeck::Asking,
            Some(b) => DropDeck::Box(b.clone()),
        }
    }

    /// Whether the deck has the box's tracks as its four stems: a Digitone
    /// II (its track groups) and an FM-1 (its channels); another box plays
    /// its main alone.
    pub fn groups(&self) -> bool {
        self.chosen.as_ref().is_some_and(has_stems)
    }

    /// Whether the box follows the master clock, with its starts and its
    /// routes in the settings: a Digitone II and an FM-1.
    pub fn follows(&self) -> bool {
        self.groups()
    }

    /// Whether the box plays through an audio input: it has no USB transfer
    /// size to pick.
    pub fn on_input(&self) -> bool {
        self.chosen
            .as_ref()
            .is_some_and(|c| path_for(c) == Path::Input)
    }

    /// The box plays, and its firmware (an FM-1's) has no snapshots.
    pub fn lacks_snapshots(&self) -> bool {
        self.on_input() && self.link == Link::Playing && self.deck_box.is_none()
    }

    /// The names and colours of the deck's stems.
    pub fn stems(&self) -> Vec<fades_formats::stem::StemInfo> {
        if self.on_input() {
            named_stems(INPUT_STEMS)
        } else {
            named_stems(GROUP_STEMS)
        }
    }

    /// The deck's title (`deck_title`).
    pub fn title(&self) -> String {
        deck_title(
            self.loaded.as_deref(),
            self.device_type.as_deref(),
            &self.name,
            self.chosen.as_ref(),
            self.chosen
                .as_ref()
                .and_then(|c| remembered::known(&self.device_names, c)),
        )
    }

    /// What the deck says while its box is not plugged in; none while it
    /// is there. Its controls are greyed then.
    pub fn absent(&self) -> Option<String> {
        remembered::not_connected(
            self.chosen.as_ref(),
            &self.boxes,
            self.listed,
            &self.device_names,
        )
    }

    /// The line under the deck's title: only while the box is not
    /// playing yet or something is in the way (first: it is not plugged
    /// in).
    pub fn text(&self) -> String {
        if let Some(absent) = self.absent() {
            return absent;
        }
        match &self.link {
            Link::Off | Link::Playing => String::new(),
            #[cfg(any(target_os = "macos", windows, test))]
            Link::Starting(what) | Link::Trouble(what) => what.clone(),
        }
    }
}

/// Whether the box `id`'s tracks are the deck's four stems.
pub fn has_stems(id: &BoxId) -> bool {
    id.is_digitone_ii() || id.is_fm1()
}

/// A Digitone II's four track groups.
const GROUP_STEMS: [&str; fades_engine::STEMS] =
    ["Tracks 1-4", "Tracks 5-8", "Tracks 9-12", "Tracks 13-16"];
/// An FM-1's channels as it sends them unless its owner routed them
/// otherwise on it.
const INPUT_STEMS: [&str; fades_engine::STEMS] = ["Track 1", "Track 2", "Track 3", "Drums"];

/// The deck's stems by these names, in the colours of the separated stems.
fn named_stems(names: [&str; fades_engine::STEMS]) -> Vec<fades_formats::stem::StemInfo> {
    fades_encode::generated_stems()
        .into_iter()
        .zip(names)
        .map(|(stem, name)| fades_formats::stem::StemInfo {
            name: tr(name).to_string(),
            color: stem.color,
        })
        .collect()
}

/// The Overbridge decks at run time.
#[derive(Debug, Default)]
pub struct Runtime {
    /// The boxes plugged in (`offered_boxes`).
    boxes: Vec<BoxId>,
    /// The boxes plugged in were looked at once at least.
    listed: bool,
    /// The boxes' own names, once read from them or remembered.
    device_names: remembered::Names,
    /// Each Overbridge deck's box.
    chosen: [Option<BoxId>; DECKS],
    /// The box each deck played last, kept after it turns another type.
    last: [Option<BoxId>; DECKS],
    /// Which decks were told to have no box (`pick`).
    pub without: [bool; DECKS],
    /// Which decks are DN2 decks.
    pub decks: [bool; DECKS],
    /// Whether each DN2 deck's sequencer runs.
    pub playing: [bool; DECKS],
    pub links: [Link; DECKS],
    /// Each deck's box name, once its audio is open.
    names: [String; DECKS],
    /// Each deck's box runs Wishes (its session found out).
    wishes: [bool; DECKS],
    /// Where the decks' FM-1s are routed.
    routing: [Routing; DECKS],
    /// What each deck's box runs, once known (for its snapshots).
    facts: [Option<crate::snapshots::Facts>; DECKS],
    /// Each deck's snapshot work.
    work: [Work; DECKS],
    /// The snapshot last loaded onto each deck's box.
    loaded: [Option<String>; DECKS],
    #[cfg(any(target_os = "macos", windows))]
    jobs: [Option<snapshot_job::Job>; DECKS],
    /// The folder of the dn2d a Digitone II's snapshot work goes through
    /// (`None`: Fades' own, in its usual place). The tests' runtime runs
    /// snapshot work only when it has one (a fake DN2's).
    #[cfg(any(target_os = "macos", windows))]
    dn2d_dir: Option<std::path::PathBuf>,
    /// The work the tests' runtime was asked for (it starts none).
    #[cfg(test)]
    asked: Vec<(usize, snapshot_job::Ask)>,
    /// A snapshot was saved since the last look: the library lists it.
    saved: bool,
    /// The settings each deck's engine deck has (sent again with every
    /// deck built).
    tunings: [Option<fades_engine::dn2_deck::Tuning>; DECKS],
    /// The USB transfer size (blocks) and safety buffer (ms) each deck's
    /// session was asked for; a new session opens its box once it has them.
    transfers: [Option<(usize, f32)>; DECKS],
    /// The routes each deck's FM-1 was last sent.
    matrices: [Option<fm1_matrix::Matrix>; DECKS],
    #[cfg(any(target_os = "macos", windows))]
    watch: Option<port::Watch>,
    #[cfg(any(target_os = "macos", windows))]
    sessions: [Option<session::Session>; DECKS],
    /// The output the decks were built for (rate, usual block).
    #[cfg(any(target_os = "macos", windows))]
    output: Option<(u32, u32)>,
    /// Never looks at USB or the MIDI ports nor starts a session: the tests' app,
    /// which must not touch a DN2 that is plugged in.
    detached: bool,
    /// The tests' stand-ins for the decks' DN2 MIDI ports.
    #[cfg(test)]
    test_lines: [Option<std::sync::Arc<dyn line::Dn2Line>>; DECKS],
}

impl Runtime {
    /// The tests' runtime: no watch, no sessions; `plugged` says whether a
    /// DN2 is offered.
    #[cfg(test)]
    pub fn detached(plugged: bool) -> Self {
        let boxes = if plugged { &["Digitone II"][..] } else { &[] };
        Self::detached_with(boxes)
    }

    /// The tests' runtime with these boxes plugged in, by their names in
    /// the table (no serial).
    #[cfg(test)]
    pub fn detached_with(boxes: &[&str]) -> Self {
        let boxes: Vec<BoxId> = boxes
            .iter()
            .map(|name| {
                let model = fades_dn2::usb::devices::DEVICES
                    .iter()
                    .find(|d| d.name == *name)
                    .expect("a box of the table");
                BoxId {
                    usb_pid: model.pid,
                    serial: String::new(),
                    name: model.name.to_string(),
                }
            })
            .collect();
        Self::detached_with_ids(boxes)
    }

    /// The tests' runtime with a Digitone II plugged in whose snapshot work
    /// goes through the dn2d in `dir` (a fake DN2's).
    #[cfg(all(test, any(target_os = "macos", windows)))]
    pub fn detached_on_dn2d(dir: std::path::PathBuf) -> Self {
        Self {
            dn2d_dir: Some(dir),
            ..Self::detached(true)
        }
    }

    /// The tests' runtime with these boxes plugged in.
    #[cfg(test)]
    pub fn detached_with_ids(boxes: Vec<BoxId>) -> Self {
        Self {
            boxes,
            listed: true,
            detached: true,
            ..Self::default()
        }
    }

    /// Every box is unplugged.
    #[cfg(test)]
    pub fn unplug(&mut self) {
        self.boxes.clear();
    }

    /// Whether an Overbridge deck plays its box: the box's sound streams
    /// in and the deck is started. It counts as a playing deck (the audio
    /// device is kept).
    pub fn sounding(&self) -> bool {
        (0..DECKS).any(|d| self.decks[d] && self.playing[d] && self.links[d] == Link::Playing)
    }

    /// The first deck whose box runs Wishes, and its DN2's MIDI port.
    pub fn wishes_line(&self) -> Option<(usize, std::sync::Arc<dyn line::Dn2Line>)> {
        (0..DECKS)
            .filter(|&d| self.decks[d] && self.wishes[d])
            .find_map(|d| self.line(d).map(|l| (d, l)))
    }

    #[cfg_attr(
        not(any(target_os = "macos", windows, test)),
        expect(
            clippy::unused_self,
            reason = "no box has a MIDI port here: the same call as where a session has one"
        )
    )]
    fn line(&self, d: usize) -> Option<std::sync::Arc<dyn line::Dn2Line>> {
        #[cfg(test)]
        if let Some(l) = &self.test_lines[d] {
            return Some(std::sync::Arc::clone(l));
        }
        #[cfg(any(target_os = "macos", windows))]
        if let Some(session) = &self.sessions[d] {
            return Some(session.line());
        }
        let _ = d;
        None
    }

    /// The tests' DN2 on deck `d`: its box runs Wishes, `line` is its port.
    #[cfg(test)]
    pub fn test_wishes_line(&mut self, d: usize, line: Option<std::sync::Arc<dyn line::Dn2Line>>) {
        self.wishes[d] = line.is_some();
        self.test_lines[d] = line;
    }

    /// A box is plugged in.
    pub fn available(&self) -> bool {
        !self.boxes.is_empty()
    }

    /// The app quits: every DN2 goes back to its own mode before the app
    /// is gone.
    #[cfg(any(target_os = "macos", windows))]
    pub fn leave(&mut self) {
        for session in self.sessions.iter_mut().filter_map(Option::take) {
            session.finish();
        }
    }

    /// Deck `d`'s look, while it is a DN2 deck.
    pub fn look(&self, d: usize) -> Option<Look> {
        (d < DECKS && self.decks[d]).then(|| Look {
            link: self.links[d].clone(),
            playing: self.playing[d],
            name: self.names[d].clone(),
            chosen: self.chosen[d].clone(),
            boxes: self.boxes.clone(),
            listed: self.listed,
            device_names: self.device_names.clone(),
            wishes: self.wishes[d],
            routing: self.routing[d],
            settings: box_settings::BoxSettings::default(),
            latency: None,
            device_type: self.device_type(d),
            deck_box: self.deck_box(d),
            snapshot: self.work[d].clone(),
            loaded: self.loaded[d].clone(),
        })
    }

    /// Deck `d`'s box: chosen, and whether it is a Digitone II running
    /// Wishes.
    pub fn chosen(&self, d: usize) -> Option<(&BoxId, bool)> {
        let id = self.chosen.get(d)?.as_ref()?;
        Some((id, self.wishes[d]))
    }

    /// Deck `d`'s box's device type, once Fades knows what it runs.
    pub fn device_type(&self, d: usize) -> Option<String> {
        self.deck_box(d).map(|b| b.device_type)
    }

    /// Deck `d`'s box for the library, once Fades knows what it runs.
    pub fn deck_box(&self, d: usize) -> Option<crate::snapshots::rules::DeckBox> {
        let id = self.chosen.get(d)?.as_ref()?;
        let facts = self.facts.get(d)?.as_ref()?;
        Some(crate::snapshots::rules::DeckBox {
            device_type: crate::snapshots::rules::device_type(id),
            wishes: facts.wishes,
        })
    }

    /// The device types of the boxes plugged in, for the library: each by
    /// its model.
    pub fn plugged_types(&self) -> Vec<String> {
        self.boxes
            .iter()
            .map(|b| {
                (0..DECKS)
                    .find(|&d| self.taken(d, b))
                    .and_then(|d| self.device_type(d))
                    .unwrap_or_else(|| b.name.clone())
            })
            .collect()
    }

    /// What deck `d`'s box runs, once known.
    pub fn facts(&self, d: usize) -> Option<&crate::snapshots::Facts> {
        self.facts.get(d)?.as_ref()
    }

    /// The tests' word of what deck `d`'s box runs (a session finds it
    /// out from the box).
    #[cfg(test)]
    pub fn set_facts(&mut self, d: usize, facts: Option<crate::snapshots::Facts>) {
        self.wishes[d] = facts.as_ref().is_some_and(|f| f.wishes);
        self.facts[d] = facts;
    }

    /// The work the tests' runtime was asked for.
    #[cfg(test)]
    pub fn asked(&self) -> &[(usize, snapshot_job::Ask)] {
        &self.asked
    }

    /// Whether deck `d` may start snapshot work: an Overbridge deck whose
    /// box plays, what it runs known, no work running.
    fn ready_for_work(&self, d: usize) -> Result<(BoxId, crate::snapshots::Facts), String> {
        let refuse = |text: &str| Err(tr(text).to_string());
        if d >= DECKS || !self.decks[d] {
            return refuse("The deck is no Overbridge deck.");
        }
        let Some(id) = self.chosen[d].clone() else {
            return refuse("The deck has no box playing.");
        };
        if self.links[d] != Link::Playing {
            return refuse("The box is not playing yet.");
        }
        let Some(facts) = self.facts[d].clone() else {
            return refuse("The box is still being asked what it runs: try again in a moment.");
        };
        if self.work[d].busy() {
            return refuse("The deck's snapshot work still runs.");
        }
        Ok((id, facts))
    }

    /// Saves deck `d`'s box's project as the snapshot `name` in `store`.
    pub fn save_snapshot(
        &mut self,
        d: usize,
        name: &str,
        store: &crate::snapshots::Store,
    ) -> Result<(), String> {
        let (id, facts) = self.ready_for_work(d)?;
        let saved_at = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |t| t.as_secs());
        let meta = snapshot_job::new_meta(name, &id, &facts, saved_at);
        self.start_work(
            d,
            id,
            snapshot_job::Ask::Save {
                meta: Box::new(meta),
                store: store.clone(),
            },
        );
        Ok(())
    }

    /// Loads the snapshot at `path` onto deck `d`'s box (asked and checked
    /// by the app before).
    pub fn load_snapshot(
        &mut self,
        d: usize,
        path: std::path::PathBuf,
        plan: crate::snapshots::LoadPlan,
    ) -> Result<(), String> {
        let (id, _) = self.ready_for_work(d)?;
        self.start_work(d, id, snapshot_job::Ask::Load { path, plan });
        Ok(())
    }

    /// Clears what deck `d`'s snapshot work said last.
    pub fn dismiss_snapshot_note(&mut self, d: usize) {
        if let Some(work) = self.work.get_mut(d)
            && !work.busy()
        {
            *work = Work::Idle;
        }
    }

    /// What deck `d`'s snapshot job told.
    #[cfg(any(target_os = "macos", windows, test))]
    pub fn take_told(&mut self, d: usize, told: snapshot_job::Told) {
        if d >= DECKS {
            return;
        }
        match told {
            #[cfg(any(target_os = "macos", windows))]
            snapshot_job::Told::Saved => self.saved = true,
            snapshot_job::Told::Work(work) => self.work[d] = work,
            snapshot_job::Told::Loaded(name) => self.loaded[d] = Some(name),
        }
    }

    /// Whether a snapshot was saved since the last call.
    pub fn take_saved(&mut self) -> bool {
        std::mem::take(&mut self.saved)
    }

    fn start_work(&mut self, d: usize, id: BoxId, ask: snapshot_job::Ask) {
        self.work[d] = Work::Busy {
            text: tr("Starting…").to_string(),
            fraction: None,
        };
        #[cfg(test)]
        self.asked.push((d, ask.clone()));
        #[cfg(any(target_os = "macos", windows))]
        {
            if self.detached && self.dn2d_dir.is_none() {
                return;
            }
            let via = match path_for(&id) {
                Path::Dn2d => snapshot_job::Via::Dn2d(
                    self.dn2d_dir.clone().unwrap_or_else(dn2d_link::dn2d_dir),
                ),
                #[cfg(target_os = "macos")]
                Path::Usb => snapshot_job::Via::Usb,
                #[cfg(windows)]
                Path::Usb => {
                    self.work[d] = Work::Trouble(tr("Snapshots need macOS for now.").to_string());
                    return;
                }
                Path::Input => {
                    // Its session does it: it has the box's one MIDI port.
                    match &mut self.sessions[d] {
                        Some(session) => session.snapshot(ask),
                        None => {
                            self.work[d] =
                                Work::Trouble(tr("The snapshot work stopped.").to_string());
                        }
                    }
                    return;
                }
            };
            self.jobs[d] = Some(snapshot_job::Job::start(id, ask, via));
        }
        #[cfg(not(any(target_os = "macos", windows)))]
        {
            if self.detached {
                return;
            }
            let _ = (id, ask);
            self.work[d] = Work::Trouble(tr("Snapshots need macOS for now.").to_string());
        }
    }

    /// The settings deck `d`'s engine deck was last sent.
    #[cfg(test)]
    pub fn tuning(&self, d: usize) -> Option<fades_engine::dn2_deck::Tuning> {
        self.tunings.get(d).copied().flatten()
    }

    /// The USB transfer size deck `d`'s session was last asked for.
    #[cfg(test)]
    pub fn transfer(&self, d: usize) -> Option<usize> {
        self.transfers
            .get(d)
            .copied()
            .flatten()
            .map(|(blocks, _)| blocks)
    }

    /// The path deck `d`'s box's sound takes, while the deck has a box
    /// (its session picks it the same way).
    #[cfg(test)]
    pub fn path(&self, d: usize) -> Option<Path> {
        self.chosen.get(d)?.as_ref().map(path_for)
    }

    /// What a session told about deck `d`'s box, as the tests tell it.
    #[cfg(test)]
    pub fn told_link(&mut self, d: usize, link: Link) {
        self.take_link(d, link);
    }

    /// What deck `d` shows about its box, from its session.
    #[cfg(any(target_os = "macos", windows, test))]
    fn take_link(&mut self, d: usize, link: Link) {
        if let Some(slot) = self.links.get_mut(d) {
            *slot = link;
        }
    }

    /// The tests' word that deck `d`'s box runs Wishes (a session finds
    /// it out from the box).
    #[cfg(test)]
    pub fn set_wishes(&mut self, d: usize, on: bool) {
        self.wishes[d] = on;
    }

    /// Deck `d`'s settings for the engine: the command when they changed.
    /// A new USB transfer size or safety buffer goes to the deck's session
    /// as well (a new transfer size opens its stream again).
    pub fn tune(&mut self, d: usize, tuning: fades_engine::dn2_deck::Tuning) -> Option<Command> {
        if d >= DECKS || !self.decks[d] || self.tunings[d] == Some(tuning) {
            return None;
        }
        self.tunings[d] = Some(tuning);
        let stream = (tuning.transfer_blocks, tuning.safety_ms);
        if self.transfers[d] != Some(stream) {
            self.transfers[d] = Some(stream);
            #[cfg(any(target_os = "macos", windows))]
            if let Some(session) = &mut self.sessions[d] {
                session.set_stream(stream.0, stream.1);
            }
        }
        Some(Command::Dn2Tune(d, tuning))
    }

    /// Deck `d`'s routes, for its FM-1: they go to its session when they
    /// changed.
    pub fn route(&mut self, d: usize, matrix: fm1_matrix::Matrix) {
        let fm1 = self
            .chosen
            .get(d)
            .is_some_and(|c| c.as_ref().is_some_and(BoxId::is_fm1));
        if !fm1 || self.matrices[d] == Some(matrix) {
            return;
        }
        self.matrices[d] = Some(matrix);
        #[cfg(any(target_os = "macos", windows))]
        if let Some(session) = &mut self.sessions[d] {
            session.set_matrix(matrix);
        }
    }

    /// The routes deck `d`'s FM-1 was last sent.
    #[cfg(test)]
    pub fn matrix(&self, d: usize) -> Option<fm1_matrix::Matrix> {
        self.matrices.get(d).copied().flatten()
    }

    /// The boxes whose decks send them the clock through their own MIDI
    /// ports, by the name in their ports'.
    pub fn driven_ports(&self) -> Vec<String> {
        (0..DECKS)
            .filter(|d| self.decks[*d])
            .filter_map(|d| self.chosen[d].as_ref().filter(|c| c.is_fm1()))
            .filter_map(|c| self.device_name(c).map(str::to_owned))
            .collect()
    }

    /// Once per frame: what the watch saw, what the sessions built. The
    /// commands for the engine are returned. `output`: the sound card's
    /// rate and usual block.
    #[cfg(any(target_os = "macos", windows))]
    pub fn poll(&mut self, output: Option<(u32, u32)>) -> Vec<Command> {
        let mut out = Vec::new();
        self.poll_boxes(output, &mut out);
        out
    }

    /// Makes deck `d` an Overbridge deck, or a track deck again. A new
    /// Overbridge deck takes the first box no other deck plays (else the
    /// first box). The commands for the engine are returned.
    pub fn set(&mut self, d: usize, on: bool) -> Vec<Command> {
        if d >= DECKS || self.decks[d] == on {
            return Vec::new();
        }
        let mut out = Vec::new();
        self.decks[d] = on;
        self.playing[d] = false;
        if on {
            out.push(Command::Deck(d, DeckCommand::Pause));
            out.push(Command::Deck(d, DeckCommand::Unload));
            let free = self
                .boxes
                .iter()
                .find(|b| !(0..DECKS).any(|o| o != d && self.taken(o, b)))
                .or_else(|| self.boxes.first())
                .filter(|_| !self.without[d])
                .cloned();
            out.extend(self.choose(d, free));
        } else {
            self.chosen[d] = None;
            self.without[d] = false;
            self.reset(d);
            out.push(Command::Dn2(d, None));
        }
        out
    }

    /// Deck `d` plays the box `id` (`None`: none yet). One deck per box
    /// (a box's audio is opened once, one deck follows the clock): a deck
    /// that played it becomes a track deck. The commands for the engine
    /// are returned.
    pub fn choose(&mut self, d: usize, id: Option<BoxId>) -> Vec<Command> {
        if d >= DECKS || !self.decks[d] {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(id) = &id {
            let others: Vec<usize> = (0..DECKS)
                .filter(|&o| self.taken(o, id) && o != d)
                .collect();
            for other in others {
                out.extend(self.set(other, false));
            }
        }
        if self.chosen[d] != id || id.is_none() {
            let had = self.chosen[d].is_some();
            self.chosen[d] = id;
            if let Some(id) = &self.chosen[d] {
                self.last[d] = Some(id.clone());
            }
            self.playing[d] = false;
            self.reset(d);
            if had {
                out.push(Command::Dn2(d, None));
            }
        }
        out
    }

    /// The box picked for deck `d`; with `None` it lets go of the one it has
    /// and takes none until one is picked: the box is free for another
    /// program. The commands for the engine are returned.
    pub fn pick(&mut self, d: usize, id: Option<BoxId>) -> Vec<Command> {
        let none = id.is_none();
        let out = self.choose(d, id);
        if d < DECKS {
            self.without[d] = none && self.decks[d];
        }
        out
    }

    /// The box deck `d` played last in this run, Overbridge deck or not
    /// now.
    pub fn last_box(&self, d: usize) -> Option<&BoxId> {
        self.last.get(d)?.as_ref()
    }

    /// The box `id`'s own name, once read (or remembered from before).
    pub fn device_name(&self, id: &BoxId) -> Option<&str> {
        remembered::known(&self.device_names, id)
    }

    /// The box `id`'s own name, as read from it. Where a box's name is
    /// read once its session talks to it, it is handed in here; the deck,
    /// its picker and its message show it from then on, and it is saved
    /// with the deck's box.
    pub fn set_device_name(&mut self, id: &BoxId, name: String) {
        let key = box_settings::key(id);
        if name.trim().is_empty() {
            self.device_names.remove(&key);
        } else {
            self.device_names.insert(key, name);
        }
    }

    /// The boxes plugged in.
    pub fn boxes(&self) -> &[BoxId] {
        &self.boxes
    }

    /// Whether a deck other than `d` plays the box `id`.
    pub fn taken_by_other(&self, d: usize, id: &BoxId) -> bool {
        (0..DECKS).any(|o| o != d && self.taken(o, id))
    }

    /// Whether deck `o` plays the box `id`.
    fn taken(&self, o: usize, id: &BoxId) -> bool {
        self.decks[o] && self.chosen[o].as_ref().is_some_and(|c| c.matches(id))
    }

    #[cfg(any(target_os = "macos", windows, test))]
    /// The watch's list is new: a deck's box chosen before it was on USB
    /// takes the serial of the one that came (its session goes on).
    fn take_boxes(&mut self, boxes: Vec<BoxId>) {
        for (chosen, last) in self.chosen.iter_mut().zip(self.last.iter_mut()) {
            if let Some(id) = chosen.as_ref().and_then(|c| known(c, &boxes)) {
                *last = Some(id.clone());
                *chosen = Some(id);
            }
        }
        for (chosen, loaded) in self.chosen.iter().zip(self.loaded.iter_mut()) {
            let there = chosen
                .as_ref()
                .is_some_and(|c| boxes.iter().any(|b| c.matches(b)));
            if !there {
                *loaded = None;
            }
        }
        self.boxes = boxes;
        self.listed = true;
    }

    /// Deck `d` starts again on its box (or stops, when it is no longer an
    /// Overbridge deck).
    fn reset(&mut self, d: usize) {
        self.links[d] = Link::Off;
        self.names[d].clear();
        self.wishes[d] = false;
        self.routing[d] = Routing::OnBox;
        self.facts[d] = None;
        self.work[d] = Work::Idle;
        self.loaded[d] = None;
        #[cfg(any(target_os = "macos", windows))]
        {
            self.jobs[d] = None;
        }
        self.tunings[d] = None;
        self.transfers[d] = None;
        self.matrices[d] = None;
        #[cfg(any(target_os = "macos", windows))]
        self.start_session(d, self.decks[d]);
    }
}

#[cfg(any(target_os = "macos", windows))]
impl Runtime {
    /// Starts deck `d`'s session (`on`, with a box) or ends it; a new one
    /// asks at once for a deck for the output already known.
    fn start_session(&mut self, d: usize, on: bool) {
        self.sessions[d] = None;
        if !on || self.detached || self.chosen[d].is_none() {
            return;
        }
        let mut session = session::Session::start(self.chosen[d].clone());
        if let Some((rate, block)) = self.output {
            session.want_deck(rate, block);
        }
        self.sessions[d] = Some(session);
        self.links[d] = Link::Starting(tr("Connecting to the box…").to_string());
    }

    /// What each deck's snapshot job told.
    fn poll_jobs(&mut self) {
        for d in 0..DECKS {
            let Some(job) = &self.jobs[d] else {
                continue;
            };
            let (told, gone) = job.told();
            for told in told {
                self.take_told(d, told);
            }
            if gone && self.work[d].busy() {
                self.work[d] = Work::Trouble(tr("The snapshot work stopped.").to_string());
            }
            if !self.work[d].busy() {
                self.jobs[d] = None;
            }
        }
    }

    fn poll_boxes(&mut self, output: Option<(u32, u32)>, out: &mut Vec<Command>) {
        self.poll_jobs();
        if self.detached {
            return;
        }
        let watch = self.watch.get_or_insert_with(port::Watch::start);
        if let Some(boxes) = watch.boxes() {
            self.take_boxes(boxes);
        }
        let output_changed = output != self.output;
        self.output = output;
        for d in 0..DECKS {
            let Some(session) = &mut self.sessions[d] else {
                continue;
            };
            if let Some((rate, block)) = output
                && output_changed
            {
                session.want_deck(rate, block);
            }
            for event in session.events() {
                self.take_event(d, event, out);
            }
        }
    }

    /// What deck `d`'s session told.
    fn take_event(&mut self, d: usize, event: session::Event, out: &mut Vec<Command>) {
        match event {
            session::Event::Link(link) => self.take_link(d, link),
            session::Event::Name(name) => self.names[d] = name,
            session::Event::DeviceName(told) => self.take_device_name(d, &told),
            session::Event::Wishes(on) => self.wishes[d] = on,
            session::Event::Routed(routing) => self.routing[d] = routing,
            session::Event::Facts(facts) => self.facts[d] = facts,
            session::Event::Deck(deck) => {
                out.push(Command::Dn2(d, Some(deck)));
                out.push(Command::Dn2Play(d, self.playing[d]));
                if let Some(tuning) = self.tunings[d] {
                    out.push(Command::Dn2Tune(d, tuning));
                }
                self.links[d] = Link::Playing;
            }
            session::Event::Told(told) => self.take_told(d, told),
            session::Event::NoDeck => {
                self.routing[d] = Routing::OnBox;
                out.push(Command::Dn2(d, None));
            }
        }
    }

    /// Deck `d`'s box told its own name: it shows from now on, and the
    /// model's again when the box says it has none.
    fn take_device_name(&mut self, d: usize, told: &str) {
        let Some(id) = self.chosen[d].clone() else {
            return;
        };
        let own = remembered::own_name(told, &id.name).unwrap_or_default();
        self.set_device_name(&id, own);
    }

    /// What a session tells once its box's own name is read, as the tests
    /// tell it.
    #[cfg(test)]
    pub fn told_device_name(&mut self, d: usize, told: &str) {
        let mut out = Vec::new();
        self.take_event(d, session::Event::DeviceName(told.to_owned()), &mut out);
    }

    /// What a session tells once its box's firmware is detected, as the
    /// tests tell it: whether it runs Wishes, then what it runs.
    #[cfg(test)]
    pub fn told_firmware(
        &mut self,
        d: usize,
        detected: firmware::Firmware,
        build: Option<&fades_dn2::wishes::buildinfo::BuildInfo>,
    ) {
        let mut out = Vec::new();
        let wishes = detected == firmware::Firmware::Wishes;
        self.take_event(d, session::Event::Wishes(wishes), &mut out);
        let facts = firmware::facts(detected, true, build);
        self.take_event(d, session::Event::Facts(facts), &mut out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_deck_at_a_time_is_a_dn2_deck() {
        let mut dn2 = Runtime::detached(true);
        let first = dn2.set(1, true);
        assert!(matches!(
            first[..],
            [
                Command::Deck(1, DeckCommand::Pause),
                Command::Deck(1, DeckCommand::Unload)
            ]
        ));
        let second = dn2.set(2, true);
        assert!(
            second.iter().any(|c| matches!(c, Command::Dn2(1, None))),
            "{second:?}"
        );
        assert_eq!(dn2.decks, [false, false, true, false]);
        assert!(dn2.look(1).is_none());
        assert!(dn2.look(2).is_some());
    }

    #[test]
    fn leaving_the_dn2_takes_the_engine_s_deck_away() {
        let mut dn2 = Runtime::detached(true);
        dn2.set(0, true);
        dn2.playing[0] = true;
        let off = dn2.set(0, false);
        assert!(matches!(off[..], [Command::Dn2(0, None)]));
        assert_eq!(dn2.playing, [false; DECKS]);
        assert!(dn2.set(0, false).is_empty(), "already a track deck");
    }

    fn id(usb_pid: u16, serial: &str, name: &str) -> BoxId {
        BoxId {
            usb_pid,
            serial: serial.into(),
            name: name.into(),
        }
    }

    #[test]
    fn a_carried_snapshot_sees_the_box_only_while_it_is_plugged_in() {
        use crate::snapshots::rules::{DeckBox, DropDeck};
        let dn2 = BoxId::digitone_ii();
        let known = DeckBox {
            device_type: "Digitone II".into(),
            wishes: true,
        };
        let look = |chosen: Option<BoxId>, boxes: Vec<BoxId>, deck_box| Look {
            chosen,
            boxes,
            deck_box,
            ..Look::default()
        };
        assert_eq!(
            look(None, vec![dn2.clone()], None).drop_deck(),
            DropDeck::NoBox
        );
        assert_eq!(
            look(Some(dn2.clone()), Vec::new(), Some(known.clone())).drop_deck(),
            DropDeck::NoBox,
            "chosen but unplugged"
        );
        assert_eq!(
            look(Some(dn2.clone()), vec![dn2.clone()], None).drop_deck(),
            DropDeck::Asking
        );
        assert_eq!(
            look(Some(dn2.clone()), vec![dn2], Some(known.clone())).drop_deck(),
            DropDeck::Box(known)
        );
    }

    #[test]
    fn only_a_digitone_ii_has_track_groups() {
        let look = |chosen: Option<BoxId>| Look {
            chosen,
            ..Look::default()
        };
        assert!(look(Some(BoxId::digitone_ii())).groups());
        assert!(!look(Some(id(0x0b2c, "D1", "Digitakt"))).groups());
        assert!(!look(None).groups(), "not before the box is known");
    }

    fn fm1() -> BoxId {
        id(fades_dn2::usb::fm1::PID, "S9", fades_dn2::usb::fm1::NAME)
    }

    #[test]
    fn an_fm1_has_stems_follows_the_clock_and_waits_for_its_firmware_s_snapshots() {
        let look = Look {
            chosen: Some(fm1()),
            link: Link::Playing,
            ..Look::default()
        };
        assert!(look.groups() && look.on_input());
        assert!(look.follows() && !look.can_save() && look.lacks_snapshots());
        let names: Vec<String> = look.stems().into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Track 1", "Track 2", "Track 3", "Drums"]);
    }

    #[test]
    fn a_dn2_s_port_offers_it_before_it_is_on_usb() {
        let syntakt = id(0x0b4a, "S1", "Syntakt");
        assert_eq!(
            offered_boxes(vec![syntakt.clone()], true),
            [syntakt.clone(), BoxId::digitone_ii()]
        );
        let dn2 = id(0x0b34, "A1", "Digitone II");
        assert_eq!(
            offered_boxes(vec![dn2.clone()], true),
            [dn2],
            "once on USB, the box itself"
        );
        assert_eq!(offered_boxes(vec![syntakt.clone()], false), [syntakt]);
        assert_eq!(offered_boxes(Vec::new(), false), []);
    }

    #[test]
    fn two_boxes_of_one_model_are_told_apart_by_their_serials() {
        let a = id(0x0b2c, "000123451234", "Digitakt");
        let b = id(0x0b2c, "000123455678", "Digitakt");
        let s = id(0x0b4a, "S1", "Syntakt");
        let all = [a.clone(), b.clone(), s.clone()];
        assert_eq!(box_label(&a, &all, None), "Digitakt · 1234");
        assert_eq!(box_label(&b, &all, None), "Digitakt · 5678");
        assert_eq!(box_label(&s, &all, None), "Syntakt");
        assert_eq!(box_label(&a, &[a.clone(), s], None), "Digitakt", "alone");
    }

    #[test]
    fn a_box_chosen_before_it_came_takes_its_serial_and_stays_chosen() {
        let mut rt = Runtime::detached_with_ids(vec![BoxId::digitone_ii()]);
        rt.set(0, true);
        assert_eq!(rt.chosen[0], Some(BoxId::digitone_ii()));
        let came = id(0x0b34, "A1", "Digitone II");
        rt.take_boxes(vec![came.clone()]);
        assert_eq!(rt.chosen[0], Some(came.clone()));
        assert!(rt.decks[0], "the deck goes on");
        rt.take_boxes(Vec::new());
        assert_eq!(rt.chosen[0], Some(came), "a box that left stays chosen");
        assert!(!rt.available());
    }

    #[test]
    fn a_started_deck_with_its_box_streaming_counts_as_sounding() {
        let mut rt = Runtime::detached_with(&["Digitone II"]);
        rt.set(0, true);
        assert!(!rt.sounding(), "not started, not streaming");
        rt.playing[0] = true;
        assert!(!rt.sounding(), "started but the box's sound is not in yet");
        rt.links[0] = Link::Playing;
        assert!(rt.sounding());
        rt.playing[0] = false;
        assert!(!rt.sounding(), "stopped");
        rt.playing[0] = true;
        rt.set(0, false);
        assert!(!rt.sounding(), "no longer an Overbridge deck");
    }

    #[test]
    fn a_new_deck_takes_a_free_box_and_a_box_plays_on_one_deck() {
        let mut rt = Runtime::detached_with(&["Digitone II", "Syntakt"]);
        rt.set(0, true);
        rt.set(1, true);
        let name = |rt: &Runtime, d: usize| rt.chosen[d].as_ref().map(|c| c.name.clone());
        assert_eq!(name(&rt, 0).as_deref(), Some("Digitone II"));
        assert_eq!(name(&rt, 1).as_deref(), Some("Syntakt"));
        assert_eq!(rt.decks, [true, true, false, false], "two boxes, two decks");
        let dn2 = rt.boxes[0].clone();
        let syntakt = rt.boxes[1].clone();
        let moved = rt.choose(1, Some(dn2.clone()));
        assert!(matches!(moved[0], Command::Dn2(0, None)), "{moved:?}");
        assert_eq!(
            rt.decks,
            [false, true, false, false],
            "the box leaves deck A"
        );
        assert_eq!(rt.look(1).unwrap().boxes, [dn2, syntakt.clone()]);
        assert!(rt.look(1).unwrap().groups(), "a Digitone II has its groups");
        rt.choose(1, Some(syntakt));
        assert!(
            !rt.look(1).unwrap().groups(),
            "a Syntakt plays its main alone"
        );
    }

    #[test]
    fn the_title_is_the_snapshot_then_the_box_then_the_deck_type() {
        let dn2 = BoxId::digitone_ii();
        assert_eq!(
            deck_title(
                Some("Set A"),
                Some("Wishes"),
                "Digitone II",
                Some(&dn2),
                None
            ),
            "Wishes · Set A"
        );
        assert_eq!(
            deck_title(Some("Set A"), None, "Digitone II", Some(&dn2), None),
            "Digitone II · Set A",
            "the box's name until its type is known"
        );
        assert_eq!(deck_title(Some("Set A"), None, "", None, None), "Set A");
        assert_eq!(
            deck_title(None, Some("Wishes"), "Digitone II", Some(&dn2), None),
            "Digitone II"
        );
        assert_eq!(
            deck_title(Some(""), None, "", Some(&dn2), None),
            "Digitone II"
        );
        assert_eq!(deck_title(None, None, "", None, None), "Overbridge");
        assert_eq!(
            deck_title(None, None, "Digitone II", Some(&dn2), Some("Digitone mots")),
            "Digitone mots",
            "the box's own name, once read"
        );
        assert_eq!(
            deck_title(Some("Set A"), None, "", Some(&dn2), Some("Digitone mots")),
            "Digitone mots · Set A"
        );
    }

    #[test]
    fn a_loaded_snapshot_is_forgotten_when_its_box_goes() {
        let mut rt = Runtime::detached(true);
        rt.set(0, true);
        rt.take_told(0, snapshot_job::Told::Loaded("Set A".into()));
        assert_eq!(rt.look(0).unwrap().title(), "Digitone II · Set A");
        rt.take_boxes(vec![BoxId::digitone_ii()]);
        assert_eq!(rt.look(0).unwrap().loaded.as_deref(), Some("Set A"));
        rt.take_boxes(Vec::new());
        assert_eq!(rt.look(0).unwrap().loaded, None, "the box went away");
        rt.take_told(0, snapshot_job::Told::Loaded("Set B".into()));
        rt.choose(0, None);
        assert_eq!(rt.look(0).unwrap().loaded, None, "another box");
    }

    #[test]
    fn a_digitone_ii_goes_through_the_daemon_and_other_boxes_fades_own_usb() {
        assert_eq!(path_for(&BoxId::digitone_ii()), Path::Dn2d);
        assert_eq!(path_for(&id(0x0b34, "A1", "Digitone II")), Path::Dn2d);
        assert_eq!(path_for(&id(0x0b4a, "S1", "Syntakt")), Path::Usb);
        assert_eq!(path_for(&id(0x0b2c, "D1", "Digitakt")), Path::Usb);
        assert_eq!(path_for(&fm1()), Path::Input);
    }

    #[test]
    fn without_fades_own_usb_only_a_digitone_ii_plays() {
        let syntakt = id(0x0b4a, "S1", "Syntakt");
        let dn2 = id(0x0b34, "A1", "Digitone II");
        assert!(plays_here(&syntakt, true));
        assert!(plays_here(&dn2, true));
        assert!(!plays_here(&syntakt, false), "no own USB stream there");
        assert!(plays_here(&dn2, false), "through dn2d");
        assert!(plays_here(&BoxId::digitone_ii(), false));
        assert!(plays_here(&fm1(), false), "an audio input on any system");
    }

    #[test]
    fn the_program_holding_the_dn2_is_named() {
        let Link::Trouble(text) = held_by("Wishes (Live plugin)") else {
            panic!("trouble");
        };
        assert_eq!(
            text,
            "Wishes (Live plugin) holds the DN2: quit it to play it here"
        );
    }

    #[test]
    fn a_dn2_port_is_known_by_its_name() {
        assert!(is_dn2_port("Elektron Digitone II"));
        assert!(is_dn2_port("Elektron Digitone II Port 1"));
        assert!(!is_dn2_port("Elektron Digitone"));
        assert!(!is_dn2_port("IAC Driver Bus 1"));
    }

    #[test]
    fn a_dn2_decks_play_starts_and_stops_its_sequencer() {
        let dn2 = [false, true, false, false];
        let mut playing = [false; DECKS];
        let toggled = translate(Command::Deck(1, DeckCommand::TogglePlay), dn2, &mut playing);
        assert!(matches!(toggled, Command::Dn2Play(1, true)));
        let toggled = translate(Command::Deck(1, DeckCommand::TogglePlay), dn2, &mut playing);
        assert!(matches!(toggled, Command::Dn2Play(1, false)));
        assert!(matches!(
            translate(Command::Deck(1, DeckCommand::Play), dn2, &mut playing),
            Command::Dn2Play(1, true)
        ));
        assert!(playing[1]);
    }

    #[test]
    fn other_decks_and_other_commands_pass_unchanged() {
        let dn2 = [false, true, false, false];
        let mut playing = [false; DECKS];
        assert!(matches!(
            translate(Command::Deck(0, DeckCommand::TogglePlay), dn2, &mut playing),
            Command::Deck(0, DeckCommand::TogglePlay)
        ));
        assert!(matches!(
            translate(Command::Deck(1, DeckCommand::Unload), dn2, &mut playing),
            Command::Deck(1, DeckCommand::Unload)
        ));
        assert_eq!(playing, [false; DECKS]);
    }
}

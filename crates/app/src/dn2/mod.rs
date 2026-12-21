//! An Overbridge box as a deck: offered while one is plugged in (and the
//! Wishes helper is installed), played through the helper. Its main is the
//! channel's sound. A Digitone II also has its four track groups as stems
//! and follows the master clock (the deck's play starts it on the next bar,
//! pause stops it); when it runs Wishes, its cue mix plays in the
//! headphones.
//!
//! `watch` sees the boxes by their MIDI ports; a `Session` per deck (a
//! thread) keeps a Wishes box in its Overbridge mode, connects to the
//! helper for the deck's box and builds the engine's deck. One deck per
//! box. macOS only for now: elsewhere nothing is ever offered.

use fades_engine::{Command, DECKS, DeckCommand};

use crate::i18n::tr;

#[cfg(target_os = "macos")]
mod port;
#[cfg(target_os = "macos")]
mod session;

/// Whether a MIDI port's name is a DN2's ("Elektron Digitone II", maybe
/// with a port number).
pub fn is_dn2_port(name: &str) -> bool {
    name.contains("Digitone II")
}

/// The box a MIDI port belongs to, by the port's name: what follows the
/// maker's name, without a port number ("Elektron Syntakt" and
/// "Digitone OB Elektron Digitone II Port 1" are the Syntakt and the
/// Digitone II). `None`: not an Overbridge box's port.
pub fn box_name(port: &str) -> Option<String> {
    const MAKER: &str = "Elektron";
    let after = &port[port.rfind(MAKER)? + MAKER.len()..];
    let mut words: Vec<&str> = after.split_whitespace().collect();
    if let [.., "Port", n] = words[..]
        && n.bytes().all(|b| b.is_ascii_digit())
    {
        words.truncate(words.len() - 2);
    }
    (!words.is_empty()).then(|| words.join(" "))
}

/// The boxes among MIDI ports' names, each once, in the ports' order.
pub fn box_names<'a>(ports: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut boxes: Vec<String> = Vec::new();
    for name in ports.into_iter().filter_map(box_name) {
        if !boxes.iter().any(|b| same_box(b, &name)) {
            boxes.push(name);
        }
    }
    boxes
}

/// Whether two names are one box's: letters and digits alike, case aside
/// (the helper's "Analog Rytm MKII" and a port's "Analog Rytm MK II").
pub fn same_box(a: &str, b: &str) -> bool {
    let key = |s: &str| -> String {
        s.chars()
            .filter(char::is_ascii_alphanumeric)
            .map(|c| c.to_ascii_lowercase())
            .collect()
    };
    key(a) == key(b)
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
    /// Switching the DN2's mode, starting the helper.
    Starting(String),
    /// Its sound comes in.
    Playing,
    /// Something is in the way, in plain words.
    Trouble(String),
}

/// What a deck's view knows of the DN2s.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeckDn2 {
    /// The deck's DN2, while it is a DN2 deck.
    pub look: Option<Look>,
    /// A DN2 is plugged in: the layout panel offers the DN2 deck type.
    pub offered: bool,
}

/// What a DN2 deck's view shows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Look {
    pub link: Link,
    pub playing: bool,
    /// The box's name as the helper gives it; empty until it is known.
    pub name: String,
    /// The deck's box, and every box plugged in (the deck's picker shows
    /// when there are several).
    pub chosen: Option<String>,
    pub boxes: Vec<String>,
}

impl Look {
    /// Whether the deck has the box's four track groups as stems: only a
    /// Digitone II (the layout they are made for); another box plays its
    /// main alone.
    pub fn groups(&self) -> bool {
        is_dn2_port(&self.name) || self.chosen.as_deref().is_some_and(is_dn2_port)
    }

    /// The deck's title: the box's name, or the deck type's until known.
    pub fn title(&self) -> String {
        if !self.name.is_empty() {
            self.name.clone()
        } else if let Some(chosen) = &self.chosen {
            chosen.clone()
        } else {
            tr("Overbridge").to_string()
        }
    }

    /// The line under the deck's title.
    pub fn text(&self) -> String {
        match &self.link {
            Link::Off => String::new(),
            Link::Starting(what) | Link::Trouble(what) => what.clone(),
            Link::Playing if self.playing => tr("Playing on the master clock").to_string(),
            Link::Playing => tr("Starts on the next bar").to_string(),
        }
    }
}

/// The deck's stems: the DN2's four track groups, in the colours of the
/// separated stems.
pub fn group_stems() -> Vec<fades_formats::stem::StemInfo> {
    let names = ["Tracks 1-4", "Tracks 5-8", "Tracks 9-12", "Tracks 13-16"];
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
    /// A box is plugged in and the helper is installed.
    available: bool,
    /// The boxes plugged in, by their MIDI ports.
    boxes: Vec<String>,
    /// Each Overbridge deck's box.
    chosen: [Option<String>; DECKS],
    /// Which decks are DN2 decks.
    pub decks: [bool; DECKS],
    /// Whether each DN2 deck's sequencer runs.
    pub playing: [bool; DECKS],
    pub links: [Link; DECKS],
    /// Each deck's box name, once the helper named it.
    names: [String; DECKS],
    #[cfg(target_os = "macos")]
    watch: Option<port::Watch>,
    #[cfg(target_os = "macos")]
    sessions: [Option<session::Session>; DECKS],
    /// The output the decks were built for (rate, usual block).
    output: Option<(u32, u32)>,
    /// Never looks at the MIDI ports nor starts a session: the tests' app,
    /// which must not touch a DN2 that is plugged in.
    detached: bool,
}

impl Runtime {
    /// The tests' runtime: no watch, no sessions; `plugged` says whether a
    /// DN2 is offered.
    #[cfg(test)]
    pub fn detached(plugged: bool) -> Self {
        let boxes = if plugged { &["Digitone II"][..] } else { &[] };
        Self::detached_with(boxes)
    }

    /// The tests' runtime with these boxes plugged in.
    #[cfg(test)]
    pub fn detached_with(boxes: &[&str]) -> Self {
        Self {
            available: !boxes.is_empty(),
            boxes: boxes.iter().map(ToString::to_string).collect(),
            detached: true,
            ..Self::default()
        }
    }

    pub fn available(&self) -> bool {
        self.available
    }

    /// The app quits: every DN2 goes back to its own mode before the app
    /// is gone.
    pub fn leave(&mut self) {
        #[cfg(target_os = "macos")]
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
        })
    }

    /// Once per frame: what the watch saw, what the sessions built. The
    /// commands for the engine are returned. `output`: the sound card's
    /// rate and usual block.
    pub fn poll(&mut self, output: Option<(u32, u32)>) -> Vec<Command> {
        let mut out = Vec::new();
        #[cfg(target_os = "macos")]
        self.poll_mac(output, &mut out);
        #[cfg(not(target_os = "macos"))]
        let _ = output;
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
                .cloned();
            out.extend(self.choose(d, free));
        } else {
            self.chosen[d] = None;
            self.reset(d);
            out.push(Command::Dn2(d, None));
        }
        out
    }

    /// Deck `d` plays the box `name` (`None`: none yet). One deck per box
    /// (the helper streams a box once, one program follows the clock): a
    /// deck that played it becomes a track deck. The commands for the
    /// engine are returned.
    pub fn choose(&mut self, d: usize, name: Option<String>) -> Vec<Command> {
        if d >= DECKS || !self.decks[d] {
            return Vec::new();
        }
        let mut out = Vec::new();
        if let Some(name) = &name {
            let others: Vec<usize> = (0..DECKS)
                .filter(|&o| self.taken(o, name) && o != d)
                .collect();
            for other in others {
                out.extend(self.set(other, false));
            }
        }
        if self.chosen[d] != name || name.is_none() {
            let had = self.chosen[d].is_some();
            self.chosen[d] = name;
            self.playing[d] = false;
            self.reset(d);
            if had {
                out.push(Command::Dn2(d, None));
            }
        }
        out
    }

    /// Whether deck `o` plays the box `name`.
    fn taken(&self, o: usize, name: &str) -> bool {
        self.decks[o] && self.chosen[o].as_deref().is_some_and(|c| same_box(c, name))
    }

    /// Deck `d` starts again on its box (or stops, when it is no longer an
    /// Overbridge deck).
    fn reset(&mut self, d: usize) {
        self.links[d] = Link::Off;
        self.names[d].clear();
        #[cfg(target_os = "macos")]
        self.start_session(d, self.decks[d]);
    }
}

#[cfg(target_os = "macos")]
impl Runtime {
    /// Starts deck `d`'s session (`on`) or ends it; a new one asks at once
    /// for a deck for the output already known.
    fn start_session(&mut self, d: usize, on: bool) {
        self.sessions[d] = None;
        if !on || self.detached {
            return;
        }
        let mut session = session::Session::start(self.chosen[d].clone());
        if let Some((rate, block)) = self.output {
            session.want_deck(rate, block);
        }
        self.sessions[d] = Some(session);
        self.links[d] = Link::Starting(tr("Connecting to the box…").to_string());
    }

    fn poll_mac(&mut self, output: Option<(u32, u32)>, out: &mut Vec<Command>) {
        if self.detached {
            return;
        }
        let watch = self.watch.get_or_insert_with(port::Watch::start);
        self.boxes = watch.boxes();
        self.available = !self.boxes.is_empty() && fades_dn2::client::helper_exe().is_some();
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
                match event {
                    session::Event::Link(link) => self.links[d] = link,
                    session::Event::Name(name) => self.names[d] = name,
                    session::Event::Deck(deck) => {
                        out.push(Command::Dn2(d, Some(deck)));
                        out.push(Command::Dn2Play(d, self.playing[d]));
                        self.links[d] = Link::Playing;
                    }
                    session::Event::NoDeck => out.push(Command::Dn2(d, None)),
                }
            }
        }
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

    #[test]
    fn only_a_digitone_ii_has_track_groups() {
        let look = |name: &str| Look {
            name: name.to_string(),
            ..Look::default()
        };
        assert!(look("Digitone II").groups());
        assert!(!look("Digitakt").groups());
        assert!(!look("").groups(), "not before the box is known");
    }

    #[test]
    fn a_box_is_named_by_its_port() {
        assert_eq!(box_name("Elektron Syntakt").as_deref(), Some("Syntakt"));
        assert_eq!(
            box_name("Digitone OB Elektron Digitone II Port 1").as_deref(),
            Some("Digitone II")
        );
        assert_eq!(
            box_name("Elektron Analog Heat MKII").as_deref(),
            Some("Analog Heat MKII")
        );
        assert_eq!(box_name("IAC Driver Bus 1"), None);
        assert_eq!(box_name("Elektron"), None);
        let ports = [
            "Elektron Digitakt",
            "IAC",
            "Elektron Digitakt Port 2",
            "Elektron Syntakt",
        ];
        assert_eq!(box_names(ports), ["Digitakt", "Syntakt"]);
        assert!(same_box("Analog Rytm MKII", "analog rytm mk ii"));
        assert!(!same_box("Digitone", "Digitone II"));
    }

    #[test]
    fn a_new_deck_takes_a_free_box_and_a_box_plays_on_one_deck() {
        let mut rt = Runtime::detached_with(&["Digitone II", "Syntakt"]);
        rt.set(0, true);
        rt.set(1, true);
        assert_eq!(rt.chosen[0].as_deref(), Some("Digitone II"));
        assert_eq!(rt.chosen[1].as_deref(), Some("Syntakt"));
        assert_eq!(rt.decks, [true, true, false, false], "two boxes, two decks");
        let moved = rt.choose(1, Some("Digitone II".into()));
        assert!(matches!(moved[0], Command::Dn2(0, None)), "{moved:?}");
        assert_eq!(
            rt.decks,
            [false, true, false, false],
            "the box leaves deck A"
        );
        assert_eq!(rt.look(1).unwrap().boxes, ["Digitone II", "Syntakt"]);
        assert!(rt.look(1).unwrap().groups(), "a Digitone II has its groups");
        rt.choose(1, Some("Syntakt".into()));
        assert!(
            !rt.look(1).unwrap().groups(),
            "a Syntakt plays its main alone"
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

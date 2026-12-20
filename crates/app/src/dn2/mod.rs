//! A Digitone II running Wishes as a deck: offered while one is plugged in
//! (and the Wishes helper is installed), played through the helper. Its
//! main is the channel's sound, its four track groups are the stems, its
//! cue mix plays in the headphones, and its sequencer follows the master
//! clock: the deck's play starts it on the next bar, pause stops it.
//!
//! `watch` sees the DN2; a `Session` per DN2 deck (a thread) keeps it in
//! its Overbridge mode, connects to the helper and builds the engine's
//! deck. macOS only for now: elsewhere nothing is ever offered.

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
}

impl Look {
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

/// The DN2 decks at run time.
#[derive(Debug, Default)]
pub struct Runtime {
    /// A DN2 is plugged in and the helper is installed.
    available: bool,
    /// Which decks are DN2 decks.
    pub decks: [bool; DECKS],
    /// Whether each DN2 deck's sequencer runs.
    pub playing: [bool; DECKS],
    pub links: [Link; DECKS],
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
        Self {
            available: plugged,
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

    /// Makes deck `d` a DN2 deck, or a track deck again. The helper serves
    /// one DN2 and one program follows the clock: a DN2 deck makes any
    /// other DN2 deck a track deck. The commands for the engine are
    /// returned.
    pub fn set(&mut self, d: usize, on: bool) -> Vec<Command> {
        if d >= DECKS || self.decks[d] == on {
            return Vec::new();
        }
        let mut out = Vec::new();
        if on {
            let others: Vec<usize> = (0..DECKS).filter(|&o| o != d && self.decks[o]).collect();
            for other in others {
                out.extend(self.set(other, false));
            }
        }
        self.decks[d] = on;
        self.playing[d] = false;
        self.links[d] = Link::Off;
        #[cfg(target_os = "macos")]
        self.start_session(d, on);
        if on {
            out.push(Command::Deck(d, DeckCommand::Pause));
            out.push(Command::Deck(d, DeckCommand::Unload));
        } else {
            out.push(Command::Dn2(d, None));
        }
        out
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
        let mut session = session::Session::start();
        if let Some((rate, block)) = self.output {
            session.want_deck(rate, block);
        }
        self.sessions[d] = Some(session);
        self.links[d] = Link::Starting(tr("Connecting to the DN2…").to_string());
    }

    fn poll_mac(&mut self, output: Option<(u32, u32)>, out: &mut Vec<Command>) {
        if self.detached {
            return;
        }
        let watch = self.watch.get_or_insert_with(port::Watch::start);
        self.available = watch.seen() && fades_dn2::client::helper_exe().is_some();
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
        assert!(matches!(second[0], Command::Dn2(1, None)), "{second:?}");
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

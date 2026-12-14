//! Gives each numbered command the frame it took effect on (pure).

use std::collections::VecDeque;

use fades_deck::{Command as DeckCommand, CueLanding};

use super::{JournalEntry, Origin, Sent, SetEvent};

/// A recorded move: the frame it took effect on, counted from the
/// recording's start, its number, who sent it and what it was.
#[derive(Debug, Clone)]
pub struct Stamped {
    pub frame: u64,
    pub seq: u64,
    pub origin: Origin,
    pub event: SetEvent,
    /// What the sender noted beside it (which track a load was).
    pub note: u64,
}

/// Joins the tap's numbered commands with the journal's counts. Either side
/// may run ahead of the other: a command waits for the count that covers
/// it, a count waits for the commands it covers.
#[derive(Debug, Default)]
pub struct Joiner {
    start: Option<u64>,
    rate: Option<u32>,
    /// (frame, through), oldest first.
    marks: VecDeque<(u64, u64)>,
    sent: VecDeque<Sent>,
    /// What cue presses did (seq, deck, landing), oldest first: kept in
    /// place of the press.
    landed: VecDeque<(u64, usize, CueLanding)>,
    /// The latest count's frame.
    latest: u64,
}

impl Joiner {
    pub fn sent(&mut self, sent: Sent) {
        self.sent.push_back(sent);
    }

    pub fn entry(&mut self, entry: JournalEntry) {
        let (frame, through) = match entry {
            JournalEntry::Started {
                frame,
                through,
                rate,
            } => {
                self.start = Some(frame);
                self.rate = Some(rate);
                (frame, through)
            }
            JournalEntry::Applied { frame, through } | JournalEntry::Ended { frame, through } => {
                (frame, through)
            }
            JournalEntry::Landed { seq, deck, landing } => {
                self.landed.push_back((seq, deck, landing));
                return;
            }
        };
        self.latest = self.latest.max(frame);
        self.marks.push_back((frame, through));
    }

    /// Appends to `out` every command whose frame is known now, in order;
    /// those that only counted (nothing kept of them) are passed over.
    pub fn stamp(&mut self, out: &mut Vec<Stamped>) {
        let Some(start) = self.start else {
            return;
        };
        while let Some(seq) = self.sent.front().map(|s| s.seq) {
            while self
                .marks
                .front()
                .is_some_and(|&(_, through)| through < seq)
            {
                self.marks.pop_front();
            }
            let Some(&(frame, _)) = self.marks.front() else {
                return;
            };
            let Some(sent) = self.sent.pop_front() else {
                return;
            };
            if let Some(event) = sent.event.map(|e| self.landed_in_place(seq, e)) {
                out.push(Stamped {
                    frame: frame.saturating_sub(start),
                    seq,
                    origin: sent.origin,
                    event,
                    note: sent.note,
                });
            }
        }
    }

    /// `event`, the command numbered `seq`, or where it landed if it was
    /// a cue press. Landings come in the order of their commands, each
    /// before the count that covers it.
    fn landed_in_place(&mut self, seq: u64, event: SetEvent) -> SetEvent {
        while self.landed.front().is_some_and(|&(s, ..)| s < seq) {
            self.landed.pop_front();
        }
        match self.landed.front() {
            Some(&(s, deck, landing)) if s == seq => {
                self.landed.pop_front();
                SetEvent::Deck(deck, DeckCommand::Landed(landing))
            }
            _ => event,
        }
    }

    /// Commands still waiting for their frame.
    pub fn waiting(&self) -> usize {
        self.sent.len()
    }

    pub fn rate(&self) -> Option<u32> {
        self.rate
    }

    /// Frames from the journal's start to the latest count.
    pub fn length(&self) -> u64 {
        self.start.map_or(0, |s| self.latest.saturating_sub(s))
    }

    /// The renderer's frame the journal went in at, once known.
    pub fn start(&self) -> Option<u64> {
        self.start
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MixerCommand;

    fn sent(seq: u64) -> Sent {
        Sent {
            seq,
            origin: Origin::Gesture,
            event: Some(SetEvent::Mixer(MixerCommand::Crossfader(seq as f32))),
            note: 0,
        }
    }

    fn frames(out: &[Stamped]) -> Vec<(u64, u64)> {
        out.iter().map(|s| (s.seq, s.frame)).collect()
    }

    #[test]
    fn each_command_takes_the_frame_of_the_first_count_that_covers_it() {
        let mut j = Joiner::default();
        j.entry(JournalEntry::Started {
            frame: 1000,
            through: 4,
            rate: 48_000,
        });
        for seq in 5..=8 {
            j.sent(sent(seq));
        }
        j.entry(JournalEntry::Applied {
            frame: 1256,
            through: 6,
        });
        j.entry(JournalEntry::Applied {
            frame: 2024,
            through: 8,
        });
        let mut out = Vec::new();
        j.stamp(&mut out);
        assert_eq!(frames(&out), [(5, 256), (6, 256), (7, 1024), (8, 1024)]);
        assert_eq!(j.waiting(), 0);
        assert_eq!(j.rate(), Some(48_000));
    }

    #[test]
    fn a_command_whose_count_has_not_come_waits_and_a_count_waits_for_its_commands() {
        let mut j = Joiner::default();
        let mut out = Vec::new();
        j.sent(sent(1));
        j.stamp(&mut out);
        assert!(out.is_empty(), "no start yet");
        j.entry(JournalEntry::Started {
            frame: 0,
            through: 0,
            rate: 44_100,
        });
        j.entry(JournalEntry::Applied {
            frame: 512,
            through: 2,
        });
        j.stamp(&mut out);
        assert_eq!(frames(&out), [(1, 512)]);
        // Command 2 was carried out before its tap entry was read.
        j.sent(sent(2));
        j.sent(sent(3));
        j.stamp(&mut out);
        assert_eq!(frames(&out), [(1, 512), (2, 512)]);
        assert_eq!(j.waiting(), 1);
        j.entry(JournalEntry::Ended {
            frame: 768,
            through: 4,
        });
        j.stamp(&mut out);
        assert_eq!(frames(&out)[2], (3, 768));
    }

    #[test]
    fn commands_kept_without_an_event_count_but_are_not_written() {
        let mut j = Joiner::default();
        j.entry(JournalEntry::Started {
            frame: 0,
            through: 0,
            rate: 44_100,
        });
        j.sent(Sent {
            seq: 1,
            origin: Origin::App,
            event: None,
            note: 0,
        });
        j.sent(sent(2));
        j.entry(JournalEntry::Applied {
            frame: 256,
            through: 2,
        });
        let mut out = Vec::new();
        j.stamp(&mut out);
        assert_eq!(frames(&out), [(2, 256)]);
    }
}

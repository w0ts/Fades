// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! A copy and a load as two jobs without any I/O: the owner feeds every
//! body from the box and the time, and sends what the job returns.
//! [`Copy`] reads the project (its length, sum and contents checked, a
//! damaged answer asked again); [`Restore`] loads one and reads it back.

use std::time::{Duration, Instant};

use super::project::{Project, Trailers};
use super::same::follows;
use super::wire::{
    Arrived, Assembler, STATE_CANCELLED, STATE_LOADED, STATE_READY, Session, get_body,
    is_answer_piece, session_body, session_state, set_bodies,
};

/// Without a piece. The first one came after 2.2-2.3 s for a nearly empty
/// project.
const COPY_TIMEOUT: Duration = Duration::from_secs(20);
const READY_TIMEOUT: Duration = Duration::from_secs(3);
/// The box refuses a load without a word, so a limit is the only sign of
/// it.
const LOAD_TIMEOUT: Duration = Duration::from_secs(60);
/// Answers asked for at most when they are damaged.
const TRIES: u32 = 3;
/// When to read back, after the box says it loaded, until the answer is
/// what was sent: the image lags behind that word by about a second, and
/// copies asked at once hold it off.
pub const READ_BACK_AT: [Duration; 3] = [
    Duration::from_secs(5),
    Duration::from_secs(15),
    Duration::from_secs(30),
];

#[derive(Debug, Clone, PartialEq)]
pub enum End {
    Copied(Box<Project>),
    /// Loaded and read back; `same` = the box now holds exactly what was
    /// sent (`differs` says what does not).
    Restored {
        now: Box<Project>,
        same: bool,
        differs: Option<String>,
    },
    /// The box kept its project: somebody answered NO on it.
    Cancelled,
    Failed(String),
}

/// What to send now, and the end if this was it.
#[derive(Debug, Default, PartialEq)]
pub struct Next {
    pub send: Vec<Vec<u8>>,
    pub end: Option<End>,
    /// For the log.
    pub note: Option<String>,
}

impl Next {
    fn send(send: Vec<Vec<u8>>) -> Self {
        Self {
            send,
            ..Self::default()
        }
    }
    fn end(end: End) -> Self {
        Self {
            end: Some(end),
            ..Self::default()
        }
    }
    fn fail(why: impl Into<String>) -> Self {
        Self::end(End::Failed(why.into()))
    }
}

/// Sequence numbers of one job's messages.
#[derive(Debug)]
struct Seq(u8);

impl Seq {
    fn next(&mut self) -> u8 {
        self.0 = self.0.wrapping_add(1);
        self.0
    }
}

#[derive(Debug)]
pub struct Copy {
    seq: Seq,
    asm: Assembler,
    layout: super::project::Layout,
    asked: u32,
    tries: u32,
    until: Instant,
}

impl Copy {
    pub fn start(seq: u8, layout: super::project::Layout, now: Instant) -> (Self, Next) {
        let mut c = Self {
            seq: Seq(seq),
            asm: Assembler::default(),
            layout,
            asked: 0,
            tries: TRIES,
            until: now,
        };
        let first = c.ask(now);
        (c, first)
    }

    fn ask(&mut self, now: Instant) -> Next {
        self.asked += 1;
        self.until = now + COPY_TIMEOUT;
        Next::send(vec![get_body(self.seq.next())])
    }

    /// How far the answer under way has come.
    pub fn arrived(&self) -> Arrived {
        self.asm.arrived()
    }

    pub fn on_body(&mut self, b: &[u8], now: Instant) -> Next {
        let got = match self.asm.add(b) {
            Ok(None) => {
                if is_answer_piece(b) {
                    self.until = now + COPY_TIMEOUT;
                }
                return Next::default();
            }
            Ok(Some(wire)) => Project::from_wire(&wire, self.layout),
            Err(e) => Err(e),
        };
        match got {
            Ok(p) => Next::end(End::Copied(Box::new(p))),
            Err(e) if self.asked >= self.tries => Next::fail(e),
            Err(e) => Next {
                note: Some(format!("asking again: {e}")),
                ..self.ask(now)
            },
        }
    }

    pub fn tick(&mut self, now: Instant) -> Next {
        if now < self.until {
            return Next::default();
        }
        Next::fail("the box did not send its project")
    }
}

#[derive(Debug)]
enum Phase {
    /// The mark and the session's opening sent.
    Opening,
    /// The project sent.
    Loading,
    /// The box said it loaded at `since`; `copy` runs, or the next one
    /// waits for its time. `reads` = started so far.
    ReadingBack {
        since: Instant,
        reads: usize,
        copy: Option<Copy>,
    },
}

/// Where a load stands, for the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Opening,
    /// The project went out; the box loads it (or asks on its screen).
    Loading,
    ReadingBack,
}

#[derive(Debug)]
pub struct Restore {
    seq: Seq,
    project: Project,
    trailers: Trailers,
    wire: Vec<u8>,
    phase: Phase,
    until: Option<Instant>,
}

impl Restore {
    /// `trailers` = `Keep` only for a box that says it takes them. Nothing
    /// is sent when the project cannot be. `id` marks the project on the
    /// box as this load's.
    pub fn start(
        seq: u8,
        id: u32,
        project: Project,
        trailers: Trailers,
        now: Instant,
    ) -> Result<(Self, Next), String> {
        let wire = project.to_wire(trailers)?;
        // checked before anything goes out
        set_bodies(0, &wire)?;
        let mut seq = Seq(seq);
        let open = vec![
            session_body(seq.next(), Session::Mark(id)),
            session_body(seq.next(), Session::Restore),
        ];
        let r = Self {
            seq,
            project,
            trailers,
            wire,
            phase: Phase::Opening,
            until: Some(now + READY_TIMEOUT),
        };
        Ok((r, Next::send(open)))
    }

    pub fn stage(&self) -> Stage {
        match self.phase {
            Phase::Opening => Stage::Opening,
            Phase::Loading => Stage::Loading,
            Phase::ReadingBack { .. } => Stage::ReadingBack,
        }
    }

    /// Give up from outside. A project already sent may still load.
    pub fn cancel(&mut self) -> Next {
        self.close("stopped")
    }

    fn close(&mut self, why: &str) -> Next {
        let send = match self.phase {
            Phase::ReadingBack { .. } => Vec::new(),
            _ => vec![session_body(self.seq.next(), Session::Close)],
        };
        Next {
            send,
            ..Next::fail(why)
        }
    }

    pub fn on_body(&mut self, b: &[u8], now: Instant) -> Next {
        if let Phase::ReadingBack { copy, .. } = &mut self.phase {
            let n = copy
                .as_mut()
                .map_or_else(Next::default, |c| c.on_body(b, now));
            return self.read_back(n, now);
        }
        let Some(state) = session_state(b) else {
            return Next::default();
        };
        match self.phase {
            Phase::Opening if state == STATE_READY => {
                self.phase = Phase::Loading;
                // a box that asks waits for a person: no limit
                self.until = (self.trailers == Trailers::Cut).then(|| now + LOAD_TIMEOUT);
                match set_bodies(self.seq.next(), &self.wire) {
                    Ok(bodies) => Next {
                        note: Some("the project goes out".into()),
                        ..Next::send(bodies)
                    },
                    Err(e) => self.close(&e),
                }
            }
            Phase::Loading if state == STATE_LOADED => {
                self.phase = Phase::ReadingBack {
                    since: now,
                    reads: 0,
                    copy: None,
                };
                self.until = None;
                Next {
                    note: Some("loaded".into()),
                    ..Next::default()
                }
            }
            Phase::Loading if STATE_CANCELLED.contains(&state) => Next::end(End::Cancelled),
            _ => Next::default(),
        }
    }

    fn read_back(&mut self, n: Next, at: Instant) -> Next {
        let Phase::ReadingBack { since, reads, copy } = &mut self.phase else {
            return n;
        };
        match n.end {
            Some(End::Copied(now)) => {
                *copy = None;
                let differs = follows(&now, &self.project, self.trailers);
                let same = differs.is_none();
                let note = Some(format!(
                    "read back, {:.1} s after the load: {}",
                    (at - *since).as_secs_f64(),
                    differs.as_deref().unwrap_or("as sent")
                ));
                let end = (same || *reads >= READ_BACK_AT.len()).then_some(End::Restored {
                    now,
                    same,
                    differs,
                });
                Next {
                    send: n.send,
                    end,
                    note,
                }
            }
            Some(End::Failed(why)) => Next::fail(format!(
                "the project was loaded, but reading it back failed: {why}"
            )),
            end => Next { end, ..n },
        }
    }

    pub fn tick(&mut self, now: Instant) -> Next {
        let layout = self.project.layout();
        if let Phase::ReadingBack { since, reads, copy } = &mut self.phase {
            let n = match (copy.as_mut(), READ_BACK_AT.get(*reads)) {
                (Some(c), _) => c.tick(now),
                (None, Some(at)) if now >= *since + *at => {
                    let (c, first) = Copy::start(self.seq.next(), layout, now);
                    *copy = Some(c);
                    *reads += 1;
                    first
                }
                _ => Next::default(),
            };
            return self.read_back(n, now);
        }
        if self.until.is_none_or(|t| now < t) {
            return Next::default();
        }
        match self.phase {
            Phase::Opening => self.close("the box did not get ready for the load"),
            _ => self.close("the box did not load the project (it refuses without saying why)"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::project::Layout;
    use super::super::project::tests::{image, project, wire};
    use super::super::wire::{answer_bodies as answer, state_body as state};
    use super::*;

    /// The same project with one value changed, as a copy's answer.
    fn changed() -> Vec<u8> {
        let mut i = image();
        i[0x00ae_02ec] ^= 1;
        Project::from_image(&i, Layout::DigitoneII)
            .unwrap()
            .to_wire(Trailers::Cut)
            .unwrap()
    }

    fn feed(mut f: impl FnMut(&[u8]) -> Next, bodies: Vec<Vec<u8>>) -> Next {
        let mut last = Next::default();
        for b in bodies {
            assert_eq!(last.end, None, "only the last piece ends it");
            last = f(&b);
        }
        last
    }

    #[test]
    fn a_damaged_answer_is_asked_again() {
        let t = Instant::now();
        let (mut c, first) = Copy::start(0, Layout::DigitoneII, t);
        assert_eq!(first.send, vec![get_body(1)]);
        let damaged = || {
            let mut a = answer(3, &wire());
            a[7][100] ^= 1;
            a
        };
        assert_eq!(feed(|b| c.on_body(b, t), damaged()).send, vec![get_body(2)]);
        let n = feed(|b| c.on_body(b, t), answer(2, &wire()));
        assert!(matches!(n.end, Some(End::Copied(p)) if p.inner() == project().inner()));

        let (mut c, _) = Copy::start(0, Layout::DigitoneII, t);
        let ends: Vec<_> = (0..TRIES)
            .map(|_| feed(|b| c.on_body(b, t), damaged()).end)
            .collect();
        assert!(matches!(ends[..], [None, None, Some(End::Failed(_))]));
    }

    #[test]
    fn a_lost_piece_costs_one_try() {
        let t = Instant::now();
        let (mut c, _) = Copy::start(0, Layout::DigitoneII, t);
        let mut holed = answer(1, &wire());
        holed.remove(2);
        let sent: Vec<_> = holed.iter().flat_map(|b| c.on_body(b, t).send).collect();
        assert_eq!(sent, vec![get_body(2)], "asked again once");
        let n = feed(|b| c.on_body(b, t), answer(2, &wire()));
        assert!(matches!(n.end, Some(End::Copied(_))));
    }

    #[test]
    fn a_silent_box_ends_the_copy_and_pieces_keep_it_alive() {
        let t = Instant::now();
        let (mut c, _) = Copy::start(0, Layout::DigitoneII, t);
        assert_eq!(c.tick(t + Duration::from_secs(19)), Next::default());
        let later = t + Duration::from_secs(15);
        c.on_body(&answer(1, &wire())[0], later);
        assert!(c.arrived().bytes > 0);
        assert_eq!(c.tick(t + COPY_TIMEOUT), Next::default(), "a piece came");
        assert!(matches!(
            c.tick(later + COPY_TIMEOUT).end,
            Some(End::Failed(_))
        ));
    }

    fn loading(trailers: Trailers, t: Instant) -> Restore {
        let (mut r, first) = Restore::start(0, 0xabcd, project(), trailers, t).unwrap();
        assert_eq!(
            first.send,
            vec![
                session_body(1, Session::Mark(0xabcd)),
                session_body(2, Session::Restore)
            ]
        );
        assert_eq!(r.stage(), Stage::Opening);
        let set = r.on_body(&state(0x0b), t);
        assert_ne!(set.send, Vec::<Vec<u8>>::new());
        assert!(set.send.iter().all(|b| b[14..16] == [0x10, 0x1d]));
        assert_eq!(r.on_body(&state(0x0b), t), Next::default(), "sent once");
        assert_eq!(r.stage(), Stage::Loading);
        r
    }

    #[test]
    fn a_load_reads_back_until_it_holds_what_was_sent() {
        let t = Instant::now();
        let at = |secs| t + Duration::from_secs(secs);
        let mut r = loading(Trailers::Cut, t);
        assert_eq!(r.on_body(&state(2), t).send.len(), 0, "not at once");
        assert_eq!(r.stage(), Stage::ReadingBack);
        assert_eq!(r.tick(at(4)).send.len(), 0);
        assert_eq!(r.tick(at(5)).send.len(), 1);
        let n = feed(|b| r.on_body(b, at(8)), answer(1, &changed()));
        assert_eq!((n.send.len(), n.end), (0, None), "read again later");
        assert_eq!(r.tick(at(15)).send.len(), 1);
        let n = feed(|b| r.on_body(b, at(18)), answer(2, &wire()));
        assert!(matches!(n.end, Some(End::Restored { same: true, .. })));

        let mut r = loading(Trailers::Cut, t);
        r.on_body(&state(2), t);
        let ends = [5, 15, 30].map(|when| {
            assert_eq!(r.tick(at(when)).send.len(), 1);
            feed(
                |b| r.on_body(b, at(when + 3)),
                answer(when as u32, &changed()),
            )
            .end
        });
        assert!(
            matches!(&ends, [None, None, Some(End::Restored { same: false, differs: Some(d), .. })] if d.starts_with("1 image bytes")),
            "said, not hidden"
        );
    }

    #[test]
    fn nothing_is_sent_before_the_box_is_ready() {
        let t = Instant::now();
        let (mut r, _) = Restore::start(0, 1, project(), Trailers::Cut, t).unwrap();
        assert_eq!(r.on_body(&state(2), t), Next::default());
        let n = r.tick(t + READY_TIMEOUT);
        assert_eq!(n.send, vec![session_body(3, Session::Close)]);
        assert!(matches!(n.end, Some(End::Failed(_))));
    }

    #[test]
    fn a_silent_refusal_ends_but_a_question_on_the_box_may_take_all_day() {
        let t = Instant::now();
        let mut r = loading(Trailers::Cut, t);
        let n = r.tick(t + LOAD_TIMEOUT);
        assert_eq!(n.send.len(), 1);
        assert!(matches!(n.end, Some(End::Failed(_))));

        let mut r = loading(Trailers::Keep, t);
        let day = t + Duration::from_hours(24);
        assert_eq!(r.tick(day), Next::default());
        assert_eq!(r.on_body(&state(3), day).end, Some(End::Cancelled));
    }

    #[test]
    fn a_stop_closes_the_session() {
        let mut r = loading(Trailers::Keep, Instant::now());
        let n = r.cancel();
        assert_eq!(n.send.len(), 1);
        assert!(matches!(n.end, Some(End::Failed(_))));
    }

    #[test]
    fn a_project_that_cannot_go_is_never_started() {
        let noise: Vec<u8> = (0..super::super::project::MAX_WIRE as u32)
            .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        let inner = [
            project().inner(),
            &super::super::project::tests::skippable(super::super::project::TRAILER_MAGIC, &noise),
        ]
        .concat();
        let big = Project::from_inner(inner, Layout::DigitoneII).unwrap();
        assert!(Restore::start(0, 1, big.clone(), Trailers::Keep, Instant::now()).is_err());
        assert!(Restore::start(0, 1, big, Trailers::Cut, Instant::now()).is_ok());
    }
}

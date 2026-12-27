use super::*;

const AT: u16 = 3;

/// A stand-in FM-1 with an open project, answering as the protocol says.
struct Fake {
    open: Vec<u8>,
    /// Open in no slot: a recall that breaks off loses it.
    in_no_slot: bool,
    coming: Option<(usize, u32, Vec<u8>)>,
    /// This many answers more are "busy".
    busy: u32,
    /// The project's size reads 0 this many times.
    not_now: u32,
    /// Refuses the bytes from this offset on, this many times.
    refuse_at: Option<(usize, u32)>,
    /// Loses its place once, at this offset.
    slip_at: Option<usize>,
    /// Edited after this many reads.
    edit_after: Option<u32>,
    /// Answers nothing to this many messages.
    deaf: u32,
    missing: bool,
    /// Its song starts at this read, for a while.
    shut_at: Option<usize>,
    /// The project is not to be had this many times once a recall broke off.
    shut_after: u32,
    /// Makes the recall the open project and does not say so.
    mute_commit: bool,
    /// Goes on with a write it has given up.
    stale: Option<usize>,
    recalls: u32,
}

impl Fake {
    fn new(open: Vec<u8>) -> Self {
        Self {
            open,
            in_no_slot: false,
            coming: None,
            busy: 0,
            not_now: 0,
            refuse_at: None,
            slip_at: None,
            edit_after: None,
            deaf: 0,
            missing: false,
            shut_at: None,
            shut_after: 0,
            mute_commit: false,
            stale: None,
            recalls: 0,
        }
    }

    fn drop_recall(&mut self) {
        self.coming = None;
        self.not_now = self.shut_after;
        if self.in_no_slot {
            self.open = b"empty".to_vec();
        }
    }

    fn answer(&mut self, message: &[u8]) -> Option<Vec<u8>> {
        assert!(
            message.len() <= 642,
            "one frame of the box: {}",
            message.len()
        );
        assert!(message[1..message.len() - 1].iter().all(|b| *b < 0x80));
        if self.deaf > 0 {
            self.deaf -= 1;
            return None;
        }
        let (cmd, body) = unframe(message).unwrap();
        assert_eq!(cmd, FILES);
        let (op, index) = (body[0], u16_at(&body, 1).unwrap());
        let (status, rest) = self.run(op, index, &body[3..]);
        if op == COMMIT && self.mute_commit {
            return None;
        }
        let head = [&[op, status][..], &index.to_le_bytes()].concat();
        Some(frame(FILES, &[head, rest].concat()))
    }

    fn run(&mut self, op: u8, index: u16, args: &[u8]) -> (u8, Vec<u8>) {
        if op == LIST {
            let name = match index {
                AT if !self.missing => "OPENPRJ",
                _ => "S01",
            };
            let head = [&(AT + 1).to_le_bytes()[..], &[1, 3], &[0; 8]].concat();
            return (OK, [&head[..], name.as_bytes(), &[0]].concat());
        }
        assert_eq!(index, AT);
        if self.busy > 0 {
            self.busy -= 1;
            return (BUSY, Vec::new());
        }
        let long = |n: usize| (n as u32).to_le_bytes().to_vec();
        match op {
            SUM if self.not_now > 0 => {
                self.not_now -= 1;
                (OK, vec![0; 8])
            }
            SUM => {
                let sum = crc32(&self.open).to_le_bytes().to_vec();
                (OK, [long(self.open.len()), sum].concat())
            }
            READ => {
                let at = u32_at(args, 0).unwrap() as usize;
                if self.shut_at == Some(at) {
                    (self.shut_at, self.not_now) = (None, 5);
                    return (OUT_OF_RANGE, Vec::new());
                }
                let end = self.open.len().min(at + 256);
                let out = [long(at), self.open[at..end].to_vec()].concat();
                if let Some(n) = &mut self.edit_after {
                    *n -= 1;
                    if *n == 0 {
                        self.edit_after = None;
                        // a part not read yet
                        *self.open.last_mut().unwrap() ^= 1;
                    }
                }
                (OK, out)
            }
            BEGIN => {
                let size = u32_at(args, 0).unwrap() as usize;
                if let Some(at) = self.stale {
                    return (OK, long(at));
                }
                self.coming = Some((size, u32_at(args, 4).unwrap(), Vec::new()));
                (OK, long(0))
            }
            DATA => self.on_data(args),
            COMMIT => {
                let (size, sum, data) = self.coming.take().unwrap();
                assert_eq!((data.len(), crc32(&data)), (size, sum));
                (self.open, self.in_no_slot) = (data, true);
                self.recalls += 1;
                (OK, vec![0; 8])
            }
            _ => panic!("op {op}"),
        }
    }

    fn on_data(&mut self, args: &[u8]) -> (u8, Vec<u8>) {
        let at = u32_at(args, 0).unwrap() as usize;
        if self.stale.take().is_some() {
            return (REFUSED, vec![0; 4]);
        }
        let have = self.coming.as_ref().map_or(0, |c| c.2.len());
        if self.coming.is_none() || at != have {
            return (OUT_OF_ORDER, (have as u32).to_le_bytes().to_vec());
        }
        if self.slip_at.is_some_and(|s| at >= s) {
            self.slip_at = None;
            self.coming = None;
            return (OUT_OF_ORDER, vec![0; 4]);
        }
        if let Some((from, left)) = self.refuse_at
            && at >= from
            && left > 0
        {
            self.refuse_at = Some((from, left - 1));
            self.drop_recall();
            return (REFUSED, vec![0; 4]);
        }
        let coming = self.coming.as_mut().unwrap();
        coming.2.extend_from_slice(&args[4..]);
        (OK, (coming.2.len() as u32).to_le_bytes().to_vec())
    }
}

fn run(mut t: Transfer, fake: &mut Fake) -> End {
    let mut now = Instant::now();
    let mut shown = 0.0;
    for _ in 0..60_000 {
        if let Some(message) = t.tick(now) {
            assert!(t.is_waiting());
            if let Some(answer) = fake.answer(&message) {
                t.on_message(&answer, now);
                t.on_message(&answer, now);
            }
        }
        if let Some(open) = t.take_open() {
            assert!(open == fake.open, "kept as it is");
            assert!(fake.coming.is_none(), "before anything is written");
            assert_eq!(t.tick(now), None, "it waits until that is done");
            t.kept();
        }
        if let Some(f) = t.fraction().filter(|_| fake.recalls == 0) {
            assert!((0.0..=1.0).contains(&f), "{f}");
            shown = f;
        }
        if let Some(end) = t.take_end() {
            if fake.open.len() > 256 && !matches!(end, End::Failed { .. }) {
                assert!(shown > 0.0, "it says how far it is");
            }
            assert_eq!(t.tick(now), None, "nothing more is asked");
            return end;
        }
        now += Duration::from_millis(5);
    }
    panic!("it never ended: {t:?}");
}

fn project(n: usize, seed: u8) -> Vec<u8> {
    (0..n).map(|i| (i as u8).wrapping_mul(31) ^ seed).collect()
}

#[test]
fn a_frame_is_packed_and_read_back() {
    assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    for n in 0..20 {
        let body = project(n, 0xA5);
        assert_eq!(unframe(&frame(FILES, &body)), Some((FILES, body)));
    }
    // 00 59 61 01 00 00 80 7F, low bits first
    let bytes = frame(FILES, &[0x80]);
    assert_eq!(
        bytes,
        [
            0xF0, 0x00, 0x32, 0x05, 0x0B, 0x00, 0x00, 0x00, 0x40, 0x7F, 0x00, 0xF7
        ]
    );
    let mut bad = bytes;
    bad[8] ^= 1;
    assert_eq!(unframe(&bad), None, "a damaged one is no message");
    for short in [&[][..], &[0xF0, 0xF7], &[0xF0, 0, 0x32, 0xF7]] {
        assert_eq!(unframe(short), None);
    }
}

#[test]
fn a_snapshot_is_the_open_project() {
    for n in [1, 256, 257, 28_000] {
        let mut fake = Fake::new(project(n, 1));
        assert_eq!(
            run(Transfer::snapshot(), &mut fake),
            End::Read(project(n, 1))
        );
        assert_eq!(fake.recalls, 0, "nothing is written");
    }
}

#[test]
fn a_box_that_is_busy_or_misses_a_question_is_asked_again() {
    let mut fake = Fake::new(project(900, 1));
    (fake.busy, fake.not_now, fake.deaf) = (5, 9, 2);
    assert_eq!(
        run(Transfer::snapshot(), &mut fake),
        End::Read(project(900, 1))
    );
}

#[test]
fn a_project_edited_meanwhile_is_read_again() {
    let mut fake = Fake::new(project(900, 1));
    fake.edit_after = Some(2);
    let End::Read(read) = run(Transfer::snapshot(), &mut fake) else {
        panic!()
    };
    assert!(read == fake.open, "as it is after the edit");
    assert!(read != project(900, 1));
}

#[test]
fn what_cannot_be_read_says_why() {
    let failed = |why| End::Failed { why, lost: false };
    let mut fake = Fake::new(project(900, 1));
    fake.missing = true;
    assert_eq!(run(Transfer::snapshot(), &mut fake), failed(Why::Missing));
    let mut fake = Fake::new(project(900, 1));
    fake.deaf = u32::MAX;
    assert_eq!(run(Transfer::snapshot(), &mut fake), failed(Why::Silent));
    let mut fake = Fake::new(project(900, 1));
    fake.not_now = u32::MAX;
    assert_eq!(run(Transfer::snapshot(), &mut fake), failed(Why::NotNow));
}

#[test]
fn a_recall_becomes_the_open_project() {
    for n in [1, 512, 513, 28_672] {
        let mut fake = Fake::new(project(900, 1));
        fake.busy = 3;
        fake.slip_at = Some(0);
        assert_eq!(
            run(Transfer::recall(project(n, 2)), &mut fake),
            End::Written
        );
        assert_eq!((fake.open, fake.recalls), (project(n, 2), 1));
    }
}

#[test]
fn a_recall_the_box_refuses_leaves_a_project_of_a_slot_alone() {
    let mut fake = Fake::new(project(900, 1));
    fake.refuse_at = Some((0, 1));
    let end = run(Transfer::recall(project(5_000, 2)), &mut fake);
    let refused = End::Failed {
        why: Why::Refused,
        lost: false,
    };
    assert_eq!(end, refused);
    assert_eq!((fake.open, fake.recalls), (project(900, 1), 0));
}

#[test]
fn a_recall_that_breaks_off_says_when_the_open_project_is_lost() {
    let mut fake = Fake::new(project(900, 1));
    (fake.in_no_slot, fake.refuse_at) = (true, Some((1_024, 1)));
    let end = run(Transfer::recall(project(5_000, 2)), &mut fake);
    let lost = End::Failed {
        why: Why::Refused,
        lost: true,
    };
    assert_eq!((end, fake.recalls), (lost, 0), "nothing more is written");
}

#[test]
fn a_box_that_cannot_say_what_is_open_is_asked_again_and_never_written_to() {
    let mut fake = Fake::new(project(900, 1));
    (fake.refuse_at, fake.shut_after) = (Some((1_024, 1)), 20);
    let end = run(Transfer::recall(project(5_000, 2)), &mut fake);
    let intact = End::Failed {
        why: Why::Refused,
        lost: false,
    };
    assert_eq!((end, fake.recalls), (intact, 0));
    let mut fake = Fake::new(project(900, 1));
    (fake.refuse_at, fake.shut_after) = (Some((1_024, 1)), u32::MAX);
    let end = run(Transfer::recall(project(5_000, 2)), &mut fake);
    assert!(matches!(end, End::Failed { lost: true, .. }), "not known");
    assert_eq!(fake.recalls, 0);
}

#[test]
fn a_recall_the_box_took_without_a_word_is_no_failure() {
    let mut fake = Fake::new(project(900, 1));
    fake.mute_commit = true;
    let end = run(Transfer::recall(project(5_000, 2)), &mut fake);
    assert_eq!((end, fake.recalls), (End::Written, 1), "asked once");
}

#[test]
fn a_write_the_box_had_given_up_is_begun_again() {
    let mut fake = Fake::new(project(900, 1));
    fake.stale = Some(1_024);
    let end = run(Transfer::recall(project(5_000, 2)), &mut fake);
    assert_eq!(end, End::Written);
    assert!(fake.open == project(5_000, 2));
}

#[test]
fn a_project_not_to_be_had_halfway_is_read_again() {
    let mut fake = Fake::new(project(900, 1));
    fake.shut_at = Some(512);
    assert_eq!(
        run(Transfer::snapshot(), &mut fake),
        End::Read(project(900, 1))
    );
}

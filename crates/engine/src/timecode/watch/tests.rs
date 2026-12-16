use super::*;

const DT: f64 = 256.0 / 48_000.0;
const NONE: [Kind; 0] = [];

/// A record rolling at normal speed, locked at `record_s`, the deck at
/// `position_s`.
fn rolling(position_s: f64, record_s: f64) -> Block {
    Block {
        dt: DT,
        position_s: Some(position_s),
        track: 1,
        looping: false,
        user_jump: false,
        deck_rate: 1.0,
        record_s: Some(record_s),
        pitch: 1.0,
        since_last_bit: 0.001,
        level: 0.3,
        peak: 0.5,
        phono: false,
        drive: Drive {
            motion: Motion::Roll { speed: 1.0 },
            correction: Correction::None,
        },
    }
}

fn kinds(found: &Found) -> Vec<Kind> {
    found
        .iter()
        .map(|(k, _)| k)
        .filter(|k| *k != Kind::Summary)
        .collect()
}

/// Plays `blocks` blocks from `at`, collecting what was found.
fn play(w: &mut Watch, at: &mut f64, blocks: usize) -> Vec<Kind> {
    let mut all = Vec::new();
    for _ in 0..blocks {
        all.extend(kinds(&w.step(&rolling(*at, *at))));
        *at += DT;
    }
    all
}

#[test]
fn steady_play_finds_nothing_but_the_first_lock() {
    let mut w = Watch::default();
    let mut at = 10.0;
    assert_eq!(play(&mut w, &mut at, 1), [Kind::LockBack]);
    assert_eq!(play(&mut w, &mut at, 500), NONE);
}

#[test]
fn a_jump_back_not_asked_for_is_found_with_where_it_went() {
    let mut w = Watch::default();
    let mut at = 10.0;
    play(&mut w, &mut at, 100);
    let mut b = rolling(at - 2.0, at);
    let found = w.step(&b);
    let (kind, detail) = found.iter().next().unwrap();
    assert_eq!(kind, Kind::JumpBack);
    let Detail::Moved { from, to } = detail else {
        panic!("{detail:?}")
    };
    assert!((from - at).abs() < 1e-9 && (to - (at - 2.0)).abs() < 1e-9);
    // Forward the other way.
    for _ in 0..200 {
        b.position_s = b.position_s.map(|p| p + DT);
        w.step(&b);
    }
    b.position_s = b.position_s.map(|p| p + 1.0);
    assert!(kinds(&w.step(&b)).contains(&Kind::Skip));
}

#[test]
fn the_user_s_jump_a_loop_and_a_needle_drop_are_not_unasked_jumps() {
    let mut w = Watch::default();
    let mut at = 10.0;
    play(&mut w, &mut at, 100);
    // The User's jump: heard the block it is made, it lands after a fade.
    let mut b = rolling(at, at);
    b.user_jump = true;
    w.step(&b);
    let mut b = rolling(at + DT, at);
    w.step(&b);
    b.position_s = Some(40.0);
    assert!(kinds(&w.step(&b)).is_empty(), "the User's jump landing");
    // A loop's wrap.
    let mut at = 40.0;
    play(&mut w, &mut at, 100);
    let mut b = rolling(at - 2.0, at);
    b.looping = true;
    assert!(kinds(&w.step(&b)).is_empty(), "a loop wraps");
    // The record's own seek is a needle drop, logged as such.
    let mut at = at - 2.0;
    play(&mut w, &mut at, 100);
    let mut b = rolling(at, at);
    b.drive.correction = Correction::Seek(100.0);
    assert_eq!(kinds(&w.step(&b)), [Kind::NeedleDrop]);
    let b = rolling(100.0, 100.0);
    let found = kinds(&w.step(&b));
    assert!(!found.contains(&Kind::Skip), "{found:?}");
}

#[test]
fn a_scratch_moves_by_what_it_asks_without_a_jump() {
    let mut w = Watch::default();
    let mut at = 10.0;
    play(&mut w, &mut at, 10);
    for i in 0..400 {
        let speed = if (i / 50) % 2 == 0 { 8.0 } else { -8.0 };
        let mut b = rolling(at, at);
        b.drive.motion = Motion::Handle {
            delta_s: speed * DT,
        };
        let found = kinds(&w.step(&b));
        assert!(
            !found.contains(&Kind::Skip) && !found.contains(&Kind::JumpBack),
            "{found:?}"
        );
        at += speed * DT;
    }
    assert!(jumped(0.3, 0.0) && !jumped(0.1, 0.0) && !jumped(0.3, 0.2));
}

#[test]
fn the_lock_going_is_a_lift_or_a_resync_and_its_return_tells_how_long() {
    let mut w = Watch::default();
    let mut at = 10.0;
    play(&mut w, &mut at, 100);
    let mut b = rolling(at, at);
    b.record_s = None;
    assert_eq!(kinds(&w.step(&b)), [Kind::Resync], "bits still arrive");
    for _ in 0..100 {
        w.step(&b);
    }
    let b = rolling(at, at + 3.0);
    let found = w.step(&b);
    let (kind, detail) = found.iter().next().unwrap();
    assert_eq!(kind, Kind::LockBack);
    let Detail::Lock { last, now, off_s } = detail else {
        panic!("{detail:?}")
    };
    assert_eq!(now, Some(at + 3.0));
    assert!(last.is_some_and(|l| (l - (at - DT)).abs() < 1e-9));
    assert!((off_s - 101.0 * DT).abs() < 1e-9);
    // No bits: the needle lifted.
    let mut w = Watch::default();
    play(&mut w, &mut at, 100);
    let mut b = rolling(at, at);
    b.record_s = None;
    b.since_last_bit = 0.2;
    assert_eq!(kinds(&w.step(&b)), [Kind::LockLost]);
}

#[test]
fn locked_reads_that_disagree_are_a_code_jump() {
    let mut w = Watch::default();
    let mut at = 10.0;
    play(&mut w, &mut at, 100);
    let b = rolling(at, at + 1.8);
    assert_eq!(kinds(&w.step(&b)), [Kind::CodeJump]);
    assert!(!code_disagrees(10.0, 10.0 + DT, 1.0, 1.0, DT));
    assert!(code_disagrees(10.0, 10.1, 1.0, 1.0, DT));
}

#[test]
fn a_weak_signal_is_found_after_a_while_and_a_clip_at_once() {
    let mut w = Watch::default();
    let mut at = 10.0;
    play(&mut w, &mut at, 10);
    let blocks = (WEAK_S / DT).ceil() as usize;
    let mut found = Vec::new();
    for _ in 0..blocks + 5 {
        let mut b = rolling(at, at);
        b.level = 0.01;
        found.extend(kinds(&w.step(&b)));
        at += DT;
    }
    assert_eq!(found, [Kind::Weak], "once, after the time");
    let mut b = rolling(at, at);
    b.level = 0.01;
    b.phono = true;
    assert_eq!(kinds(&w.step(&b)), NONE);
    b.peak = 1.0;
    b.level = 0.3;
    assert_eq!(kinds(&w.step(&b)), [Kind::Clipped]);
}

#[test]
fn each_kind_is_given_at_most_twice_a_second_but_all_are_counted() {
    let mut w = Watch::default();
    let mut at = 10.0;
    play(&mut w, &mut at, 10);
    let mut given = 0;
    let mut summaries = Vec::new();
    for _ in 0..(1.0 / DT) as usize * 2 {
        let mut b = rolling(at, at);
        b.peak = 1.0;
        let found = w.step(&b);
        given += kinds(&found).len();
        summaries.extend(found.iter().filter_map(|(_, d)| match d {
            Detail::Summary { counts, .. } => Some(counts),
            _ => None,
        }));
        at += DT;
    }
    assert!((3..=4).contains(&given), "{given}");
    assert_eq!(summaries.len(), 2);
    let counted: u32 = summaries.iter().map(|c| c.get(Kind::Clipped)).sum();
    assert!(counted > 300, "{counted}");
}

#[test]
fn a_quiet_second_has_no_summary() {
    let mut w = Watch::default();
    let mut summaries = 0;
    for _ in 0..(3.0 / DT) as usize {
        let mut b = rolling(0.0, 0.0);
        b.record_s = None;
        b.since_last_bit = 1.0;
        b.drive.motion = Motion::Free;
        b.deck_rate = 0.0;
        summaries += w
            .step(&b)
            .iter()
            .filter(|(k, _)| *k == Kind::Summary)
            .count();
    }
    assert_eq!(summaries, 0);
}

//! What the engine's real state says is left between two hosts on loopback:
//! known after the lists came, all there once the sync is over, and a device
//! that takes no audio is sent none.

use super::super::overall::Reading;
use super::*;

/// Ticks both with their pages open until `done` says so of what `a` read
/// of `b`.
fn read_until(a: &mut Side, b: &mut Side, done: impl Fn(&Reading) -> bool) -> Reading {
    let id = b.id().to_string();
    let start = Instant::now();
    let mut last = None;
    while start.elapsed() < Duration::from_secs(60) {
        a.host.scope.page_seen = Some(Instant::now());
        a.tick();
        b.tick();
        last = a.host.traffic.reading(&id);
        if let Some(reading) = last.filter(|r| !a.host.busy() && !b.host.busy() && done(r)) {
            return reading;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("never read: {last:?}");
}

/// Two own devices on loopback, `a` with one audio file of 300 KB, shared
/// with `b` or not.
fn paired(shared: bool) -> (Side, Side) {
    let (mut a, mut b) = (side("Studio Mac").called("Mac music"), side("Laptop"));
    a.add_file_track("home", "aa01", "Opening");
    let path = a.dir.path().join("music/home/aa01.mp3");
    std::fs::write(path, vec![7; 300_000]).expect("audio");
    let (a_id, b_id) = (a.id(), b.id());
    a.settings = a
        .settings
        .with_device(&b_id.to_string(), a_id)
        .expect("b on a")
        .with_music(Music::NoAudio);
    if shared {
        a.share_all();
    }
    a.tick();
    let port = a.host.listen_port().expect("a listens");
    b.settings = b
        .settings
        .with_device(&a_id.to_string(), b_id)
        .and_then(|s| s.with_address(&a_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("a on b")
        .with_music(Music::NoAudio);
    (a, b)
}

#[test]
fn what_is_left_is_read_from_both_sides_until_nothing_is() {
    let (mut a, mut b) = paired(true);
    let sent = read_until(&mut a, &mut b, |r| {
        r.outgoing
            .is_some_and(|o| o.total >= 300_000 && o.left() == 0)
            && r.incoming.is_some_and(|i| i.total > 0 && i.left() == 0)
    });
    assert!(!sent.comparing, "{sent:?}");
}

#[test]
fn with_nothing_shared_no_audio_is_waited_for() {
    let (mut a, mut b) = paired(false);
    let sent = read_until(&mut a, &mut b, |r| {
        !r.comparing && r.outgoing.is_some_and(|o| o.total > 0 && o.left() == 0)
    });
    let total = sent.outgoing.expect("known").total;
    assert!(total < 300_000, "the records only: {total}");
}

/// A phone or tablet: the exchange of the lists alone must not start the
/// screen's time again, or a device that is up to date never locks.
#[test]
fn only_music_on_its_way_keeps_the_screen_on_not_a_round() {
    let (mut a, mut b) = paired(false);
    run_until(&mut a, &mut b, |a, _| a.host.busy());
    a.host.pretend_mobile(true);
    assert!(!a.host.keeps_awake(&a.settings), "a round, no music");
    let nothing = Reading {
        comparing: false,
        incoming: None,
        outgoing: None,
    };
    let peer = b.id().to_string();
    let music = ("fades-audio-X", 1_000_000, 0);
    a.host.hear_progress(&peer, nothing, music);
    assert!(a.host.keeps_awake(&a.settings), "music comes");
    a.settings.mobile.keep_awake = false;
    assert!(!a.host.keeps_awake(&a.settings), "switched off");
    a.settings.mobile.keep_awake = true;
    a.host.pretend_mobile(false);
    assert!(!a.host.keeps_awake(&a.settings), "a computer");
}

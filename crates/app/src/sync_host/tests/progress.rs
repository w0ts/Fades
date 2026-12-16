//! What the engine's real state says is left between two hosts on loopback:
//! known after the lists came, all there once the sync is over, and a device
//! that takes no audio is sent none.

use super::super::device_shares::Taking;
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

/// Two own devices on loopback, `a` with one audio file of 300 KB, `b` with
/// what it takes of music.
fn paired(music: Music) -> (Side, Side) {
    let (mut a, mut b) = (side("Studio Mac"), side("Laptop"));
    a.add_file_track("home", "aa01", "Opening");
    let path = a.dir.path().join("music/home/aa01.mp3");
    std::fs::write(path, vec![7; 300_000]).expect("audio");
    let (a_id, b_id) = (a.id(), b.id());
    a.settings = a
        .settings
        .with_device(&b_id.to_string(), a_id)
        .expect("b on a")
        .with_music(Music::All);
    // A gives B everything when B is to take its audio.
    if music == Music::All {
        a.settings = a.settings.giving_all();
    }
    a.tick();
    let port = a.host.listen_port().expect("a listens");
    b.settings = b
        .settings
        .with_device(&a_id.to_string(), b_id)
        .and_then(|s| s.with_address(&a_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("a on b")
        .with_music(music);
    (a, b)
}

#[test]
fn what_is_left_is_read_from_both_sides_until_nothing_is() {
    let (mut a, mut b) = paired(Music::All);
    let sent = read_until(&mut a, &mut b, |r| {
        r.outgoing
            .is_some_and(|o| o.total >= 300_000 && o.left() == 0)
            && r.incoming.is_some_and(|i| i.total > 0 && i.left() == 0)
    });
    assert!(!sent.comparing, "{sent:?}");
    let taken = a.host.taken_by(&b.id().to_string());
    assert_eq!(taken.of("any"), Taking::All);
}

#[test]
fn a_device_that_takes_no_audio_is_not_waited_for() {
    let (mut a, mut b) = paired(Music::NoAudio);
    let sent = read_until(&mut a, &mut b, |r| {
        !r.comparing && r.outgoing.is_some_and(|o| o.total > 0 && o.left() == 0)
    });
    let total = sent.outgoing.expect("known").total;
    assert!(total < 300_000, "the records only: {total}");
    let taken = a.host.taken_by(&b.id().to_string());
    assert_eq!(taken.of("any"), Taking::Nothing);
}

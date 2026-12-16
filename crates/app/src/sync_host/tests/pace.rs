//! Fades Sync during a set, over loopback: the receiving side's engine and
//! rounds take the background's turn. While another piece of background
//! work holds it nothing is merged; once the turn is free the library comes
//! during the set. The sending side is not paced and runs freely.

use super::*;
use crate::background_pace::Pace;

#[test]
fn during_a_set_a_round_waits_its_turn_and_then_syncs() {
    let (mut a, mut b) = (side("Studio Mac").called("Mac music"), side("Laptop"));
    a.add_track("aa01", "Opening");
    let (a_id, b_id) = (a.id(), b.id());
    // A deck plays on B, and other background work has the one turn.
    let pace = Pace::default();
    pace.set(true);
    let other_work = pace.turn();
    b.host.use_pace(&pace);
    b.settings = b
        .settings
        .with_device(&a_id.to_string(), b_id)
        .expect("a on b")
        .with_music(Music::NoAudio);
    b.tick();
    let port = b.host.listen_port().expect("b listens");
    a.settings = a
        .settings
        .with_device(&b_id.to_string(), a_id)
        .and_then(|s| s.with_address(&b_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("b on a");
    a.share_all();
    let start = Instant::now();
    run_until(&mut a, &mut b, |_, _| {
        start.elapsed() > Duration::from_secs(5)
    });
    assert!(b.titles().is_empty(), "nothing merged without the turn");
    // The other work ends: the sync goes on, still during the set.
    drop(other_work);
    run_until(&mut a, &mut b, |_, b| b.titles() == ["Opening"]);
    assert_eq!(b.titles(), ["Opening"], "synced during the set");
    assert!(pace.is_paced());
}

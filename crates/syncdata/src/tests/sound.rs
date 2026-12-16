//! The sound vector of a track travels with it, and a library that synced
//! before they did catches up once.

use fades_library::sound::{self, LEN, MODEL};

use super::*;
use crate::record::Kind;
use crate::sound_catch_up::Caught;
use crate::track_map::SOUND;

/// A vector like the model's, different for each `n`.
fn vector(n: usize) -> Vec<f32> {
    let raw: Vec<f32> = (0..LEN)
        .map(|i| ((i * 7 + n * 131) as f32 * 0.37).sin())
        .collect();
    let norm = raw.iter().map(|x| x * x).sum::<f32>().sqrt();
    raw.iter().map(|x| x / norm).collect()
}

fn give(d: &mut Dev, uid: &str, model: &str, vector: &[f32]) {
    let id = d.track_id(uid).expect("track");
    d.lib.save_sound(id, model, vector).expect("save");
}

/// The text of the vector of `uid` here.
fn packed(d: &mut Dev, uid: &str) -> Option<String> {
    let id = d.track_id(uid)?;
    let vector = sound::stored(d.lib.sync_connection(), id, MODEL).expect("read")?;
    sound::pack(&vector)
}

/// The library as the earlier version left it: its vectors are in no
/// register, and nothing waits to go out.
pub(super) fn as_before(d: &mut Dev) {
    d.sql(
        "DELETE FROM sync_state WHERE grp = ?1",
        params![SOUND.to_owned()],
    );
    d.sql(
        "DELETE FROM sync_meta WHERE key = 'sounds_caught_up'",
        params![],
    );
    d.sql("DELETE FROM sync_dirty", params![]);
}

#[test]
fn the_group_is_named_for_the_model() {
    assert_eq!(SOUND, format!("sound:{MODEL}"));
}

#[test]
fn a_vector_travels_and_is_never_sent_back() {
    let mut a = Dev::new("DEV-A");
    let mut b = Dev::new("DEV-B");
    a.add_track("aa01", "One");
    a.export();
    give(&mut a, "aa01", MODEL, &vector(1));
    assert_eq!(a.export().lines_written, 1, "the vector alone");
    deliver(&a, &b);
    b.import();
    assert_eq!(packed(&mut b, "aa01"), sound::pack(&vector(1)));
    assert_eq!(a.snap(), b.snap());
    assert_eq!(b.export().lines_written, 0, "what came in is no edit");
    for d in [&mut a, &mut b] {
        d.set_rating("aa01", 3);
        assert_eq!(d.export().lines_written, 1, "{}: the rating alone", d.id);
    }
}

#[test]
fn a_device_without_the_vector_never_takes_it_from_the_others() {
    let mut devs = [Dev::new("DEV-A"), Dev::new("DEV-B")];
    for d in &mut devs {
        d.add_track("aa01", "One");
    }
    give(&mut devs[0], "aa01", MODEL, &vector(1));
    devs[0].export();
    // Edited later, on a device that has none.
    devs[1].set_rating("aa01", 4);
    settle(&mut devs);
    for d in &mut devs {
        assert_eq!(packed(d, "aa01"), sound::pack(&vector(1)), "{}", d.id);
    }
}

#[test]
fn a_vector_of_another_model_never_replaces_the_one_here() {
    let mut a = Dev::new("DEV-A");
    let mut b = Dev::new("DEV-B");
    for d in [&mut a, &mut b] {
        d.add_track("aa01", "One");
    }
    a.export();
    // A later version with another model wrote its group.
    let other = sound::pack(&vector(9)).expect("text");
    a.sql(
        "INSERT INTO sync_state (kind, key, grp, clock, value, author, seq) \
         VALUES ('track', 'aa01', 'sound:later', '9999999999999999-00000001-DEV-A', ?1, 'DEV-A', 900)",
        params![format!("\"{other}\"")],
    );
    a.export();
    give(&mut b, "aa01", MODEL, &vector(1));
    b.export();
    deliver(&a, &b);
    b.import();
    assert_eq!(packed(&mut b, "aa01"), sound::pack(&vector(1)));
    let kept = crate::db::load(b.lib.sync_connection(), Kind::Track, "aa01").expect("regs");
    assert!(kept.contains_key("sound:later"), "kept for that version");
    b.set_rating("aa01", 2);
    assert_eq!(b.export().lines_written, 1, "the rating alone");
    // A vector of another model here is not this version's to send.
    b.add_track("aa02", "Two");
    give(&mut b, "aa02", "earlier", &vector(2));
    b.export();
    let regs = crate::db::load(b.lib.sync_connection(), Kind::Track, "aa02").expect("regs");
    assert!(!regs.keys().any(|g| g.starts_with("sound:")), "{regs:?}");
}

#[test]
fn an_updated_library_sends_its_vectors_once_and_nothing_else() {
    let mut a = Dev::new("DEV-A");
    let mut b = Dev::new("DEV-B");
    for n in 0..600 {
        a.add_track(&format!("{n:04}"), "T");
        if n < 590 {
            give(&mut a, &format!("{n:04}"), MODEL, &vector(n));
        }
    }
    a.export();
    as_before(&mut a);
    // Stopped at once: nothing is lost, the next round does it.
    let stopped = CancelToken::new();
    stopped.cancel();
    let options = ExportOptions {
        identify: false,
        compact: false,
    };
    let round = Exporter::new("DEV-A", a.root()).run(&mut a.lib, options, &stopped);
    assert!(matches!(round, Err(crate::Error::Cancelled)), "{round:?}");
    let report = a.export();
    assert_eq!(
        report.sounds,
        Caught {
            taken: 0,
            sent: 590
        }
    );
    assert_eq!(report.lines_written, 590, "the vectors and nothing else");
    let again = a.export();
    assert_eq!((again.sounds, again.lines_written), (Caught::default(), 0));
    deliver(&a, &b);
    b.import();
    assert_eq!(a.snap(), b.snap());
}

#[test]
fn a_vector_the_earlier_version_only_kept_gets_its_row() {
    let mut a = Dev::new("DEV-A");
    let mut b = Dev::new("DEV-B");
    a.add_track("aa01", "One");
    give(&mut a, "aa01", MODEL, &vector(1));
    a.export();
    deliver(&a, &b);
    b.import();
    b.sql("DELETE FROM sound_vectors", params![]);
    b.sql("DELETE FROM sync_dirty", params![]);
    assert_eq!(packed(&mut b, "aa01"), None);
    let report = b.export();
    assert_eq!(report.sounds, Caught { taken: 1, sent: 0 });
    assert_eq!(report.lines_written, 0, "and it is no edit");
    assert_eq!(packed(&mut b, "aa01"), sound::pack(&vector(1)));
}

/// Catching up is no edit: it must not bring back what another device
/// deleted meanwhile.
#[test]
fn catching_up_does_not_bring_back_a_deleted_track() {
    let mut a = Dev::new("DEV-A");
    let mut b = Dev::new("DEV-B");
    a.add_track("aa01", "One");
    a.export();
    deliver(&a, &b);
    b.import();
    b.sql(
        "UPDATE tracks SET path = '/b/one.mp3' WHERE uid = 'aa01'",
        params![],
    );
    give(&mut b, "aa01", MODEL, &vector(1));
    as_before(&mut b);
    std::thread::sleep(std::time::Duration::from_millis(5));
    a.delete_track("aa01");
    a.export();
    std::thread::sleep(std::time::Duration::from_millis(5));
    assert_eq!(b.export().sounds.sent, 1);
    deliver(&a, &b);
    deliver(&b, &a);
    a.import();
    b.import();
    assert_eq!(a.track_id("aa01"), None, "still deleted");
    assert_eq!(b.track_id("aa01"), None, "deleted here too");
}

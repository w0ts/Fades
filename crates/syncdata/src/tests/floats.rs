//! A number that travelled is the number that was sent, so no device takes
//! one for an edit of its own.

use rand::rngs::StdRng;
use rand::{Rng as _, SeedableRng as _};

use super::*;

const SIGNAL: &str = "signal";

/// Measures with every digit a number can have.
fn measures(seed: u64) -> Vec<(String, f64)> {
    let mut rng = StdRng::seed_from_u64(seed);
    (0..200)
        .map(|i| (format!("m{i:03}"), rng.gen_range(-1.0..1.0)))
        .collect()
}

fn stored(d: &mut Dev, uid: &str) -> Vec<(String, f64)> {
    let id = d.track_id(uid).expect("track");
    let all = d.lib.measures().expect("measures");
    let mut out: Vec<(String, f64)> = all
        .into_iter()
        .filter_map(|(name, by_track)| Some((name, *by_track.get(&id)?)))
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

#[test]
fn measures_arrive_exactly_and_are_never_sent_back() {
    let mut a = Dev::new("DEV-A");
    let mut b = Dev::new("DEV-B");
    let id = a.add_track("aa01", "One");
    let sent = measures(7);
    let rows: Vec<(&str, f64)> = sent.iter().map(|(n, v)| (n.as_str(), *v)).collect();
    a.lib.save_measures(id, SIGNAL, &rows).expect("save");
    a.export();
    deliver(&a, &b);
    b.import();
    for d in [&mut a, &mut b] {
        d.set_rating("aa01", 3);
        assert_eq!(d.export().lines_written, 1, "{}: the rating alone", d.id);
    }
    assert!(stored(&mut b, "aa01") == sent, "to the last digit");
}

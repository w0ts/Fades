//! Random edits on three devices, synced in random orders, must converge.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use rand::rngs::StdRng;
use rand::seq::SliceRandom as _;
use rand::{Rng as _, SeedableRng as _};

use super::*;

struct World {
    devs: Vec<Dev>,
    rng: StdRng,
    next: u32,
}

impl World {
    fn new(seed: u64, n: usize) -> Self {
        let ids = ["DEV-A", "DEV-B", "DEV-C"];
        Self {
            devs: ids.iter().take(n).map(|i| Dev::new(i)).collect(),
            rng: StdRng::seed_from_u64(seed),
            next: 0,
        }
    }

    fn uids(dev: &mut Dev) -> Vec<String> {
        let conn = dev.lib.sync_connection();
        let mut stmt = conn
            .prepare("SELECT uid FROM tracks WHERE uid IS NOT NULL ORDER BY uid")
            .expect("q");
        stmt.query_map([], |r| r.get(0))
            .expect("q")
            .flatten()
            .collect()
    }

    fn lists(dev: &mut Dev, kind: &str) -> Vec<i64> {
        let conn = dev.lib.sync_connection();
        let mut stmt = conn.prepare("SELECT id FROM nodes WHERE kind = ?1 AND name NOT LIKE '\\_%' ESCAPE '\\' ORDER BY id").expect("q");
        stmt.query_map([kind], |r| r.get(0))
            .expect("q")
            .flatten()
            .collect()
    }

    fn step(&mut self) {
        let d = self.rng.gen_range(0..self.devs.len());
        let pick = self.rng.gen_range(0..100);
        let n = self.next;
        self.next += 1;
        let dev_id = self.devs[d].id.clone();
        let uids = Self::uids(&mut self.devs[d]);
        let playlists = Self::lists(&mut self.devs[d], "playlist");
        let folders = Self::lists(&mut self.devs[d], "folder");
        let rng = &mut self.rng;
        let dev = &mut self.devs[d];
        let uid = uids.choose(rng).cloned();
        let ctx = Step {
            pick,
            n,
            dev_id,
            uid,
            playlists,
            folders,
        };
        if pick < 45 {
            track_op(dev, rng, &ctx);
        } else {
            list_op(dev, rng, &ctx);
        }
    }
}

struct Step {
    pick: u32,
    n: u32,
    dev_id: String,
    uid: Option<String>,
    playlists: Vec<i64>,
    folders: Vec<i64>,
}

fn track_op(dev: &mut Dev, rng: &mut StdRng, s: &Step) {
    let (n, uid) = (s.n, s.uid.clone());
    {
        match (s.pick, uid) {
            (0..=14, _) => {
                dev.add_track(
                    &format!("{:08x}{n:04}{}", rng.r#gen::<u32>(), s.dev_id.len()),
                    "new",
                );
            }
            (15..=24, Some(u)) => dev.set_title(&u, &format!("title {n}")),
            (25..=32, Some(u)) => dev.set_rating(&u, rng.gen_range(0..=5)),
            (33..=36, Some(u)) => {
                let id = dev.track_id(&u).expect("id");
                dev.lib
                    .sync_connection()
                    .execute(
                        "UPDATE tracks SET bpm = ?2, color = ?3 WHERE id = ?1",
                        params![id, f64::from(rng.gen_range(80..180)), rng.gen_range(0..8)],
                    )
                    .expect("bpm");
            }
            (37..=40, Some(u)) => {
                let id = dev.track_id(&u).expect("id");
                let cue = fades_library::CuePoint {
                    kind: 0,
                    name: format!("c{n}"),
                    start_s: f64::from(n),
                    len_s: 0.0,
                    hotcue: None,
                    display_order: 0,
                    repeats: -1,
                    color: None,
                };
                dev.lib.save_cues(id, &[cue]).expect("cues");
            }
            (41..=44, Some(u)) => {
                dev.lib.sync_connection().execute("DELETE FROM playlist_entries WHERE track_id = (SELECT id FROM tracks WHERE uid = ?1)", [&u]).expect("entries");
                dev.delete_track(&u);
            }
            _ => {}
        }
    }
}

fn list_op(dev: &mut Dev, rng: &mut StdRng, s: &Step) {
    let (n, uid) = (s.n, s.uid.clone());
    let (playlists, folders) = (s.playlists.as_slice(), s.folders.as_slice());
    {
        match (s.pick, uid) {
            (45..=50, _) => {
                let parent = folders.choose(rng).copied().filter(|_| rng.gen_bool(0.3));
                dev.lib
                    .create_node(parent, NodeKind::Playlist, &format!("list {n}"), None)
                    .expect("p");
            }
            (51..=53, _) => {
                let parent = folders.choose(rng).copied().filter(|_| rng.gen_bool(0.3));
                dev.lib
                    .create_node(parent, NodeKind::Folder, &format!("folder {n}"), None)
                    .expect("f");
            }
            (54..=66, Some(u)) => {
                if let Some(&list) = playlists.choose(rng) {
                    let id = dev.track_id(&u).expect("id");
                    dev.lib.add_to_playlist(list, &[id]).expect("add");
                }
            }
            (67..=74, _) => {
                if let Some(&list) = playlists.choose(rng) {
                    let count = dev.lib.entry_count(list);
                    if count > 1 {
                        dev.lib
                            .move_playlist_entries(
                                list,
                                &[rng.gen_range(0..count)],
                                rng.gen_range(0..=count),
                            )
                            .expect("move");
                    }
                }
            }
            (75..=78, _) => {
                if let Some(&list) = playlists.choose(rng) {
                    let count = dev.lib.entry_count(list);
                    if count > 0 {
                        dev.lib
                            .remove_entries(list, &[rng.gen_range(0..count)])
                            .expect("remove");
                    }
                }
            }
            (79..=82, _) => {
                if let Some(&list) = playlists.choose(rng) {
                    let count = dev.lib.entry_count(list);
                    if count > 0 {
                        dev.lib
                            .set_entry_comment(list, rng.gen_range(0..count), &format!("note {n}"))
                            .expect("comment");
                    } else {
                        dev.lib
                            .set_playlist_note(list, &format!("memo {n}"))
                            .expect("note");
                    }
                }
            }
            (83..=86, _) => {
                if let Some(&id) = playlists
                    .iter()
                    .chain(folders)
                    .copied()
                    .collect::<Vec<_>>()
                    .choose(rng)
                {
                    dev.lib
                        .rename_node(id, &format!("renamed {n}"))
                        .expect("rename");
                }
            }
            (87..=90, _) => {
                let all: Vec<i64> = playlists.iter().chain(folders).copied().collect();
                if let (Some(&id), Some(&to)) = (all.choose(rng), folders.choose(rng))
                    && id != to
                {
                    let _ = dev.lib.move_node(id, Some(to));
                }
            }
            (91..=93, _) => {
                if let Some(&id) = playlists
                    .iter()
                    .chain(folders)
                    .copied()
                    .collect::<Vec<_>>()
                    .choose(rng)
                {
                    dev.lib.delete_node(id).expect("delete");
                }
            }
            _ => {}
        }
    }
}

impl World {
    /// One random partial sync: `from` exports and `to` imports.
    fn partial(&mut self) {
        let from = self.rng.gen_range(0..self.devs.len());
        let to = self.rng.gen_range(0..self.devs.len());
        if from == to {
            return;
        }
        self.devs[from].export();
        let (src, id) = (
            self.devs[from].root().to_path_buf(),
            self.devs[from].id.clone(),
        );
        copy_records(&src, self.devs[to].root(), &id);
        self.devs[to].import();
    }
}

trait EntryCount {
    fn entry_count(&mut self, list: i64) -> usize;
}

impl EntryCount for fades_library::Library {
    fn entry_count(&mut self, list: i64) -> usize {
        let n: i64 = self
            .sync_connection()
            .query_row(
                "SELECT COUNT(*) FROM playlist_entries WHERE node_id = ?1",
                [list],
                |r| r.get(0),
            )
            .expect("count");
        usize::try_from(n).unwrap_or(0)
    }
}

fn run(seed: u64, devices: usize, steps: usize) {
    run_in(World::new(seed, devices), seed, steps);
}

fn run_in(mut w: World, seed: u64, steps: usize) {
    for i in 0..steps {
        w.step();
        if w.rng.gen_bool(0.25) {
            w.partial();
        }
        if i % 17 == 16 {
            // A device that never saw another's files keeps working alone.
            w.step();
        }
    }
    settle(&mut w.devs);
    let first = w.devs[0].snap();
    for d in 1..w.devs.len() {
        let other = w.devs[d].snap();
        assert!(
            first == other,
            "seed {seed}: device {d} differs:\n{}",
            diff(&first, &other)
        );
    }
    // Another round changes nothing: the state is stable.
    settle(&mut w.devs);
    assert_eq!(first, w.devs[0].snap(), "seed {seed}: not stable");
}

#[test]
fn two_devices_converge_after_random_edits() {
    for seed in 0..seeds(25) {
        run(seed, 2, 60);
    }
}

#[test]
fn three_devices_converge_after_random_edits_in_any_order() {
    for seed in 1000..1000 + seeds(20) {
        run(seed, 3, 80);
    }
}

#[test]
fn devices_that_import_record_by_record_converge_too() {
    for seed in 2000..2000 + seeds(20) {
        let mut w = World::new(seed, 3);
        for d in &mut w.devs {
            d.turns = Turns::smallest(|| ());
        }
        run_in(w, seed, 80);
    }
}

/// What the app may do to the library `path` between two steps of an import.
fn edit_meanwhile(path: &Path, n: u32) {
    let mut app = Library::open(path).expect("second connection");
    let first = |app: &mut Library, sql: &str| -> Option<i64> {
        let conn = app.sync_connection();
        conn.query_row(sql, [n], |r| r.get(0)).ok()
    };
    let track = first(
        &mut app,
        "SELECT id FROM tracks ORDER BY (id * 7 + ?1) % 5, id LIMIT 1",
    );
    let list = first(
        &mut app,
        "SELECT id FROM nodes WHERE kind = 'playlist' ORDER BY (id * 7 + ?1) % 5, id LIMIT 1",
    );
    match (n % 5, track, list) {
        (0, Some(t), _) => app.set_rating(t, (n % 6) as u8).expect("rating"),
        (1, Some(t), Some(l)) => {
            app.add_to_playlist(l, &[t]).expect("added");
        }
        (2, _, Some(l)) if app.entry_count(l) > 0 => {
            app.set_entry_comment(l, 0, &format!("note {n}"))
                .expect("comment");
        }
        (3, _, Some(l)) if app.entry_count(l) > 1 => {
            app.move_playlist_entries(l, &[0], 2).expect("moved");
        }
        (4, _, Some(l)) => app
            .rename_node(l, &format!("renamed meanwhile {n}"))
            .expect("renamed"),
        _ => {}
    }
}

#[test]
fn devices_edited_while_they_import_converge_too() {
    for seed in 3000..3000 + seeds(12) {
        let mut w = World::new(seed, 3);
        let edits = Arc::new(AtomicU32::new(0));
        for d in &mut w.devs {
            *d = Dev::in_file(&d.id);
            let (path, edits) = (d.library(), Arc::clone(&edits));
            d.turns = Turns::smallest(move || {
                let n = edits.fetch_add(1, Ordering::Relaxed);
                // Now and then, and not for ever: the devices have to settle.
                if n % 5 == 0 && n < 150 {
                    edit_meanwhile(&path, n / 5);
                }
            });
        }
        run_in(w, seed, 120);
        let steps = edits.load(Ordering::Relaxed);
        assert!(steps > 100, "seed {seed}: {steps} steps");
    }
}

#[test]
fn import_order_does_not_matter() {
    // Two devices write; a third imports their files in both orders.
    let mut w = World::new(7, 2);
    for _ in 0..80 {
        w.step();
    }
    w.devs[0].export();
    w.devs[1].export();
    let mut x = Dev::new("DEV-X");
    let mut y = Dev::new("DEV-Y");
    for (first, second) in [(0, 1), (1, 0)] {
        let target = if first == 0 { &mut x } else { &mut y };
        for i in [first, second] {
            copy_records(w.devs[i].root(), target.root(), &w.devs[i].id);
            target.import();
        }
    }
    assert_eq!(x.snap(), y.snap());
}

fn diff(a: &str, b: &str) -> String {
    let (a, b): (Vec<&str>, Vec<&str>) = (a.lines().collect(), b.lines().collect());
    let at = a
        .iter()
        .zip(&b)
        .position(|(x, y)| x != y)
        .unwrap_or(a.len().min(b.len()));
    let from = at.saturating_sub(12);
    format!(
        "--- first\n{}\n--- other\n{}",
        a[from..(at + 8).min(a.len())].join("\n"),
        b[from..(at + 8).min(b.len())].join("\n")
    )
}

/// How many seeds to run: `FADES_SYNC_SEEDS` overrides the default (a longer
/// soak is run by hand).
fn seeds(default: u64) -> u64 {
    std::env::var("FADES_SYNC_SEEDS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(default)
}

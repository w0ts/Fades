//! How long each step of `Browser::refresh` takes, and how long the screen
//! waits for what a set does to the library, on a made-up library of 20,000
//! tracks or a copy of a real one.

use std::time::Instant;

use super::*;

fn step<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let done = work();
    println!(
        "{name:>24} {:7.1} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    done
}

/// A made-up library: 20,000 tracks with 8 cues and a sound vector each, in
/// 200 playlists.
fn made_up(path: &std::path::Path) {
    use fades_library::sound::LEN;
    let mut lib = Library::open(path).expect("library");
    let tx = lib.sync_connection().transaction().expect("transaction");
    tx.execute_batch(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 20000) \
         INSERT INTO tracks (path, title, artist, album, genre, comment, uid, bpm) \
         SELECT '/made-up/Artist ' || (i % 700) || '/Track ' || i || '.mp3', \
         'Track ' || (i * 7919 % 20000), 'Artist ' || (i % 700), 'Album ' || (i % 2000), \
         'Genre ' || (i % 30), 'a comment of some length', printf('%032x', i), 90 + i % 80 FROM n; \
         WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i + 1 FROM n WHERE i < 7) \
         INSERT INTO cues (track_id, position, kind, name, start_s, len_s, hotcue, display_order, repeats) \
         SELECT t.id, n.i, 0, 'cue ' || n.i, n.i * 30.0, 0, n.i, 0, -1 FROM tracks t, n; \
         INSERT INTO nodes (parent, position, kind, name, uuid) \
         SELECT NULL, id / 100, 'playlist', 'list ' || (id / 100), printf('%032x', id) \
         FROM tracks WHERE id % 100 = 0; \
         INSERT INTO playlist_entries (node_id, position, track_id, key) \
         SELECT n.id, t.id % 100, t.id, t.path FROM tracks t JOIN nodes n ON n.position = t.id / 100;",
    )
    .expect("tracks, cues and playlists");
    for id in 1..=20_000_i64 {
        let vector: Vec<f32> = (0..LEN)
            .map(|n| ((n as f32 * 7.0 + id as f32 * 131.0) * 0.37).sin() * 0.06)
            .collect();
        fades_library::sound::store(&tx, id, fades_separate::embed::MODEL, &vector)
            .expect("vector");
    }
    tx.commit().expect("commit");
}

/// The library measured: the copy named by `FADES_REFRESH_LIBRARY`, or one
/// made up in `dir`.
fn measured(dir: &tempfile::TempDir) -> Browser {
    let path = std::env::var_os("FADES_REFRESH_LIBRARY").map_or_else(
        || {
            let path = dir.path().join("library.sqlite");
            made_up(&path);
            path
        },
        PathBuf::from,
    );
    step("open", || Browser::in_file(&path))
}

#[test]
#[ignore = "a measure, on FADES_REFRESH_LIBRARY=<copy of a library> or a made-up one"]
fn what_the_library_work_of_a_set_costs() {
    let dir = tempfile::tempdir().expect("folder");
    let mut b = measured(&dir);
    // Once for what is read only the first time.
    b.add_recordings(&[dir.path().join("Recording 0.wav")]);
    step("recording added", || {
        b.add_recordings(&[dir.path().join("Recording 1.wav")]);
    });
    step("loop added", || {
        b.add_sample(&dir.path().join("Loop 1.wav"), 120.0, 2.0, Some(0.0))
    });
    step("playlist made", || {
        b.new_playlist(None, NodeKind::Playlist, "New Playlist");
    });
    let made = b.nodes.iter().map(|n| n.id).max().expect("playlist");
    let tracks: Vec<i64> = b.rows.iter().take(3).map(|r| r.id).collect();
    step("tracks added to it", || b.add_now(made, &tracks));
    step("its place", || b.move_node(made, None));
    step("playlist deleted", || {
        b.answer(super::dialogs::BrowserAsk::DeleteNode(made));
    });
}

#[test]
#[ignore = "a measure, on FADES_REFRESH_LIBRARY=<copy of a library> or a made-up one"]
fn what_a_refresh_costs() {
    let dir = tempfile::tempdir().expect("folder");
    let mut b = measured(&dir);
    println!("{} tracks", b.rows.len());
    for _ in 0..3 {
        step("refresh", || b.refresh());
    }
    // The part the screen waits for when the rest is read on its thread.
    for _ in 0..3 {
        step("refresh_soon", || b.refresh_soon());
        let mut longest = std::time::Duration::ZERO;
        let began = Instant::now();
        while b.reading.is_some() {
            let started = Instant::now();
            b.poll_reading();
            longest = longest.max(started.elapsed());
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        let (all, longest) = (began.elapsed().as_millis(), longest.as_millis());
        println!("read after {all} ms, the screen waited {longest} ms");
    }
    let lib = b.lib.as_mut().expect("library");
    step("recordings", || lib.recordings_list().ok());
    step("loops", || lib.loops_list().ok());
    step("sounds", || lib.sounds(fades_separate::embed::MODEL).ok());
    step("collections", || b.collections.reload_synced(lib));
    step("shared", || b.shared.reload(lib));
    let since = crate::played_lately::Stamp::now().day_before();
    step("plays", || {
        lib.plays_since(since.date(), since.seconds()).ok()
    });
    let rows = step("tracks", || lib.tracks().expect("tracks"));
    let nodes = step("nodes", || lib.nodes().expect("nodes"));
    step("histories", || lib.history_sessions().ok());
    step("maps", || {
        let index: HashMap<_, _> = rows.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        let paths: HashMap<_, _> = rows.iter().map(|r| (r.path.clone(), r.id)).collect();
        (index, paths)
    });
    step("remote", || b.remote.load(lib));
    step("visible", || fades_library::playlists::visible(&nodes));
    step("members", || b.update_members());
    step("notes", || b.load_notes());
    step("drives", || b.watch_drives());
    step("sets", || b.refresh_sets());
    step("recompute", || b.recompute());
}

//! How long each step of `Browser::refresh` takes, on a copy of a real
//! library.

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

#[test]
#[ignore = "a measure: FADES_REFRESH_LIBRARY=<copy of a library>"]
fn what_a_refresh_costs() {
    let path = std::env::var("FADES_REFRESH_LIBRARY").expect("FADES_REFRESH_LIBRARY");
    let mut b = step("open", || Browser::in_file(std::path::Path::new(&path)));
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

//! A real guest drive read the way the browser reads it (opt-in: set
//! `FADES_GUEST_KEY` to the drive's mount, e.g. `/Volumes/KEY`). Only
//! reads: every reader opens the drive's files read only. Prints counts and
//! timings, never the drive's contents.

use std::path::Path;
use std::time::Instant;

use fades_library::external::{ExternalLibrary, ExternalNode};
use fades_library::outside::{Program, collection_file, guest};

use super::loader::{self, Update};

/// What a library holds, in counts.
#[derive(Debug, Default)]
struct Counts {
    tracks: usize,
    /// Tracks whose file is on the drive.
    found: usize,
    playlists: usize,
    folders: usize,
    entries: usize,
    with_cues: usize,
    cues: usize,
    hotcues: usize,
    loops: usize,
    grids: usize,
    keys: usize,
    bpms: usize,
}

fn count_nodes(nodes: &[ExternalNode], c: &mut Counts) {
    for node in nodes {
        match node {
            ExternalNode::Folder { children, .. } => {
                c.folders += 1;
                count_nodes(children, c);
            }
            ExternalNode::Playlist { tracks, .. } => {
                c.playlists += 1;
                c.entries += tracks.len();
            }
        }
    }
}

fn counts(lib: &ExternalLibrary) -> Counts {
    let mut c = Counts {
        tracks: lib.tracks.len(),
        ..Counts::default()
    };
    for t in &lib.tracks {
        c.found += usize::from(!t.path.is_empty() && Path::new(&t.path).is_file());
        let cues: Vec<_> = t.cues.iter().filter(|q| !q.is_beatgrid()).collect();
        c.with_cues += usize::from(!cues.is_empty());
        c.cues += cues.len();
        c.hotcues += cues.iter().filter(|q| q.hotcue.is_some()).count();
        c.loops += cues.iter().filter(|q| q.len_s > 0.0).count();
        c.grids += usize::from(t.grid.is_some());
        c.keys += usize::from(!t.key_text.is_empty() || t.musical_key.is_some());
        c.bpms += usize::from(t.bpm.is_some());
    }
    count_nodes(&lib.playlists, &mut c);
    c
}

fn report(what: &str, started: Instant, lib: &ExternalLibrary) {
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let c = counts(lib);
    eprintln!(
        "{what}: {:.0} ms: {} tracks ({} on the drive), {} playlists ({} entries), \
         {} folders; {} with cues: {} cues ({} hot, {} loops); {} grids, {} keys, {} BPMs",
        ms,
        c.tracks,
        c.found,
        c.playlists,
        c.entries,
        c.folders,
        c.with_cues,
        c.cues,
        c.hotcues,
        c.loops,
        c.grids,
        c.keys,
        c.bpms
    );
}

#[test]
#[ignore = "needs FADES_GUEST_KEY: a drive's mount, read only"]
fn a_real_guest_drive_reads_as_the_browser_reads_it() {
    let root = fades_formats::env::var("FADES_GUEST_KEY").expect("FADES_GUEST_KEY");
    let root = Path::new(&root);
    assert!(root.is_dir(), "{} is not mounted", root.display());

    // The guest's own thread, without an add-on's readers.
    let started = Instant::now();
    let mut kind = None;
    let mut library = ExternalLibrary::default();
    let (mut failed, mut first_rows) = (None, None);
    loader::read(root, &[], false, &mut |update| {
        match update {
            Update::Kind(k) => kind = Some(k),
            Update::Library(read) => library = read.library,
            Update::Rows(rows) => library = rows.library,
            Update::Marks(marks) => {
                for (i, found) in marks {
                    library.tracks[i].cues = found.cues;
                    library.tracks[i].grid = found.grid;
                }
            }
            Update::Files(tracks) => library.tracks.extend(tracks),
            Update::Tags(_) | Update::Analysis(_) => {}
            Update::Failed(e) => failed = Some(e),
        }
        if !library.tracks.is_empty() {
            first_rows.get_or_insert_with(|| started.elapsed());
        }
        true
    });
    let kind = kind.expect("a kind");
    eprintln!(
        "the browser reads it as {}: first rows after {:.0} ms",
        kind.name(&[]),
        first_rows.unwrap_or_default().as_secs_f64() * 1000.0
    );
    report("  as the browser reads it", started, &library);
    assert_eq!(failed, None);
    for t in library.tracks.iter().filter(|t| t.grid.is_none()) {
        let ext = Path::new(&t.path).extension();
        eprintln!("    no grid: a .{ext:?} track, {:?} s", t.duration_s);
    }

    // Every other reader that finds something on it.
    if let Some(file) = collection_file::on_drive(root) {
        let started = Instant::now();
        match collection_file::read(root, &file) {
            Ok(lib) => report("  collection file", started, &lib),
            Err(e) => eprintln!("  collection file: {e}"),
        }
    }
    for program in Program::ALL {
        let Some(folder) = program.on_drive(root) else {
            continue;
        };
        let started = Instant::now();
        match guest::read_guest(&guest::GuestKind::Program(program, folder), root, &[]) {
            Ok(read) => report(&format!("  {}", program.name()), started, &read.library),
            Err(e) => eprintln!("  {}: {e}", program.name()),
        }
    }

    // As files ("Show as files"): the first rows, then the tags.
    let started = Instant::now();
    let (mut first, mut names, mut tagged) = (None, Vec::new(), std::collections::HashSet::new());
    super::files::stream(root, &mut |update| {
        match update {
            Update::Files(tracks) => {
                first.get_or_insert_with(|| started.elapsed());
                names.extend(tracks.into_iter().map(|t| t.path));
            }
            Update::Tags(rows) => tagged.extend(rows.into_iter().map(|(i, _)| i)),
            _ => {}
        }
        true
    });
    eprintln!(
        "  as files: {} files, first rows after {:.0} ms, {} tagged, all in {:.0} ms",
        names.len(),
        first.unwrap_or_default().as_secs_f64() * 1000.0,
        tagged.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    let untagged = (0..names.len()).filter(|i| !tagged.contains(i));
    for path in untagged.map(|i| Path::new(&names[i])) {
        let size = path.metadata().map_or(0, |m| m.len());
        eprintln!(
            "    no tags read: a .{:?} file of {size} bytes",
            path.extension()
        );
    }
}

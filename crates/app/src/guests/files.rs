//! A guest drive read as files: its audio files, names first (from the
//! file names, at once) and then their tags, in batches, so the first rows
//! show well under a second after the drive arrives. Reads the disk: only
//! on the guest's own thread.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fades_library::external::ExternalTrack;
use fades_library::scan::FileScan;

use super::loader::Update;

/// How deep the walk goes into folders.
const MAX_DEPTH: usize = 16;
/// The first batch goes out after this many files, or `FIRST_WAIT`.
const FIRST_BATCH: usize = 64;
const FIRST_WAIT: Duration = Duration::from_millis(50);
/// Later batches go out at most this often.
const BATCH_EVERY: Duration = Duration::from_millis(250);

/// A row from the file's name alone ("Artist - Title").
pub fn named(path: &Path) -> ExternalTrack {
    let (artist, title) = fades_library::paths::names_from_file_name(path);
    ExternalTrack {
        path: path.to_string_lossy().into_owned(),
        title,
        artist,
        ..ExternalTrack::default()
    }
}

/// `track` with its file's tags; the names from the file name stay where
/// the tags have none.
pub fn tagged(track: &ExternalTrack, scan: FileScan) -> ExternalTrack {
    let t = scan.tags;
    let or = |tag: String, name: &str| if tag.is_empty() { name.to_owned() } else { tag };
    ExternalTrack {
        path: track.path.clone(),
        title: or(t.title, &track.title),
        artist: or(t.artist, &track.artist),
        album: t.album,
        genre: t.genre,
        label: t.label,
        comment: t.comment,
        remixer: t.remixer,
        producer: t.producer,
        key_text: t.key_text,
        musical_key: t.musical_key,
        bpm: t.bpm.filter(|b| *b > 0.0),
        duration_s: t.duration_s,
        rating: i64::from(t.rating),
        playcount: i64::from(t.playcount),
        bitrate: t.bitrate.map(i64::from),
        track_number: t.track_number.map(i64::from),
        filesize_kib: scan.size_kib.and_then(|k| i64::try_from(k).ok()),
        ..ExternalTrack::default()
    }
}

/// The file at `path`, named by its tags, else by its file name.
pub fn read(path: &Path) -> ExternalTrack {
    let named = named(path);
    match fades_library::scan::read(path) {
        Some(scan) => tagged(&named, scan),
        None => named,
    }
}

/// Whether the walk skips `path`: hidden files and folders, and links.
fn skipped(path: &Path) -> bool {
    path.is_symlink()
        || path
            .file_name()
            .is_none_or(|n| n.to_string_lossy().starts_with('.'))
}

/// Gathers what is to be sent and says when a batch is due.
struct Batcher {
    started: Instant,
    last: Option<Instant>,
}

impl Batcher {
    fn due(&self, waiting: usize) -> bool {
        match self.last {
            None => waiting >= FIRST_BATCH || self.started.elapsed() >= FIRST_WAIT,
            Some(last) => last.elapsed() >= BATCH_EVERY,
        }
    }

    fn sent(&mut self) {
        self.last = Some(Instant::now());
    }
}

/// Streams the audio files under `root` through `send`: `Update::Files`
/// batches of names, then `Update::Tags` batches. Stops when `send` says
/// nobody listens any more.
pub fn stream(root: &Path, send: &mut dyn FnMut(Update) -> bool) {
    let mut batch = Batcher {
        started: Instant::now(),
        last: None,
    };
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut waiting: Vec<ExternalTrack> = Vec::new();
    let mut folders = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = folders.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        let mut inner = Vec::new();
        for path in entries.into_iter().filter(|p| !skipped(p)) {
            if path.is_dir() {
                if depth < MAX_DEPTH {
                    inner.push((path, depth + 1));
                }
            } else if crate::is_audio(&path) {
                waiting.push(named(&path));
                paths.push(path);
            }
        }
        // The first folder is walked next.
        folders.extend(inner.into_iter().rev());
        if batch.due(waiting.len()) && !waiting.is_empty() {
            if !send(Update::Files(std::mem::take(&mut waiting))) {
                return;
            }
            batch.sent();
        }
    }
    if !waiting.is_empty() && !send(Update::Files(std::mem::take(&mut waiting))) {
        return;
    }
    let mut tags = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        if let Some(scan) = fades_library::scan::read(path) {
            tags.push((i, tagged(&named(path), scan)));
        }
        if batch.due(usize::MAX) && !tags.is_empty() {
            if !send(Update::Tags(std::mem::take(&mut tags))) {
                return;
            }
            batch.sent();
        }
    }
    if !tags.is_empty() {
        send(Update::Tags(tags));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_name_gives_artist_and_title_until_the_tags_come() {
        let named = named(Path::new("/Volumes/KEY/Sets/Artist - Title.mp3"));
        assert_eq!(
            (named.artist.as_str(), named.title.as_str()),
            ("Artist", "Title")
        );
        let mut scan = FileScan::default();
        scan.tags.title = "Tagged".into();
        scan.tags.bpm = Some(124.0);
        scan.size_kib = Some(2048);
        let t = tagged(&named, scan);
        assert_eq!((t.artist.as_str(), t.title.as_str()), ("Artist", "Tagged"));
        assert_eq!((t.bpm, t.filesize_kib), (Some(124.0), Some(2048)));
        assert_eq!(t.path, named.path);
    }

    #[test]
    fn audio_files_stream_in_order_and_hidden_ones_stay_out() {
        let root = std::env::temp_dir().join(format!("fades-guest-files-{}", std::process::id()));
        drop(std::fs::remove_dir_all(&root));
        for file in [
            "b - Two.mp3",
            "A/a - One.wav",
            ".hidden/x.mp3",
            "._y.mp3",
            "notes.txt",
        ] {
            let path = root.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"not audio").unwrap();
        }
        let mut updates = Vec::new();
        stream(&root, &mut |u| {
            updates.push(u);
            true
        });
        let names: Vec<String> = updates
            .iter()
            .flat_map(|u| match u {
                Update::Files(tracks) => tracks.iter().map(|t| t.title.clone()).collect(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(names, ["Two", "One"], "the root's files, then its folders'");
        assert!(
            updates.iter().all(|u| matches!(u, Update::Files(_))),
            "files that are no audio give no tags"
        );
        let mut first = 0;
        stream(&root, &mut |_| {
            first += 1;
            false
        });
        assert_eq!(first, 1, "stops when nobody listens");
        std::fs::remove_dir_all(&root).unwrap();
    }
}

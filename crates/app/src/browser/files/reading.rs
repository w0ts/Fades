//! Reads the new files a music folder scan found on several threads and
//! hands them on in the order the scan found them, so the library stores
//! the same rows, under the same ids, whatever the number of readers.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;

/// How many files a folder scan reads at once: the rescan's rule, about
/// half the cores, so the machine keeps room for playing.
pub(super) fn readers() -> usize {
    crate::rescan_queue::readers(
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get),
    )
}

/// Reads each of `files` with `read` on `readers` threads and gives
/// `take` the file and what was read, in the order of `files`. When
/// `take` says no more, the readers stop after the file each one is on.
/// A read that panics gives the default, as a file that cannot be read
/// does.
pub(super) fn read_in_order<T: Send + Default>(
    files: &[PathBuf],
    readers: usize,
    read: &(dyn Fn(&Path) -> T + Sync),
    mut take: impl FnMut(&Path, T) -> bool,
) {
    let next = AtomicUsize::new(0);
    let (read_tx, read_rx) = mpsc::channel();
    std::thread::scope(|scope| {
        for _ in 0..readers.clamp(1, files.len().max(1)) {
            let (next, read_tx) = (&next, read_tx.clone());
            scope.spawn(move || {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(file) = files.get(at) else { break };
                    if read_tx.send((at, read_one(read, file))).is_err() {
                        break;
                    }
                }
            });
        }
        drop(read_tx);
        let mut early = BTreeMap::new();
        let mut due = 0;
        for (at, value) in read_rx {
            early.insert(at, value);
            while let Some(value) = early.remove(&due) {
                if !take(&files[due], value) {
                    next.store(files.len(), Ordering::Relaxed);
                    return;
                }
                due += 1;
            }
        }
    });
}

fn read_one<T: Default>(read: &(dyn Fn(&Path) -> T + Sync), file: &Path) -> T {
    crate::support::crash::job(|| Ok(read(file))).unwrap_or_else(|e| {
        log::warn!("music folders: cannot read {}: {e}", file.display());
        T::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_library::{FileFacts, Library, TrackRow};

    fn wavs(name: &str, count: usize) -> (PathBuf, Vec<PathBuf>) {
        let dir = std::env::temp_dir().join(format!("fades-reading-{name}-{}", std::process::id()));
        let files = (1..=count)
            .map(|i| {
                let track = fades_decode::Track::from_stereo(44_100, vec![0.0; 2 * 441 * i]);
                crate::sample_capture::write_wav(&dir, &format!("t{i:02}"), &track).unwrap()
            })
            .collect();
        (dir, files)
    }

    fn stored(files: &[PathBuf], readers: usize) -> Vec<TrackRow> {
        let mut read = Vec::new();
        read_in_order(files, readers, &FileFacts::read, |file, facts| {
            read.push((file.to_path_buf(), facts));
            true
        });
        let mut lib = Library::open_in_memory().unwrap();
        lib.add_read_files(read).unwrap();
        lib.tracks().unwrap()
    }

    #[test]
    fn several_readers_store_the_rows_one_reader_stores() {
        let (dir, mut files) = wavs("same", 16);
        files.push(dir.join("missing.wav"));
        let one = stored(&files, 1);
        assert_eq!(
            one.len(),
            files.len(),
            "a file that cannot be read is added too"
        );
        assert!(one[3].duration_s.is_some_and(|d| d > 0.0));
        let paths: Vec<&str> = one.iter().map(|t| t.path.as_str()).collect();
        let found: Vec<_> = files.iter().map(|f| f.to_string_lossy()).collect();
        assert_eq!(paths, found, "ids follow the order the scan found");
        for readers in [2, 4, 8] {
            assert_eq!(stored(&files, readers), one, "{readers} readers");
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn every_file_is_handed_on_once_in_order() {
        let files: Vec<PathBuf> = (0..500).map(|i| PathBuf::from(format!("/f/{i}"))).collect();
        let len = |p: &Path| p.as_os_str().len();
        let mut got = Vec::new();
        read_in_order(&files, 6, &len, |file, n| {
            got.push((file.to_path_buf(), n));
            true
        });
        let want: Vec<_> = files.iter().map(|f| (f.clone(), len(f))).collect();
        assert_eq!(got, want);
        read_in_order(&[], 4, &len, |_, _| unreachable!("no file"));
    }

    #[test]
    fn saying_no_more_stops_the_readers() {
        let files = vec![PathBuf::from("/f"); 2_000];
        let reads = AtomicUsize::new(0);
        let slow = |_: &Path| {
            reads.fetch_add(1, Ordering::Relaxed);
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let mut taken = 0;
        read_in_order(&files, 4, &slow, |_, ()| {
            taken += 1;
            taken < 3
        });
        assert_eq!(taken, 3);
        assert!(reads.load(Ordering::Relaxed) < 100, "the readers stopped");
    }

    #[test]
    fn a_read_that_panics_gives_the_default_and_the_rest_goes_on() {
        let files: Vec<PathBuf> = ["a", "bad", "c"].iter().map(PathBuf::from).collect();
        let read = |p: &Path| {
            assert!(p != Path::new("bad"), "unreadable");
            1
        };
        let mut got = Vec::new();
        read_in_order(&files, 2, &read, |_, n| {
            got.push(n);
            true
        });
        assert_eq!(got, [1, 0, 1]);
    }
}

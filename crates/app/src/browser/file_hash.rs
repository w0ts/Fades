//! A track file's stem hash, worked out on a thread of its own: it reads
//! the whole file, which would hold the screen still for a large one.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError, channel};

/// Where a file's hash stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hashing {
    Running,
    Done([u32; 4]),
    /// The file could not be read; asked again, it is not read again.
    Failed,
}

#[derive(Debug, Default)]
pub(crate) struct FileHashes {
    running: HashMap<i64, Receiver<Option<[u32; 4]>>>,
    failed: HashSet<i64>,
}

impl FileHashes {
    /// The hash of track `id`'s `file`: started in the background on the
    /// first call, `Running` until it is there.
    pub(crate) fn get(&mut self, id: i64, file: &Path) -> Hashing {
        if self.failed.contains(&id) {
            return Hashing::Failed;
        }
        let Some(job) = self.running.get(&id) else {
            self.start(id, file.to_path_buf());
            return Hashing::Running;
        };
        let result = match job.try_recv() {
            Err(TryRecvError::Empty) => return Hashing::Running,
            Ok(Some(hash)) => Hashing::Done(hash),
            Ok(None) | Err(TryRecvError::Disconnected) => Hashing::Failed,
        };
        self.running.remove(&id);
        if result == Hashing::Failed {
            self.failed.insert(id);
        }
        result
    }

    fn start(&mut self, id: i64, file: PathBuf) {
        let (send, receive) = channel();
        let spawned = std::thread::Builder::new()
            .name("fades-stem-hash".to_owned())
            .spawn(move || {
                let hash = fades_library::storage::track_hash(None, &file)
                    .inspect_err(|e| log::warn!("stems: cannot hash {}: {e}", file.display()))
                    .ok();
                // The browser may be gone: nobody to tell then.
                send.send(hash).ok();
            });
        match spawned {
            Ok(_) => {
                self.running.insert(id, receive);
            }
            Err(e) => {
                log::warn!("stems: no thread to hash track {id}: {e}");
                self.failed.insert(id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    fn wait(hashes: &mut FileHashes, id: i64, file: &Path) -> Hashing {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let state = hashes.get(id, file);
            if state != Hashing::Running || Instant::now() > deadline {
                return state;
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    #[test]
    fn a_file_is_hashed_in_the_background_like_on_the_spot() {
        let dir = std::env::temp_dir().join(format!("fades-file-hash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("track.wav");
        std::fs::write(&file, vec![7u8; 100_000]).unwrap();
        let expected = fades_library::storage::track_hash(None, &file).unwrap();
        let mut hashes = FileHashes::default();
        assert_eq!(hashes.get(1, &file), Hashing::Running, "it starts");
        assert_eq!(wait(&mut hashes, 1, &file), Hashing::Done(expected));
        let missing = dir.join("missing.wav");
        assert_eq!(wait(&mut hashes, 2, &missing), Hashing::Failed);
        assert_eq!(hashes.get(2, &missing), Hashing::Failed, "not read again");
        std::fs::remove_dir_all(&dir).ok();
    }
}

//! The library read again after a sync changed it: what takes long is read
//! on a thread of its own, with a connection of its own, and taken in when
//! it is still how the library is. The person's own edits read it at once
//! (`Browser::refresh_changed`).

use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::Duration;

use fades_library::{Changes, Library, TrackRow};

use super::Browser;
use super::collections_menu::Synced;

/// Readings given up because the library changed meanwhile, before one is
/// shown that lacks what was written elsewhere since.
const TRIES: u32 = 3;

/// How long a reading waits before it begins, from the [`TRIES`]th on: a
/// library written to for a while (a long sync) is not read all the time.
const REST: Duration = Duration::from_secs(2);

/// What takes long to read of a large library.
#[derive(Debug)]
pub(super) struct Read {
    pub rows: fades_library::Result<Vec<TrackRow>>,
    pub sounds: HashMap<i64, Vec<f32>>,
    pub synced: Synced,
}

impl Read {
    pub fn of(lib: &mut Library, devices: Option<&BTreeSet<String>>) -> Self {
        Self {
            rows: lib.tracks(),
            sounds: lib.sounds(fades_separate::embed::MODEL).unwrap_or_default(),
            synced: Synced::read(lib, devices),
        }
    }
}

/// What a reading goes by: anything else now, and it is out of date.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Seen {
    library: Changes,
    devices: Option<BTreeSet<String>>,
}

/// A reading under way.
#[derive(Debug)]
pub(super) struct Reading {
    read: Receiver<Result<Read, String>>,
    /// How things were before it began.
    seen: Seen,
    tries: u32,
}

/// What becomes of a reading that ended.
#[derive(Debug, PartialEq, Eq)]
enum Next {
    Take,
    /// The library changed meanwhile: what was read may lack an edit.
    ReadAgain,
    /// Others keep changing it: shown as it was, and read again.
    TakeAndReadAgain,
}

fn next(seen: &Seen, now: Option<&Seen>, tries: u32) -> Next {
    let Some(now) = now else {
        return Next::ReadAgain;
    };
    // What was read has all the person's own edits.
    let own = now.library.same_here(&seen.library) && now.devices == seen.devices;
    if now == seen {
        Next::Take
    } else if own && tries >= TRIES {
        Next::TakeAndReadAgain
    } else {
        Next::ReadAgain
    }
}

fn rest_before(tries: u32) -> Duration {
    if tries > TRIES { REST } else { Duration::ZERO }
}

impl Browser {
    /// [`refresh`](Self::refresh), without making the screen wait for the
    /// long part: for what another connection changed. A library that has no
    /// file is read at once.
    pub(crate) fn refresh_soon(&mut self) {
        // One that runs sees by itself that the library changed.
        if self.reading.is_none() {
            self.read_apart(1);
        }
    }

    fn read_apart(&mut self, tries: u32) {
        let path = self.lib.as_ref().ok().and_then(Library::file_path);
        let (Some(path), Some(seen)) = (path, self.seen_now()) else {
            self.refresh();
            return;
        };
        match self.start_reading(path, seen.devices.clone(), rest_before(tries)) {
            Ok(read) => self.reading = Some(Reading { read, seen, tries }),
            Err(e) => {
                log::warn!("cannot read the library on a thread: {e}");
                self.refresh();
            }
        }
    }

    fn seen_now(&self) -> Option<Seen> {
        let library = self.lib.as_ref().ok()?.changes().ok()?;
        let devices = self.collections.devices.clone();
        Some(Seen { library, devices })
    }

    fn start_reading(
        &self,
        path: PathBuf,
        devices: Option<BTreeSet<String>>,
        rest: Duration,
    ) -> std::io::Result<Receiver<Result<Read, String>>> {
        let (tx, read) = mpsc::channel();
        let ctx = self.ctx.clone();
        std::thread::Builder::new()
            .name("library-read".into())
            .spawn(move || {
                std::thread::sleep(rest);
                let all = Library::open(&path)
                    .map(|mut lib| Read::of(&mut lib, devices.as_ref()))
                    .map_err(|e| e.to_string());
                let _ = tx.send(all);
                if let Some(ctx) = ctx {
                    ctx.request_repaint();
                }
            })?;
        Ok(read)
    }

    /// Takes in a reading that ended; once a frame.
    pub(crate) fn poll_reading(&mut self) {
        let Some(reading) = &self.reading else { return };
        let read = match reading.read.try_recv() {
            Ok(Ok(read)) => read,
            Err(TryRecvError::Empty) => return,
            failed => {
                log::warn!("the library could not be read on a thread: {failed:?}");
                self.refresh();
                return;
            }
        };
        let tries = reading.tries;
        let next = next(&reading.seen, self.seen_now().as_ref(), tries);
        self.reading = None;
        if next != Next::ReadAgain {
            self.refresh_with(read);
        }
        if next != Next::Take {
            self.read_apart(tries.saturating_add(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A browser on a library file holding one track, and another
    /// connection to that file, as the sync has.
    fn on_a_file(dir: &tempfile::TempDir) -> (Browser, Library) {
        let path = dir.path().join("library.sqlite");
        let mut other = Library::open(&path).expect("library");
        add(&mut other, dir, "first.mp3");
        (Browser::in_file(&path), other)
    }

    fn add(lib: &mut Library, dir: &tempfile::TempDir, name: &str) -> i64 {
        let file = dir.path().join(name);
        std::fs::write(&file, b"x").expect("file");
        lib.add_file(&file).expect("added")
    }

    /// Waits for the reading's thread, then takes one step.
    fn step(b: &mut Browser) {
        let started = std::time::Instant::now();
        while b.reading.is_some() {
            let before = b.reading.as_ref().map(|r| r.tries);
            b.poll_reading();
            if b.reading.as_ref().map(|r| r.tries) != before {
                return;
            }
            assert!(started.elapsed().as_secs() < 60, "the reading did not end");
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }

    #[test]
    fn what_lacks_an_edit_of_ones_own_is_never_shown() {
        let dir = tempfile::tempdir().expect("folder");
        let (mut b, mut sync) = on_a_file(&dir);
        let seen = b.seen_now().expect("seen");
        assert_eq!(next(&seen, Some(&seen), 1), Next::Take);
        assert_eq!(next(&seen, Some(&seen), TRIES), Next::Take);
        assert_eq!(next(&seen, None, TRIES), Next::ReadAgain);
        add(&mut sync, &dir, "second.mp3");
        let elsewhere = b.seen_now().expect("seen");
        assert_eq!(next(&seen, Some(&elsewhere), 1), Next::ReadAgain);
        let late = next(&seen, Some(&elsewhere), TRIES);
        assert_eq!(late, Next::TakeAndReadAgain);
        add(b.library().expect("library"), &dir, "third.mp3");
        let own = b.seen_now().expect("seen");
        assert_eq!(next(&seen, Some(&own), TRIES + 5), Next::ReadAgain);
    }

    #[test]
    fn only_a_library_that_keeps_changing_is_read_at_rests() {
        assert_eq!(rest_before(1), Duration::ZERO);
        assert_eq!(rest_before(TRIES), Duration::ZERO);
        assert_eq!(rest_before(TRIES + 1), REST);
    }

    #[test]
    fn what_a_sync_added_comes_without_waiting_for_it() {
        let dir = tempfile::tempdir().expect("folder");
        let (mut b, mut sync) = on_a_file(&dir);
        add(&mut sync, &dir, "second.mp3");
        b.refresh_soon();
        assert_eq!(b.rows.len(), 1, "read on its thread");
        step(&mut b);
        assert_eq!(b.rows.len(), 2);
        assert!(b.reading.is_none(), "taken the first time");
    }

    #[test]
    fn an_edit_made_meanwhile_is_neither_lost_nor_shown_old() {
        let dir = tempfile::tempdir().expect("folder");
        let (mut b, mut sync) = on_a_file(&dir);
        add(&mut sync, &dir, "second.mp3");
        b.refresh_soon();
        let id = b.rows[0].id;
        // The person's edit, on this connection, after the reading began.
        let lib = b.library().expect("library");
        lib.set_rating(id, 5).expect("rated");
        b.refresh_track(id);
        step(&mut b);
        assert!(b.reading.is_some(), "what was read is not taken");
        assert_eq!(b.row(id).expect("row").rating, 5);
        step(&mut b);
        assert_eq!((b.rows.len(), b.row(id).expect("row").rating), (2, 5));
    }

    #[test]
    fn a_library_that_keeps_changing_shows_and_is_read_on_its_thread_to_the_end() {
        let dir = tempfile::tempdir().expect("folder");
        let (mut b, mut sync) = on_a_file(&dir);
        b.refresh_soon();
        for n in 1..=TRIES {
            assert_eq!(b.rows.len(), 1, "not shown before the last try");
            add(&mut sync, &dir, &format!("more {n}.mp3"));
            step(&mut b);
        }
        assert!(b.rows.len() >= TRIES as usize, "shown, though it lacks one");
        assert!(b.reading.is_some(), "and read again");
        step(&mut b);
        assert!(b.reading.is_none());
        assert_eq!(b.rows.len(), 1 + TRIES as usize);
    }

    #[test]
    fn reading_at_once_drops_a_reading_under_way() {
        let dir = tempfile::tempdir().expect("folder");
        let (mut b, mut sync) = on_a_file(&dir);
        b.refresh_soon();
        add(&mut sync, &dir, "second.mp3");
        b.refresh();
        assert!(b.reading.is_none());
        assert_eq!(b.rows.len(), 2);
    }
}

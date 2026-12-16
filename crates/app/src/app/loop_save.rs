//! Loops saved as files: written one after another on a thread of their own,
//! and listed under Loops once they are there.

use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::Duration;

use eframe::egui::Context;
use fades_engine::Track;

use crate::App;

/// How soon to look again for a loop being written.
const LOOK_AGAIN: Duration = Duration::from_millis(30);

/// A loop to write.
pub(super) struct Loop {
    pub dir: PathBuf,
    pub name: String,
    pub track: Track,
    pub bpm: f64,
    pub grid_anchor_s: Option<f64>,
}

impl Loop {
    fn write(self) -> Written {
        Written {
            file: crate::sample_capture::write_wav(&self.dir, &self.name, &self.track)
                .map_err(|e| e.to_string()),
            duration_s: self.track.duration_s(),
            name: self.name,
            bpm: self.bpm,
            grid_anchor_s: self.grid_anchor_s,
        }
    }
}

/// A loop written, or why it was not.
struct Written {
    file: Result<PathBuf, String>,
    name: String,
    duration_s: f64,
    bpm: f64,
    grid_anchor_s: Option<f64>,
}

/// The thread that writes, from the first loop saved on.
struct Writer {
    loops: Sender<Loop>,
    written: Receiver<Written>,
}

impl Writer {
    fn start() -> std::io::Result<Self> {
        let (loops, to_write) = mpsc::channel::<Loop>();
        let (done, written) = mpsc::channel();
        std::thread::Builder::new()
            .name("loop files".into())
            .spawn(move || {
                // One at a time: two of one name get a file each.
                for one in to_write {
                    if done.send(one.write()).is_err() {
                        return;
                    }
                }
            })?;
        Ok(Self { loops, written })
    }
}

#[derive(Default)]
pub(crate) struct LoopSaves {
    writer: Option<Writer>,
    /// Loops not listed yet.
    waiting: usize,
}

impl LoopSaves {
    fn write(&mut self, one: Loop) -> std::io::Result<()> {
        let writer = match self.writer.take() {
            Some(writer) => writer,
            None => Writer::start()?,
        };
        writer
            .loops
            .send(one)
            .map_err(|_| std::io::Error::other("the thread that writes loops stopped"))?;
        self.writer = Some(writer);
        self.waiting += 1;
        Ok(())
    }

    /// The loops written since the last look.
    fn take(&mut self) -> Vec<Written> {
        let mut written = Vec::new();
        while let Some(writer) = &self.writer {
            match writer.written.try_recv() {
                Ok(one) => written.push(one),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => self.writer = None,
            }
        }
        self.waiting = self.waiting.saturating_sub(written.len());
        if self.writer.is_none() {
            self.say_lost();
        }
        written
    }

    /// Waits for every loop still being written.
    fn finish(&mut self) -> Vec<Written> {
        let written: Vec<Written> = self.writer.take().map_or_default(|w| {
            drop(w.loops);
            w.written.iter().collect()
        });
        self.waiting = self.waiting.saturating_sub(written.len());
        self.say_lost();
        written
    }

    /// The thread is gone: what still waited for it is not written.
    fn say_lost(&mut self) {
        if std::mem::take(&mut self.waiting) > 0 {
            crate::toast::error("Cannot write the loop: the thread that writes loops stopped");
        }
    }
}

impl App {
    pub(super) fn write_loop(&mut self, one: Loop) {
        if let Err(e) = self.loop_saves.write(one) {
            crate::toast::error(format!("Cannot write the loop: {e}"));
        }
    }

    /// Every frame: lists the loops written since the last one.
    pub(crate) fn poll_loop_saves(&mut self, ctx: &Context) {
        for written in self.loop_saves.take() {
            self.list_loop(written);
        }
        if self.loop_saves.waiting > 0 {
            ctx.request_repaint_after(LOOK_AGAIN);
        }
    }

    /// Before the app closes: no loop asked for is left out.
    pub(crate) fn finish_loop_saves(&mut self) {
        for written in self.loop_saves.finish() {
            self.list_loop(written);
        }
    }

    fn list_loop(&mut self, loop_: Written) {
        let path = match loop_.file {
            Ok(path) => path,
            Err(e) => {
                crate::toast::error(format!("Cannot write the loop: {e}"));
                return;
            }
        };
        if self
            .browser
            .add_sample(&path, loop_.bpm, loop_.duration_s, loop_.grid_anchor_s)
            .is_some()
        {
            crate::toast::info(format!("Loop saved to Loops: {}", loop_.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(dir: &std::path::Path, name: &str) -> Loop {
        Loop {
            dir: dir.to_path_buf(),
            name: name.to_owned(),
            track: Track::from_stereo(8_000, vec![0.25; 8_000]),
            bpm: 120.0,
            grid_anchor_s: None,
        }
    }

    #[test]
    fn loops_of_one_name_are_written_in_order_to_a_file_each() {
        let dir = tempfile::tempdir().expect("folder");
        let mut saves = LoopSaves::default();
        for _ in 0..3 {
            saves.write(named(dir.path(), "Loop")).expect("asked");
        }
        assert_eq!(saves.waiting, 3);
        let files: Vec<String> = saves
            .finish()
            .into_iter()
            .map(|w| w.file.expect("written"))
            .map(|f| f.file_name().expect("name").to_string_lossy().into_owned())
            .collect();
        assert_eq!(files, ["Loop.wav", "Loop 2.wav", "Loop 3.wav"]);
        assert_eq!(saves.waiting, 0);
        saves.write(named(dir.path(), "After")).expect("asked");
        assert_eq!(saves.finish().len(), 1, "a writer again when needed");
    }

    #[test]
    fn loops_are_not_waited_for_once_their_thread_is_gone() {
        let (loops, _) = mpsc::channel();
        let (_, written) = mpsc::channel();
        let mut saves = LoopSaves {
            writer: Some(Writer { loops, written }),
            waiting: 2,
        };
        assert!(saves.take().is_empty());
        assert_eq!(saves.waiting, 0);
        let dir = tempfile::tempdir().expect("folder");
        saves.write(named(dir.path(), "After")).expect("a new one");
        assert_eq!(saves.finish().len(), 1);
    }

    #[test]
    fn a_loop_that_cannot_be_written_says_why() {
        let dir = tempfile::tempdir().expect("folder");
        let file = dir.path().join("a file");
        std::fs::write(&file, b"x").expect("file");
        let mut saves = LoopSaves::default();
        saves.write(named(&file, "Loop")).expect("asked");
        assert!(saves.finish()[0].file.is_err());
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The jobs on a real box: its parameter channel opened for the job, the
//! job fed every body and the time, what it returns sent. Blocking: run on
//! a worker thread, never on the UI or audio thread. Each job can be
//! stopped through its flag.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::job::{Copy, End, Next, Restore, Stage};
use super::project::{Layout, Project, Trailers};
use crate::usb::BoxId;
use crate::usb::params::{Inbound, ParamChannel};

/// How long one wait for a body lasts before the job's clock is looked at.
const STEP: Duration = Duration::from_millis(50);

/// How far a job is, for the deck.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// The project comes in: bytes so far, of the total (0 until known).
    Copying {
        bytes: usize,
        total: usize,
    },
    /// The box's current project is read before a load, to check the
    /// snapshot fits it.
    Checking,
    Loading(Stage),
}

/// What a load ended in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Loaded {
    /// The box holds what was sent (`differs` = `None`), or reads back with
    /// these differences.
    Done { differs: Option<String> },
    /// Somebody answered NO on the box: it kept its project.
    Refused,
}

fn send_all(chan: &mut ParamChannel, next: &Next) -> Result<(), String> {
    for b in &next.send {
        chan.send(b)?;
    }
    if let Some(note) = &next.note {
        log::info!("Overbridge snapshot: {note}");
    }
    Ok(())
}

/// Runs the copy on an open channel until it ends.
fn run_copy(
    chan: &mut ParamChannel,
    layout: Layout,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Project, String> {
    let (mut job, first) = Copy::start(seq_start(), layout, Instant::now());
    send_all(chan, &first)?;
    let mut shown = 0;
    loop {
        if stop.load(Relaxed) {
            return Err("stopped".into());
        }
        let next = match chan.recv(STEP) {
            Some(Inbound::Body(b)) => job.on_body(&b, Instant::now()),
            Some(Inbound::Failed(e)) => return Err(format!("reading from the box: {e}")),
            None => job.tick(Instant::now()),
        };
        send_all(chan, &next)?;
        let arrived = job.arrived();
        if arrived.bytes != shown {
            shown = arrived.bytes;
            progress(Progress::Copying {
                bytes: arrived.bytes,
                total: arrived.total,
            });
        }
        match next.end {
            Some(End::Copied(p)) => return Ok(*p),
            Some(End::Failed(why)) => return Err(why),
            Some(other) => return Err(format!("unexpected end of a copy: {other:?}")),
            None => {}
        }
    }
}

/// Reads the box's whole project (its own recall's copy: it reads only).
pub fn copy(
    id: &BoxId,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Project, String> {
    let mut chan = ParamChannel::open(id)?;
    progress(Progress::Copying { bytes: 0, total: 0 });
    run_copy(&mut chan, Layout::of(id.usb_pid), stop, progress)
}

/// Loads `project` onto the box and reads it back. For a box whose layout
/// Fades does not know, its current project is read first and the
/// snapshot must fit it. Never saves anything on the box.
pub fn restore(
    id: &BoxId,
    project: Project,
    trailers: Trailers,
    stop: &AtomicBool,
    progress: &mut dyn FnMut(Progress),
) -> Result<Loaded, String> {
    if project.layout() != Layout::of(id.usb_pid) {
        return Err("the snapshot was taken on another kind of box".into());
    }
    let mut chan = ParamChannel::open(id)?;
    if project.layout() == Layout::Unknown {
        progress(Progress::Checking);
        let current = run_copy(&mut chan, project.layout(), stop, &mut |_| {})?;
        project.fits_over(&current)?;
    }
    let (mut job, first) =
        Restore::start(seq_start(), mark_id(), project, trailers, Instant::now())?;
    progress(Progress::Loading(job.stage()));
    send_all(&mut chan, &first)?;
    let mut stage = job.stage();
    loop {
        if stop.load(Relaxed) && stage != Stage::ReadingBack {
            let n = job.cancel();
            send_all(&mut chan, &n)?;
            return Err("stopped".into());
        }
        let next = match chan.recv(STEP) {
            Some(Inbound::Body(b)) => job.on_body(&b, Instant::now()),
            Some(Inbound::Failed(e)) => return Err(format!("reading from the box: {e}")),
            None => job.tick(Instant::now()),
        };
        send_all(&mut chan, &next)?;
        if job.stage() != stage {
            stage = job.stage();
            progress(Progress::Loading(stage));
        }
        match next.end {
            Some(End::Restored { differs, .. }) => return Ok(Loaded::Done { differs }),
            Some(End::Cancelled) => return Ok(Loaded::Refused),
            Some(End::Failed(why)) => return Err(why),
            Some(End::Copied(_)) | None => {}
        }
    }
}

/// A job's first sequence number: from the clock, so two jobs in a row
/// do not share one.
fn seq_start() -> u8 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.subsec_millis() as u8)
}

/// The id a load marks the project with: new for every load.
fn mark_id() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |d| d.as_secs() as u32 ^ d.subsec_nanos())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Needs a box on USB, in its Overbridge mode, with no other program
    /// on its parameter channel; it only reads.
    #[test]
    #[ignore = "needs a Digitone II on USB: reads its project (reads only)"]
    fn copies_the_project_of_a_digitone_ii_on_usb() {
        let id = BoxId::digitone_ii();
        let p = copy(&id, &AtomicBool::new(false), &mut |_| {}).unwrap();
        assert_eq!(p.layout(), Layout::DigitoneII);
    }
}

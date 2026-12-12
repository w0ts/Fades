//! The public entry points: one run, with reconnects and backoff.

use std::time::{Duration, Instant};

use crate::config::{CancelToken, Config, Event, Mode, Report};
use crate::{Error, Result, backup, restore, scan};

/// Backs the directory up. Needs `config.mode == Mode::Backup`.
pub fn run_backup(
    config: &Config,
    cancel: &CancelToken,
    events: &mut dyn FnMut(Event),
) -> Result<Report> {
    if config.mode != Mode::Backup {
        return Err(Error::Config(
            "run_backup needs a Backup configuration".into(),
        ));
    }
    if !config.dir.is_dir() {
        return Err(Error::Config(format!(
            "the folder to back up does not exist: {}",
            config.dir.display()
        )));
    }
    let found = scan::scan(&config.dir, cancel, &mut |files| {
        events(Event::Scanning { files });
    })?;
    if found.entries.is_empty() {
        return Err(Error::Config(
            "there is nothing to back up: the folder is empty".into(),
        ));
    }
    with_retries(config, cancel, events, |events| {
        backup::run_once(config, &found, events, cancel)
    })
}

/// Fetches the folder into the directory. Needs `config.mode == Mode::Restore`.
pub fn run_restore(
    config: &Config,
    cancel: &CancelToken,
    events: &mut dyn FnMut(Event),
) -> Result<Report> {
    if config.mode != Mode::Restore {
        return Err(Error::Config(
            "run_restore needs a Restore configuration".into(),
        ));
    }
    let mut total = Report::default();
    with_retries(config, cancel, events, |events| {
        let report = restore::run_once(config, events, cancel)?;
        total.bytes_transferred += report.bytes_transferred;
        total.files_transferred += report.files_transferred;
        Ok(Report {
            bytes_transferred: total.bytes_transferred,
            files_transferred: total.files_transferred,
            ..report
        })
    })
}

/// Runs whichever of the two `config.mode` asks for.
pub fn run(config: &Config, cancel: &CancelToken, events: &mut dyn FnMut(Event)) -> Result<Report> {
    match config.mode {
        Mode::Backup => run_backup(config, cancel, events),
        Mode::Restore => run_restore(config, cancel, events),
    }
}

fn sleep_unless_stopped(cancel: &CancelToken, total: Duration) -> Result<()> {
    let end = Instant::now() + total;
    while Instant::now() < end {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(50).min(end - Instant::now()));
    }
    Ok(())
}

/// Tries again, with growing pauses, after failures a new connection can
/// cure; any other failure ends the run at once.
fn with_retries(
    config: &Config,
    cancel: &CancelToken,
    events: &mut dyn FnMut(Event),
    mut attempt: impl FnMut(&mut dyn FnMut(Event)) -> Result<Report>,
) -> Result<Report> {
    let mut pause = config.tuning.backoff_start;
    let mut attempts = 0u32;
    loop {
        attempts += 1;
        match attempt(events) {
            Ok(report) => return Ok(Report { attempts, ..report }),
            Err(e) => {
                let stop = !e.is_retryable()
                    || attempts >= config.tuning.max_attempts
                    || cancel.is_cancelled();
                if !matches!(e, Error::Cancelled) {
                    events(Event::Error(e.to_string()));
                }
                if stop {
                    // Asked to stop while the attempt was failing (a
                    // connection that takes long to be refused): it is
                    // the stop that ends the run.
                    return Err(if cancel.is_cancelled() {
                        Error::Cancelled
                    } else {
                        e
                    });
                }
                events(Event::Reconnecting {
                    attempt: attempts + 1,
                    in_secs: pause.as_secs(),
                    reason: e.to_string(),
                });
                sleep_unless_stopped(cancel, pause)?;
                pause = (pause * 2).min(config.tuning.backoff_max);
            }
        }
    }
}

use std::any::Any;
use std::cell::RefCell;
use std::fmt::Display;
use std::fs;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};

use super::log::Previous;
use crate::i18n::tr;

fn report_path() -> PathBuf {
    super::folder("Crashlogs").join("last-crash.txt")
}

thread_local! {
    /// The report of the last panic on this thread, saved only if the panic
    /// ends the app ([`tell_fatal`]): a frame or a background job that
    /// panics is survived, so it is no crash to report at the next start.
    static LAST: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn remember(text: String) {
    LAST.with(|last| *last.borrow_mut() = Some(text));
}

fn remembered() -> Option<String> {
    LAST.with(|last| last.borrow_mut().take())
}

pub fn install() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // A backtrace takes long to gather: not while the audio waits for it.
        let backtrace = if fades_engine::in_audio_render() {
            "(not gathered on the audio thread)".to_owned()
        } else {
            std::backtrace::Backtrace::force_capture().to_string()
        };
        let text = panic_text(&info.to_string(), &backtrace);
        log::error!("{text}");
        remember(text);
        default(info);
    }));
}

fn panic_text(info: &str, backtrace: &str) -> String {
    format!(
        "Fades {} on {} crashed:\n{info}\n\nBacktrace:\n{backtrace}",
        super::version(),
        super::system()
    )
}

/// Runs the app and, if it ends on an error, says so in a system dialog: the
/// window may never have opened, so egui cannot be the one to show it.
pub fn tell_fatal<E: Display>(run: impl FnOnce() -> Result<(), E>) -> Result<(), E> {
    match panic::catch_unwind(AssertUnwindSafe(run)) {
        Ok(Ok(())) => Ok(()),
        Ok(Err(e)) => {
            show_fatal(&e.to_string());
            Err(e)
        }
        Err(payload) => {
            save_report(remembered());
            show_fatal(panic_message(payload.as_ref()));
            panic::resume_unwind(payload)
        }
    }
}

/// Runs one frame and catches its panic, so that a bug in one frame does not
/// close the app in the middle of a set: the audio plays on its own thread
/// and the next frame runs as usual. The panic hook has already logged the
/// panic; survived, it is no crash to report. Returns whether the frame
/// finished.
pub fn survive(frame: impl FnOnce()) -> bool {
    let finished = panic::catch_unwind(AssertUnwindSafe(frame)).is_ok();
    if !finished {
        remembered();
    }
    finished
}

/// Runs one job of a background worker and turns its panic into the job's
/// error: the worker goes on with the next job and the job is reported as
/// failed, where a dead worker would leave its queue waiting forever.
pub fn job<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    panic::catch_unwind(AssertUnwindSafe(work)).unwrap_or_else(|payload| {
        Err(format!(
            "{} {}",
            tr("Failed because of an error:"),
            panic_message(payload.as_ref())
        ))
    })
}

/// Keeps the report of the panic that ends the app for the next start.
fn save_report(text: Option<String>) {
    let (Some(text), path) = (text, report_path()) else {
        return;
    };
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).ok();
    }
    fs::write(&path, text).ok();
}

fn show_fatal(error: &str) {
    crate::native_dialog::MessageDialog::new()
        .set_level(crate::native_dialog::MessageLevel::Error)
        .set_title("Fades")
        .set_description(fatal_text(error, &super::log::path()))
        .show();
}

fn fatal_text(error: &str, log: &Path) -> String {
    format!(
        "{}\n\n{error}\n\n{} {}",
        tr("Fades has to close because of an error:"),
        tr("Log file:"),
        log.display()
    )
}

fn panic_message(payload: &(dyn Any + Send)) -> &str {
    payload
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| payload.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("unknown error")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    pub panic: Option<String>,
    pub log: String,
}

pub fn take_pending(previous: &Previous) -> Option<Pending> {
    let path = report_path();
    let panic = fs::read_to_string(&path).ok();
    if panic.is_some() {
        fs::remove_file(&path).ok();
    }
    pending(panic, previous)
}

fn pending(panic: Option<String>, previous: &Previous) -> Option<Pending> {
    // iOS ends an app without a word whenever it likes (swiped away, short
    // of memory): an open session is no crash there, only a panic is.
    (panic.is_some() || (!previous.closed && !cfg!(target_os = "ios"))).then(|| Pending {
        panic,
        log: previous.text.clone(),
    })
}

impl Pending {
    pub fn title(&self) -> String {
        let what = self
            .panic
            .as_deref()
            .and_then(|p| p.lines().nth(2))
            .unwrap_or("closed unexpectedly");
        format!("Crash: {what}")
    }

    pub fn body(&self) -> String {
        let intro = match &self.panic {
            Some(p) => format!(
                "Fades crashed.\n\n**What I was doing:**\n\n\n**Error:**\n```\n{}\n```",
                first_lines(p, 12)
            ),
            None => "Fades closed unexpectedly (no error was recorded).\n\n\
                     **What I was doing:**\n"
                .to_owned(),
        };
        super::github::issue_body(&intro, &self.log)
    }
}

fn first_lines(text: &str, n: usize) -> String {
    text.lines().take(n).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(closed: bool) -> Previous {
        Previous {
            text: "x - >>> LOG OPEN, a\nx - boom\n".into(),
            closed,
        }
    }

    #[test]
    fn only_the_panic_of_the_thread_that_ends_the_app_is_kept_for_the_report() {
        remember("main thread bug".into());
        std::thread::spawn(|| remember("worker bug".into()))
            .join()
            .unwrap();
        assert_eq!(remembered().as_deref(), Some("main thread bug"));
        assert_eq!(remembered(), None, "taken once");
        let worker = std::thread::spawn(|| {
            remember("worker bug".into());
            remembered()
        });
        assert_eq!(worker.join().unwrap().as_deref(), Some("worker bug"));
        assert_eq!(remembered(), None, "a worker's panic stays on its thread");
    }

    #[test]
    fn a_job_that_panics_becomes_its_error() {
        assert_eq!(job(|| Ok::<_, String>(3)), Ok(3));
        assert_eq!(
            job(|| Err::<u8, _>("no file".to_owned())),
            Err("no file".into())
        );
        let failed = job(|| -> Result<u8, String> { panic!("decoder bug") });
        assert!(failed.unwrap_err().contains("decoder bug"));
    }

    #[test]
    fn a_frame_that_panics_is_survived_and_the_next_frame_draws() {
        use eframe::egui;
        let ctx = egui::Context::default();
        let mut finished = None;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            finished = Some(survive(|| {
                ui.label("before");
                egui::Window::new("dialog").show(ui.ctx(), |_| panic!("frame bug"));
            }));
        });
        output.textures_delta.clear();
        assert_eq!(finished, Some(false));
        let mut drawn = false;
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            drawn = survive(|| {
                egui::Window::new("dialog").show(ui.ctx(), |ui| ui.label("fine"));
            });
        });
        output.textures_delta.clear();
        assert!(drawn);
    }

    #[test]
    fn the_fatal_message_names_the_error_and_the_log() {
        let text = fatal_text("no OpenGL context", Path::new("/data/Fades.log"));
        assert!(text.contains("no OpenGL context"));
        assert!(text.contains("/data/Fades.log"));
    }

    #[test]
    fn a_panic_message_is_read_from_its_payload() {
        let text: Box<dyn Any + Send> = Box::new("boom");
        assert_eq!(panic_message(text.as_ref()), "boom");
        let owned: Box<dyn Any + Send> = Box::new(String::from("bang"));
        assert_eq!(panic_message(owned.as_ref()), "bang");
        let other: Box<dyn Any + Send> = Box::new(1);
        assert_eq!(panic_message(other.as_ref()), "unknown error");
    }

    #[test]
    fn a_panic_or_an_open_session_is_reported() {
        assert_eq!(pending(None, &session(true)), None);
        let open = pending(None, &session(false)).unwrap();
        assert_eq!(open.title(), "Crash: closed unexpectedly");
        assert!(open.body().contains("no error was recorded"));
        assert!(open.body().contains("x - boom"));
        let text = panic_text("panicked at src/a.rs:1:2:\nindex out of bounds", "0: main");
        let crashed = pending(Some(text), &session(true)).unwrap();
        assert_eq!(crashed.title(), "Crash: index out of bounds");
        assert!(crashed.body().contains("index out of bounds"));
        assert!(crashed.body().contains("x - boom"));
    }
}

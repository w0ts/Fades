// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The connection to dn2d: connect (starting dn2d when it is not running),
//! say hello, and keep the connection, reconnecting when dn2d restarts.
//! A thread reads dn2d's messages and turns them into `Event`s.

use crate::proto::{BoxId, BoxInfo, Msg, VERSION, Want, read_msg, write_msg};
use crate::sys::{no_sigpipe, user_cache};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const SOCKET_FILE: &str = "dn2d.sock";
const LOG_FILE: &str = "dn2d.log";
/// Between two starts of dn2d while it does not answer.
const RESPAWN_EVERY: Duration = Duration::from_secs(1);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// Where the Wishes app keeps dn2d when it is installed.
const INSTALLED: &str = "/Applications/Wishes.app/Contents/MacOS/dn2d";

/// `$DN2D_DIR`, else `~/Library/Caches/dn2d`.
pub fn default_dir() -> PathBuf {
    std::env::var_os("DN2D_DIR")
        .filter(|d| !d.is_empty())
        .map_or_else(|| user_cache().join("dn2d"), PathBuf::from)
}

/// `$DN2D_EXE`, else the helper the Wishes app installed; `None` when
/// neither is there.
pub fn helper_exe() -> Option<PathBuf> {
    let exe = std::env::var_os("DN2D_EXE")
        .filter(|e| !e.is_empty())
        .map_or_else(|| PathBuf::from(INSTALLED), PathBuf::from);
    exe.is_file().then_some(exe)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// The DN2 arrived (its name) or left.
    Device(Option<String>),
    Audio {
        streaming: bool,
        error: Option<String>,
    },
    /// dn2d restarted and this client is connected again: its shared
    /// memory is new, map it again.
    Reconnected,
    /// The connection ended for good (dn2d refused this client).
    Lost(String),
    /// The boxes on USB changed.
    Boxes(Vec<BoxId>),
}

#[derive(Debug, Default)]
struct State {
    shm: String,
    device: Option<String>,
    generation: u64,
    /// The box this client is served, and all the boxes on USB.
    served: BoxInfo,
    boxes: Vec<BoxId>,
}

#[derive(Debug)]
struct Inner {
    dir: PathBuf,
    name: String,
    /// The box asked for, again at every reconnect.
    want: Want,
    exe: Option<PathBuf>,
    writer: Mutex<Option<UnixStream>>,
    state: Mutex<State>,
    want_audio: AtomicBool,
    closed: AtomicBool,
    events: Mutex<Sender<Event>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn spawn_helper(exe: &Path, dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(LOG_FILE))
        .map_err(|e| format!("helper log: {e}"))?;
    let err = log.try_clone().map_err(|e| e.to_string())?;
    let mut child = Command::new(exe)
        .arg("--dir")
        .arg(dir)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(err)
        .process_group(0)
        .spawn()
        .map_err(|e| format!("cannot start {}: {e}", exe.display()))?;
    // Reaped when it exits: no zombie while Fades runs on.
    std::thread::spawn(move || child.wait());
    Ok(())
}

/// Connect + HELLO + WELCOME. Starts dn2d (at most once a second) while
/// nothing answers.
fn establish(inner: &Inner) -> Result<(UnixStream, Msg), String> {
    let sock = inner.dir.join(SOCKET_FILE);
    let end = Instant::now() + CONNECT_TIMEOUT;
    let mut spawned: Option<Instant> = None;
    let mut last = String::new();
    while !inner.closed.load(Relaxed) {
        match UnixStream::connect(&sock) {
            Ok(mut s) => {
                no_sigpipe(&s);
                s.set_read_timeout(Some(Duration::from_secs(2)))
                    .map_err(|e| e.to_string())?;
                let hello = Msg::Hello {
                    version: VERSION,
                    want: inner.want.clone(),
                    name: inner.name.clone(),
                };
                write_msg(&mut s, &hello).map_err(|e| e.to_string())?;
                match read_msg(&mut s) {
                    Ok(Some(w @ Msg::Welcome { .. })) => {
                        s.set_read_timeout(None).map_err(|e| e.to_string())?;
                        return Ok((s, w));
                    }
                    Ok(Some(Msg::Refused(why))) => return Err(format!("refused: {why}")),
                    Ok(other) => last = format!("the helper answered {other:?}"),
                    Err(e) => last = format!("handshake: {e}"),
                }
            }
            Err(e) => {
                last = format!("no helper at {}: {e}", sock.display());
                if let Some(exe) = &inner.exe
                    && spawned.is_none_or(|t| t.elapsed() >= RESPAWN_EVERY)
                {
                    spawned = Some(Instant::now());
                    spawn_helper(exe, &inner.dir)?;
                }
            }
        }
        if Instant::now() >= end {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err(last)
}

impl Inner {
    fn emit(&self, e: Event) {
        if lock(&self.events).send(e).is_err() {
            log::debug!("dn2d event dropped: nobody listens");
        }
    }

    fn install(&self, s: &UnixStream, welcome: Msg) -> Result<(), String> {
        let Msg::Welcome {
            shm,
            device,
            served,
            boxes,
            ..
        } = welcome
        else {
            return Err("no WELCOME".into());
        };
        let clone = s.try_clone().map_err(|e| e.to_string())?;
        let mut w = lock(&self.writer);
        if self.closed.load(Relaxed) {
            return Err("client closed".into());
        }
        *w = Some(clone);
        let mut st = lock(&self.state);
        st.shm = shm;
        st.device = device;
        st.served = served;
        st.boxes = boxes;
        Ok(())
    }

    fn write(&self, m: &Msg) -> Result<(), String> {
        let mut w = lock(&self.writer);
        let s = w.as_mut().ok_or("the helper is not connected")?;
        write_msg(s, m).map_err(|e| format!("helper: {e}"))
    }

    fn on_msg(&self, m: Msg) {
        match m {
            Msg::Device(d) => {
                lock(&self.state).device.clone_from(&d);
                self.emit(Event::Device(d));
            }
            Msg::AudioState { streaming, error } => self.emit(Event::Audio { streaming, error }),
            Msg::Refused(why) => self.emit(Event::Lost(format!("refused: {why}"))),
            Msg::Boxes(boxes) => {
                lock(&self.state).boxes.clone_from(&boxes);
                self.emit(Event::Boxes(boxes));
            }
            _ => {}
        }
    }

    fn mark_down(&self) {
        *lock(&self.writer) = None;
        lock(&self.state).device = None;
    }
}

fn reader_loop(inner: &Arc<Inner>, mut s: UnixStream) {
    loop {
        while let Ok(Some(m)) = read_msg(&mut s) {
            inner.on_msg(m);
        }
        inner.mark_down();
        inner.emit(Event::Device(None));
        loop {
            if inner.closed.load(Relaxed) {
                return;
            }
            match establish(inner).and_then(|(s2, w)| inner.install(&s2, w).map(|()| s2)) {
                Ok(s2) => {
                    s = s2;
                    let device = {
                        let mut st = lock(&inner.state);
                        st.generation += 1;
                        st.device.clone()
                    };
                    if inner.want_audio.load(Relaxed)
                        && let Err(e) = inner.write(&Msg::Audio(true))
                    {
                        log::warn!("dn2d: audio after reconnect: {e}");
                    }
                    inner.emit(Event::Reconnected);
                    inner.emit(Event::Device(device));
                    break;
                }
                Err(e) if e.starts_with("refused") => {
                    inner.emit(Event::Lost(e));
                    return;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(500)),
            }
        }
    }
}

/// One connection to dn2d, kept until dropped.
#[derive(Debug)]
pub struct Client {
    inner: Arc<Inner>,
    reader: Option<JoinHandle<()>>,
}

impl Client {
    /// Connects for the box `want` names, starting the helper when it is
    /// installed and not running. Blocks up to a few seconds: call it off
    /// the UI thread.
    pub fn connect(name: &str, want: Want) -> Result<(Self, Receiver<Event>), String> {
        let (tx, rx) = channel();
        let inner = Arc::new(Inner {
            dir: default_dir(),
            name: name.to_string(),
            want,
            exe: helper_exe(),
            writer: Mutex::new(None),
            state: Mutex::new(State::default()),
            want_audio: AtomicBool::new(false),
            closed: AtomicBool::new(false),
            events: Mutex::new(tx),
        });
        let (s, welcome) = establish(&inner)?;
        inner.install(&s, welcome)?;
        let reading = Arc::clone(&inner);
        let reader = std::thread::Builder::new()
            .name("dn2d-client".into())
            .spawn(move || reader_loop(&reading, s))
            .map_err(|e| e.to_string())?;
        Ok((
            Self {
                inner,
                reader: Some(reader),
            },
            rx,
        ))
    }

    /// Asks for the audio stream: dn2d streams while a client asks.
    pub fn set_audio(&self, on: bool) -> Result<(), String> {
        self.inner.want_audio.store(on, Relaxed);
        self.inner.write(&Msg::Audio(on))
    }

    pub fn device(&self) -> Option<String> {
        lock(&self.inner.state).device.clone()
    }

    /// The box this client is served (its serial empty while it is not on
    /// USB).
    pub fn served(&self) -> BoxInfo {
        lock(&self.inner.state).served.clone()
    }

    /// The boxes on USB, as dn2d last listed them.
    pub fn boxes(&self) -> Vec<BoxId> {
        lock(&self.inner.state).boxes.clone()
    }

    pub fn shm_name(&self) -> String {
        lock(&self.inner.state).shm.clone()
    }

    /// Bumped at every reconnect (a new helper, a new shared memory).
    pub fn generation(&self) -> u64 {
        lock(&self.inner.state).generation
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        self.inner.closed.store(true, Relaxed);
        if let Some(s) = lock(&self.inner.writer).take()
            && let Err(e) = s.shutdown(std::net::Shutdown::Both)
        {
            log::debug!("dn2d socket shutdown: {e}");
        }
        if let Some(r) = self.reader.take()
            && r.join().is_err()
        {
            log::warn!("dn2d client thread panicked");
        }
    }
}

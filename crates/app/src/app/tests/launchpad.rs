//! A Launchpad drives the Wishes box on an Overbridge deck by itself: the
//! Launchpad thread runs only while a Wishes box is on an Overbridge deck,
//! the Launchpad is put in its programmer mode, the box is asked for live
//! control over its own port, the Launchpad's start and stop are the deck's
//! play button, and leaving gives everything back. A fake Launchpad and a
//! fake DN2 port: no MIDI port is opened.

use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use fades_launchpad::lpx::Model;

use super::Harness;
use crate::dn2::Runtime;
use crate::dn2::line::{Dn2Line, Listener};
use crate::launchpad::Launchpads;
use crate::launchpad::worker::{Event, Opener, Pad, PadPort};
use crate::status::DeckType;

/// What the fakes saw.
#[derive(Default, Debug)]
struct Seen {
    to_pad: Vec<(PadPort, Vec<u8>)>,
    to_dn2: Vec<Vec<u8>>,
    pad_events: Option<Sender<Event>>,
    plugged: bool,
}

type Shared = Arc<Mutex<Seen>>;

fn seen(s: &Shared) -> std::sync::MutexGuard<'_, Seen> {
    s.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The DN2's port.
struct FakeLine {
    seen: Shared,
    listener: Mutex<Option<Listener>>,
}

impl std::fmt::Debug for FakeLine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("FakeLine")
    }
}

impl Dn2Line for FakeLine {
    fn send(&self, bytes: &[u8]) -> bool {
        seen(&self.seen).to_dn2.push(bytes.to_vec());
        true
    }
    fn listen(&self, to: Option<Listener>) {
        *self.listener.lock().unwrap_or_else(PoisonError::into_inner) = to;
    }
    #[cfg(any(target_os = "macos", windows))]
    fn is_open(&self) -> bool {
        true
    }
}

#[derive(Debug)]
struct FakePad(Shared);

impl Pad for FakePad {
    fn send(&mut self, port: PadPort, bytes: &[u8]) -> bool {
        seen(&self.0).to_pad.push((port, bytes.to_vec()));
        true
    }
}

struct FakeOpener(Shared);

impl Opener for FakeOpener {
    fn open(
        &mut self,
        taken: &[String],
        events: &Sender<Event>,
    ) -> Option<(&'static Model, String, Box<dyn Pad>)> {
        let mut s = seen(&self.0);
        if !s.plugged || taken.iter().any(|t| t == "LPX MIDI") {
            return None;
        }
        s.pad_events = Some(events.clone());
        let model = fades_launchpad::lpx::find("LPX MIDI")?;
        Some((
            model,
            "LPX MIDI".into(),
            Box::new(FakePad(Arc::clone(&self.0))),
        ))
    }
    fn still_there(&mut self, _: &str) -> bool {
        seen(&self.0).plugged
    }
}

struct Rig {
    h: Harness,
    seen: Shared,
    line: Arc<FakeLine>,
}

fn rig(name: &str) -> Rig {
    let mut h = Harness::new(name);
    h.app.dn2 = Runtime::detached(true);
    let shared = Shared::default();
    seen(&shared).plugged = true;
    let for_opener = Arc::clone(&shared);
    h.app.launchpads = Launchpads::with_opener(Arc::new(move || {
        Some(Box::new(FakeOpener(Arc::clone(&for_opener))) as Box<dyn Opener>)
    }));
    let line = Arc::new(FakeLine {
        seen: Arc::clone(&shared),
        listener: Mutex::new(None),
    });
    Rig {
        h,
        seen: shared,
        line,
    }
}

impl Rig {
    /// Deck `d` plays the Wishes box.
    fn wishes_on(&mut self, d: usize) {
        let state = self.h.app.engine_state();
        self.h.app.set_deck_type(d, DeckType::Overbridge, &state);
        let line: Arc<dyn Dn2Line> = self.line.clone();
        self.h.app.dn2.test_wishes_line(d, Some(line));
        self.h.frame();
    }

    /// Frames until `done` holds (at most 5 s).
    fn until(&mut self, what: &str, done: impl Fn(&Seen) -> bool) {
        let start = Instant::now();
        while !done(&seen(&self.seen)) {
            assert!(start.elapsed() < Duration::from_secs(5), "never: {what}");
            self.h.frame();
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

fn programmer_mode(s: &Seen) -> bool {
    s.to_pad
        .iter()
        .any(|(_, m)| m.starts_with(&[0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0x01]))
}

fn back_to_own_mode(s: &Seen) -> bool {
    s.to_pad
        .iter()
        .any(|(_, m)| m.starts_with(&[0xF0, 0x00, 0x20, 0x29, 0x02, 0x0C, 0x0E, 0x00]))
}

#[test]
fn the_launchpad_runs_only_while_a_wishes_box_plays_on_an_overbridge_deck() {
    let mut r = rig("launchpad-runs");
    r.h.frame();
    assert_eq!(r.h.app.launchpads.runs_for(), None, "no Wishes deck");
    r.wishes_on(1);
    assert_eq!(r.h.app.launchpads.runs_for(), Some(1));
    r.until("the Launchpad in its programmer mode", programmer_mode);
    r.h.app.dn2.test_wishes_line(1, None);
    r.h.frame();
    assert_eq!(r.h.app.launchpads.runs_for(), None);
    r.until("the Launchpad back in its own mode", back_to_own_mode);
}

#[test]
fn the_box_is_asked_for_its_live_control_over_its_own_port() {
    let mut r = rig("launchpad-live");
    r.wishes_on(0);
    r.until("a request to the box", |s| {
        s.to_dn2
            .iter()
            .any(|m| m.starts_with(&fades_dn2::wishes::frame::HEADER))
    });
}

#[test]
fn the_launchpads_start_and_stop_is_the_decks_play_button() {
    let mut r = rig("launchpad-play");
    r.wishes_on(1);
    r.until("the Launchpad opened", |s| s.pad_events.is_some());
    let events = seen(&r.seen).pad_events.clone().expect("opened");
    // The start / stop button, pressed and let go.
    events
        .send(Event::Pad(vec![0xB0, 49, 127]))
        .expect("the thread runs");
    events
        .send(Event::Pad(vec![0xB0, 49, 0]))
        .expect("the thread runs");
    let start = Instant::now();
    while !r.h.app.dn2.playing[1] {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "the deck never started"
        );
        r.h.frame();
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_launchpad_a_dj_controller_uses_is_left_alone() {
    let mut r = rig("launchpad-taken");
    if let Some(c) = &mut r.h.app.controls {
        c.set.midi_inputs.push("LPX MIDI".into());
    }
    r.wishes_on(0);
    std::thread::sleep(Duration::from_millis(700));
    r.h.frame();
    assert!(seen(&r.seen).pad_events.is_none(), "never opened");
}

/// The Launchpad pages' settings are kept with the app's settings (the
/// User, 2026-12-22), and come back from them.
#[test]
fn the_launchpad_s_settings_are_saved_with_the_app_s() {
    let mut h = Harness::new("launchpad-prefs");
    let changed = fades_launchpad::prefs::Prefs {
        octave: 5,
        fixed_vel: true,
        ..fades_launchpad::prefs::Prefs::default()
    };
    h.app.launchpads.load_prefs(&changed.to_bytes());
    h.frame();
    assert_eq!(h.app.settings.launchpad, changed.to_bytes(), "saved");

    let mut again = Launchpads::detached();
    again.load_prefs(&h.app.settings.launchpad);
    assert_eq!(again.prefs_bytes(), changed.to_bytes(), "read back");
    again.load_prefs(b"garbage");
    assert_eq!(
        again.prefs_bytes(),
        fades_launchpad::prefs::Prefs::default().to_bytes(),
        "an unreadable value is the defaults"
    );
}

/// Quitting waits for the Launchpad to leave: its pads dark and back to
/// its own mode before the app ends (the User, 2026-12-23).
#[test]
fn quitting_leaves_the_launchpad_dark_before_the_app_ends() {
    let mut r = rig("launchpad-quit");
    r.wishes_on(0);
    r.until("the Launchpad in its programmer mode", programmer_mode);
    let before = seen(&r.seen).to_pad.len();
    r.h.app.launchpads.quit();
    let s = seen(&r.seen);
    assert!(back_to_own_mode(&s), "back to its own mode, no frame after");
    assert!(
        s.to_pad[before..]
            .iter()
            .any(|(port, _)| *port == PadPort::Lights),
        "its lights sent off"
    );
    drop(s);
    assert_eq!(r.h.app.launchpads.runs_for(), None);
}

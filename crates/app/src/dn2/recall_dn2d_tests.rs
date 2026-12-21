//! Snapshots through dn2d against a fake DN2 (`dn2d::fake`, no USB, no
//! MIDI): the copy saved as a `.fsnap` and a `.fsnap` loaded come out bit
//! for bit; dn2d's words reach the deck in plain words. Projects are
//! synthetic.

use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use dn2d::embedded::{self, Handle};
use dn2d::fake::{FakeBackend, FakeControl, OnSet};
use dn2d::{Config, StreamOptions};
use fades_dn2::recall::project::{
    IMAGE_END, IMAGE_LEN, IMAGE_MAGIC, STORAGE_VERSION, TRAILER_MAGIC,
};

use super::*;

/// A synthetic Digitone II image named `name`.
pub fn image(name: &str) -> Vec<u8> {
    let mut i = vec![0u8; IMAGE_LEN];
    i[..4].copy_from_slice(&IMAGE_MAGIC);
    i[4..8].copy_from_slice(&STORAGE_VERSION.to_be_bytes());
    i[8..8 + name.len()].copy_from_slice(name.as_bytes());
    i[IMAGE_LEN - 4..].copy_from_slice(&IMAGE_END);
    i
}

/// A synthetic project named `name`, with a Wishes trailer behind it when
/// `trailer` says what it holds.
pub fn project(name: &str, trailer: Option<&[u8]>) -> Project {
    let plain = Project::from_image(&image(name), Layout::DigitoneII).unwrap();
    let Some(data) = trailer else {
        return plain;
    };
    let mut inner = plain.inner().to_vec();
    inner.extend_from_slice(&TRAILER_MAGIC.to_le_bytes());
    inner.extend_from_slice(&u32::try_from(data.len()).unwrap().to_le_bytes());
    inner.extend_from_slice(data);
    Project::from_inner(inner, Layout::DigitoneII).unwrap()
}

/// A fake DN2 holding a project, behind a dn2d of its own in a folder of
/// its own (removed with it).
pub struct FakeDn2 {
    pub fake: FakeControl,
    handle: Option<Handle>,
    pub dir: tempfile::TempDir,
}

impl FakeDn2 {
    /// `held`: the project the box holds; `trailers`: its firmware takes
    /// Wishes data back and says so.
    pub fn start(held: &Project, trailers: bool) -> Self {
        let base =
            std::env::var_os("FADES_DN2D_TEST_DIR").map_or_else(std::env::temp_dir, PathBuf::from);
        let dir = tempfile::Builder::new()
            .prefix("fr")
            .tempdir_in(base)
            .unwrap();
        let mut cfg = Config::in_dir(dir.path().to_path_buf());
        cfg.idle_exit = None;
        cfg.retry = Duration::from_millis(100);
        cfg.recall = recall_allow(Allow::ByFirmware);
        cfg.stream = StreamOptions::default();
        let (backend, fake) = FakeBackend::new();
        fake.set_project(&held.to_wire(Trailers::Keep).unwrap(), OnSet::Load);
        if trailers {
            fake.take_trailers(0);
        }
        let handle = embedded::start_with(cfg, Box::new(backend)).unwrap();
        let (probe, _) = connect(dir.path()).unwrap();
        let end = Instant::now() + Duration::from_secs(5);
        while probe.device().is_none() && Instant::now() < end {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(probe.device().is_some(), "the fake DN2 is there");
        Self {
            fake,
            handle: Some(handle),
            dir,
        }
    }

    /// The inner layer of what the box holds now.
    pub fn holds(&self) -> Vec<u8> {
        obclient::recall::Project::from_wire(&self.fake.project().unwrap())
            .unwrap()
            .inner()
            .to_vec()
    }
}

impl Drop for FakeDn2 {
    fn drop(&mut self) {
        if let Some(handle) = self.handle.take()
            && let Err(e) = handle.stop()
        {
            log::warn!("fake dn2d: {e}");
        }
    }
}

fn told(rx: &Receiver<Told>) -> Vec<Told> {
    rx.try_iter().collect()
}

fn meta(name: &str) -> Meta {
    Meta {
        name: name.into(),
        device_type: "Digitone II".into(),
        usb_pid: BoxId::digitone_ii().usb_pid,
        firmware: "wishes".into(),
        ..Meta::default()
    }
}

fn plan(trailers: Trailers) -> LoadPlan {
    LoadPlan {
        trailers,
        drops_firmware_data: false,
    }
}

#[test]
fn wishes_own_word_stays_and_no_word_copies_and_loads() {
    assert_eq!(recall_allow(Allow::ByFirmware), Allow::CopyAndLoad);
    for set in [Allow::Off, Allow::Copy, Allow::CopyAndLoad] {
        assert_eq!(recall_allow(set), set);
    }
}

#[test]
fn dn2d_s_words_are_said_plainly() {
    assert!(matches!(
        on_save(News::Copying),
        Heard::Busy(Work::Busy { .. })
    ));
    assert_eq!(
        on_save(News::Copied { file: "/x".into() }),
        Heard::Done(PathBuf::from("/x"))
    );
    assert!(matches!(on_save(News::Busy), Heard::Failed(w) if w.contains("try again")));
    assert!(matches!(on_save(News::Off), Heard::Failed(w) if w.contains("switched off")));
    assert_eq!(
        on_save(News::Failed("why".into())),
        Heard::Failed("why".into())
    );
    assert!(
        matches!(on_load(News::Asking), Heard::Busy(Work::Busy { text, .. }) if text.contains("answer on the box"))
    );
    assert_eq!(
        on_load(News::Loaded {
            same: true,
            snapshot: Some("/s".into()),
            missing: None
        }),
        Heard::Done(LoadEnd::Loaded(Work::Idle)),
        "a clean load says nothing"
    );
    let Heard::Done(LoadEnd::Loaded(Work::Note(odd))) = on_load(News::Loaded {
        same: true,
        snapshot: None,
        missing: Some("2 samples".into()),
    }) else {
        panic!("a note")
    };
    assert!(odd.contains("2 samples") && odd.contains("not saved"));
    assert!(matches!(
        on_load(News::Loaded {
            same: false,
            snapshot: None,
            missing: None
        }),
        Heard::Done(LoadEnd::Loaded(Work::Note(_)))
    ));
    assert!(matches!(
        on_load(News::Cancelled { snapshot: "/s".into() }),
        Heard::Done(LoadEnd::Kept(Work::Note(n))) if n.contains("NO on the box")
    ));
    assert!(matches!(
        on_load(News::AnotherProject),
        Heard::Done(LoadEnd::Kept(_))
    ));
    assert!(
        matches!(on_load(News::WouldCut), Heard::Failed(w) if w.contains("nothing was loaded"))
    );
}

#[test]
fn a_copy_is_saved_as_a_snapshot_bit_for_bit() {
    let held = project("HELD", Some(b"MTRLsome wishes data"));
    let dn2 = FakeDn2::start(&held, true);
    let store_dir = tempfile::tempdir().unwrap();
    let store = Store::at(store_dir.path());
    let (to, rx) = channel();
    save(
        dn2.dir.path(),
        meta("Set A"),
        &store,
        &AtomicBool::new(false),
        &to,
    )
    .unwrap();
    let told = told(&rx);
    assert!(told.contains(&Told::Saved), "{told:?}");
    assert_eq!(told.last(), Some(&Told::Work(Work::Idle)));
    let entries = store.list();
    assert_eq!(entries.len(), 1);
    let (m, data) = Store::read(&entries[0].path).unwrap();
    assert_eq!(data, held.inner(), "the box's inner layer, bit for bit");
    assert_eq!(
        obclient::recall::Project::from_inner(data.clone())
            .unwrap()
            .inner(),
        &data[..],
        "Wishes reads the same bytes"
    );
    assert_eq!(
        (m.name.as_str(), m.project_name.as_str()),
        ("Set A", "HELD")
    );
    assert!(m.has_trailers);
}

#[test]
fn a_snapshot_loads_bit_for_bit_and_its_hand_over_file_goes() {
    let dn2 = FakeDn2::start(&project("HELD", None), true);
    let store_dir = tempfile::tempdir().unwrap();
    let store = Store::at(store_dir.path());
    let want = project("WANT", Some(b"MTRLtuning"));
    let path = store.save(&meta("Set B"), want.inner()).unwrap();
    let (to, rx) = channel();
    load(
        dn2.dir.path(),
        &BoxId::digitone_ii(),
        &path,
        plan(Trailers::Keep),
        &AtomicBool::new(false),
        &to,
    )
    .unwrap();
    assert_eq!(dn2.holds(), want.inner(), "trailer and all");
    let told = told(&rx);
    assert!(told.contains(&Told::Loaded("Set B".into())), "{told:?}");
    assert_eq!(told.last(), Some(&Told::Work(Work::Idle)));
    assert!(
        !dn2.dir.path().join(HAND_OVER).join(LOAD_FILE).exists(),
        "the file handed to dn2d is gone"
    );
}

#[test]
fn a_stock_box_takes_the_snapshot_without_its_wishes_data_only_when_the_question_said_so() {
    let dn2 = FakeDn2::start(&project("HELD", None), false);
    let store_dir = tempfile::tempdir().unwrap();
    let store = Store::at(store_dir.path());
    let want = project("WANT", Some(b"MTRLinserts"));
    let path = store.save(&meta("Set C"), want.inner()).unwrap();
    let run = |plan| {
        let (to, rx) = channel();
        let r = load(
            dn2.dir.path(),
            &BoxId::digitone_ii(),
            &path,
            plan,
            &AtomicBool::new(false),
            &to,
        );
        (r, told(&rx))
    };
    let (refused, _) = run(plan(Trailers::Keep));
    assert!(
        refused.is_err_and(|e| e.contains("nothing was loaded")),
        "the question did not say the data goes"
    );
    assert_eq!(dn2.holds(), project("HELD", None).inner(), "untouched");
    let (cut, told) = run(plan(Trailers::Cut));
    cut.unwrap();
    assert!(told.contains(&Told::Loaded("Set C".into())));
    assert_eq!(
        dn2.holds(),
        project("WANT", None).inner(),
        "the image, bit for bit, without the trailer"
    );
}

#[test]
fn a_damaged_snapshot_never_reaches_dn2d() {
    let dn2 = FakeDn2::start(&project("HELD", None), true);
    let store_dir = tempfile::tempdir().unwrap();
    let store = Store::at(store_dir.path());
    let path = store.save(&meta("Bad"), b"not a project").unwrap();
    let (to, _rx) = channel();
    let r = load(
        dn2.dir.path(),
        &BoxId::digitone_ii(),
        &path,
        plan(Trailers::Keep),
        &AtomicBool::new(false),
        &to,
    );
    assert!(r.is_err());
    assert_eq!(dn2.holds(), project("HELD", None).inner());
    assert!(dn2.fake.sent().is_empty(), "nothing went to the box");
}

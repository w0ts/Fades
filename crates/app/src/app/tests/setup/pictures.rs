//! Pictures of every step of the setup, for a new user and for one who used
//! Fades before, in a window, on an iPad and on an iPhone. The folders, the
//! counts and the results are made up.

use fades_capability::{Capability, Limits, ScenarioResult, cost_order};

use super::*;
use crate::app::storage_move::Moving;
use crate::device_test::matrix::Update;
use crate::device_test::performance::flow::Stage;
use crate::setup::move_view::Report;
use crate::storage::move_check::{Check, Checked};
use crate::storage::move_plan::{Group, Move, Plan};
use crate::storage::move_run::Answer;
use crate::storage::mover::{At, Halt, Shared, Way};
use crate::test_pictures::{self, Textures};

const GB: u64 = 1_000_000_000;

#[derive(Clone, Copy)]
struct Screen {
    name: &'static str,
    /// In the system's points.
    size: egui::Vec2,
    touch: bool,
}

const SCREENS: [Screen; 5] = [
    Screen {
        name: "mac",
        size: egui::vec2(1280.0, 800.0),
        touch: false,
    },
    Screen {
        name: "ipad",
        size: egui::vec2(1180.0, 820.0),
        touch: true,
    },
    Screen {
        name: "ipad-portrait",
        size: egui::vec2(820.0, 1180.0),
        touch: true,
    },
    Screen {
        name: "iphone",
        size: egui::vec2(402.0, 874.0),
        touch: true,
    },
    Screen {
        name: "iphone-landscape",
        size: egui::vec2(874.0, 402.0),
        touch: true,
    },
];

/// A frame at two pixels per point of the system, as a screen gives it.
fn shapes(h: &mut Harness) -> Vec<egui::epaint::ClippedShape> {
    let mut input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, h.screen)),
        ..egui::RawInput::default()
    };
    input
        .viewports
        .entry(egui::ViewportId::ROOT)
        .or_default()
        .native_pixels_per_point = Some(2.0);
    let app = &mut h.app;
    let output = h.ctx.run_ui(input, |ui| app.frame(ui));
    h.keep_textures(output.textures_delta);
    output.shapes
}

fn draw(h: &mut Harness) -> image::RgbaImage {
    let shapes = shapes(h);
    let ppp = h.ctx.pixels_per_point();
    let prims = h.ctx.tessellate(shapes, ppp);
    let size = (
        (h.screen.x * ppp).round() as usize,
        (h.screen.y * ppp).round() as usize,
    );
    let mut px = vec![[0.0f32; 4]; size.0 * size.1];
    let textures = h.textures.as_ref().expect("textures kept");
    test_pictures::fill(&mut px, size, &prims, (ppp, textures));
    test_pictures::image(&px, size)
}

fn on_screen(screen: Screen) -> Harness {
    let mut h = fresh(themed("setup-pictures"));
    h.ctx = egui::Context::default();
    h.textures = Some(Textures::default());
    h.ctx.set_fonts(crate::theme::fonts());
    crate::theme::apply_for(&h.ctx, screen.touch);
    h.app.settings.compact_hub = screen.touch;
    h.screen = screen.size;
    if screen.touch {
        crate::app::hub::draw_as_touch_screen(&h.ctx);
        as_ios(&mut h);
    }
    for _ in 0..3 {
        shapes(&mut h);
    }
    h.screen = screen.size / h.ctx.zoom_factor();
    h
}

fn plan() -> Plan {
    let files = |group, n: u64, bytes| {
        (0..n).map(move |i| Move {
            from: PathBuf::from(format!("/from/{i}")),
            to: PathBuf::from(format!("/to/{i}")),
            bytes,
            group,
            ..Move::default()
        })
    };
    Plan {
        moves: files(Group::Music, 912, 12_000_000)
            .chain(files(Group::Received, 104, 11_000_000))
            .chain(files(Group::Recordings, 36, 700_000_000))
            .chain(files(Group::Sets, 12, 90_000))
            .collect(),
        numbered: 3,
        loaded: vec![PathBuf::from("/a")],
        missing: vec![PathBuf::from("/b"), PathBuf::from("/c")],
        stays: vec![PathBuf::from("/d"), PathBuf::from("/e")],
        ..Plan::default()
    }
}

/// The place chosen was looked at, with `plan` found there.
fn found(h: &mut Harness, plan: Plan, free: u64) {
    h.app.with_setup(|open| {
        let root = open.root.chosen().expect("chosen").to_path_buf();
        let free = Some(free);
        open.root
            .checking(root, Check::Done(Checked { plan, free }));
    });
}

fn picked(h: &mut Harness, kind: RootKind, folder: &str) {
    let folder = PathBuf::from(folder);
    h.app.with_setup(|open| open.root.picked(kind, folder));
}

struct Shots {
    dir: PathBuf,
    screen: &'static str,
}

impl Shots {
    fn save(&self, h: &mut Harness, what: &str) {
        for _ in 0..10 {
            shapes(h);
        }
        draw(h)
            .save(self.dir.join(format!("{}-{what}.png", self.screen)))
            .expect("written");
    }
}

fn result() -> (Capability, Limits) {
    let limits = Limits {
        max_decks: 4,
        live_stems_decks: 2,
        ..Limits::none()
    };
    (Capability::default(), limits)
}

/// The test as it runs: `n` of its rows done, the next one under way.
fn tested(h: &mut Harness, n: usize) {
    let flow = h.app.device_test.setup.flow_mut().expect("the models");
    assert!(flow.stage() == Stage::Running || flow.start_test(false));
    let order = cost_order();
    for (i, s) in order.iter().take(n).enumerate() {
        let load = 68.0 - i as f32 * 4.0;
        flow.apply(&Update::Done {
            result: ScenarioResult {
                decks: s.decks,
                stems: s.stems,
                keylock: s.keylock,
                passed: true,
                headroom_pct: 100.0 - load,
                avg_load_pct: Some(load - 12.0),
                max_load_pct: Some(load + 6.0),
                ..ScenarioResult::default()
            },
            fail: None,
        });
    }
    if let Some(next) = order.get(n) {
        flow.apply(&Update::Started(*next));
        flow.apply(&Update::Progress(*next, 0.8, None));
    }
}

fn new_user(screen: Screen, shots: &Shots) {
    let mut h = on_screen(screen);
    h.app.open_setup(Who::New);
    found(&mut h, Plan::default(), 412 * GB);
    shots.save(&mut h, "new-1-folder");
    if screen.touch {
        h.app
            .with_setup(|open| open.root.kind = RootKind::DeviceMusic);
        shots.save(&mut h, "new-1b-music-on-device");
    }
    picked(&mut h, RootKind::Custom, "/Volumes/Crate/Fades");
    found(&mut h, Plan::default(), 1_800 * GB);
    shots.save(&mut h, "new-1c-other-folder");
    h.app.with_setup(|open| open.root.kind = RootKind::InFades);
    found(&mut h, Plan::default(), 412 * GB);
    h.app.setup_continue();

    shots.save(&mut h, "new-2-models");
    let flow = h.app.device_test.setup.flow_mut().expect("the models");
    flow.skip(Model::StemFast);
    flow.download_all();
    flow.finished(Model::StemBest, true);
    flow.progress(Model::CoreMl, 0.46);
    shots.save(&mut h, "new-2b-models-arriving");
    flow_done(&mut h);
    h.app.setup_continue();

    shots.save(&mut h, "new-3-test");
    tested(&mut h, 2);
    shots.save(&mut h, "new-3b-test-running");
    tested(&mut h, usize::MAX);
    let flow = h.app.device_test.setup.flow_mut().expect("the models");
    flow.finish();
    h.app.device_test.tested = Some(result());
    shots.save(&mut h, "new-3c-test-done");
    h.app.setup_continue();
    shots.save(&mut h, "new-4-ready");
}

fn flow_done(h: &mut Harness) {
    let flow = h.app.device_test.setup.flow_mut().expect("the models");
    flow.finished(Model::CoreMl, true);
    flow.finished(Model::Beat, true);
}

fn existing_user(screen: Screen, shots: &Shots) {
    let mut h = on_screen(screen);
    h.app.setup.env.models = all_there;
    h.app.open_setup(Who::Existing {
        models: true,
        tested: true,
    });
    found(&mut h, plan(), 412 * GB);
    shots.save(&mut h, "existing-1-folder-and-move");
    picked(&mut h, RootKind::Custom, "/Volumes/Crate/Fades");
    let copied = plan().total().bytes;
    found(&mut h, Plan { copied, ..plan() }, 30 * GB);
    shots.save(&mut h, "existing-1b-no-room");
    h.app.with_setup(|open| open.root.kind = RootKind::InFades);
    found(&mut h, plan(), 412 * GB);
    h.app.setup_continue();
    shots.save(&mut h, "existing-2-ready");

    // The same person with no test yet, while something else plays.
    h.app.setup.close();
    h.app.open_setup(Who::Existing {
        models: true,
        tested: false,
    });
    h.app.with_setup(|open| {
        open.leave(crate::setup::Answer::Skipped);
    });
    h.app.decks[0].live = true;
    shots.save(&mut h, "existing-2b-test-refused");
}

/// The page of the move: how far it is, and what came of it.
fn the_move(screen: Screen, shots: &Shots) {
    let mut h = on_screen(screen);
    let root = h.dir.join("drive");
    h.app.settings.storage_root = Some(root);
    let (_open, answer) = Answer::never();
    h.app.moving = Moving::Running {
        log: PathBuf::new(),
        way: Way::There,
        shared: Arc::new(Shared::showing(At {
            done: 412,
            total: 1064,
            name: "05 Dawn.mp3".to_owned(),
        })),
        answer,
    };
    shots.save(&mut h, "move-1-running");
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let log = crate::storage::move_log::file_in(Path::new("/logs"), now);
    h.app.settings.storage_move = MoveState::Done(log.clone());
    let done = Report {
        moved: 1064,
        ..Report::nothing(Way::There)
    };
    h.app.moving = Moving::Over(done.clone());
    shots.save(&mut h, "move-2-done");
    h.app.settings.storage_move = MoveState::Stopped(log);
    let why = "The library cannot be changed: it is busy".to_owned();
    h.app.moving = Moving::Over(Report {
        moved: 412,
        loaded: 1,
        stay: vec![
            (
                PathBuf::from("/Users/me/Music/Fades/House/Ada/Dawn.mp3"),
                why,
            ),
            (
                PathBuf::from("/Users/me/Music/Fades/House/Grace/Noon.mp3"),
                "The file is not there".to_owned(),
            ),
        ],
        halted: Some(Halt::Away(PathBuf::from("/Volumes/Crate/Fades"))),
        rest: true,
        ..done
    });
    shots.save(&mut h, "move-3-stopped");
}

#[test]
#[ignore = "writes pictures; set FADES_SETUP_SHOTS=<dir>"]
fn pictures_of_the_setup() {
    let dir = PathBuf::from(
        fades_formats::env::var_os("FADES_SETUP_SHOTS").expect("FADES_SETUP_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).expect("made");
    for screen in SCREENS {
        let shots = Shots {
            dir: dir.clone(),
            screen: screen.name,
        };
        new_user(screen, &shots);
        existing_user(screen, &shots);
        the_move(screen, &shots);
    }
}

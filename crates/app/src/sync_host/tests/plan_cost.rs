//! How long the work after a round takes, on copies of a real library, its
//! settings and its sync folder. Nothing connects anywhere.

use super::*;

fn step<T>(name: &str, work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let done = work();
    println!(
        "{name:>24} {:7.1} ms",
        started.elapsed().as_secs_f64() * 1e3
    );
    done
}

#[test]
#[ignore = "a measure: FADES_PLAN_DIR=<library.sqlite, settings.json, sync/> FADES_PLAN_OWN=<ID>"]
fn what_the_work_after_a_round_costs() {
    let at = PathBuf::from(std::env::var("FADES_PLAN_DIR").expect("FADES_PLAN_DIR"));
    let own = std::env::var("FADES_PLAN_OWN").expect("FADES_PLAN_OWN");
    let own = DeviceId::parse(&own).expect("an ID");
    let text = std::fs::read_to_string(at.join("settings.json")).expect("settings");
    let all: crate::prefs::Settings = serde_json::from_str(&text).expect("settings");
    let (settings, dir) = (&all.fades_sync, at.join("sync"));
    let mut side = side("Copy");
    side.lib = Arc::new(Mutex::new(
        Library::open(at.join("library.sqlite")).expect("library"),
    ));
    side.host.library = Some(Arc::clone(&side.lib));
    side.host.config.dir = Some(dir.clone());
    side.host.use_collections(&all.collections);
    let engine: Arc<SyncEngine> = SyncEngine::new(
        own,
        Arc::new(FileState::new(dir.join("state"))),
        Arc::new(PolicyResolver),
        EngineConfig::new("Copy".to_owned()),
    );
    let audio_dir = at.join("audio");
    for _ in 0..2 {
        let takes = step("takes", || side.host.takes_now(settings));
        let apart = step("apart", || side.host.apart());
        let work = planning::Work {
            settings: settings.clone(),
            takes,
            apart,
            dir: dir.clone(),
            own,
            audio_dir: Some(audio_dir.clone()),
            engine: Arc::clone(&engine),
            music: side.host.placing.music.clone(),
            received: side.host.receive_roots(),
        };
        let mut lib = side.lib.lock().expect("library");
        let plan = step("on the thread", || work.run(&mut lib).expect("a plan"));
        println!(
            "offers {}, receives {}",
            plan.send.len(),
            plan.receive.len()
        );
        step("progress", || {
            shares::progress(
                &plan,
                &engine,
                &mut crate::transfer_list::TransferList::default(),
            )
        });
        step("configs", || shares::configs(settings, &dir, own, &plan));
        drop(lib);
        step("pairs", || {
            side.host.follow_pairs(settings, &all.collections)
        });
        step("collections", || {
            side.host.follow_collections(settings, &all.collections)
        });
        step("shares marked", || {
            all.collections
                .with_shares_marked(&given::ticked_collections(settings))
        });
    }
}

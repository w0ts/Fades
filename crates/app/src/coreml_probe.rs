//! Starts the Core ML memory probe (`fades_separate::probe`) on iOS, only
//! when the marker file `Documents/coreml-probe.txt` is in the app's
//! container; its content is the probe's options. Nothing runs without it.

use std::path::Path;
use std::time::Duration;

/// The marker's name in the container's `Documents` folder.
const MARKER: &str = "coreml-probe.txt";
/// The wait after start, so the window and the log are up first.
const DELAY: Duration = Duration::from_secs(8);

/// Reads the marker and, when it is there, runs the probe on a thread of its
/// own after a short wait. The marker is removed before anything risky, so a
/// system kill cannot start the probe again at the next launch.
pub(crate) fn start() {
    let home = crate::dirs::home();
    let marker = home.join("Documents").join(MARKER);
    let Ok(text) = std::fs::read_to_string(&marker) else {
        return;
    };
    let models = crate::prefs::stem_model_path()
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let cache = home.join("Library/Caches/coreml-probe");
    let spawned = std::thread::Builder::new()
        .name("coreml-probe".into())
        .spawn(move || {
            std::thread::sleep(DELAY);
            match std::fs::remove_file(&marker) {
                Ok(()) => log::info!("probe: marker removed, it runs once"),
                Err(e) => {
                    log::warn!("probe: the marker cannot be removed ({e}), not running");
                    return;
                }
            }
            fades_separate::probe::run(&text, &models, &cache);
        });
    if let Err(e) = spawned {
        log::warn!("probe: the thread did not start: {e}");
    }
}

/// Asks the separation to run the short model on Core ML directly when the
/// marker `Documents/coreml-stems.txt` is in the container (and the compiled
/// model is in the models folder: `fades_separate::coreml` checks that and the
/// memory, and gives the work back to the processor on any error). Without the
/// marker nothing changes. The marker stays, so every run of the app uses it
/// until it is deleted.
pub(crate) fn request_stems() {
    let documents = crate::dirs::home().join("Documents");
    // The marker (a device with the package copied by hand) or the package
    // itself, which the Performance page downloads: either asks for Core
    // ML; the memory guard still decides at each load.
    let models = crate::prefs::stem_model_path();
    // What the marker says besides being there (units, quality of service):
    // tolerant, defaults when empty.
    let settings = fades_separate::coreml::settings::load(&documents);
    let on = fades_separate::coreml::marker_present(&documents)
        || fades_separate::coreml::compiled_path(&models).is_dir();
    fades_separate::coreml::request(on);
    if on {
        log::info!(
            "realtime stems: Core ML will be tried (Documents/{} or the downloaded package), units {}, quality of service {}",
            fades_separate::coreml::MARKER,
            settings.units.name(),
            settings.qos.map_or("by policy", fades_separate::Qos::name)
        );
    }
}

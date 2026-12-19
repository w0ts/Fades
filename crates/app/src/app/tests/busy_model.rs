//! A track loads at once while the similarity model works on another one
//! (the analysis or the background measures hold it for a while per
//! track): the interface never waits for it.

use std::sync::mpsc;
use std::time::Duration;

use super::Harness;

#[test]
fn a_load_does_not_wait_for_the_similarity_model_at_work() {
    let mut h = Harness::new("busy-model");
    let track = h.tracks(&["song"])[0];
    let model = h.dir.join("model.onnx");
    std::fs::write(&model, b"stands in for the model").unwrap();
    let shared = h.app.browser.sound_model();
    let (held, release) = (mpsc::channel(), mpsc::channel::<()>());
    let worker = std::thread::spawn(move || {
        let mut m = shared.lock().unwrap();
        m.set_path(Some(model));
        held.0.send(()).unwrap();
        // A long track's vector: until the test lets go, or on its own when
        // the load waits for it.
        release.1.recv_timeout(Duration::from_secs(30)).is_ok()
    });
    held.1.recv().unwrap();
    h.app.load_from_library(0, track);
    h.frame();
    let _ = release.0.send(());
    assert!(
        worker.join().unwrap(),
        "the load and a frame waited for the busy model"
    );
}

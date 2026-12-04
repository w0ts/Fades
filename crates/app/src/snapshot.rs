//! For working on the interface: with `FADES_SNAPSHOT=<file.png>` the app
//! opens without taking the focus, saves a picture of its window once the
//! screen has settled, and quits. Point `FADES_SETTINGS` and
//! `FADES_LIBRARY` at copies to leave the real ones alone.
//! `FADES_SNAPSHOT_FRAMES` sets how many frames to wait first;
//! `FADES_SNAPSHOT_PREFS` opens the preferences for the picture;
//! `FADES_SNAPSHOT_MATCHES` shows the list as the next-track matches
//! (`=stats` with their Stats window).

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{self, ColorImage};

/// Frames drawn before the picture, so tracks and waveforms have loaded.
const SETTLE_FRAMES: u32 = 240;

fn settle_frames() -> u32 {
    fades_formats::env::var("FADES_SNAPSHOT_FRAMES")
        .and_then(|n| n.parse().ok())
        .unwrap_or(SETTLE_FRAMES)
}

/// Whether the picture shows the preferences.
pub fn wants_prefs() -> bool {
    fades_formats::env::var_os("FADES_SNAPSHOT_PREFS").is_some()
}

/// Whether the picture shows the list as the next-track matches, and
/// whether with their Stats window.
pub fn wants_matches() -> Option<bool> {
    fades_formats::env::var("FADES_SNAPSHOT_MATCHES").map(|v| v == "stats")
}

#[derive(Debug)]
pub struct Snapshot {
    path: PathBuf,
    frames: u32,
    settle: u32,
    requested: bool,
    saved: Arc<AtomicBool>,
}

impl Snapshot {
    pub fn from_env() -> Option<Self> {
        fades_formats::env::var_os("FADES_SNAPSHOT").map(|p| Self {
            path: PathBuf::from(p),
            frames: 0,
            settle: settle_frames(),
            requested: false,
            saved: Arc::default(),
        })
    }

    /// Counts a frame; asks for the picture once settled, and closes the
    /// window once it is saved.
    pub fn tick(&mut self, ctx: &egui::Context) {
        if self.saved.load(Ordering::Relaxed) {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        self.frames += 1;
        ctx.request_repaint();
        if self.frames < self.settle || self.requested {
            return;
        }
        self.requested = true;
        let (path, saved, wake) = (self.path.clone(), Arc::clone(&self.saved), ctx.clone());
        ctx.request_screenshot(move |image| {
            if let Err(e) = save(&image, &path) {
                log::error!("snapshot: cannot save {}: {e}", path.display());
            }
            saved.store(true, Ordering::Relaxed);
            wake.request_repaint();
        });
    }
}

fn save(image: &ColorImage, path: &std::path::Path) -> image::ImageResult<()> {
    let [w, h] = image.size;
    let bytes: Vec<u8> = image
        .pixels
        .iter()
        .flat_map(egui::Color32::to_array)
        .collect();
    let width = u32::try_from(w).unwrap_or(u32::MAX);
    let height = u32::try_from(h).unwrap_or(u32::MAX);
    image::save_buffer(path, &bytes, width, height, image::ExtendedColorType::Rgba8)
}

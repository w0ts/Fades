use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};

use eframe::egui::{self, Color32, ColorImage, Rect, TextureHandle};
use fades_library::TrackRow;

pub(crate) mod mark;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Source {
    File(PathBuf),
    Stored(PathBuf),
    #[default]
    None,
}

impl Source {
    pub fn read(&self) -> Option<Vec<u8>> {
        match self {
            Self::File(path) => fades_decode::cover_art(path),
            Self::Stored(path) => std::fs::read(path).ok(),
            Self::None => None,
        }
    }
}

pub fn store_dir() -> PathBuf {
    crate::browser::library_path().with_file_name("Covers")
}

pub fn source(track: &TrackRow, store: &Path) -> Source {
    match track.cover.as_deref() {
        None => {
            let file = fades_library::drives::file_part(&track.path);
            Source::File(PathBuf::from(file))
        }
        Some("") => Source::None,
        Some(name) => Source::Stored(store.join(name)),
    }
}

pub fn thumbnail(bytes: &[u8], side: f32) -> Option<ColorImage> {
    let image = image::load_from_memory(bytes).ok()?;
    let pixels = (side * 2.0) as u32;
    let small = image.thumbnail(pixels, pixels).to_rgba8();
    let size = [small.width() as usize, small.height() as usize];
    Some(ColorImage::from_rgba_unmultiplied(size, small.as_raw()))
}

/// The picture filling `rect`, cropped at the sides it is too long on.
pub fn paint_filled(painter: &egui::Painter, rect: Rect, texture: &egui::TextureHandle) {
    let size = texture.size_vec2();
    let (have, want) = (
        size.x / size.y.max(1.0),
        rect.width() / rect.height().max(1.0),
    );
    let (u, v) = if have > want {
        let keep = want / have;
        ((1.0 - keep) / 2.0, 0.0)
    } else {
        (0.0, (1.0 - have / want) / 2.0)
    };
    painter.image(
        texture.id(),
        rect,
        Rect::from_min_max(egui::pos2(u, v), egui::pos2(1.0 - u, 1.0 - v)),
        Color32::WHITE,
    );
}

pub fn paint(
    painter: &egui::Painter,
    rect: Rect,
    texture: Option<egui::TextureId>,
    colour: Color32,
) {
    if let Some(texture) = texture {
        painter.image(
            texture,
            rect,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
    } else {
        let glyph = wash(painter, rect, colour);
        painter.text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            "♪",
            egui::FontId::proportional(rect.width().min(rect.height()) * 0.42),
            glyph,
        );
    }
}

/// An Overbridge deck's cover: the Elektron mark on the deck colour's
/// wash.
pub fn paint_mark(painter: &egui::Painter, rect: Rect, colour: Color32) {
    let glyph = wash(painter, rect, colour);
    mark::paint(painter, rect, glyph);
}

/// The wash of a cover without a picture, in `colour`; returns the ink
/// drawn on it.
fn wash(painter: &egui::Painter, rect: Rect, colour: Color32) -> Color32 {
    let radius = (rect.width() * 0.1).min(6.0);
    let (wash, ink) = wash_colours(colour);
    painter.rect_filled(rect, radius, wash);
    ink
}

/// The wash of a cover without a picture in `colour`, and the ink drawn
/// on it.
pub(crate) fn wash_colours(colour: Color32) -> (Color32, Color32) {
    let wash = colour.gamma_multiply(0.18);
    let ink = crate::toolkit::ink::readable_on(colour.gamma_multiply(0.7), wash);
    (wash, ink)
}

const CAPACITY: usize = 400;
/// The most pictures kept on iOS, where every 100 MB counts.
const CAPACITY_IOS: usize = 120;

fn capacity() -> usize {
    if cfg!(target_os = "ios") {
        CAPACITY_IOS
    } else {
        CAPACITY
    }
}

pub struct CoverCache {
    requests: Sender<(i64, Source)>,
    results: Receiver<(i64, Option<ColorImage>)>,
    textures: HashMap<i64, Option<TextureHandle>>,
    pending: HashSet<i64>,
}

impl std::fmt::Debug for CoverCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CoverCache")
            .field("textures", &self.textures.len())
            .field("pending", &self.pending.len())
            .finish_non_exhaustive()
    }
}

impl CoverCache {
    pub fn new(ctx: &egui::Context, side: f32) -> Self {
        let (requests, jobs) = mpsc::channel::<(i64, Source)>();
        let (done, results) = mpsc::channel();
        let wake = ctx.clone();
        let spawned = std::thread::Builder::new()
            .name("covers".into())
            .spawn(move || {
                for (id, source) in jobs {
                    let image = source.read().and_then(|b| thumbnail(&b, side));
                    if done.send((id, image)).is_err() {
                        break;
                    }
                    wake.request_repaint();
                }
            });
        if let Err(e) = spawned {
            log::warn!("covers: cannot start the loader: {e}");
        }
        Self {
            requests,
            results,
            textures: HashMap::new(),
            pending: HashSet::new(),
        }
    }

    /// The pictures kept now (for the memory log).
    pub fn kept(&self) -> usize {
        self.textures.len()
    }

    pub fn get(&mut self, ctx: &egui::Context, track: &TrackRow) -> Option<&TextureHandle> {
        if crate::memory::flags().no_covers {
            return None;
        }
        let id = track.id;
        while let Ok((done, image)) = self.results.try_recv() {
            self.pending.remove(&done);
            let texture = image.map(|i| {
                ctx.load_texture(format!("cover-{done}"), i, egui::TextureOptions::LINEAR)
            });
            self.textures.insert(done, texture);
        }
        if !self.textures.contains_key(&id) && self.pending.insert(id) {
            if self.textures.len() >= capacity() {
                self.textures.clear();
            }
            drop(self.requests.send((id, source(track, &store_dir()))));
        }
        self.textures.get(&id).and_then(Option::as_ref)
    }

    pub fn forget(&mut self, tracks: &[i64]) {
        for id in tracks {
            self.textures.remove(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_track_cover_comes_from_its_file_the_store_or_nowhere() {
        let store = Path::new("/covers");
        let mut t = TrackRow {
            path: "/m/a.mp3#2".into(),
            ..TrackRow::default()
        };
        assert_eq!(source(&t, store), Source::File("/m/a.mp3".into()));
        t.cover = Some("x.png".into());
        assert_eq!(source(&t, store), Source::Stored("/covers/x.png".into()));
        t.cover = Some(String::new());
        assert_eq!(source(&t, store), Source::None);
    }
}

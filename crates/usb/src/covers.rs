//! The covers the copied files hold, as the players' libraries need them: each distinct
//! picture decoded once and kept in every size an export writes, whichever tracks show it.
//! The Engine library takes the fitted size ([`crate::engine::art`]), the Pioneer side the
//! two squares ([`crate::artwork`]).

use std::collections::HashMap;
use std::io::Cursor;
use std::path::Path;

use image::codecs::jpeg::JpegEncoder;
use image::imageops::{self, FilterType};
use image::{DynamicImage, RgbImage};
use sha1::{Digest, Sha1};

use crate::header::header;
use crate::orphans::resolve;

/// The longest side a fitted cover has, in pixels.
pub const SIDE: u32 = 256;
/// The side of the small square, in pixels.
pub const SMALL: u32 = 80;
/// The side of the medium square, in pixels.
pub const MEDIUM: u32 = 240;
/// The JPEG quality covers are stored at.
const QUALITY: u8 = 85;

/// The value a picture is known by.
pub type Hash = [u8; 20];

/// One cover as JPEGs, ready for the libraries.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Art {
    pub hash: Hash,
    /// In its own shape, at most [`SIDE`] pixels on its longer side.
    pub jpeg: Vec<u8>,
    /// [`SMALL`] pixels square.
    pub small: Vec<u8>,
    /// [`MEDIUM`] pixels square.
    pub medium: Vec<u8>,
}

/// The value the picture `image` (as the tag holds it) is known by.
pub fn hash_of(image: &[u8]) -> Hash {
    Sha1::digest(image).into()
}

/// The side lengths `width` × `height` has once its longer side is `side`.
fn scaled(width: u32, height: u32, side: u32) -> (u32, u32) {
    let longer = u64::from(width.max(height).max(1));
    let scale = |n: u32| ((u64::from(n) * u64::from(side) + longer / 2) / longer).max(1) as u32;
    (scale(width), scale(height))
}

/// The side lengths `width` × `height` is shown at: shrunk to fit [`SIDE`], never grown.
pub fn fitted(width: u32, height: u32) -> (u32, u32) {
    if width.max(height) <= SIDE {
        return (width, height);
    }
    scaled(width, height, SIDE)
}

fn resized(picture: &DynamicImage, (w, h): (u32, u32)) -> RgbImage {
    if (w, h) == (picture.width(), picture.height()) {
        return picture.to_rgb8();
    }
    picture.resize_exact(w, h, FilterType::Triangle).to_rgb8()
}

/// `picture` scaled to fit a square of `side` pixels, centred on black.
fn square(picture: &DynamicImage, side: u32) -> RgbImage {
    let inner = resized(picture, scaled(picture.width(), picture.height(), side));
    let mut out = RgbImage::new(side, side);
    let at = |n: u32| i64::from((side - n) / 2);
    imageops::replace(&mut out, &inner, at(inner.width()), at(inner.height()));
    out
}

fn jpeg_of(picture: &RgbImage) -> Option<Vec<u8>> {
    let mut out = Cursor::new(Vec::new());
    JpegEncoder::new_with_quality(&mut out, QUALITY)
        .encode_image(picture)
        .ok()?;
    Some(out.into_inner())
}

/// The picture `image` in every stored size. `None` when it cannot be read.
pub fn art_of(image: &[u8]) -> Option<Art> {
    let picture = image::load_from_memory(image).ok()?;
    let medium = square(&picture, MEDIUM);
    let jpeg = jpeg_of(&resized(
        &picture,
        fitted(picture.width(), picture.height()),
    ))?;
    Some(Art {
        hash: hash_of(image),
        jpeg,
        medium: jpeg_of(&medium)?,
        small: jpeg_of(&square(&DynamicImage::ImageRgb8(medium), SMALL))?,
    })
}

/// The export's covers, each picture once, in the order first met.
#[derive(Debug, Default)]
pub struct Gallery {
    pub arts: Vec<Art>,
    /// Every picture met, by its hash: where it sits in `arts`, `None` when unreadable.
    seen: HashMap<Hash, Option<usize>>,
}

impl Gallery {
    /// The place of the picture `image` in `arts`, adding it the first time it is met.
    pub fn add(&mut self, image: &[u8]) -> Option<usize> {
        let hash = hash_of(image);
        if let Some(&at) = self.seen.get(&hash) {
            return at;
        }
        let at = art_of(image).map(|art| {
            self.arts.push(art);
            self.arts.len() - 1
        });
        self.seen.insert(hash, at);
        at
    }
}

/// What one copied file says.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Facts {
    /// The sample rate, `None` when the file does not say.
    pub rate: Option<u32>,
    /// Its cover's place in the gallery.
    pub cover: Option<usize>,
}

/// The copied files' headers and covers, each file read once however many libraries ask.
#[derive(Debug, Default)]
pub struct CopiedFiles {
    pub gallery: Gallery,
    read: HashMap<String, Facts>,
}

impl CopiedFiles {
    /// What the file at `device_path` on the key at `dest` says, read the first time.
    pub fn facts(&mut self, dest: &Path, device_path: &str) -> Facts {
        if let Some(&known) = self.read.get(device_path) {
            return known;
        }
        let header = header(&dest.join(device_path.trim_start_matches('/')));
        let facts = Facts {
            rate: header.rate,
            cover: header.cover.and_then(|c| self.gallery.add(&c)),
        };
        self.read.insert(device_path.to_owned(), facts);
        facts
    }
}

/// Deletes the cover file `name` (a path we built) from `folder` on the key at `dest`; one
/// that is not there is fine. Refused when it leads out of that folder, or that folder out
/// of the key.
pub fn remove_cover_file(dest: &Path, folder: &Path, name: &Path) -> Result<(), String> {
    let file = folder.join(name);
    if std::fs::symlink_metadata(&file).is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound) {
        return Ok(());
    }
    let (root, target) = (resolve(folder), resolve(&file));
    if !root.starts_with(resolve(dest)) || !target.starts_with(&root) || target == root {
        return Err(format!(
            "refused to remove a cover outside its folder: {}",
            target.display()
        ));
    }
    std::fs::remove_file(&target).map_err(|e| format!("cover {}: {e}", name.display()))
}

#[cfg(test)]
#[path = "covers_tests.rs"]
pub(crate) mod tests;

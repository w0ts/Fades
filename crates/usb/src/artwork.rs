//! The covers Pioneer players show: files under `PIONEER/Artwork/` and the rows naming them
//! in `export.pdb` and `exportLibrary.db`.
//!
//! What this relies on, in our words:
//! - Picture number `n` is four JPEGs in the folder `n / 20 + 1`, written with five digits:
//!   `a<n>.jpg` (80 pixels square), `a<n>_m.jpg` (240), and the same two again as `b<n>`.
//! - `export.pdb` names the small `a` file, `exportLibrary.db` the small `b` file; players
//!   find the `_m` file from that name.
//! - In `export.pdb` an artwork row is an id and that path, and a track row holds the id, 0
//!   for no artwork. Numbers start at 1; our rows use the number as their id.
//!
//! A picture already on the key is known by its bytes: the files hold exactly what this
//! export would write. Rows and files already there are never changed or renumbered, and a
//! new picture takes a number no row and no file uses.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::covers::{Art, CopiedFiles, remove_cover_file};
use crate::existing::Existing;
use crate::export::{PIONEER_DIR, Progress};
use crate::{Result, format_error, io_error};

/// The folder of cover files, within `PIONEER`.
pub const ARTWORK_DIR: &str = "Artwork";
/// How many numbers share a folder.
const PER_FOLDER: u32 = 20;

/// An artwork row: its id and the path it names.
pub type Row = (u32, String);

/// Which of a picture's files.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Variant {
    prefix: char,
    suffix: &'static str,
}

/// The file `export.pdb` names.
const PDB: Variant = Variant {
    prefix: 'a',
    suffix: "",
};
/// The file `exportLibrary.db` names.
const ONE_LIBRARY: Variant = Variant {
    prefix: 'b',
    suffix: "",
};
const PDB_MEDIUM: Variant = Variant {
    prefix: 'a',
    suffix: "_m",
};
const ONE_LIBRARY_MEDIUM: Variant = Variant {
    prefix: 'b',
    suffix: "_m",
};
const VARIANTS: [Variant; 4] = [PDB, PDB_MEDIUM, ONE_LIBRARY, ONE_LIBRARY_MEDIUM];

impl Variant {
    /// The JPEG of `art` this file holds.
    fn bytes(self, art: &Art) -> &[u8] {
        if self.suffix.is_empty() {
            &art.small
        } else {
            &art.medium
        }
    }
}

/// A file of picture `number`, within the artwork folder.
fn file_in_folder(number: u32, v: Variant) -> String {
    format!(
        "{:05}/{}{number}{}.jpg",
        number / PER_FOLDER + 1,
        v.prefix,
        v.suffix
    )
}

/// The path a database names a file of picture `number` by.
fn device_path(number: u32, v: Variant) -> String {
    format!("/{PIONEER_DIR}/{ARTWORK_DIR}/{}", file_in_folder(number, v))
}

fn folder(dest: &Path) -> PathBuf {
    dest.join(PIONEER_DIR).join(ARTWORK_DIR)
}

fn file(dest: &Path, number: u32, v: Variant) -> PathBuf {
    folder(dest).join(file_in_folder(number, v))
}

/// The number in a cover file's name, whatever its folder.
fn number_in_name(path: &str) -> Option<u32> {
    let name = path.rsplit('/').next()?.to_ascii_lowercase();
    let stem = name.strip_suffix(".jpg")?;
    let stem = stem.strip_suffix("_m").unwrap_or(stem);
    stem.strip_prefix(['a', 'b'])?.parse().ok()
}

/// The picture number of a path laid out exactly as ours are, else `None`.
fn number_of(path: &str) -> Option<u32> {
    number_in_name(path).filter(|&n| device_path(n, PDB) == path)
}

/// The path `exportLibrary.db` names for the cover `export.pdb` names `path`: its `b` file
/// when the key at `dest` has it, else the same file.
pub fn one_library_path(dest: &Path, path: &str) -> String {
    number_of(path)
        .filter(|&n| file(dest, n, ONE_LIBRARY).is_file())
        .map_or_else(|| path.to_owned(), |n| device_path(n, ONE_LIBRARY))
}

/// The artwork rows of the key at `dest`, taking new pictures.
struct Shelf<'a> {
    dest: &'a Path,
    rows: Vec<Row>,
    /// The number to try next for a new picture.
    next: Option<u32>,
    /// The rows whose files are laid out as ours, as (id, number), by the length of their
    /// medium file: only those as long as a picture need reading.
    by_length: HashMap<u64, Vec<(u32, u32)>>,
    /// The row of each picture placed, by its place in the gallery.
    placed: HashMap<usize, u32>,
}

impl<'a> Shelf<'a> {
    fn new(dest: &'a Path, rows: Vec<Row>) -> Self {
        let highest = rows
            .iter()
            .flat_map(|(id, path)| [Some(*id), number_in_name(path)])
            .flatten()
            .max()
            .unwrap_or(0);
        Self {
            dest,
            rows,
            next: highest.checked_add(1),
            by_length: HashMap::new(),
            placed: HashMap::new(),
        }
    }

    /// Looks at the files there before the first picture is placed.
    fn measure(&mut self) {
        for (id, path) in &self.rows {
            let Some(number) = number_of(path) else {
                continue;
            };
            if let Ok(meta) = std::fs::metadata(file(self.dest, number, PDB_MEDIUM)) {
                self.by_length
                    .entry(meta.len())
                    .or_default()
                    .push((*id, number));
            }
        }
    }

    /// The row, as (id, number), whose files already hold `art`.
    fn same(&self, art: &Art) -> Option<(u32, u32)> {
        let holds = |number: u32, v: Variant| {
            std::fs::read(file(self.dest, number, v)).is_ok_and(|b| b == v.bytes(art))
        };
        self.by_length
            .get(&(art.medium.len() as u64))?
            .iter()
            .copied()
            .find(|&(_, n)| holds(n, PDB_MEDIUM) && holds(n, PDB))
    }

    /// A number no row and no file on the key uses.
    fn free_number(&mut self) -> Result<u32> {
        while let Some(n) = self.next {
            self.next = n.checked_add(1);
            if !VARIANTS.iter().any(|&v| file(self.dest, n, v).exists()) {
                return Ok(n);
            }
        }
        Err(format_error("no artwork number is left on the key"))
    }

    /// Writes the files of picture `number` that are not there; on failure none of those
    /// it wrote stay.
    fn write_files(&self, number: u32, art: &Art) -> Result<()> {
        let mut written = Vec::new();
        for v in VARIANTS {
            let path = file(self.dest, number, v);
            if path.exists() {
                continue;
            }
            let dir = path.parent().unwrap_or(self.dest);
            let wrote = std::fs::create_dir_all(dir)
                .map_err(io_error(dir))
                .and_then(|()| {
                    written.push(path.clone());
                    std::fs::write(&path, v.bytes(art)).map_err(io_error(&path))
                });
            if let Err(e) = wrote {
                for p in &written {
                    let _ = std::fs::remove_file(p);
                }
                return Err(e);
            }
        }
        Ok(())
    }

    /// The row of the picture `art`, at `at` in the gallery; its files are on the key.
    fn place(&mut self, at: usize, art: &Art) -> Result<u32> {
        if let Some(&id) = self.placed.get(&at) {
            return Ok(id);
        }
        if self.placed.is_empty() {
            self.measure();
        }
        let id = if let Some((id, number)) = self.same(art) {
            self.write_files(number, art)?;
            id
        } else {
            let number = self.free_number()?;
            self.write_files(number, art)?;
            self.rows.push((number, device_path(number, PDB)));
            number
        };
        self.placed.insert(at, id);
        Ok(id)
    }
}

/// The artwork of the database about to be written.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Artwork {
    pub rows: Vec<Row>,
    /// The rows the key had that only tracks this export drops pointed at.
    pub dropped: Vec<Row>,
    /// The artwork id of each track this export lists that has a cover, by device path.
    pub of_track: HashMap<String, u32>,
    /// What stopped the covers from being written, if anything did.
    pub error: Option<String>,
}

/// A track this export lists.
#[derive(Debug, Clone, Copy)]
pub struct Listed<'a> {
    pub device_path: &'a str,
    /// Nothing about it changed: the cover it has on the key stays, unread.
    pub unchanged: bool,
}

/// Puts the covers of the tracks `listed` on the key at `dest`, which held `before`, and
/// says which row each points at. A file without a cover leaves its track the one it had.
/// Covers never cost the export: after a failure the rest of the tracks keep theirs. With
/// `replace` only the `listed` tracks stay, and the covers the others alone showed go.
pub fn place_covers(
    dest: &Path,
    before: &Existing,
    listed: &[Listed],
    replace: bool,
    files: &mut CopiedFiles,
    progress: &mut dyn Progress,
) -> Artwork {
    let mut shelf = Shelf::new(dest, before.artwork.clone());
    let mut out = Artwork::default();
    let mut told = false;
    for t in listed {
        let had = before
            .get(t.device_path)
            .map(|c| c.fields.artwork_id)
            .filter(|&id| id != 0);
        let mut id = had;
        let settled = t.unchanged && had.is_some();
        if !settled && out.error.is_none() && !progress.should_stop() {
            if !told {
                progress.phase("Writing covers…");
                told = true;
            }
            if let Some(at) = files.facts(dest, t.device_path).cover {
                match shelf.place(at, &files.gallery.arts[at]) {
                    Ok(placed) => id = Some(placed),
                    Err(e) => out.error = Some(format!("covers: {e}")),
                }
            }
        }
        if let Some(id) = id {
            out.of_track.insert(t.device_path.to_owned(), id);
        }
    }
    out.rows = shelf.rows;
    if replace {
        out.drop_unused(before, &listed.iter().map(|t| t.device_path).collect());
    }
    out
}

impl Artwork {
    /// Takes out the rows only the tracks this export drops pointed at: the ones `before`
    /// listed that are not in `remaining`. A row no track pointed at stays.
    fn drop_unused(&mut self, before: &Existing, remaining: &HashSet<&str>) {
        let used: HashSet<u32> = self.of_track.values().copied().collect();
        let gone: BTreeSet<u32> = before
            .tracks
            .iter()
            .filter(|(path, _)| !remaining.contains(path.as_str()))
            .map(|(_, c)| c.fields.artwork_id)
            .filter(|id| *id != 0 && !used.contains(id))
            .collect();
        (self.dropped, self.rows) = std::mem::take(&mut self.rows)
            .into_iter()
            .partition(|(id, _)| gone.contains(id));
    }

    /// Deletes the files of the dropped rows, once the databases without them are in
    /// place; what went wrong. Only files named as ours are, and none whose number a row
    /// still names.
    pub fn remove_files(&self, dest: &Path) -> Vec<String> {
        let named: HashSet<u32> = self
            .rows
            .iter()
            .filter_map(|(_, path)| number_in_name(path))
            .collect();
        let numbers: BTreeSet<u32> = self
            .dropped
            .iter()
            .filter_map(|(_, path)| number_of(path))
            .filter(|n| !named.contains(n))
            .collect();
        let dir = folder(dest);
        numbers
            .into_iter()
            .flat_map(|n| VARIANTS.map(|v| file_in_folder(n, v)))
            .filter_map(|name| remove_cover_file(dest, &dir, Path::new(&name)).err())
            .collect()
    }
}

#[cfg(test)]
#[path = "artwork_tests.rs"]
mod tests;

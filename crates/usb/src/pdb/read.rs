//! Reads an `export.pdb`: its table directory, and the rows of the tables the export needs.

use std::collections::HashSet;

use super::{PAGE_HEADER_SIZE, strings, table, u16_at, u32_at};
use crate::{Result, format_error};

const ROW_GROUP_SIZE: usize = 0x24;

/// One entry of the table directory in the file header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Table {
    pub kind: u32,
    pub empty_candidate: u32,
    pub first_page: u32,
    pub last_page: u32,
}

/// A track row.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Track {
    pub id: u32,
    pub sample_rate: u32,
    pub composer_id: u32,
    pub file_size: u32,
    /// The artwork row of its cover; 0 for none.
    pub artwork_id: u32,
    pub key_id: u32,
    pub original_artist_id: u32,
    pub label_id: u32,
    pub remixer_id: u32,
    pub bitrate: u32,
    pub track_number: u32,
    pub tempo: u32,
    pub genre_id: u32,
    pub album_id: u32,
    pub artist_id: u32,
    pub disc_number: u16,
    pub year: u16,
    pub sample_depth: u16,
    pub duration: u16,
    pub color_id: u8,
    pub rating: u8,
    /// The 21 string slots, in file order.
    pub strings: Vec<String>,
}

impl Track {
    fn s(&self, i: usize) -> &str {
        self.strings.get(i).map_or("", String::as_str)
    }
    pub fn date_added(&self) -> &str {
        self.s(10)
    }
    pub fn release_date(&self) -> &str {
        self.s(11)
    }
    pub fn analyze_path(&self) -> &str {
        self.s(14)
    }
    pub fn comment(&self) -> &str {
        self.s(16)
    }
    pub fn title(&self) -> &str {
        self.s(17)
    }
    pub fn filename(&self) -> &str {
        self.s(19)
    }
    pub fn file_path(&self) -> &str {
        self.s(20)
    }
}

/// A row with an id and a name: genres, artists, labels, keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub id: u32,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Album {
    pub id: u32,
    pub name: String,
    pub artist_id: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TreeNode {
    pub id: u32,
    pub parent_id: u32,
    pub sort_order: u32,
    pub name: String,
    pub is_folder: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub entry_index: u32,
    pub track_id: u32,
    pub playlist_id: u32,
}

/// A parsed `export.pdb`.
#[derive(Debug, Clone, Default)]
pub struct Database {
    pub page_size: usize,
    pub tables: Vec<Table>,
    pub tracks: Vec<Track>,
    pub genres: Vec<Named>,
    pub artists: Vec<Named>,
    pub albums: Vec<Album>,
    pub labels: Vec<Named>,
    pub keys: Vec<Named>,
    pub tree: Vec<TreeNode>,
    pub entries: Vec<Entry>,
    /// Covers: each row's name is the path of its small picture.
    pub artwork: Vec<Named>,
}

impl Database {
    pub fn from_file(path: &std::path::Path) -> Result<Self> {
        let data = std::fs::read(path).map_err(crate::io_error(path))?;
        Self::parse(&data)
    }

    pub fn parse(data: &[u8]) -> Result<Self> {
        if data.len() < 0x1C {
            return Err(format_error("export.pdb is too short"));
        }
        let page_size = u32_at(data, 4) as usize;
        if page_size < 0x100 {
            return Err(format_error("export.pdb has a bad page size"));
        }
        let num_tables = u32_at(data, 8) as usize;
        let mut db = Self {
            page_size,
            ..Self::default()
        };
        for i in 0..num_tables {
            let off = 0x1C + i * 16;
            if off + 16 > data.len() {
                return Err(format_error("export.pdb table directory is cut short"));
            }
            db.tables.push(Table {
                kind: u32_at(data, off),
                empty_candidate: u32_at(data, off + 4),
                first_page: u32_at(data, off + 8),
                last_page: u32_at(data, off + 12),
            });
        }
        for t in db.tables.clone() {
            for (page, row) in rows_of(data, page_size, &t)? {
                db.add_row(t.kind, page, row)?;
            }
        }
        Ok(db)
    }

    fn add_row(&mut self, kind: u32, page: &[u8], row: usize) -> Result<()> {
        match kind {
            table::TRACKS => self.tracks.push(parse_track(page, row)?),
            table::GENRES => self.genres.push(named(page, row, 4)?),
            table::LABELS => self.labels.push(named(page, row, 4)?),
            table::KEYS => self.keys.push(named(page, row, 8)?),
            table::ARTISTS => self.artists.push(parse_artist(page, row)?),
            table::ALBUMS => {
                need(page, row, 0x16)?;
                let at = usize::from(page[row + 0x15]);
                self.albums.push(Album {
                    id: u32_at(page, row + 12),
                    artist_id: u32_at(page, row + 8),
                    name: strings::decode(page, row + at)?,
                });
            }
            table::PLAYLIST_TREE => {
                need(page, row, 20)?;
                self.tree.push(TreeNode {
                    parent_id: u32_at(page, row),
                    sort_order: u32_at(page, row + 8),
                    id: u32_at(page, row + 12),
                    is_folder: u32_at(page, row + 16) != 0,
                    name: strings::decode(page, row + 20)?,
                });
            }
            table::PLAYLIST_ENTRIES => {
                need(page, row, 12)?;
                self.entries.push(Entry {
                    entry_index: u32_at(page, row),
                    track_id: u32_at(page, row + 4),
                    playlist_id: u32_at(page, row + 8),
                });
            }
            // A cover is never worth losing the library over.
            table::ARTWORK => match named(page, row, 4) {
                Ok(n) => self.artwork.push(n),
                Err(e) => log::warn!("an artwork row of export.pdb was skipped: {e}"),
            },
            _ => {}
        }
        Ok(())
    }

    /// Every row's absolute file offset in table `kind`, in table order.
    pub fn row_locations(data: &[u8], kind: u32) -> Result<Vec<usize>> {
        let db_page = u32_at(data, 4) as usize;
        let num_tables = u32_at(data, 8) as usize;
        for i in 0..num_tables {
            let off = 0x1C + i * 16;
            if u32_at(data, off) == kind {
                let t = Table {
                    kind,
                    empty_candidate: u32_at(data, off + 4),
                    first_page: u32_at(data, off + 8),
                    last_page: u32_at(data, off + 12),
                };
                let mut out = Vec::new();
                walk(data, db_page, &t, |index, _page, row| {
                    out.push(index * db_page + row);
                })?;
                return Ok(out);
            }
        }
        Ok(Vec::new())
    }
}

fn need(page: &[u8], row: usize, len: usize) -> Result<()> {
    if row + len > page.len() {
        return Err(format_error("a row runs past its page"));
    }
    Ok(())
}

fn named(page: &[u8], row: usize, name_at: usize) -> Result<Named> {
    need(page, row, name_at + 1)?;
    Ok(Named {
        id: u32_at(page, row),
        name: strings::decode(page, row + name_at)?,
    })
}

fn parse_artist(page: &[u8], row: usize) -> Result<Named> {
    need(page, row, 12)?;
    let at = if u16_at(page, row) == 0x64 {
        usize::from(u16_at(page, row + 0x0A))
    } else {
        usize::from(page[row + 9])
    };
    Ok(Named {
        id: u32_at(page, row + 4),
        name: strings::decode(page, row + at)?,
    })
}

fn parse_track(page: &[u8], row: usize) -> Result<Track> {
    need(page, row, 0x88)?;
    let u32f = |o: usize| u32_at(page, row + o);
    let u16f = |o: usize| u16_at(page, row + o);
    let mut strings_out = Vec::with_capacity(21);
    for i in 0..21 {
        let ofs = usize::from(u16f(0x5E + 2 * i));
        strings_out.push(strings::decode(page, row + ofs)?);
    }
    Ok(Track {
        sample_rate: u32f(0x08),
        composer_id: u32f(0x0C),
        file_size: u32f(0x10),
        artwork_id: u32f(0x1C),
        key_id: u32f(0x20),
        original_artist_id: u32f(0x24),
        label_id: u32f(0x28),
        remixer_id: u32f(0x2C),
        bitrate: u32f(0x30),
        track_number: u32f(0x34),
        tempo: u32f(0x38),
        genre_id: u32f(0x3C),
        album_id: u32f(0x40),
        artist_id: u32f(0x44),
        id: u32f(0x48),
        disc_number: u16f(0x4C),
        year: u16f(0x50),
        sample_depth: u16f(0x52),
        duration: u16f(0x54),
        color_id: page[row + 0x58],
        rating: page[row + 0x59],
        strings: strings_out,
    })
}

/// The pages of a table, each with the in-page offsets of its present rows.
fn rows_of<'a>(data: &'a [u8], page_size: usize, t: &Table) -> Result<Vec<(&'a [u8], usize)>> {
    let mut out = Vec::new();
    walk(data, page_size, t, |index, _p, row| {
        out.push((index, row));
    })?;
    Ok(out
        .into_iter()
        .map(|(index, row)| (&data[index * page_size..(index + 1) * page_size], row))
        .collect())
}

fn walk(
    data: &[u8],
    page_size: usize,
    t: &Table,
    mut each: impl FnMut(usize, &[u8], usize),
) -> Result<()> {
    let mut index = t.first_page as usize;
    let mut seen = HashSet::new();
    loop {
        if !seen.insert(index) {
            return Err(format_error("export.pdb has a page loop"));
        }
        let page = data
            .get(index * page_size..(index + 1) * page_size)
            .ok_or_else(|| format_error("export.pdb points past its end"))?;
        for row in row_offsets(page, page_size) {
            each(index, page, row);
        }
        if index == t.last_page as usize {
            return Ok(());
        }
        index = u32_at(page, 12) as usize;
    }
}

/// The in-page offsets of the present rows of a data page.
fn row_offsets(page: &[u8], page_size: usize) -> Vec<usize> {
    if page[27] & 0x40 != 0 {
        return Vec::new();
    }
    let num_rows = usize::from(page[24]) + 0x100 * usize::from(page[25] & 1);
    if num_rows == 0 {
        return Vec::new();
    }
    let groups = (num_rows - 1) / 16 + 1;
    let mut out = Vec::new();
    for group in 0..groups {
        let base = page_size - group * ROW_GROUP_SIZE;
        let present = u16_at(page, base - 4);
        let in_group = if group < groups - 1 {
            16
        } else {
            (num_rows - 1) % 16 + 1
        };
        for i in 0..in_group {
            if (present >> i) & 1 == 1 {
                out.push(PAGE_HEADER_SIZE + usize::from(u16_at(page, base - 6 - 2 * i)));
            }
        }
    }
    out
}

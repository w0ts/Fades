//! Extends an `export.pdb` in memory the way rekordbox does: rows appended to page heaps with their page
//! bookkeeping, long artist and album names 4-aligned, playlist entries counted as written.
//!
//! Derived from rekordbox-pdb, <https://github.com/fragmede/rekordbox-pdb>,
//! Copyright (c) 2026 fragmede, MIT License (the notice is in `NOTICE`).

use std::collections::{BTreeSet, HashMap};

use super::read::Database;
use super::{PAGE_HEADER_SIZE, align4, put_u16, put_u32, strings, table, u16_at, u32_at};
use crate::{Result, format_error};

/// The file-type code the writer gives a track row by extension (no FLAC: the export
/// corrects the code afterwards, see [`crate::export`]).
const LIBRARY_FILE_TYPES: [(&str, u16); 5] = [
    (".mp3", 0x01),
    (".m4a", 0x04),
    (".wav", 0x0B),
    (".aiff", 0x0C),
    (".aif", 0x0C),
];

const ARTIST_NAME_AT: usize = 0x0A;
const ALBUM_NAME_AT: usize = 0x16;

/// What a track row says. Names of lookups are created or reused by name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackFields {
    pub title: String,
    pub file_path: String,
    pub filename: String,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub genre: Option<String>,
    pub key: Option<String>,
    pub comment: String,
    pub release_date: String,
    pub analyze_path: String,
    pub date_added: String,
    pub tempo: u32,
    pub duration: u16,
    pub year: u16,
    pub bitrate: u32,
    pub sample_rate: u32,
    pub file_size: u32,
    pub track_number: u32,
    pub rating: u8,
    /// The artwork row of its cover; 0 for none.
    pub artwork_id: u32,
}

impl Default for TrackFields {
    fn default() -> Self {
        Self {
            title: String::new(),
            file_path: String::new(),
            filename: String::new(),
            artist: None,
            album: None,
            genre: None,
            key: None,
            comment: String::new(),
            release_date: String::new(),
            analyze_path: String::new(),
            date_added: String::new(),
            tempo: 0,
            duration: 0,
            year: 0,
            bitrate: 0,
            sample_rate: 44100,
            file_size: 0,
            track_number: 0,
            rating: 0,
            artwork_id: 0,
        }
    }
}

/// An `export.pdb` being extended.
#[derive(Debug)]
pub struct Editor {
    buf: Vec<u8>,
    page_size: usize,
    orig_slots: HashMap<usize, usize>,
    appends: HashMap<usize, usize>,
    new_gen: HashMap<u32, u32>,
    touched: HashMap<u32, BTreeSet<usize>>,
    structural: bool,
    /// Table -> name -> id, first match wins.
    names: HashMap<u32, HashMap<String, u32>>,
    track_ids: Vec<u32>,
    uniques: Vec<u32>,
    /// Track id -> the absolute offset of its row.
    track_rows: HashMap<u32, usize>,
    /// (id, parent, sort order, is folder).
    nodes: Vec<(u32, u32, u32, bool)>,
    /// Playlist -> the entry index its next track takes.
    next_entry: HashMap<u32, u32>,
}

impl Editor {
    pub fn new(data: Vec<u8>) -> Result<Self> {
        let db = Database::parse(&data)?;
        let mut names: HashMap<u32, HashMap<String, u32>> = HashMap::new();
        let mut add = |t: u32, rows: Vec<(u32, String)>| {
            let m = names.entry(t).or_default();
            for (id, name) in rows {
                m.entry(name).or_insert(id);
            }
        };
        let pairs = |v: &[super::read::Named]| v.iter().map(|n| (n.id, n.name.clone())).collect();
        add(table::GENRES, pairs(&db.genres));
        add(table::ARTISTS, pairs(&db.artists));
        add(table::LABELS, pairs(&db.labels));
        add(table::KEYS, pairs(&db.keys));
        add(
            table::ALBUMS,
            db.albums.iter().map(|a| (a.id, a.name.clone())).collect(),
        );
        let locations = Database::row_locations(&data, table::TRACKS)?;
        let uniques = locations
            .iter()
            .map(|&loc| u32_at(&data, loc + 0x14))
            .collect();
        let track_rows = db.tracks.iter().map(|t| t.id).zip(locations).collect();
        let mut next_entry: HashMap<u32, u32> = HashMap::new();
        for e in &db.entries {
            let n = next_entry.entry(e.playlist_id).or_insert(1);
            *n = (*n).max(e.entry_index + 1);
        }
        Ok(Self {
            page_size: u32_at(&data, 4) as usize,
            buf: data,
            orig_slots: HashMap::new(),
            appends: HashMap::new(),
            new_gen: HashMap::new(),
            touched: HashMap::new(),
            structural: false,
            names,
            track_ids: db.tracks.iter().map(|t| t.id).collect(),
            uniques,
            track_rows,
            nodes: db
                .tree
                .iter()
                .map(|n| (n.id, n.parent_id, n.sort_order, n.is_folder))
                .collect(),
            next_entry,
        })
    }

    /// The finished file. Call once.
    pub fn into_bytes(mut self) -> Vec<u8> {
        for (t, pages) in &self.touched {
            let gen_value = self.new_gen[t];
            for &p in pages {
                put_u32(&mut self.buf, p * self.page_size + 0x10, gen_value);
            }
        }
        if self.structural {
            // Above every page's: a page that is not below it counts as unfinished, and
            // its last row is taken off again when the key is opened.
            let seq = self
                .new_gen
                .values()
                .copied()
                .fold(u32_at(&self.buf, 0x14), u32::max);
            put_u32(&mut self.buf, 0x14, seq + 1);
        }
        self.buf
    }

    fn dir_bytes(n: usize) -> usize {
        if n == 0 {
            0
        } else {
            2 * n + 4 * n.div_ceil(16)
        }
    }

    fn table_entry(&self, kind: u32) -> Result<usize> {
        let n = u32_at(&self.buf, 8) as usize;
        (0..n)
            .map(|i| 0x1C + i * 16)
            .find(|&off| u32_at(&self.buf, off) == kind)
            .ok_or_else(|| format_error(format!("no table of type {kind}")))
    }

    fn slot_count(&self, page_off: usize) -> usize {
        usize::from(self.buf[page_off + 0x18]) + 0x100 * usize::from(self.buf[page_off + 0x19] & 1)
    }

    fn mark_touched(&mut self, kind: u32, page: usize) -> Result<()> {
        if !self.new_gen.contains_key(&kind) {
            let entry = self.table_entry(kind)?;
            let (first, last) = (
                u32_at(&self.buf, entry + 8) as usize,
                u32_at(&self.buf, entry + 12) as usize,
            );
            let mut generation = 0;
            let mut p = first;
            let mut steps = 0;
            loop {
                generation = generation.max(u32_at(&self.buf, p * self.page_size + 0x10));
                if p == last || steps > self.buf.len() / self.page_size {
                    break;
                }
                p = u32_at(&self.buf, p * self.page_size + 0x0C) as usize;
                steps += 1;
            }
            self.new_gen.insert(kind, generation + 1);
        }
        self.touched.entry(kind).or_default().insert(page);
        self.structural = true;
        Ok(())
    }

    fn allocate_page(&mut self, kind: u32) -> Result<usize> {
        let entry = self.table_entry(kind)?;
        let new_page = u32_at(&self.buf, entry + 4) as usize;
        let next_unused = u32_at(&self.buf, 12);
        let needed = (new_page + 1) * self.page_size;
        if self.buf.len() < needed {
            self.buf.resize(needed, 0);
        }
        let old_last = u32_at(&self.buf, entry + 12) as usize;
        let off = new_page * self.page_size;
        self.buf[off..off + self.page_size].fill(0);
        put_u32(&mut self.buf, off + 4, new_page as u32);
        put_u32(&mut self.buf, off + 8, kind);
        put_u32(&mut self.buf, off + 0x0C, next_unused);
        self.buf[off + 0x1B] = 0x24;
        put_u16(
            &mut self.buf,
            off + 0x1C,
            (self.page_size - PAGE_HEADER_SIZE) as u16,
        );
        put_u32(&mut self.buf, entry + 12, new_page as u32);
        put_u32(&mut self.buf, entry + 4, next_unused);
        put_u32(&mut self.buf, 12, next_unused + 1);
        if self.buf[old_last * self.page_size + 0x1B] & 0x40 != 0 {
            let heap = old_last * self.page_size + PAGE_HEADER_SIZE;
            if u32_at(&self.buf, heap + 4) == super::seed::NO_PAGE {
                put_u32(&mut self.buf, heap + 4, new_page as u32);
            }
        }
        self.orig_slots.insert(new_page, 0);
        self.appends.insert(new_page, 0);
        self.mark_touched(kind, new_page)?;
        Ok(new_page)
    }

    fn present_count(&self, page_off: usize, n: usize) -> u32 {
        (0..n.div_ceil(16))
            .map(|g| {
                let base = page_off + self.page_size - g * 0x24;
                let in_group = (n - g * 16).min(16);
                let mask = if in_group == 16 {
                    u16::MAX
                } else {
                    (1u16 << in_group) - 1
                };
                (u16_at(&self.buf, base - 4) & mask).count_ones()
            })
            .sum()
    }

    /// Appends one row to the end of table `kind`; returns its absolute offset.
    fn append_row(
        &mut self,
        kind: u32,
        row: &[u8],
        alloc: usize,
        index_shift_at: Option<usize>,
    ) -> Result<usize> {
        let ps = self.page_size;
        if alloc > ps - PAGE_HEADER_SIZE - Self::dir_bytes(1) {
            return Err(format_error(format!(
                "row allocation {alloc} exceeds page capacity"
            )));
        }
        if row.len() > alloc {
            return Err(format_error("row larger than its allocation"));
        }
        let entry = self.table_entry(kind)?;
        let mut page = u32_at(&self.buf, entry + 12) as usize;
        if self.buf[page * ps + 0x1B] & 0x40 != 0 {
            page = self.allocate_page(kind)?;
        }
        let mut off = page * ps;
        let mut n = self.slot_count(off);
        let mut used = usize::from(u16_at(&self.buf, off + 0x1E));
        if PAGE_HEADER_SIZE + used + alloc + Self::dir_bytes(n + 1) > ps {
            page = self.allocate_page(kind)?;
            off = page * ps;
            n = 0;
            used = 0;
        }
        if let std::collections::hash_map::Entry::Vacant(slot) = self.orig_slots.entry(page) {
            slot.insert(n);
            self.appends.insert(page, 0);
            for g in 0..n.div_ceil(16) {
                put_u16(&mut self.buf, off + ps - g * 0x24 - 2, 0);
            }
        }
        self.mark_touched(kind, page)?;
        let (group, bit) = (n / 16, n % 16);
        let base = off + ps - group * 0x24;
        if bit == 0 {
            put_u16(&mut self.buf, base - 4, 0);
            put_u16(&mut self.buf, base - 2, 0);
        }
        let start = off + PAGE_HEADER_SIZE + used;
        self.buf[start..start + alloc].fill(0);
        self.buf[start..start + row.len()].copy_from_slice(row);
        if let Some(at) = index_shift_at {
            put_u16(&mut self.buf, start + at, (0x20 * n) as u16);
        }
        put_u16(&mut self.buf, base - 6 - 2 * bit, used as u16);
        let present = u16_at(&self.buf, base - 4) | (1 << bit);
        put_u16(&mut self.buf, base - 4, present);
        let written = u16_at(&self.buf, base - 2) | (1 << bit);
        put_u16(&mut self.buf, base - 2, written);
        *self.appends.entry(page).or_default() += 1;
        let new_n = n + 1;
        if new_n > 511 {
            return Err(format_error("slot count encoding caps at 511 per page"));
        }
        let present_rows = self.present_count(off, new_n);
        self.buf[off + 0x18] = (new_n & 0xFF) as u8;
        put_u16(
            &mut self.buf,
            off + 0x19,
            ((0x20 * present_rows) | u32::from(new_n > 255)) as u16,
        );
        used += alloc;
        put_u16(&mut self.buf, off + 0x1E, used as u16);
        put_u16(
            &mut self.buf,
            off + 0x1C,
            (ps - PAGE_HEADER_SIZE - used - Self::dir_bytes(new_n)) as u16,
        );
        put_u16(&mut self.buf, off + 0x20, self.appends[&page] as u16);
        put_u16(&mut self.buf, off + 0x22, self.orig_slots[&page] as u16);
        Ok(start)
    }

    fn get_or_create(
        &mut self,
        kind: u32,
        name: &str,
        build: impl FnOnce(u32) -> Result<(Vec<u8>, usize, Option<usize>)>,
    ) -> Result<u32> {
        let names = self.names.entry(kind).or_default();
        if let Some(&id) = names.get(name) {
            return Ok(id);
        }
        let id = names.values().copied().max().unwrap_or(0) + 1;
        let (row, alloc, shift) = build(id)?;
        self.append_row(kind, &row, alloc, shift)?;
        self.names
            .entry(kind)
            .or_default()
            .insert(name.to_owned(), id);
        Ok(id)
    }

    fn named_row(id: u32, name: &str) -> Result<(Vec<u8>, usize, Option<usize>)> {
        let s = strings::encode(name)?;
        let mut row = id.to_le_bytes().to_vec();
        row.extend_from_slice(&s);
        let alloc = align4(4 + s.len());
        Ok((row, alloc, None))
    }

    fn key_row(id: u32, name: &str) -> Result<(Vec<u8>, usize, Option<usize>)> {
        let s = strings::encode(name)?;
        let mut row = id.to_le_bytes().to_vec();
        row.extend_from_slice(&id.to_le_bytes());
        row.extend_from_slice(&s);
        let alloc = align4(8 + s.len());
        Ok((row, alloc, None))
    }

    fn name_at(natural: usize, s: &[u8]) -> usize {
        if strings::is_short(s) {
            natural
        } else {
            align4(natural)
        }
    }

    fn artist_row(id: u32, name: &str) -> Result<(Vec<u8>, usize, Option<usize>)> {
        let s = strings::encode(name)?;
        let at = Self::name_at(ARTIST_NAME_AT, &s);
        let mut row = Vec::with_capacity(at + s.len());
        row.extend_from_slice(&0x60u16.to_le_bytes());
        row.extend_from_slice(&0u16.to_le_bytes());
        row.extend_from_slice(&id.to_le_bytes());
        row.push(0x03);
        row.push(at as u8);
        row.resize(at, 0);
        row.extend_from_slice(&s);
        Ok((row, align4(at + align4(s.len())) + 4, Some(2)))
    }

    fn album_row(id: u32, name: &str, artist_id: u32) -> Result<(Vec<u8>, usize, Option<usize>)> {
        let s = strings::encode(name)?;
        let at = Self::name_at(ALBUM_NAME_AT, &s);
        let mut row = Vec::with_capacity(at + s.len());
        row.extend_from_slice(&0x80u16.to_le_bytes());
        row.extend_from_slice(&0u16.to_le_bytes());
        for v in [0, artist_id, id, 0] {
            row.extend_from_slice(&u32::to_le_bytes(v));
        }
        row.push(0x03);
        row.push(at as u8);
        row.resize(at, 0);
        row.extend_from_slice(&s);
        Ok((row, align4(at + align4(s.len())) + 4, Some(2)))
    }

    fn lookup(&mut self, kind: u32, name: Option<&str>, artist_id: u32) -> Result<u32> {
        let Some(name) = name.filter(|n| !n.is_empty()) else {
            return Ok(0);
        };
        match kind {
            table::ARTISTS => self.get_or_create(kind, name, |id| Self::artist_row(id, name)),
            table::ALBUMS => {
                self.get_or_create(kind, name, |id| Self::album_row(id, name, artist_id))
            }
            table::KEYS => self.get_or_create(kind, name, |id| Self::key_row(id, name)),
            _ => self.get_or_create(kind, name, |id| Self::named_row(id, name)),
        }
    }

    /// Adds a track row, creating or reusing its lookups; returns its id.
    pub fn add_track(&mut self, f: &TrackFields) -> Result<u32> {
        let texts: [&str; 21] = [
            "",
            "",
            "2",
            "2",
            "",
            "",
            "ON",
            "ON",
            "",
            "",
            &f.date_added,
            &f.release_date,
            "",
            "",
            &f.analyze_path,
            &f.date_added,
            &f.comment,
            &f.title,
            "",
            &f.filename,
            &f.file_path,
        ];
        let encoded = texts
            .iter()
            .map(|s| strings::encode(s))
            .collect::<Result<Vec<_>>>()?;
        let alloc = 0x88 + encoded.iter().map(|e| align4(e.len())).sum::<usize>() + 4;
        if alloc > self.page_size - PAGE_HEADER_SIZE - Self::dir_bytes(1) {
            return Err(format_error("track row too large for one page"));
        }
        let artist_id = self.lookup(table::ARTISTS, f.artist.as_deref(), 0)?;
        let album_id = self.lookup(table::ALBUMS, f.album.as_deref(), artist_id)?;
        let genre_id = self.lookup(table::GENRES, f.genre.as_deref(), 0)?;
        let key_id = self.lookup(table::KEYS, f.key.as_deref(), 0)?;
        let track_id = self.track_ids.iter().copied().max().unwrap_or(0) + 1;
        let unique = self.uniques.iter().copied().max().unwrap_or(0x0010_0000) + 1;
        let file_type = library_file_type(&f.file_path);

        let mut row = Vec::with_capacity(alloc);
        let u16s = |row: &mut Vec<u8>, vals: &[u16]| {
            for v in vals {
                row.extend_from_slice(&v.to_le_bytes());
            }
        };
        let u32s = |row: &mut Vec<u8>, vals: &[u32]| {
            for v in vals {
                row.extend_from_slice(&v.to_le_bytes());
            }
        };
        u16s(&mut row, &[0x0024, 0]);
        u32s(
            &mut row,
            &[0x000C_0700, f.sample_rate, 0, f.file_size, unique],
        );
        u16s(&mut row, &[0xAE49, 0x03DD]);
        u32s(
            &mut row,
            &[
                f.artwork_id,
                key_id,
                0,
                0,
                0,
                f.bitrate,
                f.track_number,
                f.tempo,
                genre_id,
                album_id,
                artist_id,
                track_id,
            ],
        );
        u16s(&mut row, &[0, 0, f.year, 16, f.duration, 0x0029]);
        row.extend_from_slice(&[0, f.rating]);
        u16s(&mut row, &[file_type, 0x0003]);
        debug_assert_eq!(row.len(), 0x5E);
        let mut offsets = Vec::with_capacity(21);
        let mut blob = Vec::new();
        let mut pos = 0x88;
        for enc in &encoded {
            if !strings::is_short(enc) && pos % 4 != 0 {
                let pad = 4 - pos % 4;
                blob.resize(blob.len() + pad, 0);
                pos += pad;
            }
            offsets.push(pos as u16);
            blob.extend_from_slice(enc);
            pos += enc.len();
        }
        u16s(&mut row, &offsets);
        row.extend_from_slice(&blob);
        let at = self.append_row(table::TRACKS, &row, alloc, Some(2))?;
        self.track_ids.push(track_id);
        self.uniques.push(unique);
        self.track_rows.insert(track_id, at);
        Ok(track_id)
    }

    /// Adds the artwork row `id`, naming the picture at `path` on the key.
    pub fn add_artwork(&mut self, id: u32, path: &str) -> Result<()> {
        let (row, alloc, shift) = Self::named_row(id, path)?;
        self.append_row(table::ARTWORK, &row, alloc, shift)?;
        Ok(())
    }

    /// Sets the u16 file type of track `id`'s row.
    pub fn set_file_type(&mut self, id: u32, code: u16) -> Result<()> {
        let at = *self
            .track_rows
            .get(&id)
            .ok_or_else(|| format_error(format!("no row for track {id}")))?;
        put_u16(&mut self.buf, at + 0x5A, code);
        Ok(())
    }

    /// Adds a playlist or folder under `parent`; returns its id.
    pub fn create_playlist(&mut self, name: &str, parent: u32, is_folder: bool) -> Result<u32> {
        let id = self.nodes.iter().map(|n| n.0).max().unwrap_or(0) + 1;
        let sort = self
            .nodes
            .iter()
            .filter(|n| n.1 == parent)
            .map(|n| i64::from(n.2))
            .max()
            .unwrap_or(-1)
            + 1;
        let sort = u32::try_from(sort).unwrap_or(0);
        let s = strings::encode(name)?;
        let mut row = Vec::with_capacity(20 + s.len());
        for v in [parent, 0, sort, id, u32::from(is_folder)] {
            row.extend_from_slice(&v.to_le_bytes());
        }
        row.extend_from_slice(&s);
        self.append_row(table::PLAYLIST_TREE, &row, align4(20 + s.len()), None)?;
        self.nodes.push((id, parent, sort, is_folder));
        if !is_folder {
            self.next_entry.insert(id, 1);
        }
        Ok(id)
    }

    /// Appends `track` to playlist `playlist`.
    pub fn add_to_playlist(&mut self, playlist: u32, track: u32) -> Result<()> {
        if !self.nodes.iter().any(|n| n.0 == playlist && !n.3) {
            return Err(format_error(format!("no playlist with id {playlist}")));
        }
        let index = *self.next_entry.entry(playlist).or_insert(1);
        let mut row = Vec::with_capacity(12);
        for v in [index, track, playlist] {
            row.extend_from_slice(&v.to_le_bytes());
        }
        self.append_row(table::PLAYLIST_ENTRIES, &row, 12, None)?;
        self.next_entry.insert(playlist, index + 1);
        Ok(())
    }
}

fn library_file_type(file_path: &str) -> u16 {
    let ext = file_path
        .rsplit_once('.')
        .map_or_else(String::new, |(_, e)| format!(".{}", e.to_lowercase()));
    LIBRARY_FILE_TYPES
        .iter()
        .find(|(e, _)| *e == ext)
        .map_or(0x01, |(_, c)| *c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pdb::{pages, seed};

    fn track(path: &str, artist: &str) -> TrackFields {
        TrackFields {
            title: "T".into(),
            file_path: path.into(),
            filename: path.rsplit('/').next().unwrap_or_default().into(),
            artist: Some(artist.into()),
            album: Some("Album".into()),
            key: Some("8A".into()),
            date_added: "2026-12-03".into(),
            tempo: 12_800,
            ..TrackFields::default()
        }
    }

    #[test]
    fn artwork_rows_and_the_tracks_pointing_at_them_read_back() {
        let mut ed = Editor::new(seed::build()).expect("seed");
        for id in [3, 900] {
            ed.add_artwork(id, &format!("/PIONEER/Artwork/00001/a{id}.jpg"))
                .expect("artwork");
        }
        ed.add_track(&TrackFields {
            artwork_id: 900,
            ..track("/Contents/a.mp3", "A")
        })
        .expect("a");
        ed.add_track(&track("/Contents/b.mp3", "A")).expect("b");
        let bytes = pages::fix_row_counts(&ed.into_bytes());
        let db = Database::parse(&bytes).expect("parses");
        let rows: Vec<_> = db.artwork.iter().map(|a| (a.id, a.name.as_str())).collect();
        assert_eq!(
            rows,
            [
                (3, "/PIONEER/Artwork/00001/a3.jpg"),
                (900, "/PIONEER/Artwork/00001/a900.jpg")
            ]
        );
        assert_eq!((db.tracks[0].artwork_id, db.tracks[1].artwork_id), (900, 0));
        // Where the format keeps it: 0x1C into the track row, before the key.
        let row = Database::row_locations(&bytes, table::TRACKS).expect("rows")[0];
        assert_eq!(u32_at(&bytes, row + 0x1C), 900);
    }

    #[test]
    fn rows_written_read_back() {
        let mut ed = Editor::new(seed::build()).expect("seed");
        let a = ed
            .add_track(&track("/Contents/a.mp3", "NØRBAK"))
            .expect("a");
        let b = ed
            .add_track(&track("/Contents/b.flac", "NØRBAK"))
            .expect("b");
        ed.set_file_type(b, 5).expect("type");
        let folder = ed.create_playlist("Gigs", 0, true).expect("folder");
        let list = ed.create_playlist("Set", folder, false).expect("list");
        ed.add_to_playlist(list, b).expect("entry");
        ed.add_to_playlist(list, a).expect("entry");
        assert!(ed.add_to_playlist(folder, a).is_err());
        let bytes = pages::fix_row_counts(&ed.into_bytes());
        let db = Database::parse(&bytes).expect("parses");
        assert_eq!(db.tracks.len(), 2);
        assert_eq!(db.tracks[1].file_path(), "/Contents/b.flac");
        assert_eq!(db.artists.len(), 1);
        assert_eq!(db.artists[0].name, "NØRBAK");
        assert_eq!(db.albums[0].artist_id, 1);
        assert_eq!(db.keys[0].name, "8A");
        assert_eq!(db.tree.len(), 2);
        assert_eq!(
            db.entries.iter().map(|e| e.track_id).collect::<Vec<_>>(),
            [b, a]
        );
        assert_eq!(u32_at(&bytes, 0x14), 3, "one above the pages");
    }

    #[test]
    fn every_page_is_older_than_the_file_so_no_row_counts_as_unfinished() {
        let mut ed = Editor::new(seed::build()).expect("seed");
        let list = ed.create_playlist("Set", 0, false).expect("list");
        for i in 0..40 {
            let id = ed
                .add_track(&track(&format!("/Contents/A/B/{i}.mp3"), "A"))
                .expect("track");
            ed.add_to_playlist(list, id).expect("entry");
        }
        let bytes = pages::fix_row_counts(&ed.into_bytes());
        let file = u32_at(&bytes, 0x14);
        for (n, page) in bytes.chunks(pages::PAGE_SIZE).enumerate().skip(1) {
            assert!(u32_at(page, 0x10) < file, "page {n}");
        }
    }

    #[test]
    fn many_rows_spill_onto_new_pages() {
        let mut ed = Editor::new(seed::build()).expect("seed");
        for i in 0..200 {
            ed.add_track(&track(&format!("/Contents/t{i}.mp3"), &format!("A{i}")))
                .expect("track");
        }
        let bytes = ed.into_bytes();
        let db = Database::parse(&bytes).expect("parses");
        assert_eq!(db.tracks.len(), 200);
        assert_eq!(db.artists.len(), 200);
        assert!(bytes.len() > 41 * 4096);
    }
}

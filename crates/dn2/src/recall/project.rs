// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! A box's whole project as its own recall carries it, checked.
//!
//! Two LZ4 frames inside each other: the OUTER one is only transport, the
//! INNER layer is what is stored: the image's frame, then any skippable
//! frames (`TRAILER_MAGIC`...) the firmware added behind it. The inner layer
//! is kept byte for byte, unknown trailers included. The box's own load
//! checks almost nothing, so everything is checked here, before a byte
//! goes out.

use std::io::{Read, Write};

/// The unpacked image of a Digitone II (OS 1.12): exactly this. The box
/// unpacks into a block of this size without checking.
pub const IMAGE_LEN: usize = 12_890_116;
/// Digitone II image bytes +4..+8. Other versions have another layout:
/// refused.
pub const STORAGE_VERSION: u32 = 5;
/// A Digitone II image's first and last four bytes.
pub const IMAGE_MAGIC: [u8; 4] = [0xbe, 0xef, 0xba, 0xce];
pub const IMAGE_END: [u8; 4] = [0xba, 0xce, 0xf0, 0x0c];
/// The mark of a firmware that adds trailers, in free bytes of the
/// project's settings.
const MARK_AT: usize = 12_836_864 + 558;
const MARK_NOT_MADE: u8 = 2;
const NAME: std::ops::Range<usize> = 8..24;
/// Song records: a row count above 99 makes the box write past its songs
/// at load and halt.
const SONG_BASE: usize = 0x00c3_ee04;
const SONG_LEN: usize = 3072;
const SONG_ROWS: usize = 0x147;
const SONGS: usize = 17;
const MAX_ROWS: u16 = 99;
/// The bytes every image starts with that say what it is: they must be the
/// box's own for an image of a box whose layout Fades does not know.
const HEAD: usize = 8;

const LZ4_MAGIC: u32 = 0x184d_2204;
/// LZ4's skippable frames: `0x184D2A50..=0x184D2A5F`, then a u32 LE size.
pub const SKIPPABLE: u32 = 0x184d_2a50;
/// The one the Wishes firmware writes.
pub const TRAILER_MAGIC: u32 = 0x184d_2a57;
/// The inner layer may hold at most this (an image that does not pack, and
/// a trailer).
pub const MAX_INNER: usize = 16 * 1024 * 1024;
/// The most a recall may carry, packed once and packed twice. Above about
/// 2.1 MB a Digitone II runs out of memory without checking and goes on at
/// address 0. Never to be raised; kept for every box.
pub const MAX_WIRE: usize = 2_000_000;

/// What the box's project is laid out as, by its USB product id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// A Digitone II: every check is known.
    DigitoneII,
    /// Another box: only the frames and the image's head are checked, and
    /// an image goes back only over one of the same length and head.
    Unknown,
}

impl Layout {
    pub fn of(usb_pid: u16) -> Self {
        if usb_pid == crate::usb::devices::DIGITONE_II.pid {
            Self::DigitoneII
        } else {
            Self::Unknown
        }
    }
}

/// Why a project cannot be taken back, in words.
pub fn too_full(bytes: usize) -> String {
    format!(
        "the project is too full to be sent back: {} KB packed, the box takes at most {} KB",
        bytes.div_ceil(1000),
        MAX_WIRE / 1000
    )
}

fn bad(why: impl Into<String>) -> String {
    format!("project image: {}", why.into())
}

fn u32_le(b: &[u8], at: usize) -> Result<u32, String> {
    b.get(at..at + 4)
        .map(|x| u32::from_le_bytes([x[0], x[1], x[2], x[3]]))
        .ok_or_else(|| bad("cut short"))
}

/// Length of the LZ4 frame at the start of `b`, by walking its blocks
/// (nothing is unpacked).
fn lz4_frame_len(b: &[u8]) -> Result<usize, String> {
    if u32_le(b, 0)? != LZ4_MAGIC {
        return Err(bad("no LZ4 frame"));
    }
    let flags = *b.get(4).ok_or_else(|| bad("cut short"))?;
    let block_sum = flags & 0x10 != 0;
    let content_size = flags & 8 != 0;
    let content_sum = flags & 4 != 0;
    let dict = flags & 1 != 0;
    let mut at = 7 + if content_size { 8 } else { 0 } + if dict { 4 } else { 0 };
    loop {
        let size = (u32_le(b, at)? & 0x7fff_ffff) as usize;
        at += 4;
        if size == 0 {
            break;
        }
        at = at
            .checked_add(size + if block_sum { 4 } else { 0 })
            .ok_or_else(|| bad("the LZ4 frame is cut short"))?;
    }
    at += if content_sum { 4 } else { 0 };
    if at > b.len() {
        return Err(bad("the LZ4 frame is cut short"));
    }
    Ok(at)
}

/// Unpack one whole LZ4 frame into at most `max` bytes.
fn unpack(frame: &[u8], max: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    lz4_flex::frame::FrameDecoder::new(frame)
        .take(max as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| bad(format!("LZ4: {e}")))?;
    if out.len() > max {
        return Err(bad(format!("unpacks to more than {max} bytes")));
    }
    Ok(out)
}

/// The outer layer as the boxes write it: linked 64 KiB blocks, no sizes,
/// no checksums.
fn pack(data: &[u8]) -> Result<Vec<u8>, String> {
    use lz4_flex::frame::{BlockMode, BlockSize, FrameEncoder, FrameInfo};
    let info = FrameInfo::new()
        .block_size(BlockSize::Max64KB)
        .block_mode(BlockMode::Linked);
    let mut enc = FrameEncoder::with_frame_info(info, Vec::new());
    enc.write_all(data).map_err(|e| bad(format!("LZ4: {e}")))?;
    enc.finish().map_err(|e| bad(format!("LZ4: {e}")))
}

fn check_digitone_ii(image: &[u8]) -> Result<(), String> {
    if image.len() != IMAGE_LEN {
        return Err(bad(format!("{} bytes, not {IMAGE_LEN}", image.len())));
    }
    if image[..4] != IMAGE_MAGIC || image[IMAGE_LEN - 4..] != IMAGE_END {
        return Err(bad("wrong start or end mark"));
    }
    let version = u32::from_be_bytes([image[4], image[5], image[6], image[7]]);
    if version != STORAGE_VERSION {
        return Err(bad(format!(
            "storage version {version}, Fades knows {STORAGE_VERSION}"
        )));
    }
    for song in 0..SONGS {
        let at = SONG_BASE + song * SONG_LEN + SONG_ROWS;
        let rows = u16::from_be_bytes([image[at], image[at + 1]]);
        if rows > MAX_ROWS {
            return Err(bad(format!(
                "song record {song} has {rows} rows (at most {MAX_ROWS}): the box would halt"
            )));
        }
    }
    Ok(())
}

fn check_image(image: &[u8], layout: Layout) -> Result<(), String> {
    match layout {
        Layout::DigitoneII => check_digitone_ii(image),
        Layout::Unknown if image.len() < HEAD => Err(bad("too short")),
        Layout::Unknown => Ok(()),
    }
}

/// What goes behind the image when a project is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trailers {
    /// Every box that does not say it takes them back: they refuse the
    /// whole project otherwise.
    Cut,
    Keep,
}

/// A checked project: the inner layer exactly as the box sent it.
#[derive(Clone, PartialEq, Eq)]
pub struct Project {
    inner: Vec<u8>,
    image_frame: usize,
    image: Vec<u8>,
    layout: Layout,
}

impl std::fmt::Debug for Project {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Project")
            .field("inner", &self.inner.len())
            .field("image", &self.image.len())
            .field("layout", &self.layout)
            .finish_non_exhaustive()
    }
}

impl Project {
    /// From a copy's joined data (both layers).
    pub fn from_wire(wire: &[u8], layout: Layout) -> Result<Self, String> {
        // the box pads nothing, so a frame that ends early is damage
        if lz4_frame_len(wire)? != wire.len() {
            return Err(bad("bytes after the outer LZ4 frame"));
        }
        Self::from_inner(unpack(wire, MAX_INNER)?, layout)
    }

    /// From the stored inner layer.
    pub fn from_inner(inner: Vec<u8>, layout: Layout) -> Result<Self, String> {
        if inner.len() > MAX_INNER {
            return Err(bad("too long"));
        }
        let image_frame = lz4_frame_len(&inner)?;
        let most = match layout {
            Layout::DigitoneII => IMAGE_LEN,
            Layout::Unknown => MAX_INNER,
        };
        let image = unpack(&inner[..image_frame], most)?;
        check_image(&image, layout)?;
        let p = Self {
            inner,
            image_frame,
            image,
            layout,
        };
        p.walk_trailers()?;
        Ok(p)
    }

    /// From an unpacked image, for fakes and tests: what is sent to a box
    /// always comes from a box.
    pub fn from_image(image: &[u8], layout: Layout) -> Result<Self, String> {
        Self::from_inner(pack(image)?, layout)
    }

    /// `(magic, content)` of every skippable frame behind the image.
    /// Anything else there is an error.
    fn walk_trailers(&self) -> Result<Vec<(u32, &[u8])>, String> {
        let mut out = Vec::new();
        let mut at = self.image_frame;
        while at < self.inner.len() {
            let magic = u32_le(&self.inner, at)?;
            if magic & !0xf != SKIPPABLE {
                return Err(bad(format!("unknown data behind the image ({magic:08x})")));
            }
            let len = u32_le(&self.inner, at + 4)? as usize;
            let data = at
                .checked_add(8 + len)
                .and_then(|end| self.inner.get(at + 8..end))
                .ok_or_else(|| bad("a trailer is cut short"))?;
            out.push((magic, data));
            at += 8 + len;
        }
        Ok(out)
    }

    pub fn trailers(&self) -> Vec<(u32, &[u8])> {
        // checked in from_inner
        self.walk_trailers().unwrap_or_default()
    }

    pub fn has_trailers(&self) -> bool {
        self.image_frame < self.inner.len()
    }

    /// The same project without the skippable frames of `magic` (one a
    /// program added to a stored copy, not the box's own); every other
    /// frame stays as it was, in order.
    #[must_use]
    pub fn without(&self, magic: u32) -> Self {
        let mut inner = self.inner[..self.image_frame].to_vec();
        for (m, data) in self.trailers().into_iter().filter(|t| t.0 != magic) {
            inner.extend_from_slice(&m.to_le_bytes());
            // read with a u32 length in from_inner
            inner.extend_from_slice(&u32::try_from(data.len()).unwrap_or(u32::MAX).to_le_bytes());
            inner.extend_from_slice(data);
        }
        Self {
            inner,
            image_frame: self.image_frame,
            image: self.image.clone(),
            layout: self.layout,
        }
    }

    /// What is stored: the inner layer, byte for byte.
    pub fn inner(&self) -> &[u8] {
        &self.inner
    }

    pub fn image(&self) -> &[u8] {
        &self.image
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    /// The project's name on a Digitone II; empty for another box.
    pub fn name(&self) -> String {
        if self.layout != Layout::DigitoneII {
            return String::new();
        }
        let n = &self.image[NAME];
        let end = n.iter().position(|c| *c == 0).unwrap_or(n.len());
        String::from_utf8_lossy(&n[..end]).trim_end().to_string()
    }

    /// The data of a load (both layers), refused above `MAX_WIRE`.
    pub fn to_wire(&self, trailers: Trailers) -> Result<Vec<u8>, String> {
        let inner = match trailers {
            Trailers::Keep => &self.inner[..],
            Trailers::Cut => &self.inner[..self.image_frame],
        };
        let wire = pack(inner)?;
        let most = wire.len().max(inner.len());
        if most > MAX_WIRE {
            return Err(too_full(most));
        }
        Ok(wire)
    }

    /// Why this copy could never be loaded again, or `None`. Asked before
    /// it is saved.
    pub fn no_way_back(&self) -> Option<String> {
        self.to_wire(Trailers::Keep).err()
    }

    /// The firmware says in its image that it could not add its own data
    /// (inserts, tuning, records): not a whole copy.
    pub fn incomplete(&self) -> bool {
        if self.layout != Layout::DigitoneII {
            return false;
        }
        let m = &self.image[MARK_AT..MARK_AT + 16];
        m[..4] == *b"MTRL" && m[5] & MARK_NOT_MADE != 0
    }

    /// Whether this project may replace `current` (what the box holds
    /// now): the same layout, image length and head. For a box whose layout
    /// Fades does not know, the one check of what the box takes.
    pub fn fits_over(&self, current: &Self) -> Result<(), String> {
        if self.layout != current.layout
            || self.image.len() != current.image.len()
            || self.image[..HEAD] != current.image[..HEAD]
        {
            return Err("the snapshot is not in the format of the box's own project".to_string());
        }
        Ok(())
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A synthetic Digitone II image: marks, version, empty songs, some
    /// bytes that change.
    pub(crate) fn image() -> Vec<u8> {
        let mut i = vec![0u8; IMAGE_LEN];
        i[..4].copy_from_slice(&IMAGE_MAGIC);
        i[4..8].copy_from_slice(&STORAGE_VERSION.to_be_bytes());
        i[8..19].copy_from_slice(b"NEW PROJECT");
        i[IMAGE_LEN - 4..].copy_from_slice(&IMAGE_END);
        // bytes that do not pack: the copy takes many pieces
        let mut x = 7u32;
        for b in &mut i[1000..61_000] {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            *b = (x >> 24) as u8;
        }
        i
    }

    pub(crate) fn project() -> Project {
        Project::from_image(&image(), Layout::DigitoneII).unwrap()
    }

    /// The project as a box sends it (both layers).
    pub(crate) fn wire() -> Vec<u8> {
        project().to_wire(Trailers::Cut).unwrap()
    }

    pub(crate) fn skippable(magic: u32, data: &[u8]) -> Vec<u8> {
        [
            &magic.to_le_bytes()[..],
            &(data.len() as u32).to_le_bytes(),
            data,
        ]
        .concat()
    }

    fn with_image(change: impl Fn(&mut Vec<u8>)) -> Result<Project, String> {
        let mut i = image();
        change(&mut i);
        Project::from_inner(pack(&i)?, Layout::DigitoneII)
    }

    #[test]
    fn a_copy_comes_through_both_layers_whole() {
        let p = Project::from_wire(&wire(), Layout::DigitoneII).unwrap();
        assert_eq!(p.name(), "NEW PROJECT");
        assert_eq!(p.image(), &image()[..]);
        assert!(p.trailers().is_empty() && !p.has_trailers());
        assert_eq!(p, project());
    }

    #[test]
    fn a_frame_another_program_added_is_taken_off_and_the_rest_kept() {
        const WORD: u32 = 0x184d_2a5d;
        let plain = project();
        let box_trailer = skippable(TRAILER_MAGIC, b"MTRL data");
        let box_own = [plain.inner(), &box_trailer].concat();
        let with_word = [&box_own[..], &skippable(WORD, b"word")].concat();
        let p = Project::from_inner(with_word, Layout::DigitoneII).unwrap();
        let back = p.without(WORD);
        assert_eq!(back.inner(), &box_own[..], "the box's own bytes");
        assert_eq!(
            back,
            Project::from_inner(box_own, Layout::DigitoneII).unwrap()
        );
        assert_eq!(plain.without(WORD), plain, "nothing to take off");
    }

    #[test]
    fn the_outer_layer_has_linked_64k_blocks_without_sums() {
        let w = wire();
        assert_eq!(w[..4], LZ4_MAGIC.to_le_bytes());
        assert_eq!(w[4..6], [0x40, 0x40], "version 1, linked; 64 KiB blocks");
    }

    #[test]
    fn trailers_survive_storing_and_are_cut_for_a_box_that_does_not_take_them() {
        let plain = project();
        let inner = [
            plain.inner(),
            &skippable(TRAILER_MAGIC, b"MTRL unknown"),
            &skippable(SKIPPABLE, b""),
        ]
        .concat();
        let p = Project::from_inner(inner.clone(), Layout::DigitoneII).unwrap();
        assert_eq!(p.inner(), &inner[..]);
        assert!(p.has_trailers());
        assert_eq!(
            p.trailers(),
            vec![(TRAILER_MAGIC, &b"MTRL unknown"[..]), (SKIPPABLE, &b""[..])]
        );
        let back = |t| {
            Project::from_wire(&p.to_wire(t).unwrap(), Layout::DigitoneII)
                .unwrap()
                .inner()
                .to_vec()
        };
        assert_eq!(back(Trailers::Keep), inner);
        assert_eq!(back(Trailers::Cut), plain.inner());
    }

    #[test]
    fn damage_is_refused() {
        let w = wire();
        for cut in [0, 3, 100, w.len() / 2, w.len() - 4, w.len() - 1] {
            assert!(
                Project::from_wire(&w[..cut], Layout::DigitoneII).is_err(),
                "cut at {cut}"
            );
        }
        assert!(Project::from_wire(&[&w[..], &[0]].concat(), Layout::DigitoneII).is_err());
        let inner = project().inner;
        let from = |b: Vec<u8>| Project::from_inner(b, Layout::DigitoneII);
        assert!(from(inner[..inner.len() - 1].to_vec()).is_err());
        assert!(from([&inner[..], b"junk behind it"].concat()).is_err());
        let cut_trailer = skippable(TRAILER_MAGIC, b"MTRL");
        assert!(from([&inner[..], &cut_trailer[..10]].concat()).is_err());
        let huge = [&TRAILER_MAGIC.to_le_bytes()[..], &u32::MAX.to_le_bytes()].concat();
        assert!(from([&inner[..], &huge].concat()).is_err());
    }

    #[test]
    fn images_that_would_harm_the_box_are_refused() {
        assert!(with_image(|_| {}).is_ok());
        assert!(with_image(|i| i.push(0)).is_err(), "one byte too long");
        assert!(with_image(|i| i.truncate(IMAGE_LEN - 1)).is_err());
        assert!(with_image(|i| i[0] = 0).is_err());
        assert!(with_image(|i| i[IMAGE_LEN - 1] = 0).is_err());
        assert!(with_image(|i| i[7] = 4).is_err(), "another storage version");
        let rows = |song: usize, n: u16| {
            move |i: &mut Vec<u8>| {
                let at = SONG_BASE + song * SONG_LEN + SONG_ROWS;
                i[at..at + 2].copy_from_slice(&n.to_be_bytes());
            }
        };
        assert!(with_image(rows(0, 99)).is_ok());
        assert!(with_image(rows(0, 100)).is_err());
        assert!(with_image(rows(16, 21_503)).is_err());
    }

    #[test]
    fn a_copy_that_the_firmware_could_not_complete_is_known() {
        let mark = |flags: u8| {
            with_image(|i| {
                i[MARK_AT..MARK_AT + 6].copy_from_slice(&[b'M', b'T', b'R', b'L', 1, flags]);
            })
            .unwrap()
        };
        assert!(mark(MARK_NOT_MADE).incomplete());
        assert!(!mark(1).incomplete() && !mark(0).incomplete() && !project().incomplete());
    }

    #[test]
    fn a_project_too_big_for_the_box_is_not_sent() {
        let mut x = 1u32;
        let noise: Vec<u8> = (0..MAX_WIRE)
            .map(|_| {
                x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (x >> 24) as u8
            })
            .collect();
        let inner = [project().inner(), &skippable(TRAILER_MAGIC, &noise)].concat();
        let p = Project::from_inner(inner, Layout::DigitoneII).unwrap();
        assert!(p.to_wire(Trailers::Keep).is_err());
        assert!(p.to_wire(Trailers::Cut).is_ok());
        assert!(
            p.no_way_back()
                .unwrap()
                .ends_with(" KB packed, the box takes at most 2000 KB")
        );
        assert_eq!(project().no_way_back(), None);
    }

    #[test]
    fn another_box_s_image_goes_back_only_over_one_like_it() {
        let other = |len: usize, head: u8| {
            let mut i = vec![head; len];
            i[100..].fill(3);
            Project::from_image(&i, Layout::Unknown).unwrap()
        };
        let current = other(50_000, 9);
        assert!(other(50_000, 9).fits_over(&current).is_ok());
        assert!(other(50_001, 9).fits_over(&current).is_err(), "length");
        assert!(other(50_000, 8).fits_over(&current).is_err(), "head");
        assert!(project().fits_over(&current).is_err(), "layout");
        assert!(Project::from_image(&[1, 2, 3], Layout::Unknown).is_err());
        assert_eq!(other(50_000, 9).name(), "");
        assert_eq!(Layout::of(0x0b34), Layout::DigitoneII);
        assert_eq!(Layout::of(0x0b4a), Layout::Unknown);
    }
}

//! The analysis files rekordbox keeps per track: `ANLZ0000.DAT` (path, VBR
//! table, beat grid, waveform overview, hot cues A–C), `.EXT` (scrolling and colour
//! waveforms, all cues with colours) and `.2EX` (the byte-per-channel colour waveforms).
//!
//! A file is a `PMAI` header and a flat run of tags, every integer big-endian; each tag
//! declares its own header length and the payload follows it.

use std::path::Path;

use crate::waveform::Waveform;
use crate::{Result, format_error};

pub const FILE_MAGIC: &[u8; 4] = b"PMAI";
pub const FILE_HEADER_LEN: usize = 28;

/// Rekordbox's stock hot cue colours for A–H.
pub const HOTCUE_COLOURS: [(u8, u8, u8); 8] = [
    (0xFF, 0x00, 0x17),
    (0x00, 0xC4, 0xFF),
    (0x33, 0xFF, 0x00),
    (0x4D, 0x00, 0xFF),
    (0x00, 0xFF, 0x30),
    (0xFF, 0x5E, 0x00),
    (0x00, 0x00, 0xFF),
    (0xFF, 0xE8, 0x00),
];

/// Only hot cues A–C go in the `.DAT`; D–H live in the `.EXT`.
pub const DAT_MAX_HOTCUE: u32 = 3;
pub const COLOUR_PREVIEW_COLUMNS: usize = 1200;
/// Widens a 3-bit channel to a byte: full scale 7 × 36 = 252.
pub const CHANNEL_SCALE: u32 = 36;
/// `PWVC`'s three values (medians of reference files; meaning unknown).
pub const WAVE_COLOUR_VALUES: [u16; 3] = [104, 231, 118];
pub const PVBR_PAYLOAD_LEN: usize = 1604;
/// A grid longer than this is a tempo or a duration that cannot be right.
const MAX_BEATS: usize = 100_000;

/// One tag, kept whole (fourcc, lengths, fields and payload).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tag {
    pub fourcc: [u8; 4],
    pub len_header: usize,
    pub body: Vec<u8>,
}

impl Tag {
    pub fn payload(&self) -> &[u8] {
        &self.body[self.len_header.min(self.body.len())..]
    }
}

/// A parsed analysis file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Anlz {
    pub header: Vec<u8>,
    pub tags: Vec<Tag>,
}

impl Anlz {
    pub fn get(&self, fourcc: &[u8; 4]) -> Option<&Tag> {
        self.tags.iter().find(|t| &t.fourcc == fourcc)
    }
}

/// One cue. `hot_cue` is 0 for a memory cue, 1–8 for hot cues A–H.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Cue {
    pub time_ms: i64,
    pub hot_cue: u32,
    pub loop_end_ms: Option<i64>,
    pub rgb: Option<(u8, u8, u8)>,
    /// The cue's name, shown by players that read the extended list; empty for none.
    pub comment: String,
    /// The library's type ([`crate::cue_types`]), for the collection files: the analysis
    /// files hold cues and loops only.
    pub kind: i32,
}

impl Cue {
    pub fn is_loop(&self) -> bool {
        self.loop_end_ms.is_some_and(|end| end > self.time_ms)
    }
}

/// A beat: (beat in the bar 1–4, BPM, milliseconds).
pub type Beat = (i64, f64, i64);

/// Parses an analysis file.
pub fn parse(raw: &[u8]) -> Result<Anlz> {
    if raw.len() < FILE_HEADER_LEN || &raw[..4] != FILE_MAGIC {
        return Err(format_error("not an ANLZ file (bad PMAI magic)"));
    }
    let len_header = be32(raw, 4) as usize;
    let len_file = be32(raw, 8) as usize;
    if len_file != raw.len() || len_header > raw.len() {
        return Err(format_error(format!(
            "declared length {len_file} != actual {}",
            raw.len()
        )));
    }
    let mut out = Anlz {
        header: raw[..len_header].to_vec(),
        tags: Vec::new(),
    };
    let mut off = len_header;
    while off + 12 <= raw.len() {
        let tag_header = be32(raw, off + 4) as usize;
        let tag_len = be32(raw, off + 8) as usize;
        if tag_len < 12 || off + tag_len > raw.len() {
            return Err(format_error(format!(
                "tag at {off} has bad length {tag_len}"
            )));
        }
        out.tags.push(Tag {
            fourcc: [raw[off], raw[off + 1], raw[off + 2], raw[off + 3]],
            len_header: tag_header,
            body: raw[off..off + tag_len].to_vec(),
        });
        off += tag_len;
    }
    if off != raw.len() {
        return Err(format_error(format!(
            "tags end at {off}, file is {}",
            raw.len()
        )));
    }
    Ok(out)
}

fn be32(b: &[u8], off: usize) -> u32 {
    u32::from_be_bytes([b[off], b[off + 1], b[off + 2], b[off + 3]])
}

/// Serialises, fixing up the file length.
pub fn build(anlz: &Anlz) -> Vec<u8> {
    let mut header = if anlz.header.is_empty() {
        default_header()
    } else {
        anlz.header.clone()
    };
    let body_len: usize = anlz.tags.iter().map(|t| t.body.len()).sum();
    let hl = header.len() as u32;
    header[4..8].copy_from_slice(&hl.to_be_bytes());
    header[8..12].copy_from_slice(&(hl + body_len as u32).to_be_bytes());
    let mut out = header;
    for t in &anlz.tags {
        out.extend_from_slice(&t.body);
    }
    out
}

/// The 28-byte header rekordbox 7.2.18 writes: the lengths, then 1, 0x10000, 0x10000, 0.
pub fn default_header() -> Vec<u8> {
    let mut h = vec![0u8; FILE_HEADER_LEN];
    h[..4].copy_from_slice(FILE_MAGIC);
    for (i, v) in [28u32, 28, 1, 0x0001_0000, 0x0001_0000, 0]
        .iter()
        .enumerate()
    {
        h[4 + 4 * i..8 + 4 * i].copy_from_slice(&v.to_be_bytes());
    }
    h
}

fn tag(fourcc: [u8; 4], fields: &[u8], payload: &[u8]) -> Tag {
    let len_header = 12 + fields.len();
    let len_tag = len_header + payload.len();
    let mut body = Vec::with_capacity(len_tag);
    body.extend_from_slice(&fourcc);
    body.extend_from_slice(&(len_header as u32).to_be_bytes());
    body.extend_from_slice(&(len_tag as u32).to_be_bytes());
    body.extend_from_slice(fields);
    body.extend_from_slice(payload);
    Tag {
        fourcc,
        len_header,
        body,
    }
}

fn be(vals: &[u32]) -> Vec<u8> {
    vals.iter().flat_map(|v| v.to_be_bytes()).collect()
}

fn fit_u32(v: i64, what: &str) -> Result<u32> {
    u32::try_from(v).map_err(|_| format_error(format!("{what} {v} does not fit in 4 bytes")))
}

/// `PPTH`: the path, NUL-terminated UTF-16BE.
pub fn path_tag(file_path: &str) -> Tag {
    let mut encoded: Vec<u8> = file_path
        .encode_utf16()
        .flat_map(u16::to_be_bytes)
        .collect();
    encoded.extend_from_slice(&[0, 0]);
    tag(*b"PPTH", &be(&[encoded.len() as u32]), &encoded)
}

/// `PQTZ`: the beat grid.
pub fn beat_grid_tag(beats: &[Beat]) -> Result<Tag> {
    let mut payload = Vec::with_capacity(beats.len() * 8);
    for &(number, bpm, ms) in beats {
        payload.extend_from_slice(&((number & 0xFFFF) as u16).to_be_bytes());
        let tempo = (bpm * 100.0).round_ties_even() as i64;
        payload.extend_from_slice(&((tempo & 0xFFFF) as u16).to_be_bytes());
        payload.extend_from_slice(&fit_u32(ms, "beat")?.to_be_bytes());
    }
    Ok(tag(
        *b"PQTZ",
        &be(&[0, 0x0008_0000, beats.len() as u32]),
        &payload,
    ))
}

/// A time as the tags store it: whole milliseconds, never before zero.
fn position(ms: i64) -> Result<u32> {
    fit_u32(ms.max(0), "position")
}

fn loop_end(cue: &Cue) -> Result<u32> {
    match cue.loop_end_ms {
        Some(end) if cue.is_loop() => position(end),
        _ => Ok(0xFFFF_FFFF),
    }
}

fn cue_entry(cue: &Cue) -> Result<Vec<u8>> {
    let kind: u8 = if cue.is_loop() { 2 } else { 1 };
    let start = position(cue.time_ms)?;
    let end = loop_end(cue)?;
    let mut body = Vec::with_capacity(44);
    body.extend_from_slice(&be(&[cue.hot_cue, 0, 0x0001_0000]));
    body.extend_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF, kind, 0x00, 0x03, 0xE8]);
    body.extend_from_slice(&be(&[start, end]));
    let frames = (u64::from(start) * 75 / 1000) as u32;
    body.extend_from_slice(&be(&[frames, 0, 0, 0]));
    let mut out = Vec::with_capacity(12 + body.len());
    out.extend_from_slice(b"PCPT");
    out.extend_from_slice(&be(&[28, 12 + body.len() as u32]));
    out.extend_from_slice(&body);
    Ok(out)
}

/// Highest hot cue first, as rekordbox writes them.
fn ordered(cues: &[Cue]) -> Vec<&Cue> {
    let mut v: Vec<&Cue> = cues.iter().collect();
    v.sort_by_key(|c| (std::cmp::Reverse(c.hot_cue), c.time_ms));
    v
}

/// `PCOB`: the original cue list, one for memory cues and one for hot cues.
pub fn cue_tag(cues: &[Cue], hot: bool) -> Result<Tag> {
    let mut entries = Vec::new();
    for c in ordered(cues) {
        entries.extend(cue_entry(c)?);
    }
    let mut fields = be(&[u32::from(hot)]);
    fields.extend_from_slice(&[0, 0]);
    fields.extend_from_slice(&(cues.len() as u16).to_be_bytes());
    fields.extend_from_slice(&be(&[0xFFFF_FFFF]));
    Ok(tag(*b"PCOB", &fields, &entries))
}

/// RGB for a cue: its own, else the stock colour of its slot.
pub fn cue_colour(cue: &Cue) -> (u8, u8, u8) {
    if let Some(rgb) = cue.rgb {
        return rgb;
    }
    match cue.hot_cue {
        h @ 1..=8 => HOTCUE_COLOURS[(h - 1) as usize],
        _ => (0, 0, 0),
    }
}

/// A comment as `PCP2` stores it: UTF-16BE ending in a NUL; nothing for no comment.
fn comment_bytes(comment: &str) -> Vec<u8> {
    if comment.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<u8> = comment.encode_utf16().flat_map(u16::to_be_bytes).collect();
    out.extend_from_slice(&[0, 0]);
    out
}

/// One `PCP2` entry: 88 bytes without a comment. A comment goes after its length at entry
/// offset 40 and pushes the colour bytes (code, red, green, blue) and the entry along.
fn cue2_entry(cue: &Cue) -> Result<Vec<u8>> {
    let comment = comment_bytes(&cue.comment);
    let len = 88 + comment.len();
    let mut body = vec![0u8; len - 12];
    body[0..4].copy_from_slice(&cue.hot_cue.to_be_bytes());
    body[4] = if cue.is_loop() { 2 } else { 1 };
    body[6..8].copy_from_slice(&1000u16.to_be_bytes());
    body[8..12].copy_from_slice(&position(cue.time_ms)?.to_be_bytes());
    body[12..16].copy_from_slice(&loop_end(cue)?.to_be_bytes());
    body[16..18].copy_from_slice(&1u16.to_be_bytes());
    let comment_len = u32::try_from(comment.len())
        .map_err(|_| format_error("a cue comment does not fit in 4 bytes"))?;
    body[28..32].copy_from_slice(&comment_len.to_be_bytes());
    body[32..32 + comment.len()].copy_from_slice(&comment);
    let (r, g, b) = cue_colour(cue);
    let at = 33 + comment.len();
    body[at] = r;
    body[at + 1] = g;
    body[at + 2] = b;
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(b"PCP2");
    out.extend_from_slice(&be(&[16, len as u32]));
    out.extend_from_slice(&body);
    Ok(out)
}

/// `PCO2`: the extended cue list (colours). `.EXT` only.
pub fn cue2_tag(cues: &[Cue], hot: bool) -> Result<Tag> {
    let mut entries = Vec::new();
    for c in ordered(cues) {
        entries.extend(cue2_entry(c)?);
    }
    let mut fields = be(&[u32::from(hot)]);
    fields.extend_from_slice(&(cues.len() as u16).to_be_bytes());
    fields.extend_from_slice(&[0, 0]);
    Ok(tag(*b"PCO2", &fields, &entries))
}

/// A monochrome column: height 0–31 low, whiteness 0–7 high.
fn mono_byte(h: i32) -> u8 {
    let white = (h.div_euclid(4)).clamp(0, 7) as u8;
    let height = h.clamp(0, 31) as u8;
    ((white & 7) << 5) | (height & 0x1F)
}

/// `PWAV`: the 400-column overview.
pub fn waveform_preview_tag(heights: &[i32]) -> Tag {
    let mut data: Vec<u8> = heights.iter().take(400).map(|&h| mono_byte(h)).collect();
    data.resize(400, 0);
    tag(*b"PWAV", &be(&[400, 0x0001_0000]), &data)
}

/// `PWV2`: the 100-column tiny preview, height 0–15 in the low nibble.
pub fn waveform_tiny_tag(heights: &[i32]) -> Tag {
    let packed: Vec<u8> = (0..100)
        .map(|i| {
            heights
                .get(i)
                .map_or(0, |&h| h.div_euclid(2).clamp(0, 15) as u8)
        })
        .collect();
    tag(*b"PWV2", &be(&[100, 0x0001_0000]), &packed)
}

/// `PWV3`: the scrolling monochrome waveform, 150 columns a second.
pub fn waveform_detail_tag(heights: &[i32]) -> Tag {
    let data: Vec<u8> = heights.iter().map(|&h| mono_byte(h)).collect();
    tag(*b"PWV3", &be(&[1, data.len() as u32, 0x0096_0000]), &data)
}

fn ch(v: i32) -> u32 {
    v.clamp(0, 7) as u32
}

/// `PWV5`: the scrolling colour waveform, a u16 `rrrgggbbbhhhhh00` per column.
pub fn waveform_colour_detail_tag(heights: &[i32], colours: &[(i32, i32, i32)]) -> Tag {
    let mut packed = Vec::with_capacity(2 * heights.len().min(colours.len()));
    for (&h, &(r, g, b)) in heights.iter().zip(colours) {
        let word = (ch(r) << 13) | (ch(g) << 10) | (ch(b) << 7) | ((h.clamp(0, 31) as u32) << 2);
        packed.extend_from_slice(&(word as u16).to_be_bytes());
    }
    tag(
        *b"PWV5",
        &be(&[2, (packed.len() / 2) as u32, 0x0096_0305]),
        &packed,
    )
}

/// The span of detail columns preview column `i` of 1200 covers.
fn span(i: usize, n: usize) -> (usize, usize) {
    let lo = i * n / COLOUR_PREVIEW_COLUMNS;
    let hi = (lo + 1).max((i + 1) * n / COLOUR_PREVIEW_COLUMNS);
    (lo, hi)
}

/// `PWV4`: the 1200-column colour overview, six bytes a column.
pub fn waveform_colour_preview_tag(heights: &[i32], colours: &[(i32, i32, i32)]) -> Tag {
    let n = heights.len().min(colours.len());
    let mut out = vec![0u8; COLOUR_PREVIEW_COLUMNS * 6];
    for i in 0..COLOUR_PREVIEW_COLUMNS {
        let (red, green, blue, height) = if n == 0 {
            (0.0, 0.0, 0.0, 0.0)
        } else {
            let (lo, hi) = span(i, n);
            let s = &colours[lo..hi];
            let w = s.len() as f64;
            let sum = |f: fn(&(i32, i32, i32)) -> i32| f64::from(s.iter().map(f).sum::<i32>());
            let hs = &heights[lo..hi];
            (
                sum(|c| c.0) / w,
                sum(|c| c.1) / w,
                sum(|c| c.2) / w,
                f64::from(hs.iter().sum::<i32>()) / hs.len() as f64,
            )
        };
        let r8 = ((red * 36.0) as i64).min(252) as u8;
        let g8 = ((green * 36.0) as i64).min(252) as u8;
        let b8 = ((blue * 36.0) as i64).min(252) as u8;
        let amp = ((height * 255.0 / 31.0) as i64).min(255) as u8;
        out[i * 6..i * 6 + 6].copy_from_slice(&[amp, 255 - amp, r8.max(g8).max(b8), r8, g8, b8]);
    }
    tag(*b"PWV4", &be(&[6, COLOUR_PREVIEW_COLUMNS as u32, 0]), &out)
}

/// `PWV7`: colour detail, a byte a channel, 150 columns a second.
pub fn colour_detail_rgb_tag(colours: &[(i32, i32, i32)]) -> Tag {
    let payload: Vec<u8> = colours
        .iter()
        .flat_map(|&(r, g, b)| [r, g, b])
        .map(|c| (ch(c) * CHANNEL_SCALE) as u8)
        .collect();
    tag(
        *b"PWV7",
        &be(&[3, colours.len() as u32, 0x0096_0000]),
        &payload,
    )
}

/// `PWV6`: the 1200-column colour overview, a byte a channel.
pub fn colour_preview_rgb_tag(heights: &[i32], colours: &[(i32, i32, i32)]) -> Tag {
    let n = if heights.is_empty() {
        colours.len()
    } else {
        heights.len().min(colours.len())
    };
    let mut out = vec![0u8; COLOUR_PREVIEW_COLUMNS * 3];
    if n > 0 {
        for i in 0..COLOUR_PREVIEW_COLUMNS {
            let (lo, hi) = span(i, n);
            let s = &colours[lo..hi];
            let w = s.len() as f64;
            for (k, get) in [
                (
                    0,
                    (|c: &(i32, i32, i32)| c.0) as fn(&(i32, i32, i32)) -> i32,
                ),
                (1, |c| c.1),
                (2, |c| c.2),
            ] {
                let sum: u32 = s.iter().map(|c| ch(get(c))).sum();
                let mean = f64::from(sum) / w;
                out[i * 3 + k] = ((mean * f64::from(CHANNEL_SCALE)) as i64).min(252) as u8;
            }
        }
    }
    tag(*b"PWV6", &be(&[3, COLOUR_PREVIEW_COLUMNS as u32]), &out)
}

/// `PWVC`: six bytes of unknown meaning, present in every `.2EX`.
pub fn wave_colour_tag() -> Tag {
    let payload: Vec<u8> = WAVE_COLOUR_VALUES
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .collect();
    tag(*b"PWVC", &[0, 0], &payload)
}

/// `PVBR`: the VBR seek table, written empty as rekordbox does when it has none.
pub fn vbr_tag() -> Tag {
    tag(*b"PVBR", &[0; 4], &[0; PVBR_PAYLOAD_LEN])
}

/// `ANLZ0000.2EX`, or `None` without a colour waveform.
pub fn make_2ex(file_path: &str, waveform: Option<&Waveform>) -> Option<Vec<u8>> {
    let w = waveform.filter(|w| !w.colour.is_empty())?;
    let anlz = Anlz {
        header: default_header(),
        tags: vec![
            path_tag(file_path),
            colour_detail_rgb_tag(&w.colour),
            colour_preview_rgb_tag(&w.detail, &w.colour),
            wave_colour_tag(),
        ],
    };
    Some(build(&anlz))
}

/// `ANLZ0000.DAT`.
pub fn make_dat(file_path: &str, beats: &[Beat], cues: &[Cue], heights: &[i32]) -> Result<Vec<u8>> {
    let mut tags = vec![path_tag(file_path), vbr_tag()];
    if !beats.is_empty() {
        tags.push(beat_grid_tag(beats)?);
    }
    if !heights.is_empty() {
        tags.push(waveform_preview_tag(heights));
        tags.push(waveform_tiny_tag(heights));
    }
    let hot: Vec<Cue> = cues
        .iter()
        .filter(|c| c.hot_cue > 0 && c.hot_cue <= DAT_MAX_HOTCUE)
        .cloned()
        .collect();
    let memory: Vec<Cue> = cues.iter().filter(|c| c.hot_cue == 0).cloned().collect();
    tags.push(cue_tag(&hot, true)?);
    tags.push(cue_tag(&memory, false)?);
    Ok(build(&Anlz {
        header: default_header(),
        tags,
    }))
}

/// `ANLZ0000.EXT`.
pub fn make_ext(file_path: &str, cues: &[Cue], waveform: Option<&Waveform>) -> Result<Vec<u8>> {
    let mut tags = vec![path_tag(file_path)];
    if let Some(w) = waveform.filter(|w| !w.detail.is_empty()) {
        tags.push(waveform_detail_tag(&w.detail));
    }
    let hot: Vec<Cue> = cues.iter().filter(|c| c.hot_cue != 0).cloned().collect();
    let memory: Vec<Cue> = cues.iter().filter(|c| c.hot_cue == 0).cloned().collect();
    let late: Vec<Cue> = hot
        .iter()
        .filter(|c| c.hot_cue > DAT_MAX_HOTCUE)
        .cloned()
        .collect();
    tags.push(cue_tag(&late, true)?);
    tags.push(cue_tag(&memory, false)?);
    tags.push(cue2_tag(&hot, true)?);
    tags.push(cue2_tag(&memory, false)?);
    if let Some(w) = waveform.filter(|w| !w.colour.is_empty()) {
        tags.push(waveform_colour_detail_tag(&w.detail, &w.colour));
        tags.push(waveform_colour_preview_tag(&w.detail, &w.colour));
    }
    Ok(build(&Anlz {
        header: default_header(),
        tags,
    }))
}

/// The first beat at or after zero, and how many beats from the anchor it is.
fn grid_start(anchor_ms: f64, period: f64) -> (f64, i64) {
    let (mut start, mut from_anchor) = (anchor_ms, 0i64);
    while start - period >= 0.0 {
        start -= period;
        from_anchor -= 1;
    }
    while start < 0.0 {
        start += period;
        from_anchor += 1;
    }
    (start, from_anchor)
}

/// A constant-tempo beat grid from one anchor (beat 1 of a bar) and a BPM.
pub fn beats_from_grid(bpm: f64, first_beat_ms: f64, duration_ms: f64) -> Vec<Beat> {
    // Python's `bpm <= 0` is false for NaN; a NaN tempo never gets here from a library row.
    if bpm.is_nan() || bpm <= 0.0 || duration_ms <= 0.0 {
        return Vec::new();
    }
    let period = 60_000.0 / bpm;
    let (mut t, mut from_anchor) = grid_start(first_beat_ms, period);
    let mut beats = Vec::new();
    while t < duration_ms && beats.len() < MAX_BEATS {
        beats.push((
            from_anchor.rem_euclid(4) + 1,
            bpm,
            t.round_ties_even() as i64,
        ));
        t += period;
        from_anchor += 1;
    }
    beats
}

/// A waveform read back from analysis files already on a key, so a track whose cues alone
/// changed is not decoded again.
pub fn waveform_from_files(dat_path: &Path) -> Option<Waveform> {
    let ext = dat_path.with_extension("EXT");
    let a = parse(&std::fs::read(dat_path).ok()?).ok()?;
    let e = if ext.is_file() {
        parse(&std::fs::read(&ext).ok()?).ok()?
    } else {
        Anlz::default()
    };
    let low5 = |t: Option<&Tag>| -> Vec<i32> {
        t.map_or_else(Vec::new, |t| {
            t.payload().iter().map(|b| i32::from(b & 0x1F)).collect()
        })
    };
    let preview = low5(a.get(b"PWAV"));
    let detail = low5(e.get(b"PWV3"));
    let colour: Vec<(i32, i32, i32)> = e.get(b"PWV5").map_or_else(Vec::new, |t| {
        t.payload()
            .as_chunks::<2>()
            .0
            .iter()
            .map(|w| {
                let w = i32::from(u16::from_be_bytes(*w));
                ((w >> 13) & 7, (w >> 10) & 7, (w >> 7) & 7)
            })
            .collect()
    });
    if preview.is_empty() && detail.is_empty() && colour.is_empty() {
        return None;
    }
    Some(Waveform {
        preview,
        detail,
        colour,
    })
}

#[cfg(test)]
#[path = "anlz_tests.rs"]
mod tests;

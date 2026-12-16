//! The bytes of a drive's analysis file: a magic, the schema version, then
//! a deflated body. The body holds the track index (each track's path,
//! size and modified time) and then parts, each with its name, its own
//! version and its length, so a reader takes the parts it knows and steps
//! over the others.

use std::io::{Read as _, Write as _};

use super::{Entry, Sound, TrackAnalysis};

const MAGIC: &[u8; 8] = b"FADESDA\n";
/// The layout of the file around the parts.
pub const SCHEMA: u16 = 1;
/// The most a body may inflate to (a damaged or hostile file stops here).
const MAX_BODY: u64 = 1 << 30;

/// The parts this version writes and reads, with their versions.
pub const TEMPO_KEY: (&str, u16) = ("tempo_key", 1);
pub const MEASURES: (&str, u16) = ("measures", 1);
pub const SOUNDS: (&str, u16) = ("sounds", 1);
pub const TAGS: (&str, u16) = ("tags", 1);

/// What a file gave: its tracks, and the parts left out because this
/// version does not know them (their names, with their version).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Decoded {
    pub entries: Vec<Entry>,
    pub skipped: Vec<String>,
}

#[derive(Default)]
struct Out(Vec<u8>);

impl Out {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn i64(&mut self, v: i64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn len(&mut self, n: usize) {
        self.u32(u32::try_from(n).unwrap_or(u32::MAX));
    }
    fn str(&mut self, s: &str) {
        self.len(s.len());
        self.0.extend_from_slice(s.as_bytes());
    }
}

struct In<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> In<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, at: 0 }
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let out = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(out)
    }
    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }
    fn u16(&mut self) -> Option<u16> {
        self.array().map(u16::from_le_bytes)
    }
    fn u32(&mut self) -> Option<u32> {
        self.array().map(u32::from_le_bytes)
    }
    fn u64(&mut self) -> Option<u64> {
        self.array().map(u64::from_le_bytes)
    }
    fn i64(&mut self) -> Option<i64> {
        self.array().map(i64::from_le_bytes)
    }
    fn f32(&mut self) -> Option<f32> {
        self.array().map(f32::from_le_bytes)
    }
    fn len(&mut self) -> Option<usize> {
        usize::try_from(self.u32()?).ok()
    }
    fn str(&mut self) -> Option<String> {
        let n = self.len()?;
        String::from_utf8(self.take(n)?.to_vec()).ok()
    }
}

fn number(v: Option<f64>) -> f32 {
    v.map_or(f32::NAN, |v| v as f32)
}

fn read_number(v: f32) -> Option<f64> {
    v.is_finite().then_some(f64::from(v))
}

fn tempo_key(entries: &[Entry]) -> Vec<u8> {
    let mut out = Out::default();
    for e in entries {
        out.f32(number(e.analysis.bpm));
        out.u8(e.analysis.key.filter(|k| *k < 24).unwrap_or(u8::MAX));
    }
    out.0
}

fn read_tempo_key(bytes: &[u8], entries: &mut [Entry]) -> Option<()> {
    let mut r = In::new(bytes);
    for e in entries.iter_mut() {
        e.analysis.bpm = read_number(r.f32()?).filter(|b| *b > 0.0);
        e.analysis.key = Some(r.u8()?).filter(|k| *k < 24);
    }
    Some(())
}

fn measures(entries: &[Entry]) -> Vec<u8> {
    let mut names: Vec<&str> = entries
        .iter()
        .flat_map(|e| e.analysis.measures.iter().map(|(n, _)| n.as_str()))
        .collect();
    names.sort_unstable();
    names.dedup();
    let mut out = Out::default();
    out.len(names.len());
    for n in &names {
        out.str(n);
    }
    for e in entries {
        for n in &names {
            let v = e.analysis.measures.iter().find(|(m, _)| m == n);
            out.f32(number(v.map(|(_, v)| *v)));
        }
    }
    out.0
}

fn read_measures(bytes: &[u8], entries: &mut [Entry]) -> Option<()> {
    let mut r = In::new(bytes);
    let count = r.len()?;
    let names: Vec<String> = (0..count).map(|_| r.str()).collect::<Option<_>>()?;
    for e in entries.iter_mut() {
        let mut values = Vec::new();
        for n in &names {
            if let Some(v) = read_number(r.f32()?) {
                values.push((n.clone(), v));
            }
        }
        e.analysis.measures = values;
    }
    Some(())
}

/// A vector as bytes: its largest magnitude over 127, then each number in
/// that step as a signed byte (a cosine moves by well under a percent).
fn quantised(vector: &[f32]) -> (f32, Vec<u8>) {
    let peak = vector.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    let scale = if peak > 0.0 { peak / 127.0 } else { 1.0 };
    let bytes = vector
        .iter()
        .map(|x| (x / scale).round().clamp(-127.0, 127.0) as i8 as u8)
        .collect();
    (scale, bytes)
}

fn sounds(entries: &[Entry]) -> Vec<u8> {
    let mut models: Vec<&str> = entries
        .iter()
        .filter_map(|e| e.analysis.sound.as_ref().map(|s| s.model.as_str()))
        .collect();
    models.sort_unstable();
    models.dedup();
    let mut out = Out::default();
    out.len(models.len());
    for m in &models {
        out.str(m);
    }
    for e in entries {
        let Some(sound) = &e.analysis.sound else {
            out.u16(u16::MAX);
            continue;
        };
        let at = models.iter().position(|m| *m == sound.model).unwrap_or(0);
        out.u16(u16::try_from(at).unwrap_or(u16::MAX));
        let (scale, bytes) = quantised(&sound.vector);
        out.len(bytes.len());
        out.f32(scale);
        out.0.extend_from_slice(&bytes);
    }
    out.0
}

fn read_sounds(bytes: &[u8], entries: &mut [Entry]) -> Option<()> {
    let mut r = In::new(bytes);
    let count = r.len()?;
    let models: Vec<String> = (0..count).map(|_| r.str()).collect::<Option<_>>()?;
    for e in entries.iter_mut() {
        let at = r.u16()?;
        if at == u16::MAX {
            e.analysis.sound = None;
            continue;
        }
        let dim = r.len()?;
        let scale = r.f32()?;
        let vector = r
            .take(dim)?
            .iter()
            .map(|b| f32::from(*b as i8) * scale)
            .collect();
        e.analysis.sound = Some(Sound {
            model: models.get(usize::from(at))?.clone(),
            vector,
        });
    }
    Some(())
}

fn tags(entries: &[Entry]) -> Vec<u8> {
    let mut out = Out::default();
    for e in entries {
        out.str(&e.analysis.genre);
        out.str(&e.analysis.label);
        out.len(e.analysis.styles.len());
        for (name, p) in &e.analysis.styles {
            out.str(name);
            out.f32(*p as f32);
        }
    }
    out.0
}

fn read_tags(bytes: &[u8], entries: &mut [Entry]) -> Option<()> {
    let mut r = In::new(bytes);
    for e in entries.iter_mut() {
        e.analysis.genre = r.str()?;
        e.analysis.label = r.str()?;
        let n = r.len()?;
        let mut styles = Vec::new();
        for _ in 0..n {
            let name = r.str()?;
            styles.push((name, f64::from(r.f32()?)));
        }
        e.analysis.styles = styles;
    }
    Some(())
}

type PartReader = fn(&[u8], &mut [Entry]) -> Option<()>;

/// The next part: its name, version and bytes.
fn next_part<'a>(r: &mut In<'a>) -> Option<(String, u16, &'a [u8])> {
    let name = r.str()?;
    let version = r.u16()?;
    let n = r.len()?;
    Some((name, version, r.take(n)?))
}

/// The file's bytes for `entries`.
pub fn encode(entries: &[Entry]) -> Result<Vec<u8>, String> {
    encode_with(entries, &[])
}

/// [`encode`], with `extra` parts after this version's own (tests: a part
/// of a later version).
pub fn encode_with(entries: &[Entry], extra: &[(&str, u16, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let mut body = Out::default();
    body.len(entries.len());
    for e in entries {
        body.str(&e.path);
        body.u64(e.size);
        body.i64(e.modified);
    }
    let own = [
        (TEMPO_KEY, tempo_key(entries)),
        (MEASURES, measures(entries)),
        (SOUNDS, sounds(entries)),
        (TAGS, tags(entries)),
    ];
    let parts = own
        .iter()
        .map(|((name, version), bytes)| (*name, *version, bytes.as_slice()))
        .chain(extra.iter().map(|(n, v, b)| (*n, *v, b.as_slice())));
    body.u16(u16::try_from(own.len() + extra.len()).unwrap_or(u16::MAX));
    for (name, version, bytes) in parts {
        body.str(name);
        body.u16(version);
        body.len(bytes.len());
        body.0.extend_from_slice(bytes);
    }
    let mut out = MAGIC.to_vec();
    out.extend_from_slice(&SCHEMA.to_le_bytes());
    let mut deflate = flate2::write::DeflateEncoder::new(out, flate2::Compression::default());
    deflate.write_all(&body.0).map_err(|e| e.to_string())?;
    deflate.finish().map_err(|e| e.to_string())
}

/// What `bytes` hold: every track, with the parts this version knows; the
/// others are named in `skipped`. A newer layout gives no track at all.
pub fn decode(bytes: &[u8]) -> Result<Decoded, String> {
    let mut head = In::new(bytes);
    if head.take(MAGIC.len()) != Some(MAGIC.as_slice()) {
        return Err("not a Fades drive analysis".into());
    }
    let schema = head.u16().ok_or("cut short")?;
    if schema > SCHEMA {
        return Ok(Decoded {
            entries: Vec::new(),
            skipped: vec![format!("schema v{schema}")],
        });
    }
    let mut body = Vec::new();
    flate2::read::DeflateDecoder::new(&bytes[head.at..])
        .take(MAX_BODY)
        .read_to_end(&mut body)
        .map_err(|e| e.to_string())?;
    let mut r = In::new(&body);
    let count = r.len().ok_or("cut short")?;
    let mut entries = Vec::with_capacity(count.min(1 << 20));
    for _ in 0..count {
        let read = (|| Some((r.str()?, r.u64()?, r.i64()?)))();
        let (path, size, modified) = read.ok_or("the track index is cut short")?;
        entries.push(Entry {
            path,
            size,
            modified,
            analysis: TrackAnalysis::default(),
        });
    }
    let mut skipped = Vec::new();
    let parts = r.u16().unwrap_or(0);
    for _ in 0..parts {
        let Some((name, version, bytes)) = next_part(&mut r) else {
            skipped.push("cut short".into());
            break;
        };
        let reader: Option<PartReader> = match (name.as_str(), version) {
            (n, v) if (n, v) == TEMPO_KEY => Some(read_tempo_key),
            (n, v) if (n, v) == MEASURES => Some(read_measures),
            (n, v) if (n, v) == SOUNDS => Some(read_sounds),
            (n, v) if (n, v) == TAGS => Some(read_tags),
            _ => None,
        };
        // A part is taken whole or not at all.
        let mut trial = entries.clone();
        if reader.and_then(|read| read(bytes, &mut trial)).is_some() {
            entries = trial;
        } else {
            skipped.push(format!("{name} v{version}"));
        }
    }
    Ok(Decoded { entries, skipped })
}

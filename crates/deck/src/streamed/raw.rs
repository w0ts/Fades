//! A deck's raw file on flash: written block by block while the audio
//! decodes or separates, read back block by block by the reader. Never
//! touched by the audio thread. The file goes with the last owner.

use std::fs::{File, OpenOptions};
use std::io;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use super::layout::{Form, Layout};
use crate::STEMS;

/// Bytes written to raw files since the start, for the log.
static WRITTEN: AtomicU64 = AtomicU64::new(0);
/// Raw files there now, and their bytes.
static FILES: AtomicU64 = AtomicU64::new(0);
static FILE_BYTES: AtomicU64 = AtomicU64::new(0);

/// What the raw files cost: bytes written since the start, files there now
/// and the bytes they take.
pub fn written_bytes() -> u64 {
    WRITTEN.load(Ordering::Relaxed)
}

pub fn files() -> (u64, u64) {
    (
        FILES.load(Ordering::Relaxed),
        FILE_BYTES.load(Ordering::Relaxed),
    )
}

#[derive(Debug)]
pub struct RawFile {
    file: File,
    path: PathBuf,
    layout: Layout,
    written: Box<[AtomicBool]>,
}

impl RawFile {
    /// Creates (or empties) the file at `path` for `layout`. Nothing is
    /// written until the blocks are.
    pub fn create(path: PathBuf, layout: Layout) -> io::Result<Self> {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)?;
        FILES.fetch_add(1, Ordering::Relaxed);
        FILE_BYTES.fetch_add(layout.file_bytes(), Ordering::Relaxed);
        Ok(Self {
            file,
            path,
            written: (0..layout.blocks())
                .map(|_| AtomicBool::new(false))
                .collect(),
            layout,
        })
    }

    pub fn layout(&self) -> &Layout {
        &self.layout
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn is_written(&self, b: usize) -> bool {
        self.written
            .get(b)
            .is_some_and(|w| w.load(Ordering::Acquire))
    }

    pub fn written_blocks(&self) -> usize {
        (0..self.written.len())
            .filter(|&b| self.is_written(b))
            .count()
    }

    pub fn is_complete(&self) -> bool {
        (0..self.written.len()).all(|b| self.is_written(b))
    }

    /// Writes block `b` of an `F32` file: one interleaved stereo slice per
    /// layer, each of the block's length.
    pub fn write_block(&self, b: usize, layers: &[&[f32]]) -> io::Result<()> {
        let n = self.checked(b, Form::F32)?;
        if layers.len() != self.layout.layers || layers.iter().any(|l| l.len() != 2 * n) {
            return Err(invalid("a block of the wrong shape"));
        }
        let bytes: Vec<u8> = layers
            .iter()
            .flat_map(|l| l.iter().flat_map(|v| v.to_le_bytes()))
            .collect();
        self.put(b, &bytes)
    }

    /// Writes block `b` of a `Stems16` file: the gain of each stem and its
    /// interleaved `i16` samples.
    pub fn write_stems(
        &self,
        b: usize,
        gains: [f32; STEMS],
        stems: [&[i16]; STEMS],
    ) -> io::Result<()> {
        let n = self.checked(b, Form::Stems16)?;
        if stems.iter().any(|s| s.len() != 2 * n) {
            return Err(invalid("stems of the wrong length"));
        }
        let gains = gains.iter().flat_map(|g| g.to_le_bytes());
        let samples = stems
            .iter()
            .flat_map(|s| s.iter().flat_map(|v| v.to_le_bytes()));
        let bytes: Vec<u8> = gains.chain(samples).collect();
        self.put(b, &bytes)
    }

    /// The frames of block `b`, after checking the block and the form.
    fn checked(&self, b: usize, form: Form) -> io::Result<usize> {
        if self.layout.form != form || b >= self.layout.blocks() {
            return Err(invalid("no such block in this file"));
        }
        Ok(self.layout.block_frames(b).len())
    }

    fn put(&self, b: usize, bytes: &[u8]) -> io::Result<()> {
        write_at(&self.file, bytes, self.layout.offset(b))?;
        WRITTEN.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        self.written[b].store(true, Ordering::Release);
        Ok(())
    }

    /// Reads `bytes` (from the block's start) of written block `b` into
    /// `buf`, which is resized to fit.
    pub(crate) fn read(&self, b: usize, bytes: Range<usize>, buf: &mut Vec<u8>) -> io::Result<()> {
        if !self.is_written(b) {
            return Err(invalid("the block is not written yet"));
        }
        buf.resize(bytes.len(), 0);
        read_at(&self.file, buf, self.layout.offset(b) + bytes.start as u64)
    }

    /// Layer `layer` of an `F32` file for `frames`, interleaved stereo
    /// (allocates: for cutting a sample or a loop, never the audio
    /// thread). Frames past the end or not written yet read as silence.
    pub fn read_layer(&self, layer: usize, frames: Range<usize>) -> io::Result<Vec<f32>> {
        if self.layout.form != Form::F32 || layer >= self.layout.layers {
            return Err(invalid("no such layer in this file"));
        }
        let frames = frames.start.min(self.layout.frames)..frames.end.min(self.layout.frames);
        let mut out = vec![0.0; 2 * frames.len()];
        let mut buf = Vec::new();
        let first = frames.start / super::BLOCK;
        let last = frames.end.div_ceil(super::BLOCK);
        for b in (first..last).filter(|&b| self.is_written(b)) {
            let span = self.layout.block_frames(b);
            let n = span.len();
            self.read(b, self.layout.layer_bytes(n, layer..layer + 1), &mut buf)?;
            let from = frames.start.max(span.start);
            let to = frames.end.min(span.end);
            for f in from..to {
                for c in 0..2 {
                    let at = 4 * (2 * (f - span.start) + c);
                    out[2 * (f - frames.start) + c] = f32_at(&buf, at);
                }
            }
        }
        Ok(out)
    }

    /// Block `b` of a `Stems16` file back as its gains and samples.
    pub fn read_stems(&self, b: usize) -> io::Result<([f32; STEMS], [Vec<i16>; STEMS])> {
        let n = self.checked(b, Form::Stems16)?;
        let mut buf = Vec::new();
        self.read(b, 0..self.layout.block_bytes(n), &mut buf)?;
        let gains = std::array::from_fn(|s| f32_at(&buf, 4 * s));
        let base = 4 * STEMS;
        let stems = std::array::from_fn(|s| {
            (0..2 * n)
                .map(|i| i16_at(&buf, base + 2 * (s * 2 * n + i)))
                .collect()
        });
        Ok((gains, stems))
    }
}

impl Drop for RawFile {
    fn drop(&mut self) {
        FILES.fetch_sub(1, Ordering::Relaxed);
        FILE_BYTES.fetch_sub(self.layout.file_bytes(), Ordering::Relaxed);
        match std::fs::remove_file(&self.path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => log::warn!("streaming: cannot remove {}: {e}", self.path.display()),
        }
    }
}

pub(crate) fn f32_at(buf: &[u8], at: usize) -> f32 {
    buf.get(at..at + 4)
        .and_then(|b| b.try_into().ok())
        .map_or(0.0, f32::from_le_bytes)
}

pub(crate) fn i16_at(buf: &[u8], at: usize) -> i16 {
    buf.get(at..at + 2)
        .and_then(|b| b.try_into().ok())
        .map_or(0, i16::from_le_bytes)
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, what.to_owned())
}

#[cfg(unix)]
fn write_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

#[cfg(unix)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
}

#[cfg(windows)]
fn write_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while done < bytes.len() {
        let n = file.seek_write(&bytes[done..], offset + done as u64)?;
        if n == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        done += n;
    }
    Ok(())
}

#[cfg(windows)]
fn read_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    use std::os::windows::fs::FileExt;
    let mut done = 0;
    while done < buf.len() {
        let n = file.seek_read(&mut buf[done..], offset + done as u64)?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        done += n;
    }
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::super::BLOCK;
    use super::*;

    /// A file path of its own in the system's temporary folder (the file
    /// goes with the `RawFile`).
    pub(crate) fn temp_path(name: &str) -> PathBuf {
        use std::sync::atomic::AtomicUsize;
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "fades-stream-test-{}-{name}-{n}.raw",
            std::process::id()
        ))
    }

    fn f32_file(frames: usize, layers: usize) -> RawFile {
        let layout = Layout {
            rate: 44_100,
            frames,
            layers,
            form: Form::F32,
        };
        RawFile::create(temp_path("f32"), layout).unwrap()
    }

    #[test]
    fn layers_come_back_as_written_and_the_file_goes_with_its_owner() {
        let frames = BLOCK + 7;
        let raw = f32_file(frames, 2);
        let a: Vec<f32> = (0..2 * frames).map(|i| i as f32 * 0.25).collect();
        let b: Vec<f32> = a.iter().map(|v| -v).collect();
        for blk in 0..2 {
            let span = raw.layout().block_frames(blk);
            let s = 2 * span.start..2 * span.end;
            raw.write_block(blk, &[&a[s.clone()], &b[s]]).unwrap();
        }
        assert!(raw.is_complete());
        assert_eq!(
            raw.read_layer(1, 3..BLOCK + 5).unwrap(),
            b[6..2 * BLOCK + 10]
        );
        assert_eq!(
            raw.read_layer(0, 0..frames + 50).unwrap()[..2 * frames],
            a[..]
        );
        let path = raw.path().to_owned();
        assert!(path.is_file());
        drop(raw);
        assert!(!path.exists(), "removed with its owner");
    }

    #[test]
    fn a_block_not_written_reads_as_silence_and_shapes_are_checked() {
        let raw = f32_file(2 * BLOCK, 1);
        let whole = vec![0.5; 2 * BLOCK];
        assert!(raw.write_block(0, &[&whole]).is_ok());
        assert!(raw.write_block(1, &[&[0.5; 2]]).is_err(), "too short");
        assert!(raw.write_block(2, &[&whole]).is_err(), "no block 2");
        assert!(
            raw.write_stems(0, [1.0; 4], [&[0; 2]; 4]).is_err(),
            "wrong form"
        );
        assert_eq!(raw.written_blocks(), 1);
        let back = raw.read_layer(0, BLOCK - 1..BLOCK + 1).unwrap();
        assert_eq!(back, [0.5, 0.5, 0.0, 0.0]);
    }

    #[test]
    fn stems_come_back_with_their_gains() {
        let layout = Layout {
            rate: 48_000,
            frames: 5,
            layers: STEMS,
            form: Form::Stems16,
        };
        let raw = RawFile::create(temp_path("stems"), layout).unwrap();
        let stems: [Vec<i16>; STEMS] =
            std::array::from_fn(|s| (0..10).map(|i| (i * 100 + s) as i16 - 300).collect());
        let refs = std::array::from_fn(|s| stems[s].as_slice());
        raw.write_stems(0, [0.5, 0.25, 0.0, 2.0], refs).unwrap();
        let (gains, back) = raw.read_stems(0).unwrap();
        assert_eq!(gains, [0.5, 0.25, 0.0, 2.0]);
        assert_eq!(back, stems);
    }
}

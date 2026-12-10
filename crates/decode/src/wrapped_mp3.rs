//! MP3 frames stored inside a RIFF/WAVE container (format tag 0x55), often
//! after an ID3 tag. The WAV reader refuses that format, so the `data` chunk
//! is handed to the MP3 reader as a bounded sub-stream of the file.

use std::io::{Read, Result, Seek, SeekFrom};

use symphonia::core::io::MediaSource;

const FORMAT_MPEG_LAYER3: u16 = 0x0055;
const ID3_HEADER_LEN: u64 = 10;

/// A window of `len` bytes of `inner`, starting at `start`.
struct Window {
    inner: Box<dyn MediaSource>,
    start: u64,
    len: u64,
    pos: u64,
}

impl Read for Window {
    fn read(&mut self, buf: &mut [u8]) -> Result<usize> {
        let left = self.len.saturating_sub(self.pos);
        let want = usize::try_from(left).map_or(buf.len(), |l| l.min(buf.len()));
        let n = self.inner.read(&mut buf[..want])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Window {
    fn seek(&mut self, to: SeekFrom) -> Result<u64> {
        let target = match to {
            SeekFrom::Start(p) => Some(p),
            SeekFrom::Current(d) => self.pos.checked_add_signed(d),
            SeekFrom::End(d) => self.len.checked_add_signed(d),
        }
        .ok_or_else(|| std::io::Error::other("seek before the start"))?
        .min(self.len);
        self.inner.seek(SeekFrom::Start(self.start + target))?;
        self.pos = target;
        Ok(target)
    }
}

impl MediaSource for Window {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.len)
    }
}

/// `source` itself, or, when it is an MP3 inside a WAV container, just the
/// MP3 frames. The second value says which of the two it is.
pub(crate) fn unwrap(mut source: Box<dyn MediaSource>) -> (Box<dyn MediaSource>, bool) {
    if !source.is_seekable() {
        return (source, false);
    }
    let found = locate(source.as_mut());
    if source.seek(SeekFrom::Start(0)).is_err() {
        return (source, false);
    }
    match found {
        Some((start, len)) => (
            Box::new(Window {
                inner: source,
                start,
                len,
                pos: 0,
            }),
            true,
        ),
        None => (source, false),
    }
}

/// Offset and length of the `data` chunk of an MP3-in-WAV file.
fn locate(source: &mut dyn MediaSource) -> Option<(u64, u64)> {
    let file_len = source.seek(SeekFrom::End(0)).ok()?;
    source.seek(SeekFrom::Start(0)).ok()?;
    let mut pos = 0;
    let mut head = [0u8; 12];
    source
        .read_exact(&mut head[..ID3_HEADER_LEN as usize])
        .ok()?;
    if &head[..3] == b"ID3" {
        let size = head[6..10]
            .iter()
            .fold(0u64, |acc, b| (acc << 7) | u64::from(b & 0x7f));
        let footer = if head[5] & 0x10 != 0 { 10 } else { 0 };
        pos = ID3_HEADER_LEN + size + footer;
        source.seek(SeekFrom::Start(pos)).ok()?;
        source.read_exact(&mut head).ok()?;
    } else {
        source.seek(SeekFrom::Start(0)).ok()?;
        source.read_exact(&mut head).ok()?;
    }
    if &head[..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return None;
    }
    pos += 12;
    let mut is_mp3 = false;
    while pos + 8 <= file_len {
        source.seek(SeekFrom::Start(pos)).ok()?;
        let mut chunk = [0u8; 8];
        source.read_exact(&mut chunk).ok()?;
        let size = u64::from(u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]));
        let body = pos + 8;
        match &chunk[..4] {
            b"fmt " if size >= 2 => {
                let mut tag = [0u8; 2];
                source.read_exact(&mut tag).ok()?;
                is_mp3 = u16::from_le_bytes(tag) == FORMAT_MPEG_LAYER3;
            }
            b"data" => {
                let end = file_len.min(body.saturating_add(size));
                let len = if size == 0 || size == u64::from(u32::MAX) {
                    file_len.saturating_sub(body)
                } else {
                    end.saturating_sub(body)
                };
                return is_mp3.then_some((body, len));
            }
            _ => {}
        }
        pos = body + size + (size & 1);
    }
    None
}

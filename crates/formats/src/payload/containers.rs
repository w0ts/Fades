//! The audio of the containers made of boxes or blocks: FLAC, WAV, AIFF and
//! MP4.

use std::io::{self, Read, Seek};

use super::{Span, only, read_at};

/// `RIFF` (or `RF64`) holding `WAVE`.
pub(super) fn is_riff_wave(head: &[u8]) -> bool {
    (head.starts_with(b"RIFF") || head.starts_with(b"RF64")) && head.get(8..12) == Some(b"WAVE")
}

/// `FORM` holding `AIFF` or `AIFC`.
pub(super) fn is_aiff(head: &[u8]) -> bool {
    head.starts_with(b"FORM") && matches!(head.get(8..12), Some(b"AIFF" | b"AIFC"))
}

/// FLAC: the frames after the last metadata block. `None` when the blocks
/// run past `end`.
pub(super) fn flac<R: Read + Seek>(
    file: &mut R,
    start: u64,
    end: u64,
) -> io::Result<Option<Vec<Span>>> {
    let mut at = start + 4;
    loop {
        let head = read_at(file, at, 4)?;
        let [flags, a, b, c] = head[..] else {
            return Ok(None);
        };
        at += 4 + u64::from(u32::from_be_bytes([0, a, b, c]));
        if at > end {
            return Ok(None);
        }
        if flags & 0x80 != 0 {
            return Ok(Some(only(at..end)));
        }
    }
}

/// The first chunk named `id` of a chunked file whose chunks start at `at`:
/// its payload. `big` for big-endian sizes (AIFF). A size past the end (a
/// stream written without knowing its length) runs to the end.
fn chunk<R: Read + Seek>(
    file: &mut R,
    mut at: u64,
    len: u64,
    id: [u8; 4],
    big: bool,
) -> io::Result<Option<Vec<Span>>> {
    while at + 8 <= len {
        let head = read_at(file, at, 8)?;
        let size_bytes = [head[4], head[5], head[6], head[7]];
        let size = u64::from(if big {
            u32::from_be_bytes(size_bytes)
        } else {
            u32::from_le_bytes(size_bytes)
        });
        let body = at + 8;
        if head[..4] == id {
            return Ok(Some(only(body..(body + size).min(len))));
        }
        at = body + size + (size & 1);
    }
    Ok(None)
}

/// WAV: the `data` chunk.
pub(super) fn wav<R: Read + Seek>(
    file: &mut R,
    start: u64,
    len: u64,
) -> io::Result<Option<Vec<Span>>> {
    chunk(file, start + 12, len, *b"data", false)
}

/// AIFF: the `SSND` chunk.
pub(super) fn aiff<R: Read + Seek>(
    file: &mut R,
    start: u64,
    len: u64,
) -> io::Result<Option<Vec<Span>>> {
    chunk(file, start + 12, len, *b"SSND", true)
}

/// MP4: the payload of every top-level `mdat` box, in order. `None` without
/// one.
pub(super) fn mp4<R: Read + Seek>(
    file: &mut R,
    start: u64,
    len: u64,
) -> io::Result<Option<Vec<Span>>> {
    let mut spans = Vec::new();
    let mut at = start;
    while at + 8 <= len {
        let head = read_at(file, at, 16)?;
        let size = u64::from(u32::from_be_bytes([head[0], head[1], head[2], head[3]]));
        let (header, size) = match size {
            0 => (8, len - at),
            1 => match head.get(8..16) {
                Some(large) => (16, u64::from_be_bytes(large.try_into().unwrap_or([0; 8]))),
                None => break,
            },
            n => (8, n),
        };
        if size < header {
            break;
        }
        let end = (at + size).min(len);
        if &head[4..8] == b"mdat" {
            spans.push(at + header..end);
        }
        at = end;
    }
    Ok((!spans.is_empty()).then_some(spans))
}

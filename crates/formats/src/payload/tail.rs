//! The tags a file can carry at its end: `ID3v1` (and its enhanced block),
//! APE, Lyrics3 (versions 1 and 2) and an appended `ID3v2` with a footer.
//! They come in any order, so they are taken off one at a time until none
//! is left.

use std::io::{self, Read, Seek};

use super::read_at;

const ID3V1_LEN: u64 = 128;
const ID3V1_ENHANCED_LEN: u64 = 227;
const APE_FOOTER_LEN: u64 = 32;
const ID3_FOOTER_LEN: u64 = 10;
const LYRICS_END_LEN: u64 = 9;
/// Lyrics3 version 1 is at most this long, its end marker included.
const LYRICS1_MOST: u64 = 5100 + 11 + 9;

/// Where the tags at the end of the file begin: the audio ends there.
/// Never before `start`.
pub(super) fn tags_start<R: Read + Seek>(file: &mut R, start: u64, len: u64) -> io::Result<u64> {
    let mut end = len;
    loop {
        let before = tag_before(file, start, end)?;
        match before {
            Some(at) if at < end && at >= start => end = at,
            _ => return Ok(end),
        }
    }
}

/// The start of a tag that ends at `end`, if one does.
fn tag_before<R: Read + Seek>(file: &mut R, start: u64, end: u64) -> io::Result<Option<u64>> {
    let room = end - start;
    if room >= ID3V1_LEN && read_at(file, end - ID3V1_LEN, 3)? == b"TAG" {
        let at = end - ID3V1_LEN;
        let enhanced = room >= ID3V1_LEN + ID3V1_ENHANCED_LEN
            && read_at(file, at - ID3V1_ENHANCED_LEN, 4)? == b"TAG+";
        return Ok(Some(if enhanced {
            at - ID3V1_ENHANCED_LEN
        } else {
            at
        }));
    }
    if room >= APE_FOOTER_LEN {
        let footer = read_at(file, end - APE_FOOTER_LEN, APE_FOOTER_LEN as usize)?;
        if footer.starts_with(b"APETAGEX") {
            return Ok(ape_start(&footer, end));
        }
    }
    if room >= ID3_FOOTER_LEN {
        let footer = read_at(file, end - ID3_FOOTER_LEN, ID3_FOOTER_LEN as usize)?;
        if footer.starts_with(b"3DI") {
            return Ok(appended_id3_start(&footer, end));
        }
    }
    if room >= LYRICS_END_LEN {
        let marker = read_at(file, end - LYRICS_END_LEN, LYRICS_END_LEN as usize)?;
        if marker == b"LYRICS200" {
            return lyrics2_start(file, start, end);
        }
        if marker == b"LYRICSEND" {
            return lyrics1_start(file, start, end);
        }
    }
    Ok(None)
}

fn le_u32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// An APE tag from its footer: the size counts the items and the footer; a
/// header, when the flags say there is one, comes before them.
fn ape_start(footer: &[u8], end: u64) -> Option<u64> {
    let size = u64::from(le_u32(footer, 12)?);
    let flags = le_u32(footer, 20)?;
    let header = if flags & 0x8000_0000 != 0 {
        APE_FOOTER_LEN
    } else {
        0
    };
    end.checked_sub(size + header)
}

/// An `ID3v2` tag appended at the end, from its footer (`3DI`).
fn appended_id3_start(footer: &[u8], end: u64) -> Option<u64> {
    if footer[6..].iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    let size = footer[6..]
        .iter()
        .fold(0u64, |n, &b| (n << 7) | u64::from(b));
    end.checked_sub(size + 2 * ID3_FOOTER_LEN)
}

/// Lyrics3 version 2: six digits give the size of what comes before them.
fn lyrics2_start<R: Read + Seek>(file: &mut R, start: u64, end: u64) -> io::Result<Option<u64>> {
    let size_at = end - LYRICS_END_LEN;
    if size_at < start + 6 {
        return Ok(None);
    }
    let digits = read_at(file, size_at - 6, 6)?;
    let size = std::str::from_utf8(&digits)
        .ok()
        .and_then(|d| d.parse::<u64>().ok());
    Ok(size.and_then(|s| (size_at - 6).checked_sub(s)))
}

/// Lyrics3 version 1: no size, the start marker is looked for.
fn lyrics1_start<R: Read + Seek>(file: &mut R, start: u64, end: u64) -> io::Result<Option<u64>> {
    let from = end.saturating_sub(LYRICS1_MOST).max(start);
    let bytes = read_at(file, from, usize::try_from(end - from).unwrap_or(0))?;
    Ok(bytes
        .windows(11)
        .rposition(|w| w == b"LYRICSBEGIN")
        .map(|at| from + at as u64))
}

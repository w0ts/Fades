//! Where the audio of a file lies, apart from its tags.
//!
//! A track's identity is a hash of its audio only, so that editing the
//! file's tags (in any application) leaves it unchanged. This module finds
//! the byte spans that hold the audio; everything outside them is metadata:
//!
//! - MP3: everything between the tags at the start (`ID3v2`, with its
//!   extended header, padding and footer) and the tags at the end (`ID3v1`,
//!   APE, Lyrics3, an appended `ID3v2`), less the Xing/Info/VBRI header frame:
//!   it holds no music, only the stream's length, seek table and encoder
//!   delay, and header-fixing tools rewrite it;
//! - FLAC: the frames after the metadata blocks (tags, pictures, padding,
//!   seek table, stream info);
//! - Ogg (Vorbis, Opus, FLAC): the packets of every page but the comment
//!   header, without the page framing (page numbers and checksums move when
//!   the comment header grows);
//! - MP4/M4A: the payload of the `mdat` boxes;
//! - WAV: the `data` chunk; AIFF: the `SSND` chunk.
//!
//! Anything else is not known here: [`audio_spans`] gives `None` and the
//! caller takes the whole file.

mod containers;
mod ogg;
mod tail;

use std::io::{self, Read, Seek, SeekFrom};
use std::ops::Range;

use crate::mpeg;

/// A run of bytes of the file, from its start.
pub type Span = Range<u64>;

/// The spans of `file` that hold its audio, in order and apart; `None` for
/// a format not known here (or one too damaged to tell its audio apart).
pub fn audio_spans<R: Read + Seek>(file: &mut R) -> io::Result<Option<Vec<Span>>> {
    let len = file.seek(SeekFrom::End(0))?;
    let start = past_leading_id3(file, len)?;
    let head = read_at(file, start, 12)?;
    let spans = if head.starts_with(b"fLaC") {
        let end = tail::tags_start(file, start, len)?;
        containers::flac(file, start, end)?
    } else if head.starts_with(b"OggS") {
        ogg::spans(file, start, len)?
    } else if containers::is_riff_wave(&head) {
        containers::wav(file, start, len)?
    } else if containers::is_aiff(&head) {
        containers::aiff(file, start, len)?
    } else if head.get(4..8) == Some(b"ftyp") {
        containers::mp4(file, start, len)?
    } else if start > 0 || head.first() == Some(&0xff) {
        let end = tail::tags_start(file, start, len)?;
        mpeg_spans(file, start, end)?
    } else {
        None
    };
    Ok(spans)
}

/// The number of audio bytes `spans` cover.
pub fn spans_len(spans: &[Span]) -> u64 {
    spans.iter().map(|s| s.end - s.start).sum()
}

/// Where the file goes on after the `ID3v2` tags it starts with (a file can
/// carry more than one).
fn past_leading_id3<R: Read + Seek>(file: &mut R, len: u64) -> io::Result<u64> {
    let mut at = 0u64;
    loop {
        let head = read_at(file, at, mpeg::ID3_HEADER_LEN)?;
        let tag = mpeg::id3v2_len(&head) as u64;
        if tag == 0 || at + tag > len {
            return Ok(at);
        }
        at += tag;
    }
}

/// The music of an MP3 stream from `start` to `end`: from its first frame
/// (junk before it skipped), less a header frame. A stream in which no frame
/// is found is taken whole.
fn mpeg_spans<R: Read + Seek>(file: &mut R, start: u64, end: u64) -> io::Result<Option<Vec<Span>>> {
    let scan = usize::try_from((end - start).min(mpeg::SCAN_LEN as u64)).unwrap_or(0);
    let bytes = read_at(file, start, scan)?;
    let skip = mpeg::music_start(&bytes).map_or(0, |(at, header)| (at + header) as u64);
    Ok(Some(only((start + skip).min(end)..end)))
}

/// A list of one span.
fn only(span: Span) -> Vec<Span> {
    std::iter::once(span).collect()
}

/// Up to `n` bytes from `at` (fewer at the end of the file).
pub(crate) fn read_at<R: Read + Seek>(file: &mut R, at: u64, n: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(at))?;
    let mut out = Vec::with_capacity(n);
    file.take(n as u64).read_to_end(&mut out)?;
    Ok(out)
}

#[cfg(test)]
mod tests;

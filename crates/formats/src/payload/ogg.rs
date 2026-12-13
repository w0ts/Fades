//! The audio of an Ogg file: the packet data of its pages, less the comment
//! header packet of each stream. The page headers are left out: their page
//! numbers and checksums change on every page after a comment header that
//! grew or shrank.

use std::collections::HashMap;
use std::io::{self, Read, Seek};

use super::{Span, read_at};

const PAGE_HEADER_LEN: u64 = 27;

/// Whether a packet is a stream's comment header (tags): Vorbis, Opus, or a
/// FLAC stream's comment or padding block.
fn is_comment(first: &[u8], flac_stream: bool) -> bool {
    first.starts_with(b"\x03vorbis")
        || first.starts_with(b"OpusTags")
        || (flac_stream && matches!(first.first().map(|b| b & 0x7f), Some(4 | 1)))
}

/// What is known of one logical stream.
#[derive(Default)]
struct Stream {
    flac: bool,
    /// The packet going on is a comment header.
    skipping: bool,
    /// The next segment begins a packet.
    fresh: bool,
}

/// The spans of every page's packet data from `start`, comment headers left
/// out. Reading stops where the pages stop (a tag appended after them, or
/// damage). `None` when the file does not start with a page.
pub(super) fn spans<R: Read + Seek>(
    file: &mut R,
    start: u64,
    len: u64,
) -> io::Result<Option<Vec<Span>>> {
    let mut streams: HashMap<u32, Stream> = HashMap::new();
    let mut out: Vec<Span> = Vec::new();
    let mut at = start;
    while at + PAGE_HEADER_LEN <= len {
        let head = read_at(file, at, PAGE_HEADER_LEN as usize)?;
        if !head.starts_with(b"OggS") {
            break;
        }
        let continued = head[5] & 0x01 != 0;
        let serial = u32::from_le_bytes([head[14], head[15], head[16], head[17]]);
        let lacing = read_at(file, at + PAGE_HEADER_LEN, usize::from(head[26]))?;
        let mut body = at + PAGE_HEADER_LEN + lacing.len() as u64;
        let stream = streams.entry(serial).or_insert_with(|| Stream {
            fresh: true,
            ..Stream::default()
        });
        if !continued {
            stream.fresh = true;
        }
        for &size in &lacing {
            let size = u64::from(size);
            if stream.fresh {
                let first = read_at(file, body, 8)?;
                if first.starts_with(b"\x7fFLAC") {
                    stream.flac = true;
                }
                stream.skipping = is_comment(&first, stream.flac);
            }
            if !stream.skipping && size > 0 {
                push(&mut out, body..(body + size).min(len));
            }
            stream.fresh = size < 255;
            body += size;
        }
        if body > len {
            break;
        }
        at = body;
    }
    if at == start {
        return Ok(None);
    }
    Ok(Some(out))
}

/// Adds `span`, joined to the last one when they touch.
fn push(out: &mut Vec<Span>, span: Span) {
    match out.last_mut() {
        Some(last) if last.end == span.start => last.end = span.end,
        _ => out.push(span),
    }
}

//! Repairs of ID3v2.4 tags that older taggers wrote and lofty refuses to read.
//!
//! The repair is made on a copy of the file's bytes, never on the file: the
//! caller reads the copy, and whatever it writes later replaces the tag.

use std::path::Path;

const HEADER_LEN: usize = 10;
const FRAME_HEADER_LEN: usize = 10;
/// Tag header flags that change the layout: unsynchronisation of the whole
/// tag, an extended header, a footer. Such tags are left alone.
const TAG_LAYOUT_FLAGS: u8 = 0x80 | 0x40 | 0x10;
/// Frame format flags: grouping, compression and encryption keep their own
/// layout, and the frame is copied as it is.
const OPAQUE_FORMAT_FLAGS: u8 = 0x40 | 0x08 | 0x04;
const UNSYNCHRONISED: u8 = 0x02;
const HAS_DATA_LENGTH: u8 = 0x01;
const UTF16_WITH_BOM: u8 = 1;
const UTF16_BE: u8 = 2;

/// The file's bytes with its ID3v2.4 tag repaired, or `None` when the file
/// has no such tag or the tag needed nothing.
pub(crate) fn repaired_file(path: &Path) -> Option<Vec<u8>> {
    let mut bytes = std::fs::read(path).ok()?;
    let repaired = repair_tag(&bytes)?;
    bytes.splice(..repaired.len(), repaired);
    Some(bytes)
}

/// The repaired tag (header, frames and padding, the length it had), or
/// `None` when it is not an ID3v2.4 tag this can repair or nothing changed.
///
/// Two faults are mended: a frame flagged as unsynchronised (its flag is
/// cleared and the `FF 00` pairs are undone), and a UTF-16 text frame with an
/// odd length (the one-byte terminator is dropped).
fn repair_tag(bytes: &[u8]) -> Option<Vec<u8>> {
    let header = bytes.get(..HEADER_LEN)?;
    if &header[..3] != b"ID3" || header[3] != 4 || header[5] & TAG_LAYOUT_FLAGS != 0 {
        return None;
    }
    let end = HEADER_LEN + synchsafe(&header[6..10])?;
    let tag = bytes.get(..end)?;
    let mut out = header.to_vec();
    let mut changed = false;
    let mut at = HEADER_LEN;
    while at + FRAME_HEADER_LEN <= end && tag[at] != 0 {
        let size = synchsafe(&tag[at + 4..at + 8])?;
        let next = at + FRAME_HEADER_LEN + size;
        let frame = tag.get(at..next)?;
        match repair_frame(frame) {
            Some(fixed) => {
                changed = true;
                out.extend(fixed);
            }
            None => out.extend_from_slice(frame),
        }
        at = next;
    }
    if !changed {
        return None;
    }
    out.resize(end, 0);
    Some(out)
}

/// One frame (header included) repaired, or `None` when it is fine.
fn repair_frame(frame: &[u8]) -> Option<Vec<u8>> {
    let id = &frame[..4];
    let (status, format) = (frame[8], frame[9]);
    if format & OPAQUE_FORMAT_FLAGS != 0 {
        return None;
    }
    let data = &frame[FRAME_HEADER_LEN..];
    let has_length = format & HAS_DATA_LENGTH != 0;
    let (length_field, content) = if has_length {
        data.split_at_checked(4)?
    } else {
        (&data[..0], data)
    };
    let unsynchronised = format & UNSYNCHRONISED != 0;
    let mut content = if unsynchronised {
        remove_unsynchronisation(content)
    } else {
        content.to_vec()
    };
    let dropped = drop_odd_terminator(id, &mut content);
    if !unsynchronised && !dropped {
        return None;
    }
    let mut out = frame[..4].to_vec();
    let size = length_field.len() + content.len();
    out.extend(to_synchsafe(size)?);
    out.push(status);
    out.push(format & !UNSYNCHRONISED);
    if has_length {
        out.extend(to_synchsafe(content.len())?);
    }
    out.extend(content);
    Some(out)
}

/// A UTF-16 text frame whose text has an odd length: the writer ended it
/// with one null byte instead of two. Returns whether the byte was dropped.
fn drop_odd_terminator(id: &[u8], content: &mut Vec<u8>) -> bool {
    let is_text = id[0] == b'T' && id != b"TXXX";
    let is_utf16 = matches!(content.first(), Some(&(UTF16_WITH_BOM | UTF16_BE)));
    if is_text && is_utf16 && content.len().is_multiple_of(2) && content.last() == Some(&0) {
        content.pop();
        return true;
    }
    false
}

fn remove_unsynchronisation(content: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(content.len());
    let mut after_ff = false;
    for &byte in content {
        if after_ff && byte == 0 {
            after_ff = false;
            continue;
        }
        after_ff = byte == 0xFF;
        out.push(byte);
    }
    out
}

/// A synchsafe integer; `None` when a byte has its high bit set (a writer
/// that used plain sizes in a v2.4 tag: not repaired).
fn synchsafe(bytes: &[u8]) -> Option<usize> {
    bytes.iter().try_fold(0usize, |sum, &b| {
        (b < 0x80).then_some((sum << 7) | usize::from(b))
    })
}

fn to_synchsafe(value: usize) -> Option<[u8; 4]> {
    let value = u32::try_from(value).ok().filter(|v| *v < 1 << 28)?;
    let mut out = [0u8; 4];
    for (byte, shift) in out.iter_mut().zip([21, 14, 7, 0]) {
        *byte = u8::try_from((value >> shift) & 0x7f).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unsynchronisation_is_undone() {
        assert_eq!(
            remove_unsynchronisation(&[1, 0xFF, 0, 0, 0xFF, 0xFE, 0xFF, 0]),
            [1, 0xFF, 0, 0xFF, 0xFE, 0xFF]
        );
    }

    #[test]
    fn synchsafe_round_trips_and_rejects_plain_sizes() {
        assert_eq!(synchsafe(&to_synchsafe(2038).unwrap()), Some(2038));
        assert_eq!(synchsafe(&[0, 0, 0x02, 0x80]), None);
        assert_eq!(to_synchsafe(1 << 28), None);
    }

    fn frame(id: [u8; 4], format: u8, data: &[u8]) -> Vec<u8> {
        let mut out = id.to_vec();
        out.extend(to_synchsafe(data.len()).unwrap());
        out.extend([0, format]);
        out.extend(data);
        out
    }

    /// A tag with both faults, a data-length frame and some padding.
    fn faulty_tag() -> Vec<u8> {
        let mut frames = frame(*b"TPE1", UNSYNCHRONISED, b"\x01\xff\x00\xfeS\x00\x00");
        frames.extend(frame(
            *b"TIT2",
            UNSYNCHRONISED | HAS_DATA_LENGTH,
            b"\x00\x00\x00\x04\x00\xff\x00ab",
        ));
        frames.extend(frame(*b"TALB", 0, b"\x00plain"));
        let mut tag = b"ID3\x04\x00\x00".to_vec();
        tag.extend(to_synchsafe(frames.len() + 12).unwrap());
        tag.extend(frames);
        tag.extend([0; 12]);
        tag
    }

    const AUDIO: &[u8] = &[0xff, 0xfb, 0x90, 0x00, 0xff, 0x00, 0x00, 0xff, 7, 8, 9];

    /// A repair never reaches past the tag the header declares.
    fn assert_inside_the_tag(input: &[u8]) {
        if let Some(repaired) = repair_tag(input) {
            let declared = HEADER_LEN + synchsafe(&input[6..10]).unwrap();
            assert_eq!(repaired.len(), declared, "{input:02x?}");
            assert!(repaired.len() <= input.len(), "{input:02x?}");
        }
    }

    #[test]
    fn a_repair_replaces_the_tag_and_leaves_the_audio_bytes() {
        let tag = faulty_tag();
        let path = std::env::temp_dir().join(format!("fades-id3-audio-{}.mp3", std::process::id()));
        let file = [tag.as_slice(), AUDIO].concat();
        std::fs::write(&path, &file).unwrap();
        let repaired = repaired_file(&path);
        let on_disk = std::fs::read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        let repaired = repaired.unwrap();
        assert_eq!(on_disk, file, "the file itself is never touched");
        assert_eq!(repaired.len(), file.len());
        assert_eq!(&repaired[tag.len()..], AUDIO);
        assert_eq!(repair_tag(&repaired), None, "nothing left to mend");
    }

    #[test]
    fn a_tag_cut_short_anywhere_is_left_alone() {
        let tag = faulty_tag();
        for len in 0..tag.len() {
            assert_eq!(repair_tag(&tag[..len]), None, "cut at {len}");
        }
    }

    #[test]
    fn a_damaged_byte_anywhere_in_the_tag_never_reaches_past_it() {
        let file = [faulty_tag().as_slice(), AUDIO].concat();
        for at in 0..faulty_tag().len() {
            for value in [0x00, 0x01, 0x02, 0x0b, 0x3f, 0x7f, 0x80, 0xff] {
                let mut damaged = file.clone();
                damaged[at] = value;
                assert_inside_the_tag(&damaged);
            }
        }
    }

    #[test]
    fn frames_that_cannot_be_what_they_say_are_not_repaired_wrongly() {
        // A frame longer than the tag, with audio behind it to run into.
        let mut long = faulty_tag();
        long[HEADER_LEN + 7] = 0x7f;
        long.extend([0; 200]);
        assert_eq!(repair_tag(&long), None);
        // A data length announced on a frame too short to hold one.
        let short = frame(*b"TIT2", HAS_DATA_LENGTH | UNSYNCHRONISED, b"ab");
        assert_eq!(repair_frame(&short), None);
        // An empty unsynchronised frame only loses its flag.
        let empty = frame(*b"TIT2", UNSYNCHRONISED, b"");
        assert_eq!(repair_frame(&empty), Some(frame(*b"TIT2", 0, b"")));
    }
}

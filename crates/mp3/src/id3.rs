//! The `ID3v2.3` tag a recording starts with: its track list as chapters
//! (`CHAP`, listed by a `CTOC`) and as plain text (`USLT`, the lyrics: the
//! field made for text of several lines).
//!
//! The tag always takes [`ROOM`] bytes, padded with zeros. The file starts
//! with one that holds no list, so that the list, known at the end, goes in
//! without moving the audio; the tag's header never changes.

/// What the tag takes of the file, its header included: the chapters and the
/// text of a few hundred tracks.
pub(crate) const ROOM: usize = 64 * 1024;
const HEADER_LEN: usize = 10;
/// A `CTOC` counts its chapters in one byte.
const MOST_CHAPTERS: usize = 255;
const ENCODER: &str = "Fades";
/// The last line of a text that did not fit.
const MORE: &str = "...";

/// One chapter of a recording, in seconds from the file's start.
#[derive(Debug, Clone, PartialEq)]
pub struct Chapter {
    pub start_s: f64,
    pub end_s: f64,
    pub name: String,
}

/// The tag of [`ROOM`] bytes, and whether all of the list is in it. What
/// does not fit is left out: the end of the text first, then the last
/// chapters.
pub(crate) fn tag(chapters: &[Chapter], text: &str) -> (Vec<u8>, bool) {
    let mut out = b"ID3\x03\x00\x00".to_vec();
    out.extend(synchsafe(ROOM - HEADER_LEN));
    out.extend(frame(*b"TSSE", &text_body(ENCODER)));

    let mut kept = Vec::new();
    let mut kept_len = 0;
    for (n, chapter) in chapters.iter().enumerate().take(MOST_CHAPTERS) {
        let next = chapter_frame(n, chapter);
        if out.len() + contents_frame(n + 1).len() + kept_len + next.len() > ROOM {
            break;
        }
        kept_len += next.len();
        kept.push(next);
    }
    if !kept.is_empty() {
        out.extend(contents_frame(kept.len()));
        out.extend(kept.concat());
    }

    let fitting = shortened(text, ROOM - out.len());
    if let Some(text) = &fitting {
        out.extend(lyrics_frame(text));
    }
    let whole = kept.len() == chapters.len() && fitting.as_deref().unwrap_or_default() == text;
    out.resize(ROOM, 0);
    (out, whole)
}

/// `text`, or as many of its first lines as a lyrics frame of `room` bytes
/// holds; `None` when there are none.
fn shortened(text: &str, room: usize) -> Option<String> {
    if text.is_empty() {
        return None;
    }
    if lyrics_frame(text).len() <= room {
        return Some(text.to_owned());
    }
    let mut out = String::new();
    let mut left = room.checked_sub(lyrics_frame(MORE).len() + wide_extra(text))?;
    for line in text.lines() {
        let cost = encoded_len(line, text.is_ascii()) + encoded_len("\n", text.is_ascii());
        let Some(rest) = left.checked_sub(cost) else {
            break;
        };
        left = rest;
        out.push_str(line);
        out.push('\n');
    }
    (!out.is_empty()).then(|| out + MORE)
}

/// What a lyrics frame of [`MORE`] takes more when it is in UTF-16.
fn wide_extra(text: &str) -> usize {
    if text.is_ascii() {
        0
    } else {
        // Two byte order marks, a wider terminator, two bytes a character.
        2 + 2 + 1 + MORE.len()
    }
}

fn encoded_len(text: &str, ascii: bool) -> usize {
    if ascii {
        text.len()
    } else {
        text.encode_utf16().count() * 2
    }
}

/// A 28-bit size, seven bits to a byte.
fn synchsafe(size: usize) -> [u8; 4] {
    [21, 14, 7, 0].map(|shift| ((size >> shift) & 0x7f) as u8)
}

fn frame(id: [u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((body.len() as u32).to_be_bytes());
    out.extend([0, 0]);
    out.extend(body);
    out
}

/// `text` as version 2.3 has it: ASCII as it is, anything else in UTF-16
/// with its byte order mark (2.3 has no UTF-8).
fn encoded(text: &str, ascii: bool) -> Vec<u8> {
    if ascii {
        return text.as_bytes().to_vec();
    }
    let mut out = vec![0xff, 0xfe];
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    out
}

/// The body of a text frame: the encoding and the text.
fn text_body(text: &str) -> Vec<u8> {
    let ascii = text.is_ascii();
    let mut out = vec![u8::from(!ascii)];
    out.extend(encoded(text, ascii));
    out
}

fn lyrics_frame(text: &str) -> Vec<u8> {
    let ascii = text.is_ascii();
    let mut body = vec![u8::from(!ascii)];
    body.extend(b"eng");
    // An empty description, ended.
    body.extend(encoded("\0", ascii));
    body.extend(encoded(text, ascii));
    frame(*b"USLT", &body)
}

fn chapter_id(n: usize) -> Vec<u8> {
    format!("c{n}\0").into_bytes()
}

fn contents_frame(chapters: usize) -> Vec<u8> {
    const TOP_LEVEL_AND_ORDERED: u8 = 0b11;
    let mut body = b"toc\0".to_vec();
    body.extend([TOP_LEVEL_AND_ORDERED, chapters as u8]);
    body.extend((0..chapters).flat_map(chapter_id));
    frame(*b"CTOC", &body)
}

fn chapter_frame(n: usize, chapter: &Chapter) -> Vec<u8> {
    // No byte offsets: players go by the times.
    const NO_OFFSET: [u8; 4] = [0xff; 4];
    let ms = |seconds: f64| ((seconds * 1000.0).round() as u32).to_be_bytes();
    let mut body = chapter_id(n);
    body.extend(ms(chapter.start_s));
    body.extend(ms(chapter.end_s));
    body.extend([NO_OFFSET, NO_OFFSET].concat());
    body.extend(frame(*b"TIT2", &text_body(&chapter.name)));
    frame(*b"CHAP", &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chapters(n: usize, name: &str) -> Vec<Chapter> {
        (0..n)
            .map(|i| Chapter {
                start_s: i as f64,
                end_s: i as f64 + 1.0,
                name: format!("{name} {i}"),
            })
            .collect()
    }

    /// The frames of a tag as (id, body), up to the padding, which must be
    /// zeros to the tag's end.
    fn frames(tag: &[u8]) -> Vec<(String, Vec<u8>)> {
        assert_eq!(tag.len(), ROOM);
        assert_eq!(tag[..6], *b"ID3\x03\x00\x00");
        let size = tag[6..10].iter().fold(0, |n, &b| n << 7 | usize::from(b));
        assert_eq!(size, ROOM - HEADER_LEN);
        let mut at = HEADER_LEN;
        let mut out = Vec::new();
        while at < ROOM && tag[at] != 0 {
            let id = String::from_utf8(tag[at..at + 4].to_vec()).unwrap();
            let len = u32::from_be_bytes(tag[at + 4..at + 8].try_into().unwrap()) as usize;
            out.push((id, tag[at + 10..at + 10 + len].to_vec()));
            at += 10 + len;
        }
        assert!(tag[at..].iter().all(|&b| b == 0));
        out
    }

    fn count(frames: &[(String, Vec<u8>)], id: &str) -> usize {
        frames.iter().filter(|(i, _)| i == id).count()
    }

    #[test]
    fn a_tag_without_a_list_has_no_chapters_and_no_text() {
        let (tag, whole) = tag(&[], "");
        assert!(whole);
        assert_eq!(frames(&tag), [("TSSE".to_owned(), b"\0Fades".to_vec())]);
    }

    #[test]
    fn the_end_of_a_long_text_goes_before_any_chapter() {
        for word in ["Track", "Pi\u{f1}ata \u{6771}\u{4eac}"] {
            let lines: Vec<String> = (0..9000).map(|i| format!("0:00 {word} {i}")).collect();
            let (tag, whole) = tag(&chapters(100, word), &lines.join("\n"));
            assert!(!whole);
            let frames = frames(&tag);
            assert_eq!(count(&frames, "CHAP"), 100);
            let (_, lyrics) = frames.last().unwrap();
            let text = if word.is_ascii() {
                String::from_utf8(lyrics[5..].to_vec()).unwrap()
            } else {
                let units = lyrics[10..].as_chunks::<2>().0.iter();
                String::from_utf16(&units.map(|&b| u16::from_le_bytes(b)).collect::<Vec<_>>())
                    .unwrap()
            };
            let got: Vec<&str> = text.lines().collect();
            let (more, kept) = got.split_last().unwrap();
            assert_eq!(*more, MORE);
            assert!(kept.len() > 500, "{}", kept.len());
            assert_eq!(kept, &lines[..kept.len()]);
            // The next line would not have fitted.
            let used: usize = frames.iter().map(|(_, body)| body.len() + 10).sum();
            let next = encoded_len(&lines[kept.len()], word.is_ascii()) + 2;
            assert!(HEADER_LEN + used + next > ROOM, "{used}");
        }
    }

    #[test]
    fn chapters_past_the_room_or_the_count_are_left_out() {
        let (many, whole) = tag(&chapters(300, "Track"), "");
        assert!(!whole);
        let many = frames(&many);
        assert_eq!(count(&many, "CHAP"), MOST_CHAPTERS);
        assert_eq!(many[1].1[..6], *b"toc\0\x03\xff");

        let (long, whole) = tag(&chapters(100, &"x".repeat(1000)), "a line");
        assert!(!whole);
        let long = frames(&long);
        let kept = count(&long, "CHAP");
        assert!((50..100).contains(&kept), "{kept}");
        assert_eq!(usize::from(long[1].1[5]), kept, "the contents list them");

        let (none, whole) = tag(&chapters(1, &"x".repeat(ROOM)), &"y".repeat(ROOM));
        assert!(!whole);
        assert_eq!(frames(&none).len(), 1);
    }
}

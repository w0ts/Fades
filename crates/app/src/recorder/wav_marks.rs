//! The chunks that carry a recording's track list after a WAV file's audio:
//! `cue ` with a marker where each chapter starts, `LIST adtl` with the
//! markers' names, and `LIST INFO` with the list as text (`ICMT`, the
//! comment) and what made the file (`ISFT`).
//!
//! The format names no encoding for text. It is UTF-8 here: ASCII stays the
//! same in it, and it holds every name. A program that takes a name for
//! Windows-1252 (the Mac's own audio library does) shows other characters
//! for the letters outside ASCII, or no name; the marker stays.

use fades_library::tags::RECORDER_SOFTWARE;

use crate::track_list::embedded::Embedded;

/// The chunks, each of an even length; none without a list.
pub(super) fn chunks(list: &Embedded, rate: u32) -> Vec<u8> {
    if *list == Embedded::default() {
        return Vec::new();
    }
    let ids = 1u32..;
    let mut cue = (list.chapters.len() as u32).to_le_bytes().to_vec();
    let mut names = b"adtl".to_vec();
    for (id, chapter) in ids.zip(&list.chapters) {
        let frame = (chapter.start_s * f64::from(rate)).round() as u32;
        cue.extend(id.to_le_bytes());
        cue.extend(frame.to_le_bytes());
        cue.extend(b"data");
        // Where the data chunk and the block start: there is only one.
        cue.extend([0; 8]);
        cue.extend(frame.to_le_bytes());
        let label = [&id.to_le_bytes()[..], &ended(&chapter.name)].concat();
        names.extend(chunk(*b"labl", &label));
    }
    let mut info = b"INFO".to_vec();
    info.extend(chunk(*b"ISFT", &ended(RECORDER_SOFTWARE)));
    info.extend(chunk(*b"ICMT", &ended(&list.text)));
    [
        chunk(*b"cue ", &cue),
        chunk(*b"LIST", &names),
        chunk(*b"LIST", &info),
    ]
    .concat()
}

/// The text with the zero that ends it.
fn ended(text: &str) -> Vec<u8> {
    [text.as_bytes(), &[0]].concat()
}

/// A chunk, followed by a zero when its body is of an odd length (its size
/// does not count it).
fn chunk(id: [u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = id.to_vec();
    out.extend((body.len() as u32).to_le_bytes());
    out.extend(body);
    if !body.len().is_multiple_of(2) {
        out.push(0);
    }
    out
}

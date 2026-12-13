use std::io::Cursor;

use super::*;

/// The bytes the spans of `file` cover, joined; `None` for an unknown format.
fn audio(file: &[u8]) -> Option<Vec<u8>> {
    let spans = audio_spans(&mut Cursor::new(file)).unwrap()?;
    let mut out = Vec::new();
    let mut end = 0;
    for span in spans {
        assert!(
            span.start >= end && span.start <= span.end,
            "in order, apart"
        );
        end = span.end;
        out.extend_from_slice(&file[span.start as usize..span.end as usize]);
    }
    Some(out)
}

fn syncsafe(n: usize) -> [u8; 4] {
    std::array::from_fn(|i| ((n >> (7 * (3 - i))) & 0x7f) as u8)
}

/// An `ID3v2` tag holding `body` (with a footer when `footer`).
fn id3v2(body: &[u8], footer: bool) -> Vec<u8> {
    let mut out = b"ID3\x04\x00".to_vec();
    out.push(if footer { 0x10 } else { 0 });
    out.extend(syncsafe(body.len()));
    out.extend_from_slice(body);
    if footer {
        out.extend_from_slice(b"3DI\x04\x00\x10");
        out.extend(syncsafe(body.len()));
    }
    out
}

fn id3v1(title: &str) -> Vec<u8> {
    let mut out = b"TAG".to_vec();
    out.extend(title.bytes());
    out.resize(128, 0);
    out
}

fn ape(items: &[u8], header: bool) -> Vec<u8> {
    let size = (items.len() + 32) as u32;
    let block = |flags: u32| {
        let mut b = b"APETAGEX".to_vec();
        b.extend(2000u32.to_le_bytes());
        b.extend(size.to_le_bytes());
        b.extend(1u32.to_le_bytes());
        b.extend(flags.to_le_bytes());
        b.extend([0; 8]);
        b
    };
    let mut out = if header {
        block(0xa000_0000)
    } else {
        Vec::new()
    };
    out.extend_from_slice(items);
    out.extend(block(if header { 0x8000_0000 } else { 0 }));
    out
}

fn lyrics2(text: &str) -> Vec<u8> {
    let mut out = b"LYRICSBEGIN".to_vec();
    out.extend(text.bytes());
    let size = out.len();
    out.extend(format!("{size:06}LYRICS200").bytes());
    out
}

fn lyrics1(text: &str) -> Vec<u8> {
    let mut out = b"LYRICSBEGIN".to_vec();
    out.extend(text.bytes());
    out.extend(b"LYRICSEND");
    out
}

/// MPEG-1 Layer III frames (128 kbit/s, 44.1 kHz) filled with `fill`.
fn frames(n: usize, fill: u8) -> Vec<u8> {
    let mut out = Vec::new();
    for _ in 0..n {
        let mut f = vec![fill; 417];
        f[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
        out.extend(f);
    }
    out
}

/// A header frame (`Info`) with `note` somewhere in it.
fn info_frame(note: u8) -> Vec<u8> {
    let mut f = vec![0; 417];
    f[..4].copy_from_slice(&[0xff, 0xfb, 0x90, 0x00]);
    f[36..40].copy_from_slice(b"Info");
    f[300] = note;
    f
}

fn join(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

#[test]
fn an_mp3_s_audio_is_the_same_whatever_its_tags() {
    let music = frames(5, 7);
    let plain = audio(&music).unwrap();
    assert_eq!(plain, music);
    let header = info_frame(1);
    let variants = [
        join(&[&id3v2(b"title one", false), &header, &music]),
        join(&[&id3v2(&[0; 900], true), &header, &music, &id3v1("x")]),
        join(&[&id3v2(b"a", false), &[0; 33], &info_frame(2), &music]),
        join(&[&header, &music, &ape(b"items", true), &id3v1("y")]),
        join(&[&header, &music, &ape(b"other items", false)]),
        join(&[&header, &music, &lyrics2("words"), &id3v1("z")]),
        join(&[&header, &music, &lyrics1("old words")]),
        join(&[&header, &music, &id3v2(b"appended", true)]),
        join(&[
            &id3v2(b"one", false),
            &id3v2(b"two", false),
            &header,
            &music,
            &vec![b'x'; 227 - 4]
                .iter()
                .copied()
                .fold(b"TAG+".to_vec(), |mut v, b| {
                    v.push(b);
                    v
                }),
            &id3v1("e"),
        ]),
    ];
    for (i, file) in variants.iter().enumerate() {
        assert_eq!(audio(file).as_ref(), Some(&music), "variant {i}");
    }
    assert_ne!(audio(&frames(5, 8)), Some(music), "other audio");
}

#[test]
fn a_flac_s_audio_is_the_frames_after_its_metadata() {
    let streaminfo = {
        let mut b = vec![0x00, 0, 0, 34];
        b.extend([1; 34]);
        b
    };
    let block = |kind: u8, last: bool, body: &[u8]| {
        let mut b = vec![kind | if last { 0x80 } else { 0 }];
        b.extend(&(body.len() as u32).to_be_bytes()[1..]);
        b.extend_from_slice(body);
        b
    };
    let music = vec![0xff, 0xf8, 9, 9, 9, 9];
    let mut last_info = streaminfo.clone();
    last_info[0] |= 0x80;
    let plain = join(&[b"fLaC", &last_info, &music]);
    let tagged = join(&[
        b"fLaC",
        &streaminfo,
        &block(4, false, b"comments"),
        &block(1, true, &[0; 500]),
        &music,
    ]);
    let wrapped = join(&[&id3v2(b"t", false), &tagged, &id3v1("t")]);
    for file in [&plain, &tagged, &wrapped] {
        assert_eq!(audio(file).as_ref(), Some(&music));
    }
    let broken = join(&[b"fLaC", &block(4, false, b"c"), &[0x01, 0xff, 0xff]]);
    assert_eq!(audio(&broken), None, "blocks past the end");
}

/// An Ogg page of stream 7 holding `packets` (the first continuing one when
/// `continued`).
fn page(seq: u32, continued: bool, packets: &[&[u8]], open_end: bool) -> Vec<u8> {
    let mut out = b"OggS\x00".to_vec();
    out.push(u8::from(continued));
    out.extend([0; 8]);
    out.extend(7u32.to_le_bytes());
    out.extend(seq.to_le_bytes());
    out.extend(seq.wrapping_mul(2_654_435_761).to_le_bytes());
    let mut table = Vec::new();
    for (i, p) in packets.iter().enumerate() {
        let mut left = p.len();
        while left >= 255 {
            table.push(255u8);
            left -= 255;
        }
        if !(open_end && i == packets.len() - 1) {
            table.push(left as u8);
        }
    }
    out.push(table.len() as u8);
    out.extend(table);
    for p in packets {
        out.extend_from_slice(p);
    }
    out
}

fn opus_file(tags: &[u8]) -> Vec<u8> {
    let head = b"OpusHead\x01\x02\x38\x01\x80\xbb\x00\x00\x00\x00\x00".to_vec();
    let mut comment = b"OpusTags".to_vec();
    comment.extend_from_slice(tags);
    // A long comment header goes over two pages.
    let (first, rest) = comment.split_at(comment.len().min(255 * 2));
    let mut out = page(0, false, &[&head], false);
    let mut seq = 1;
    if rest.is_empty() {
        out.extend(page(seq, false, &[first], false));
    } else {
        out.extend(page(seq, false, &[first], true));
        seq += 1;
        out.extend(page(seq, true, &[rest], false));
    }
    out.extend(page(seq + 1, false, &[&[0xfc, 1, 2], &[0xfc, 3]], false));
    out.extend(page(seq + 2, false, &[&[0xfc; 300]], false));
    out
}

#[test]
fn an_ogg_s_audio_leaves_out_the_comment_header_and_the_page_framing() {
    let short = audio(&opus_file(b"short")).unwrap();
    let long = audio(&opus_file(&[b'x'; 700])).unwrap();
    assert_eq!(short, long, "a comment header over more pages");
    let mut with_v1 = opus_file(b"short");
    with_v1.extend(id3v1("appended"));
    assert_eq!(audio(&with_v1).unwrap(), short, "a tag after the pages");
    assert!(short.starts_with(b"OpusHead"), "the stream header counts");
    assert!(short.ends_with(&[0xfc; 300]));
    assert!(!short.windows(8).any(|w| w == b"OpusTags"));
    let mut other = opus_file(b"short");
    let n = other.len();
    other[n - 1] = 0;
    assert_ne!(audio(&other).unwrap(), short, "other audio");
}

fn mp4_box(name: [u8; 4], body: &[u8]) -> Vec<u8> {
    let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
    out.extend_from_slice(&name);
    out.extend_from_slice(body);
    out
}

#[test]
fn an_mp4_s_audio_is_its_mdat_payload_wherever_the_tags_are() {
    let ftyp = mp4_box(*b"ftyp", b"M4A \0\0\0\0M4A ");
    let mdat = mp4_box(*b"mdat", &[5; 64]);
    let before = join(&[&ftyp, &mp4_box(*b"moov", b"udta title"), &mdat]);
    let after = join(&[
        &ftyp,
        &mdat,
        &mp4_box(*b"moov", b"udta a much longer title"),
    ]);
    let large = {
        let mut b = 1u32.to_be_bytes().to_vec();
        b.extend(b"mdat");
        b.extend(80u64.to_be_bytes());
        b.extend([5; 64]);
        join(&[&ftyp, &b, &mp4_box(*b"free", &[0; 10])])
    };
    for file in [&before, &after, &large] {
        assert_eq!(audio(file).unwrap(), vec![5; 64]);
    }
    assert_eq!(audio(&join(&[&ftyp, &mp4_box(*b"moov", b"")])), None);
}

#[test]
fn a_wav_or_aiff_s_audio_is_its_sound_chunk() {
    let le_chunk = |id: &[u8; 4], body: &[u8]| {
        let mut c = id.to_vec();
        c.extend((body.len() as u32).to_le_bytes());
        c.extend_from_slice(body);
        if body.len() % 2 == 1 {
            c.push(0);
        }
        c
    };
    let riff = |chunks: &[Vec<u8>]| join(&[b"RIFF\0\0\0\0WAVE", &chunks.concat()]);
    let fmt = le_chunk(b"fmt ", &[1; 16]);
    let data = le_chunk(b"data", &[3; 40]);
    let plain = riff(&[fmt.clone(), data.clone()]);
    let tagged = riff(&[
        fmt.clone(),
        le_chunk(b"LIST", b"odd"),
        data.clone(),
        le_chunk(b"id3 ", &id3v2(b"x", false)),
    ]);
    for file in [&plain, &tagged] {
        assert_eq!(audio(file).unwrap(), vec![3; 40]);
    }
    let be_chunk = |id: &[u8; 4], body: &[u8]| {
        let mut c = id.to_vec();
        c.extend((body.len() as u32).to_be_bytes());
        c.extend_from_slice(body);
        c
    };
    let aiff = join(&[
        b"FORM\0\0\0\0AIFF",
        &be_chunk(b"COMM", &[0; 18]),
        &be_chunk(b"ID3 ", b"tags"),
        &be_chunk(b"SSND", &[4; 20]),
    ]);
    assert_eq!(audio(&aiff).unwrap(), vec![4; 20]);
}

#[test]
fn other_files_are_not_known() {
    assert_eq!(audio(b"just some text"), None);
    assert_eq!(audio(b""), None);
    assert_eq!(spans_len(&[0..4, 10..12]), 6);
}

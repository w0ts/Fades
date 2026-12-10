// SPDX-License-Identifier: GPL-3.0-only
//
// A minimal WAV reader for the opt-in tests on recordings of timecode
// records (also included by the engine's margin test). Part of the
// timecode crate (see src/lib.rs): GPL-3.0-only.

/// The picked channels of a PCM or float WAV file, as f32.
pub struct Wav {
    pub rate: u32,
    pub channels: Vec<Vec<f32>>,
}

fn u16_at(b: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([b[at], b[at + 1]])
}

fn u32_at(b: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([b[at], b[at + 1], b[at + 2], b[at + 3]])
}

/// One sample of `bytes` (little endian) as f32.
fn sample(bytes: &[u8], float: bool) -> f32 {
    match (bytes.len(), float) {
        (2, false) => f32::from(i16::from_le_bytes([bytes[0], bytes[1]])) / 32_768.0,
        (3, false) => {
            let v = i32::from_le_bytes([0, bytes[0], bytes[1], bytes[2]]) >> 8;
            v as f32 / 8_388_608.0
        }
        (4, false) => {
            let v = i32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
            (f64::from(v) / 2_147_483_648.0) as f32
        }
        (4, true) => f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]),
        _ => panic!("unsupported sample format"),
    }
}

/// The channels `picks` (0-based) of the WAV file in `bytes`.
pub fn read_wav(bytes: &[u8], picks: &[usize]) -> Wav {
    assert!(bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WAVE");
    let (mut at, mut fmt, mut data) = (12, None, None);
    while at + 8 <= bytes.len() {
        let size = u32_at(bytes, at + 4) as usize;
        let body = &bytes[at + 8..(at + 8 + size).min(bytes.len())];
        match &bytes[at..at + 4] {
            b"fmt " => fmt = Some(body),
            b"data" => data = Some(body),
            _ => {}
        }
        at += 8 + size + (size & 1);
    }
    let (fmt, data) = (fmt.expect("no fmt chunk"), data.expect("no data chunk"));
    let mut tag = u16_at(fmt, 0);
    if tag == 0xfffe {
        tag = u16_at(fmt, 24); // the extensible format's sub-format
    }
    let count = usize::from(u16_at(fmt, 2));
    let rate = u32_at(fmt, 4);
    let width = usize::from(u16_at(fmt, 14) / 8);
    assert!(tag == 1 || tag == 3, "format tag {tag}");
    assert!(
        picks.iter().all(|&c| c < count),
        "the file has {count} channels"
    );
    let frames = data.len() / (width * count);
    let mut channels = vec![Vec::with_capacity(frames); picks.len()];
    for frame in data.chunks_exact(width * count) {
        for (out, &c) in channels.iter_mut().zip(picks) {
            out.push(sample(&frame[c * width..(c + 1) * width], tag == 3));
        }
    }
    Wav { rate, channels }
}

/// The channels named by the environment variable `name` ("2,3"), or
/// `0,1`.
pub fn channels_from_env(name: &str) -> Vec<usize> {
    let picks: Vec<usize> = std::env::var(name)
        .unwrap_or_else(|_| "0,1".into())
        .split(',')
        .map(|c| {
            c.trim()
                .parse()
                .unwrap_or_else(|_| panic!("{name}: two numbers"))
        })
        .collect();
    assert_eq!(picks.len(), 2, "{name}: two numbers");
    picks
}

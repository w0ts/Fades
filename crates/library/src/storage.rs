use std::path::{Path, PathBuf};

use base64::Engine as _;

pub fn hash(data: &[u8]) -> [u32; 4] {
    let mut hasher = Hasher::new();
    hasher.update(data);
    hasher.finish()
}

/// [`hash`] of data that comes in pieces (a file read a buffer at a
/// time): the same value as the pieces joined.
#[derive(Debug, Clone)]
pub struct Hasher {
    state: [u32; 4],
    /// The start of a block still to fill.
    pending: [u8; 64],
    filled: usize,
}

impl Default for Hasher {
    fn default() -> Self {
        Self::new()
    }
}

impl Hasher {
    pub fn new() -> Self {
        Self {
            state: [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476],
            pending: [0; 64],
            filled: 0,
        }
    }

    pub fn update(&mut self, mut data: &[u8]) {
        if self.filled > 0 {
            let take = (64 - self.filled).min(data.len());
            self.pending[self.filled..self.filled + take].copy_from_slice(&data[..take]);
            self.filled += take;
            data = &data[take..];
            if self.filled < 64 {
                return;
            }
            let block = self.pending;
            compress(&mut self.state, &block);
            self.filled = 0;
        }
        let (blocks, rest) = data.as_chunks::<64>();
        for block in blocks {
            compress(&mut self.state, block);
        }
        self.pending[..rest.len()].copy_from_slice(rest);
        self.filled = rest.len();
    }

    /// The last block, zero-filled (always one, even empty), then the value.
    pub fn finish(mut self) -> [u32; 4] {
        let mut last = [0u8; 64];
        last[..self.filled].copy_from_slice(&self.pending[..self.filled]);
        compress(&mut self.state, &last);
        self.state
    }
}

/// The hash of the file at `path`, read a buffer at a time.
pub fn file_hash(path: &Path) -> std::io::Result<[u32; 4]> {
    use std::io::Read as _;
    let mut file = std::fs::File::open(path)?;
    let mut buffer = vec![0u8; 1 << 20];
    let mut hasher = Hasher::new();
    loop {
        match file.read(&mut buffer) {
            Ok(0) => return Ok(hasher.finish()),
            Ok(n) => hasher.update(&buffer[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
}

/// MD5's round constants, `|sin(i + 1)| · 2³²`, worked out once.
static ROUND: std::sync::LazyLock<[u32; 64]> = std::sync::LazyLock::new(|| {
    std::array::from_fn(|i| ((i as f64 + 1.0).sin().abs() * 4_294_967_296.0) as u32)
});

/// Which word of the block each of the 64 steps adds.
const WORD: [usize; 64] = {
    let mut at = [0; 64];
    let mut i = 0;
    while i < 64 {
        at[i] = match i / 16 {
            0 => i,
            1 => (5 * i + 1) % 16,
            2 => (3 * i + 5) % 16,
            _ => (7 * i) % 16,
        };
        i += 1;
    }
    at
};

const SHIFTS: [[u32; 4]; 4] = [
    [7, 12, 17, 22],
    [5, 9, 14, 20],
    [4, 11, 16, 23],
    [6, 10, 15, 21],
];

/// The 16 steps of `ROUND`, each mixing with `mix(b, c, d)`.
#[allow(clippy::many_single_char_names)]
fn steps<const ROUND_NO: usize>(
    abcd: &mut [u32; 4],
    words: &[u32; 16],
    round: &[u32; 64],
    mix: impl Fn(u32, u32, u32) -> u32,
) {
    let [mut a, mut b, mut c, mut d] = *abcd;
    for j in 0..16 {
        let i = ROUND_NO * 16 + j;
        let rotated = a
            .wrapping_add(mix(b, c, d))
            .wrapping_add(round[i])
            .wrapping_add(words[WORD[i]])
            .rotate_left(SHIFTS[ROUND_NO][j % 4]);
        (a, d, c) = (d, c, b);
        b = b.wrapping_add(rotated);
    }
    *abcd = [a, b, c, d];
}

fn compress(state: &mut [u32; 4], block: &[u8; 64]) {
    let words: [u32; 16] = std::array::from_fn(|i| {
        u32::from_le_bytes([
            block[4 * i],
            block[4 * i + 1],
            block[4 * i + 2],
            block[4 * i + 3],
        ])
    });
    let round = &*ROUND;
    let mut abcd = *state;
    steps::<0>(&mut abcd, &words, round, |b, c, d| (b & c) | (!b & d));
    steps::<1>(&mut abcd, &words, round, |b, c, d| (d & b) | (!d & c));
    steps::<2>(&mut abcd, &words, round, |b, c, d| b ^ c ^ d);
    steps::<3>(&mut abcd, &words, round, |b, c, d| c ^ (b | !d));
    for (s, v) in state.iter_mut().zip(abcd) {
        *s = s.wrapping_add(v);
    }
}

pub fn file_name(hash: [u32; 4]) -> (String, String) {
    const LETTERS: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ012345";
    let name = hash
        .iter()
        .flat_map(|w| (0..7).map(move |k| LETTERS[((w >> (5 * k)) & 31) as usize] as char))
        .collect();
    (format!("{:03}", hash[0] & 0x7f), name)
}

pub fn track_hash(audio_id: Option<&str>, file: &Path) -> std::io::Result<[u32; 4]> {
    if let Some(bytes) = audio_id.and_then(|id| {
        base64::engine::general_purpose::STANDARD
            .decode(id.trim())
            .ok()
    }) {
        let mut id = [0u8; 256];
        let n = bytes.len().min(id.len());
        id[..n].copy_from_slice(&bytes[..n]);
        return Ok(hash(&id));
    }
    file_hash(file)
}

pub fn hash_text(hash: [u32; 4]) -> String {
    format!(
        "{:08x}{:08x}{:08x}{:08x}",
        hash[0], hash[1], hash[2], hash[3]
    )
}

pub fn parse_hash(text: &str) -> Option<[u32; 4]> {
    if text.len() != 32 {
        return None;
    }
    let word = |i: usize| u32::from_str_radix(text.get(8 * i..8 * i + 8)?, 16).ok();
    Some([word(0)?, word(1)?, word(2)?, word(3)?])
}

pub fn stem_file(base: &Path, hash: [u32; 4]) -> PathBuf {
    let (folder, name) = file_name(hash);
    base.join(folder).join(format!("{name}.stem.mp4"))
}

pub fn own_stem_file(base: &Path, hash: [u32; 4]) -> PathBuf {
    let (folder, name) = file_name(hash);
    base.join(folder)
        .join(format!("{name}.{}", fades_formats::bstem::EXTENSION))
}

/// Where [`own_stem_file`] was written under the app's earlier name (the
/// earlier extension): still looked for, never written.
pub fn earlier_own_stem_file(base: &Path, hash: [u32; 4]) -> PathBuf {
    let (folder, name) = file_name(hash);
    base.join(folder).join(format!(
        "{name}.{}",
        fades_formats::bstem::EARLIER_EXTENSION
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_compression_is_md5s() {
        let mut state = [0x6745_2301, 0xefcd_ab89, 0x98ba_dcfe, 0x1032_5476];
        let mut block = [0u8; 64];
        block[0] = 0x80;
        compress(&mut state, &block);
        let digest: Vec<u8> = state.iter().flat_map(|w| w.to_le_bytes()).collect();
        let expected: Vec<u8> = (0..16)
            .map(|k| {
                u8::from_str_radix(&"d41d8cd98f00b204e9800998ecf8427e"[2 * k..2 * k + 2], 16)
                    .unwrap()
            })
            .collect();
        assert_eq!(digest, expected, "MD5 of nothing");
    }

    /// Bytes 0, 1, 2… wrapping at 251, `n` of them.
    fn counting(n: usize) -> Vec<u8> {
        (0..n).map(|i| (i % 251) as u8).collect()
    }

    #[test]
    fn hashes_keep_their_values() {
        // Stems are filed under these: a change would lose every stem made.
        let got: Vec<String> = [0, 1, 63, 64, 65, 1000, 300_001]
            .iter()
            .map(|&n| hash_text(hash(&counting(n))))
            .collect();
        let want = [
            "031f1dac6ea58ed01fab67b774317791",
            "031f1dac6ea58ed01fab67b774317791",
            "ab943b83abc83b1e9e9d6683d710ae8d",
            "88464548d3612e15303bb4bc30c83bc3",
            "e339c1c82f2cfb76343d0fc880814867",
            "60480accaaa197cdc43e8aed09294b80",
            "12f696183d77c6ef5ec20c19b14ae4ca",
        ];
        assert_eq!(got, want);
    }

    #[test]
    fn data_hashed_in_pieces_hashes_as_one() {
        let data = counting(10_000);
        for cut in [0, 1, 63, 64, 65, 4096, 9_999, 10_000] {
            for step in [1, 7, 64, 1000] {
                let mut h = Hasher::new();
                h.update(&data[..cut]);
                for piece in data[cut..].chunks(step) {
                    h.update(piece);
                }
                assert_eq!(h.finish(), hash(&data), "cut {cut}, step {step}");
            }
        }
    }

    #[test]
    fn hashes_round_trip_as_text() {
        let h = [1, 0xdead_beef, 0, u32::MAX];
        assert_eq!(parse_hash(&hash_text(h)), Some(h));
        assert_eq!(parse_hash("xyz"), None);
    }

    #[test]
    fn names_follow_the_layout() {
        let (folder, name) = file_name([0x0000_0081, 0, 0, u32::MAX]);
        assert_eq!(folder, "001");
        assert_eq!(name.len(), 28);
        assert!(name.starts_with("BEAAAAA"), "{name}");
        assert!(name.ends_with("555555D"), "{name}");
        let base = Path::new("/stems");
        assert_eq!(
            stem_file(base, [5, 0, 0, 0]),
            Path::new("/stems/005/FAAAAAAAAAAAAAAAAAAAAAAAAAAA.stem.mp4")
        );
        assert_eq!(
            own_stem_file(base, [5, 0, 0, 0]),
            Path::new("/stems/005/FAAAAAAAAAAAAAAAAAAAAAAAAAAA.fstem")
        );
        assert_eq!(
            earlier_own_stem_file(base, [5, 0, 0, 0]),
            Path::new("/stems/005/FAAAAAAAAAAAAAAAAAAAAAAAAAAA.bstem")
        );
    }

    #[test]
    fn the_audio_id_decides_and_files_without_one_use_their_contents() {
        let dir = std::env::temp_dir().join(format!("fades-storage-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a.mp3");
        std::fs::write(&file, b"some audio").unwrap();
        let id = base64::engine::general_purpose::STANDARD.encode([7u8; 256]);
        let by_id = track_hash(Some(&id), &file).unwrap();
        assert_eq!(by_id, hash(&[7u8; 256]));
        assert_eq!(track_hash(None, &file).unwrap(), hash(b"some audio"));
        assert_eq!(
            track_hash(Some("not base64!"), &file).unwrap(),
            hash(b"some audio")
        );
        assert!(track_hash(None, &dir.join("missing")).is_err());
        let _ = std::fs::remove_dir_all(dir);
    }
}

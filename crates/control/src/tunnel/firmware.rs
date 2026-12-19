//! The bridge box's firmware as the board's loader takes it: an Intel HEX
//! file read into a flash image, then cut into the blocks the loader writes.
//! Pure, so the flasher's I/O (`flash`) stays thin.

/// Flash of the Teensy 4.1 the loader can write.
pub const FLASH_SIZE: usize = 8_126_464;
/// Bytes of flash in one write.
pub const BLOCK_SIZE: usize = 1024;
/// Bytes before the data in one write: the address, then padding.
pub const BLOCK_HEADER: usize = 64;
/// Where the board maps its flash; HEX files use these addresses.
const FLASH_BASE: u32 = 0x6000_0000;

/// The box's firmware that comes with the app (built with
/// `RELEASE=1 firmware/bridge/teensy/build.sh`), and its version. The file
/// is left out on a phone or tablet, which cannot install it.
#[cfg(not(target_os = "ios"))]
pub const BUNDLED_HEX: &str =
    include_str!("../../../../firmware/bridge/release/bridge-teensy41.hex");
pub const BUNDLED_VERSION: [u8; 3] = [0, 2, 1];

/// What a box's firmware is, next to the one that comes with the app.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Offer {
    /// Older: the app offers to install its own.
    Update,
    Current,
    /// Newer than the app's: nothing to offer.
    Newer,
}

#[must_use]
pub fn offer(on_box: [u8; 3]) -> Offer {
    match on_box.cmp(&BUNDLED_VERSION) {
        std::cmp::Ordering::Less => Offer::Update,
        std::cmp::Ordering::Equal => Offer::Current,
        std::cmp::Ordering::Greater => Offer::Newer,
    }
}

/// A firmware image: the bytes, and which of them the file set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image {
    bytes: Vec<u8>,
    set: Vec<bool>,
}

/// Why a HEX file was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HexError {
    /// A line that is not a HEX record (1-based line number).
    Malformed(usize),
    /// A line whose checksum does not match.
    Checksum(usize),
    /// Data outside the board's flash.
    OutOfRange(usize),
    /// No data at all.
    Empty,
}

impl std::fmt::Display for HexError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Malformed(n) => write!(f, "line {n} is not a HEX record"),
            Self::Checksum(n) => write!(f, "line {n} has a wrong checksum"),
            Self::OutOfRange(n) => write!(f, "line {n} writes outside the board's flash"),
            Self::Empty => write!(f, "the file holds no firmware"),
        }
    }
}

fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

impl Image {
    /// Reads an Intel HEX file for the board.
    ///
    /// # Errors
    /// When a line is malformed, fails its checksum, or writes outside the flash.
    pub fn from_hex(text: &str) -> Result<Self, HexError> {
        let mut image = Self {
            bytes: vec![0xFF; FLASH_SIZE],
            set: vec![false; FLASH_SIZE],
        };
        let mut base: u32 = 0;
        let mut any = false;
        for (i, line) in text.lines().enumerate() {
            let n = i + 1;
            let line = line.trim();
            if line.is_empty() {
                continue;
            }
            let record = line
                .strip_prefix(':')
                .and_then(hex_bytes)
                .ok_or(HexError::Malformed(n))?;
            let [len, hi, lo, kind, rest @ ..] = record.as_slice() else {
                return Err(HexError::Malformed(n));
            };
            if rest.len() != usize::from(*len) + 1 {
                return Err(HexError::Malformed(n));
            }
            if record.iter().fold(0u8, |a, b| a.wrapping_add(*b)) != 0 {
                return Err(HexError::Checksum(n));
            }
            let data = &rest[..usize::from(*len)];
            match kind {
                0 => {
                    let at = base.wrapping_add(u32::from(u16::from_be_bytes([*hi, *lo])));
                    let at = at.checked_sub(FLASH_BASE).unwrap_or(at);
                    let start = usize::try_from(at).map_err(|_| HexError::OutOfRange(n))?;
                    let end = start + data.len();
                    if end > FLASH_SIZE {
                        return Err(HexError::OutOfRange(n));
                    }
                    image.bytes[start..end].copy_from_slice(data);
                    image.set[start..end].fill(true);
                    any |= !data.is_empty();
                }
                1 => break,
                2 => {
                    let [a, b] = data else {
                        return Err(HexError::Malformed(n));
                    };
                    base = u32::from(u16::from_be_bytes([*a, *b])) << 4;
                }
                4 => {
                    let [a, b] = data else {
                        return Err(HexError::Malformed(n));
                    };
                    base = u32::from(u16::from_be_bytes([*a, *b])) << 16;
                }
                3 | 5 => {}
                _ => return Err(HexError::Malformed(n)),
            }
        }
        if any { Ok(image) } else { Err(HexError::Empty) }
    }

    /// The writes the loader needs, in order: the first block always (it
    /// erases the flash), then every block the file sets that is not blank.
    #[must_use]
    pub fn writes(&self) -> Vec<Vec<u8>> {
        (0..FLASH_SIZE)
            .step_by(BLOCK_SIZE)
            .filter(|&at| {
                let range = at..at + BLOCK_SIZE;
                at == 0
                    || (self.set[range.clone()].iter().any(|&s| s)
                        && self.bytes[range].iter().any(|&b| b != 0xFF))
            })
            .map(|at| block(at, &self.bytes[at..at + BLOCK_SIZE]))
            .collect()
    }
}

/// One write: the address in its first three bytes, the data after the header.
#[must_use]
pub fn block(at: usize, data: &[u8]) -> Vec<u8> {
    let mut out = vec![0; BLOCK_HEADER + BLOCK_SIZE];
    out[..3].copy_from_slice(&at.to_le_bytes()[..3]);
    let n = data.len().min(BLOCK_SIZE);
    out[BLOCK_HEADER..BLOCK_HEADER + n].copy_from_slice(&data[..n]);
    out
}

/// The write that ends the loading and starts the new firmware.
#[must_use]
pub fn boot() -> Vec<u8> {
    let mut out = vec![0; BLOCK_HEADER + BLOCK_SIZE];
    out[..3].fill(0xFF);
    out
}

#[cfg(test)]
#[path = "firmware_tests.rs"]
mod tests;

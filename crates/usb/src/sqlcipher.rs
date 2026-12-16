//! `SQLCipher` 4 page encryption at its default settings, for `exportLibrary.db`:
//! AES-256-CBC per 4096-byte page with a random IV, a per-page HMAC-SHA512 over the
//! ciphertext, the IV and the page number, keys from PBKDF2-HMAC-SHA512 (256 000 rounds,
//! 2 for the HMAC key) and the 16-byte salt in place of the file's first bytes.
//!
//! The plain database must already reserve [`RESERVE`] bytes at the end of every page: see
//! [`blank_database`].

use aes::Aes256;
use cbc::cipher::{BlockEncryptMut, KeyIvInit, block_padding::NoPadding};
use hmac::{Hmac, Mac};
use sha2::Sha512;

use crate::{Result, format_error};

pub const PAGE_SIZE: usize = 4096;
pub const SALT_LEN: usize = 16;
const IV_LEN: usize = 16;
const HMAC_LEN: usize = 64;
/// IV and HMAC at the end of every page.
pub const RESERVE: usize = IV_LEN + HMAC_LEN;
pub const KDF_ITERATIONS: u32 = 256_000;
const HMAC_KDF_ITERATIONS: u32 = 2;
const HMAC_SALT_MASK: u8 = 0x3a;

/// An empty SQLite database of one page that reserves [`RESERVE`] bytes a page; SQLite
/// keeps that reserve for every page it adds.
pub fn blank_database() -> Vec<u8> {
    let mut page = vec![0u8; PAGE_SIZE];
    page[..16].copy_from_slice(b"SQLite format 3\0");
    page[16..18].copy_from_slice(&(PAGE_SIZE as u16).to_be_bytes());
    page[18] = 1;
    page[19] = 1;
    page[20] = RESERVE as u8;
    page[21] = 64;
    page[22] = 32;
    page[23] = 32;
    page[24..28].copy_from_slice(&1u32.to_be_bytes()); // change counter
    page[28..32].copy_from_slice(&1u32.to_be_bytes()); // pages
    page[44..48].copy_from_slice(&4u32.to_be_bytes()); // schema format
    page[56..60].copy_from_slice(&1u32.to_be_bytes()); // UTF-8
    page[92..96].copy_from_slice(&1u32.to_be_bytes()); // version valid for
    page[96..100].copy_from_slice(&3_046_000u32.to_be_bytes());
    // Page 1 is an empty table leaf: no cells, its content area starting at the reserve.
    page[100] = 0x0D;
    page[105..107].copy_from_slice(&((PAGE_SIZE - RESERVE) as u16).to_be_bytes());
    page
}

fn keys(passphrase: &str, salt: &[u8; SALT_LEN], iterations: u32) -> ([u8; 32], [u8; 32]) {
    let mut key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha512>(passphrase.as_bytes(), salt, iterations, &mut key);
    let hmac_salt: Vec<u8> = salt.iter().map(|b| b ^ HMAC_SALT_MASK).collect();
    let mut hmac_key = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<Sha512>(&key, &hmac_salt, HMAC_KDF_ITERATIONS, &mut hmac_key);
    (key, hmac_key)
}

/// `plain` (a SQLite file with the reserve) encrypted under `passphrase`.
pub fn encrypt(plain: &[u8], passphrase: &str) -> Result<Vec<u8>> {
    let mut salt = [0u8; SALT_LEN];
    getrandom::fill(&mut salt).map_err(|e| format_error(format!("no randomness: {e}")))?;
    encrypt_with(plain, passphrase, &salt, KDF_ITERATIONS, &mut |iv| {
        getrandom::fill(iv).map_err(|e| format_error(format!("no randomness: {e}")))
    })
}

/// [`encrypt`] with its salt, rounds and IVs given (tests use fewer rounds).
pub fn encrypt_with(
    plain: &[u8],
    passphrase: &str,
    salt: &[u8; SALT_LEN],
    iterations: u32,
    next_iv: &mut dyn FnMut(&mut [u8]) -> Result<()>,
) -> Result<Vec<u8>> {
    if plain.is_empty() || !plain.len().is_multiple_of(PAGE_SIZE) {
        return Err(format_error("not a whole number of pages"));
    }
    if usize::from(plain[20]) != RESERVE {
        return Err(format_error(
            "the database does not reserve room for the cipher",
        ));
    }
    let (key, hmac_key) = keys(passphrase, salt, iterations);
    let mut out = Vec::with_capacity(plain.len());
    for (i, page) in plain.as_chunks::<PAGE_SIZE>().0.iter().enumerate() {
        let pgno = u32::try_from(i + 1).map_err(|_| format_error("too many pages"))?;
        let offset = if i == 0 { SALT_LEN } else { 0 };
        let mut data = page[offset..PAGE_SIZE - RESERVE].to_vec();
        let mut iv = [0u8; IV_LEN];
        next_iv(&mut iv)?;
        let len = data.len();
        cbc::Encryptor::<Aes256>::new(&key.into(), &iv.into())
            .encrypt_padded_mut::<NoPadding>(&mut data, len)
            .map_err(|_| format_error("page not a whole number of blocks"))?;
        let mut mac = <Hmac<Sha512> as Mac>::new_from_slice(&hmac_key)
            .map_err(|_| format_error("bad HMAC key"))?;
        mac.update(&data);
        mac.update(&iv);
        mac.update(&pgno.to_le_bytes());
        let tag = mac.finalize().into_bytes();
        if i == 0 {
            out.extend_from_slice(salt);
        }
        out.extend_from_slice(&data);
        out.extend_from_slice(&iv);
        out.extend_from_slice(&tag);
    }
    Ok(out)
}

/// The plain database back from [`encrypt_with`]'s output, for tests that read what was
/// written. The HMACs are not checked.
#[cfg(test)]
pub(crate) fn decrypt_with(cipher: &[u8], passphrase: &str, iterations: u32) -> Vec<u8> {
    use cbc::cipher::BlockDecryptMut;
    let salt: [u8; SALT_LEN] = cipher[..SALT_LEN].try_into().expect("salt");
    let (key, _) = keys(passphrase, &salt, iterations);
    let mut out = Vec::with_capacity(cipher.len());
    for (i, page) in cipher.as_chunks::<PAGE_SIZE>().0.iter().enumerate() {
        let offset = if i == 0 { SALT_LEN } else { 0 };
        let mut data = page[offset..PAGE_SIZE - RESERVE].to_vec();
        let iv: [u8; IV_LEN] = page[PAGE_SIZE - RESERVE..PAGE_SIZE - HMAC_LEN]
            .try_into()
            .expect("iv");
        cbc::Decryptor::<Aes256>::new(&key.into(), &iv.into())
            .decrypt_padded_mut::<NoPadding>(&mut data)
            .expect("whole blocks");
        if i == 0 {
            out.extend_from_slice(b"SQLite format 3\0");
        }
        out.extend_from_slice(&data);
        out.extend_from_slice(&page[PAGE_SIZE - RESERVE..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_database_decrypts_back_to_itself() {
        let mut page = blank_database();
        page[200..210].copy_from_slice(b"0123456789");
        let plain = [page, vec![7u8; PAGE_SIZE]].concat();
        let out = encrypt_with(&plain, "pw", &[3u8; SALT_LEN], 2, &mut |iv| {
            iv.fill(5);
            Ok(())
        })
        .expect("encrypts");
        let back = decrypt_with(&out, "pw", 2);
        let usable = |b: &[u8]| {
            b.as_chunks::<PAGE_SIZE>()
                .0
                .iter()
                .flat_map(|p| p[..PAGE_SIZE - RESERVE].to_vec())
                .collect::<Vec<u8>>()
        };
        assert_eq!(usable(&back), usable(&plain));
    }

    #[test]
    fn pages_keep_their_size_and_the_salt_leads() {
        let plain = [blank_database(), vec![7u8; PAGE_SIZE]].concat();
        let salt = [9u8; SALT_LEN];
        let mut n = 0u8;
        let out = encrypt_with(&plain, "pw", &salt, 2, &mut |iv| {
            n += 1;
            iv.fill(n);
            Ok(())
        })
        .expect("encrypts");
        assert_eq!(out.len(), plain.len());
        assert_eq!(&out[..16], &salt);
        assert_eq!(&out[PAGE_SIZE - RESERVE..PAGE_SIZE - HMAC_LEN], &[1u8; 16]);
        assert_ne!(&out[16..64], &plain[16..64]);
        assert!(encrypt_with(&plain[..100], "pw", &salt, 2, &mut |_| Ok(())).is_err());
    }
}

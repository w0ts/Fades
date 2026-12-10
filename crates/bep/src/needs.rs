//! What to do about one name when the peer announced a record for it: the
//! pure decision, from the two records and their version vectors.

use sha2::{Digest, Sha256};

use crate::proto::{FileInfo, FileInfoType};
use crate::vector::{Order, compare};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Nothing to do: we have it, or we are newer (the peer will ask us).
    Skip,
    /// Take the peer's record: fetch the file, create or delete.
    Apply,
    /// Both changed it without knowing of each other and the results differ.
    Conflict,
    /// Both made the same change: only merge the version vectors.
    Adopt,
}

fn is_dir(info: &FileInfo) -> bool {
    info.r#type == FileInfoType::Directory as i32
}

fn content_hash(info: &FileInfo) -> Vec<u8> {
    if !info.blocks_hash.is_empty() || info.blocks.is_empty() {
        return info.blocks_hash.clone();
    }
    let mut sha = Sha256::new();
    for b in &info.blocks {
        sha.update(&b.hash);
    }
    sha.finalize().to_vec()
}

/// Whether two records mean the same thing on disk, whatever their vectors.
pub fn equivalent(a: &FileInfo, b: &FileInfo) -> bool {
    if a.deleted || b.deleted {
        return a.deleted == b.deleted;
    }
    if is_dir(a) != is_dir(b) {
        return false;
    }
    is_dir(a) || (a.size == b.size && content_hash(a) == content_hash(b))
}

/// Decides for `remote` (the peer's record) against `local` (ours, if any).
pub fn decide(remote: &FileInfo, local: Option<&FileInfo>) -> Decision {
    let Some(local) = local else {
        return if remote.deleted {
            Decision::Skip
        } else {
            Decision::Apply
        };
    };
    match compare(remote.version.as_ref(), local.version.as_ref()) {
        Order::Equal | Order::Lesser => Decision::Skip,
        Order::Greater => Decision::Apply,
        Order::Concurrent => {
            if equivalent(remote, local) {
                Decision::Adopt
            } else if local.deleted && !remote.deleted {
                // A change beats a deletion.
                Decision::Apply
            } else {
                Decision::Conflict
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Counter, Vector};

    fn rec(version: &[(u64, u64)], size: i64, hash: u8) -> FileInfo {
        FileInfo {
            name: "f".into(),
            size,
            blocks_hash: vec![hash; 32],
            version: Some(Vector {
                counters: version
                    .iter()
                    .map(|&(id, value)| Counter { id, value })
                    .collect(),
            }),
            ..FileInfo::default()
        }
    }

    #[test]
    fn the_decisions() {
        let base = rec(&[(1, 1)], 3, 1);
        assert_eq!(decide(&base, None), Decision::Apply);
        let gone = FileInfo {
            deleted: true,
            ..base.clone()
        };
        assert_eq!(decide(&gone, None), Decision::Skip);
        assert_eq!(decide(&base, Some(&base)), Decision::Skip);
        let newer = rec(&[(1, 2)], 4, 2);
        assert_eq!(decide(&newer, Some(&base)), Decision::Apply);
        assert_eq!(decide(&base, Some(&newer)), Decision::Skip);
        let theirs = rec(&[(1, 1), (2, 1)], 5, 3);
        let ours = rec(&[(1, 1), (3, 1)], 6, 4);
        assert_eq!(decide(&theirs, Some(&ours)), Decision::Conflict);
        let same = rec(&[(1, 1), (3, 1)], 5, 3);
        assert_eq!(decide(&theirs, Some(&same)), Decision::Adopt);
        let our_delete = FileInfo {
            deleted: true,
            ..ours.clone()
        };
        assert_eq!(decide(&theirs, Some(&our_delete)), Decision::Apply);
        let their_delete = FileInfo {
            deleted: true,
            ..theirs.clone()
        };
        assert_eq!(decide(&their_delete, Some(&ours)), Decision::Conflict);
    }
}

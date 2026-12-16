//! How far a folder is with one peer, in bytes: what the peer offers and how
//! much of it is here, what this device offers and how much of it the peer
//! has. Worked out from both indexes (not from what moved), so it is right
//! after a restart and counts what was already there. A file one side made
//! and the other has got is offered back by it: that did not come from there
//! and is not counted as if it had.

use crate::device_id::DeviceId;
use crate::engine::SyncEngine;
use crate::needs::{Decision, decide};
use crate::proto::{FileInfo, FileInfoType, FolderType};

/// Bytes there already and in all.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Amount {
    pub have: u64,
    pub total: u64,
}

impl Amount {
    pub fn left(self) -> u64 {
        self.total.saturating_sub(self.have)
    }

    /// The two together.
    #[must_use]
    pub fn plus(self, other: Self) -> Self {
        Self {
            have: self.have + other.have,
            total: self.total + other.total,
        }
    }

    /// With a file of `size` bytes more, there already or not.
    fn with_file(self, size: u64, here: bool) -> Self {
        self.plus(Self {
            have: if here { size } else { 0 },
            total: size,
        })
    }
}

/// What the application knows of the peer and one offered file, beyond what
/// the peer's index says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    /// It takes it: there once its index holds it.
    Takes,
    /// It takes it, and has it already (from elsewhere).
    Has,
    /// It does not take it: not counted.
    Leaves,
}

/// One folder with one peer.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Standing {
    /// What comes from the peer.
    pub incoming: Amount,
    /// What goes to it.
    pub outgoing: Amount,
}

fn size_of(info: &FileInfo) -> Option<u64> {
    (!info.deleted && info.r#type != FileInfoType::Directory as i32)
        .then(|| u64::try_from(info.size).unwrap_or(0))
}

/// Whether the side holding `mine` has nothing to fetch for `offered`.
fn holds(offered: &FileInfo, mine: Option<&FileInfo>) -> bool {
    matches!(decide(offered, mine), Decision::Skip | Decision::Adopt)
}

impl SyncEngine {
    /// How far folder `id` is with `peer`. `want` says which of the files
    /// offered here the peer takes. `None` for a folder that is not shared.
    /// One pass over both indexes, with the folder's lock held: for a screen
    /// that asks every few seconds, not every frame.
    pub fn standing(
        &self,
        id: &str,
        peer: DeviceId,
        want: &dyn Fn(&str) -> Want,
    ) -> Option<Standing> {
        let folder = self.find_folder(id)?;
        let cfg = &folder.cfg;
        let (own, theirs) = (self.me.short(), peer.short());
        Some(folder.with_db(|db| {
            let view = db.peers.get(&peer);
            let mut out = Standing::default();
            let offered = view
                .filter(|_| cfg.kind != FolderType::SendOnly)
                .map(|v| v.files.values());
            for r in offered.into_iter().flatten() {
                let Some(size) = size_of(r) else { continue };
                let here = holds(r, db.files.get(&r.name));
                if here && r.modified_by == own {
                    continue;
                }
                let barred = || {
                    cfg.max_file.is_some_and(|max| size > max)
                        || folder.ignore.is_ignored(&r.name, false)
                };
                // What is here counts even when the patterns no longer ask
                // for it, so the amount does not shrink as files arrive.
                if here || !barred() {
                    out.incoming = out.incoming.with_file(size, here);
                }
            }
            if cfg.kind == FolderType::ReceiveOnly {
                return out;
            }
            for f in db.files.values() {
                let Some(size) = size_of(f) else { continue };
                let there = match want(&f.name) {
                    Want::Leaves => continue,
                    Want::Has => true,
                    Want::Takes => view
                        .and_then(|v| v.files.get(&f.name))
                        .is_some_and(|it| holds(f, Some(it))),
                };
                if there && f.modified_by == theirs {
                    continue;
                }
                out.outgoing = out.outgoing.with_file(size, there);
            }
            out
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Instant;

    use super::*;
    use crate::engine::{ConflictCopyResolver, EngineConfig};
    use crate::folder::{FolderConfig, PeerView};
    use crate::proto::{Counter, Vector};
    use crate::state::MemoryState;

    fn file(name: &str, size: i64, edit: u64) -> FileInfo {
        FileInfo {
            name: name.to_owned(),
            size,
            sequence: 1,
            version: Some(Vector {
                counters: vec![Counter { id: 1, value: edit }],
            }),
            ..FileInfo::default()
        }
    }

    fn peer() -> DeviceId {
        DeviceId::from_bytes([2; 32])
    }

    /// An engine with the folder `cfg` holding `ours`, the peer `theirs`.
    fn engine(cfg: FolderConfig, ours: Vec<FileInfo>, theirs: Vec<FileInfo>) -> Arc<SyncEngine> {
        let id = cfg.id.clone();
        let engine = SyncEngine::new(
            DeviceId::from_bytes([1; 32]),
            Arc::new(MemoryState::default()),
            Arc::new(ConflictCopyResolver),
            EngineConfig::new("test"),
        );
        engine.add_folder(cfg).unwrap();
        engine.find_folder(&id).unwrap().with_db(|db| {
            db.files = ours.into_iter().map(|f| (f.name.clone(), f)).collect();
            let view = PeerView {
                index_id: 7,
                max_sequence: 1,
                files: theirs.into_iter().map(|f| (f.name.clone(), f)).collect(),
            };
            db.peers.insert(peer(), view);
        });
        engine
    }

    /// A folder that is not scanned (its directory does not exist).
    fn folder(kind: FolderType) -> FolderConfig {
        FolderConfig::new("f", "/nonexistent/fades-standing").with_kind(kind)
    }

    fn amount(have: u64, total: u64) -> Amount {
        Amount { have, total }
    }

    #[test]
    fn a_two_way_folder_counts_what_each_side_lacks() {
        let gone = FileInfo {
            deleted: true,
            ..file("gone", 999, 1)
        };
        let e = engine(
            folder(FolderType::SendReceive),
            vec![file("same", 10, 1), file("mine", 5, 1), file("new", 8, 2)],
            vec![
                file("same", 10, 1),
                file("theirs", 7, 1),
                file("new", 6, 1),
                gone,
            ],
        );
        let s = e.standing("f", peer(), &|_| Want::Takes).unwrap();
        // "new" is newer here: nothing to fetch, its 8 bytes are to send.
        assert_eq!(s.incoming, amount(16, 23));
        assert_eq!(s.outgoing, amount(10, 23));
        assert_eq!((s.incoming.left(), s.outgoing.left()), (7, 13));
        assert_eq!(e.standing("nope", peer(), &|_| Want::Takes), None);
        // A peer not heard from lacks everything and offers nothing known.
        let other = DeviceId::from_bytes([3; 32]);
        let s = e.standing("f", other, &|_| Want::Takes).unwrap();
        assert_eq!((s.incoming, s.outgoing), (amount(0, 0), amount(0, 23)));
    }

    #[test]
    fn what_a_side_made_itself_did_not_come_from_the_other() {
        let by = |device: u8, f: FileInfo| FileInfo {
            modified_by: DeviceId::from_bytes([device; 32]).short(),
            ..f
        };
        // This device is 1, the peer 2; 3 is another one.
        let both = || {
            vec![
                by(1, file("mine", 100, 1)),
                by(2, file("theirs", 10, 1)),
                by(3, file("other", 1, 1)),
            ]
        };
        let (mut ours, mut offered) = (both(), both());
        // Made here, lost here: it does come from the peer.
        offered.push(by(1, file("lost", 1000, 1)));
        ours.push(by(2, file("lost there", 5000, 1)));
        let e = engine(folder(FolderType::SendReceive), ours, offered);
        let s = e.standing("f", peer(), &|_| Want::Takes).unwrap();
        assert_eq!(s.incoming, amount(11, 1011));
        assert_eq!(s.outgoing, amount(101, 5101));
    }

    #[test]
    fn what_the_peer_leaves_or_has_from_elsewhere_is_not_to_be_sent() {
        let e = engine(
            folder(FolderType::SendOnly),
            vec![
                file("a", 1, 1),
                file("b", 10, 1),
                file("c", 100, 1),
                file("d", 1000, 1),
            ],
            vec![file("d", 1000, 1)],
        );
        let s = e.standing("f", peer(), &|name| match name {
            "a" => Want::Leaves,
            "b" => Want::Has,
            _ => Want::Takes,
        });
        let s = s.unwrap();
        assert_eq!(s.outgoing, amount(1010, 1110));
        assert_eq!(s.incoming, amount(0, 0), "send-only takes nothing");
    }

    #[test]
    fn a_receive_folder_counts_what_its_patterns_let_in_and_what_arrived() {
        let mut cfg = folder(FolderType::ReceiveOnly);
        cfg.ignore = vec!["!/want".to_owned(), "*".to_owned()];
        let e = engine(
            cfg,
            vec![file("arrived", 3, 1)],
            vec![
                file("want", 4, 1),
                file("other", 50, 1),
                file("arrived", 3, 1),
            ],
        );
        let s = e.standing("f", peer(), &|_| Want::Takes).unwrap();
        assert_eq!(s.incoming, amount(3, 7));
        assert_eq!(s.outgoing, amount(0, 0));
    }

    /// What one reading costs for a large library, in both index states
    /// that matter. Prints the time; the bound only catches a walk that went
    /// quadratic.
    #[test]
    fn a_reading_of_a_large_folder_is_quick() {
        const FILES: usize = 20_000;
        let name = |i: usize| format!("{i:032x}/Some Artist - Some Title {i}.mp3");
        let all: Vec<FileInfo> = (0..FILES).map(|i| file(&name(i), 8_000_000, 1)).collect();
        let half = all[..FILES / 2].to_vec();
        let mut receive = folder(FolderType::ReceiveOnly);
        receive.ignore = (0..FILES).map(|i| format!("!/{i:032x}")).collect();
        receive.ignore.push("*".to_owned());
        for (what, cfg, ours, theirs) in [
            ("two-way", folder(FolderType::SendReceive), &all, &half),
            ("receive", receive, &half, &all),
        ] {
            let e = engine(cfg, ours.clone(), theirs.clone());
            let start = Instant::now();
            let s = e.standing("f", peer(), &|_| Want::Takes).unwrap();
            let took = start.elapsed();
            println!("{what}: {FILES} files in {took:?}");
            assert_eq!(s.incoming.plus(s.outgoing).left(), 80_000_000_000);
            assert!(took.as_secs() < 5, "{took:?}");
        }
    }
}

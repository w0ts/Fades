//! How far the sync with a device is, on its card (the words and when they
//! show are `sync_host::overall`, tested there), and the helpers for what is
//! shared with it.

use std::path::PathBuf;

use fades_bep::standing::Amount;

use super::*;
use crate::sync_host::device_shares::Taken;
use crate::sync_host::overall::Reading;

const MB: u64 = 1_000_000;

fn reading(incoming: (u64, u64), outgoing: (u64, u64)) -> Reading {
    let amount = |(have, total)| Some(Amount { have, total });
    Reading {
        comparing: false,
        incoming: amount(incoming),
        outgoing: amount(outgoing),
    }
}

impl Page {
    /// Device `bytes` listed as "iPad", chosen and connected.
    pub(super) fn syncing_device(&mut self, bytes: u8) -> String {
        let id = self.add_device(bytes);
        self.s.fades_sync = self
            .s
            .fades_sync
            .with_name(&id, "iPad")
            .with_music(Music::All);
        self.connect(bytes);
        id
    }

    /// A collection here, shared with device `id`.
    pub(super) fn share(&mut self, key: &str, name: &str, id: &str) {
        self.s.collections = self
            .s
            .collections
            .adopted(key, name, 1, PathBuf::from("/d").join(name))
            .and_then(|c| {
                let i = c.index_of_id(key)?;
                c.with_shared(i, id, true)
            })
            .expect("shared");
        self.frames(2);
    }

    /// Device `bytes` (`id`) says it takes the first `takes` of the 2,414
    /// tracks of the collection `key`, and its sync is over.
    pub(super) fn takes(&mut self, (bytes, id): (u8, &str), key: &str, takes: usize) {
        let tracks = |n: usize| (0..n).map(|i| format!("u{i}")).collect();
        let own = fades_syncdata::Catalog {
            collections: [(key.to_owned(), tracks(2_414))].into(),
            collection_info: vec![fades_syncdata::scope::CollectionInfo {
                id: key.to_owned(),
                name: key.to_owned(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let take = fades_syncdata::Take::Tracks(tracks(takes));
        {
            let mut host = self.handle.borrow_mut();
            host.hear_taken(id, Taken::new(Some(&take), Some(&own)));
            host.hear_sync(&fades_bep::engine::SyncEvent::UpToDate {
                folder: fades_syncdata::FOLDER_LIBRARY.to_owned(),
                peer: fades_bep::DeviceId::from_bytes([bytes; 32]),
            });
        }
        self.frames(2);
    }

    fn progress(&mut self, id: &str, reading: Reading, moved: (u64, u64)) {
        self.handle
            .borrow_mut()
            .hear_progress(id, reading, ("fades-audio-X", moved.0, moved.1));
        self.frames(2);
    }
}

#[test]
fn a_syncing_card_keeps_its_height_whatever_the_numbers() {
    for size in [PHONE, FULL] {
        let mut p = Page::new(size, "card-progress");
        let id = p.syncing_device(9);
        assert!(!p.shows("Receiving"), "nothing to sync: no line");
        // Diagnostics stands under the cards: it moves when a card grows.
        let below = |p: &Page| {
            let under = p
                .nodes
                .iter()
                .find(|n| n.text.eq_ignore_ascii_case("diagnostics"));
            under
                .unwrap_or_else(|| panic!("{:?}", p.texts()))
                .rect
                .min
                .y
        };
        let states = [
            (
                reading((1_200 * MB, 3_400 * MB), (10 * MB, 250 * MB)),
                (16 * MB, 4 * MB),
            ),
            // A pause, the last bytes, one way done, hours left.
            (
                reading((1_200 * MB, 3_400 * MB), (10 * MB, 250 * MB)),
                (0, 0),
            ),
            (
                reading((3_400 * MB - 70_000, 3_400 * MB), (0, 99_000 * MB)),
                (70_000, 60 * MB),
            ),
            (
                reading((3_400 * MB, 3_400 * MB), (0, 250 * MB)),
                (200_000, 200_000),
            ),
        ];
        let heights: Vec<f32> = states
            .into_iter()
            .map(|(reading, moved)| {
                p.progress(&id, reading, moved);
                assert!(p.shows("Connected, syncing"), "{:?}", p.texts());
                below(&p)
            })
            .collect();
        assert!(
            heights.windows(2).all(|w| (w[0] - w[1]).abs() < 0.5),
            "{heights:?}"
        );
        p.progress(&id, reading((MB, MB), (MB, MB)), (0, 0));
        assert!(!p.shows("received") && !p.shows("sent"), "{:?}", p.texts());
        assert!(below(&p) < heights[0], "up to date: the lines are gone");
    }
}

/// The card in its three states, on a phone's width and a wide window's.
#[test]
#[ignore = "writes pictures; set FADES_SYNC_SHOTS=<dir>"]
fn pictures_of_the_device_card() {
    let dir = PathBuf::from(
        fades_formats::env::var_os("FADES_SYNC_SHOTS").expect("FADES_SYNC_SHOTS=<dir>"),
    );
    std::fs::create_dir_all(&dir).expect("folder");
    let comparing = Reading {
        comparing: true,
        ..Reading::default()
    };
    let both = reading((1_200 * MB, 3_400 * MB), (231 * MB, 254 * MB));
    let done = reading((MB, MB), (MB, MB));
    for (name, reading, moved) in [
        ("comparing", comparing, (0, 0)),
        ("syncing", both, (16 * MB, 2 * MB)),
        ("up-to-date", done, (0, 0)),
    ] {
        for (wide, size) in [
            ("phone", egui::vec2(390.0, 620.0)),
            ("mac", egui::vec2(760.0, 560.0)),
        ] {
            let mut p = Page::new(size, "card-pictures");
            p.textures = Some(crate::test_pictures::Textures::default());
            p.ctx.set_pixels_per_point(2.0);
            p.ctx.set_fonts(crate::theme::fonts());
            crate::theme::apply(&p.ctx);
            let id = p.syncing_device(9);
            p.handle
                .borrow_mut()
                .hear_sync(&fades_bep::engine::SyncEvent::UpToDate {
                    folder: fades_syncdata::FOLDER_LIBRARY.to_owned(),
                    peer: fades_bep::DeviceId::from_bytes([9; 32]),
                });
            p.share("t", "Tracks", &id);
            p.progress(&id, reading, moved);
            p.picture()
                .save(dir.join(format!("card-{name}-{wide}.png")))
                .expect("saved");
        }
    }
}

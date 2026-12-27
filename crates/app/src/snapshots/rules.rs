//! The rules of snapshots: a box's device type, which snapshot may go onto
//! which box, the default name, and when the library shows the section.

use fades_dn2::recall::Trailers;
use fades_dn2::usb::BoxId;
use fades_dn2::wishes::buildinfo::BuildInfo;

use super::fsnap::Meta;
use super::store::Entry;

/// The device type of snapshots saved before every Digitone II went into
/// one folder (2026-12-21): a Digitone II running Wishes.
pub const WISHES: &str = "Wishes";

/// What the box runs, once its deck's session knows.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Facts {
    pub wishes: bool,
    /// A Wishes box's BUILDINFO answer, if it gave one.
    pub build: Option<BuildInfo>,
}

impl Facts {
    /// Whether the firmware takes its own data back with a project.
    pub fn takes_trailers(&self) -> bool {
        self.wishes && self.build.as_ref().is_some_and(BuildInfo::takes_trailers)
    }
}

/// The box's device type: its model, whatever firmware it runs (a
/// Digitone II running Wishes is a Digitone II: the User, 2026-12-21).
pub fn device_type(id: &BoxId) -> String {
    id.name.clone()
}

/// A deck's box, for the library: its device type and whether it runs
/// Wishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeckBox {
    pub device_type: String,
    pub wishes: bool,
}

/// Whether the snapshot was saved on a box running Wishes (an earlier
/// snapshot says so by its device type).
pub fn saved_on_wishes(meta: &Meta) -> bool {
    meta.firmware == "wishes" || meta.device_type == WISHES
}

/// The model a snapshot of `device_type` is for: an earlier "Wishes"
/// snapshot is a Digitone II's.
fn model_of(device_type: &str) -> &str {
    if device_type == WISHES {
        fades_dn2::usb::devices::DIGITONE_II.name
    } else {
        device_type
    }
}

/// Whether a snapshot (its folder's device type and description) may be
/// offered to `deck`'s box: the same model, and a Wishes snapshot only
/// onto a box running Wishes (a stock one goes onto either).
pub fn fits(device_type: &str, meta: &Meta, deck: &DeckBox) -> bool {
    model_of(device_type) == deck.device_type && (!saved_on_wishes(meta) || deck.wishes)
}

/// Snapshots of every box but the Digitone II have not been tried.
pub fn untried(usb_pid: u16) -> bool {
    usb_pid != fades_dn2::usb::devices::DIGITONE_II.pid
}

/// Why a snapshot does not go onto a deck's box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The deck is not an Overbridge deck.
    NotOverbridge,
    /// The deck has no box playing yet.
    NoBox,
    /// The box is still being asked what it runs.
    NotKnownYet,
    /// The box's firmware has no snapshots.
    NoSnapshots,
    /// The snapshot is of another device type.
    OtherType { snapshot: String, deck: String },
    /// The snapshot was saved on Wishes and the box runs stock firmware.
    NeedsWishes,
}

impl Refusal {
    /// In plain words, for the deck.
    pub fn text(&self) -> String {
        match self {
            Self::NotOverbridge => crate::i18n::tr("Not an Overbridge deck.").to_string(),
            Self::NoBox => crate::i18n::tr("The deck has no box playing.").to_string(),
            Self::NotKnownYet => {
                crate::i18n::tr("The box is still being asked what it runs: try again in a moment.")
                    .to_string()
            }
            Self::NoSnapshots => {
                crate::i18n::tr("This box's firmware has no snapshots.").to_string()
            }
            Self::OtherType { snapshot, deck } => format!(
                "{} ({snapshot} → {deck})",
                crate::i18n::tr("This snapshot is for another kind of box")
            ),
            Self::NeedsWishes => crate::i18n::tr(
                "This snapshot was saved on Wishes: it loads only onto a box running Wishes.",
            )
            .to_string(),
        }
    }
}

impl Refusal {
    /// In a few words, beside the forbidden sign of a deck a snapshot is
    /// carried over.
    pub fn hint(&self) -> String {
        use crate::i18n::tr;
        match self {
            Self::NotOverbridge => tr("Not an Overbridge deck").to_string(),
            Self::NoBox => tr("The box is not connected").to_string(),
            Self::NotKnownYet => tr("The box is still being asked what it runs").to_string(),
            Self::NoSnapshots => tr("This box's firmware has no snapshots").to_string(),
            Self::OtherType { snapshot, deck } => {
                tr("Made on a {snapshot}: this deck plays a {deck}")
                    .replace("{snapshot}", snapshot)
                    .replace("{deck}", deck)
            }
            Self::NeedsWishes => tr("Saved on Wishes: this box runs stock").to_string(),
        }
    }
}

/// What a deck is to a snapshot carried over it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DropDeck {
    /// A deck of another type (tracks, samples, timecode…).
    NotOverbridge,
    /// An Overbridge deck whose box is not plugged in, or has none.
    NoBox,
    /// Its box is plugged in and still being asked what it runs.
    Asking,
    /// Its box's firmware has no snapshots.
    NoSnapshots,
    /// Its box, known.
    Box(DeckBox),
}

/// Whether a snapshot (its folder's device type and description) carried
/// over `deck` lands there: where the library offers it (`fits`), else why
/// not.
pub fn drop_onto(device_type: &str, meta: &Meta, deck: &DropDeck) -> Result<(), Refusal> {
    match deck {
        DropDeck::NotOverbridge => Err(Refusal::NotOverbridge),
        DropDeck::NoBox => Err(Refusal::NoBox),
        DropDeck::Asking => Err(Refusal::NotKnownYet),
        DropDeck::NoSnapshots => Err(Refusal::NoSnapshots),
        DropDeck::Box(b) if fits(device_type, meta, b) => Ok(()),
        DropDeck::Box(b) if model_of(device_type) != b.device_type => Err(Refusal::OtherType {
            snapshot: model_of(device_type).to_string(),
            deck: b.device_type.clone(),
        }),
        DropDeck::Box(_) => Err(Refusal::NeedsWishes),
    }
}

/// How a snapshot goes onto a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadPlan {
    pub trailers: Trailers,
    /// The snapshot carries firmware data this box cannot take back: it is
    /// left out.
    pub drops_firmware_data: bool,
}

/// Whether the snapshot `meta` may go onto the box `id` (whose firmware is
/// `facts`, `None` while unknown): the same model; a stock snapshot goes
/// onto stock or Wishes, a Wishes one only onto Wishes (the User,
/// 2026-12-21).
pub fn may_load(
    meta: &Meta,
    id: Option<&BoxId>,
    facts: Option<&Facts>,
) -> Result<LoadPlan, Refusal> {
    let id = id.ok_or(Refusal::NoBox)?;
    let facts = facts.ok_or(Refusal::NotKnownYet)?;
    if meta.usb_pid != id.usb_pid {
        return Err(Refusal::OtherType {
            snapshot: meta.device_type.clone(),
            deck: device_type(id),
        });
    }
    if saved_on_wishes(meta) && !facts.wishes {
        return Err(Refusal::NeedsWishes);
    }
    let trailers = if facts.takes_trailers() {
        Trailers::Keep
    } else {
        Trailers::Cut
    };
    Ok(LoadPlan {
        trailers,
        drops_firmware_data: meta.has_trailers && trailers == Trailers::Cut,
    })
}

/// A new snapshot's name: "<type> YYYY-MM-DD HH.MM" (local time).
pub fn default_name(device_type: &str, now: fades_library::clock::LocalTime) -> String {
    format!(
        "{device_type} {:04}-{:02}-{:02} {:02}.{:02}",
        now.year,
        now.month,
        now.day,
        now.seconds / 3600,
        now.seconds / 60 % 60
    )
}

/// The library shows its Overbridge section while there are snapshots or
/// a box is plugged in.
pub fn section_shown(entries: &[Entry], boxes_plugged: bool) -> bool {
    boxes_plugged || !entries.is_empty()
}

/// The section's folders: one per device type with snapshots, by name;
/// each with its snapshots. A box plugged in with none has no folder.
pub fn folders(entries: &[Entry]) -> Vec<(String, Vec<&Entry>)> {
    let mut types: Vec<String> = entries.iter().map(|e| e.device_type.clone()).collect();
    types.sort_by_key(|t| t.to_lowercase());
    types.dedup();
    types
        .into_iter()
        .map(|t| {
            let of: Vec<&Entry> = entries.iter().filter(|e| e.device_type == t).collect();
            (t, of)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dn2() -> BoxId {
        BoxId {
            usb_pid: 0x0b34,
            serial: "A1".into(),
            name: "Digitone II".into(),
        }
    }

    fn syntakt() -> BoxId {
        BoxId {
            usb_pid: 0x0b4a,
            serial: "S1".into(),
            name: "Syntakt".into(),
        }
    }

    fn meta(id: &BoxId, wishes: bool, has_trailers: bool) -> Meta {
        Meta {
            device_type: device_type(id),
            firmware: if wishes { "wishes" } else { "stock" }.to_string(),
            usb_pid: id.usb_pid,
            has_trailers,
            ..Meta::default()
        }
    }

    fn build(caps: u32) -> BuildInfo {
        BuildInfo {
            capabilities: caps,
            ..BuildInfo::default()
        }
    }

    #[test]
    fn a_digitone_ii_is_one_device_type_whatever_it_runs() {
        assert_eq!(device_type(&dn2()), "Digitone II");
        assert_eq!(device_type(&syntakt()), "Syntakt");
        assert!(!untried(0x0b34) && untried(0x0b4a));
    }

    #[test]
    fn stock_snapshots_are_offered_to_wishes_but_not_the_other_way() {
        let stock_deck = DeckBox {
            device_type: "Digitone II".into(),
            wishes: false,
        };
        let wishes_deck = DeckBox {
            wishes: true,
            ..stock_deck.clone()
        };
        let stock = meta(&dn2(), false, false);
        let on_wishes = meta(&dn2(), true, true);
        assert!(fits("Digitone II", &stock, &stock_deck));
        assert!(fits("Digitone II", &stock, &wishes_deck));
        assert!(fits("Digitone II", &on_wishes, &wishes_deck));
        assert!(!fits("Digitone II", &on_wishes, &stock_deck));
        let earlier = Meta {
            device_type: WISHES.into(),
            firmware: String::new(),
            ..stock.clone()
        };
        assert!(saved_on_wishes(&earlier), "an earlier Wishes snapshot");
        assert!(fits(WISHES, &earlier, &wishes_deck));
        assert!(!fits(WISHES, &earlier, &stock_deck));
        assert!(!fits("Syntakt", &stock, &stock_deck));
    }

    #[test]
    fn a_snapshot_goes_onto_its_model_and_wishes_only_onto_wishes() {
        let stock = Facts::default();
        let wishes = Facts {
            wishes: true,
            build: Some(build(0x8000)),
        };
        let old_wishes = Facts {
            wishes: true,
            build: None,
        };
        let plan = may_load(&meta(&dn2(), false, false), Some(&dn2()), Some(&stock)).unwrap();
        assert_eq!(
            plan,
            LoadPlan {
                trailers: Trailers::Cut,
                drops_firmware_data: false
            }
        );
        assert_eq!(
            may_load(&meta(&dn2(), true, true), Some(&dn2()), Some(&stock)),
            Err(Refusal::NeedsWishes),
            "Wishes onto stock"
        );
        assert_eq!(
            may_load(&meta(&dn2(), false, false), Some(&dn2()), Some(&wishes)),
            Ok(LoadPlan {
                trailers: Trailers::Keep,
                drops_firmware_data: false
            }),
            "stock onto Wishes"
        );
        assert!(matches!(
            may_load(&meta(&syntakt(), false, false), Some(&dn2()), Some(&stock)),
            Err(Refusal::OtherType { .. })
        ));
        let keep = may_load(&meta(&dn2(), true, true), Some(&dn2()), Some(&wishes)).unwrap();
        assert_eq!(keep.trailers, Trailers::Keep);
        let cut = may_load(&meta(&dn2(), true, true), Some(&dn2()), Some(&old_wishes)).unwrap();
        assert_eq!(
            cut,
            LoadPlan {
                trailers: Trailers::Cut,
                drops_firmware_data: true
            }
        );
        assert_eq!(
            may_load(&meta(&dn2(), false, false), Some(&dn2()), None),
            Err(Refusal::NotKnownYet)
        );
        assert_eq!(
            may_load(&meta(&dn2(), false, false), None, None),
            Err(Refusal::NoBox)
        );
        let mut renamed_model = meta(&syntakt(), false, false);
        renamed_model.usb_pid = 0x0b34;
        renamed_model.device_type = "Digitone II".into();
        assert!(may_load(&renamed_model, Some(&syntakt()), Some(&stock)).is_err());
    }

    #[test]
    fn a_carried_snapshot_lands_only_where_the_library_offers_it() {
        let dn2_box = |wishes| {
            DropDeck::Box(DeckBox {
                device_type: "Digitone II".into(),
                wishes,
            })
        };
        let stock = meta(&dn2(), false, false);
        let on_wishes = meta(&dn2(), true, true);
        assert_eq!(drop_onto("Digitone II", &stock, &dn2_box(false)), Ok(()));
        assert_eq!(
            drop_onto("Digitone II", &stock, &dn2_box(true)),
            Ok(()),
            "stock onto Wishes"
        );
        assert_eq!(drop_onto("Digitone II", &on_wishes, &dn2_box(true)), Ok(()));
        assert_eq!(
            drop_onto("Digitone II", &on_wishes, &dn2_box(false)),
            Err(Refusal::NeedsWishes),
            "Wishes onto stock"
        );
        assert_eq!(
            drop_onto("Digitone II", &stock, &DropDeck::NotOverbridge),
            Err(Refusal::NotOverbridge),
            "a track deck"
        );
        let syntakt_box = DropDeck::Box(DeckBox {
            device_type: "Syntakt".into(),
            wishes: false,
        });
        let other = drop_onto(WISHES, &on_wishes, &syntakt_box);
        assert_eq!(
            other,
            Err(Refusal::OtherType {
                snapshot: "Digitone II".into(),
                deck: "Syntakt".into()
            }),
            "an earlier Wishes snapshot is a Digitone II's"
        );
        assert_eq!(
            other.unwrap_err().hint(),
            "Made on a Digitone II: this deck plays a Syntakt"
        );
        assert_eq!(
            drop_onto("Digitone II", &stock, &DropDeck::NoBox),
            Err(Refusal::NoBox)
        );
        assert_eq!(
            drop_onto("Digitone II", &stock, &DropDeck::Asking),
            Err(Refusal::NotKnownYet)
        );
    }

    #[test]
    fn the_default_name_is_the_type_and_the_local_time() {
        let t = fades_library::clock::LocalTime {
            year: 2026,
            month: 12,
            day: 21,
            seconds: 14 * 3600 + 5 * 60 + 59,
        };
        assert_eq!(default_name("Wishes", t), "Wishes 2026-12-21 14.05");
    }

    #[test]
    fn the_section_shows_with_snapshots_or_a_box_and_has_a_folder_per_type() {
        let entry = |t: &str, n: &str| Entry {
            device_type: t.into(),
            name: n.into(),
            path: n.into(),
            meta: Meta::default(),
        };
        assert!(!section_shown(&[], false));
        assert!(section_shown(&[], true));
        let entries = [
            entry("Wishes", "a"),
            entry("Digitone II", "b"),
            entry("Wishes", "c"),
        ];
        assert!(section_shown(&entries, false));
        let f = folders(&entries);
        let names: Vec<(&str, usize)> = f.iter().map(|(t, e)| (t.as_str(), e.len())).collect();
        assert_eq!(
            names,
            [("Digitone II", 1), ("Wishes", 2)],
            "a box plugged in with no snapshots has no folder (the User, 2026-12-22)"
        );
    }
}

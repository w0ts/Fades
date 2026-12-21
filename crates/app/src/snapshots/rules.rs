//! The rules of snapshots: a box's device type, which snapshot may go onto
//! which box, the default name, and when the library shows the section.

use fades_dn2::recall::Trailers;
use fades_dn2::usb::BoxId;
use fades_dn2::wishes::buildinfo::BuildInfo;

use super::fsnap::Meta;
use super::store::Entry;

/// A Digitone II running Wishes: a device type of its own.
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

/// The box's device type: "Wishes" for a Digitone II running it, else its
/// model.
pub fn device_type(id: &BoxId, wishes: bool) -> String {
    if wishes && id.is_digitone_ii() {
        WISHES.to_string()
    } else {
        id.name.clone()
    }
}

/// Snapshots of every box but the Digitone II have not been tried.
pub fn untried(usb_pid: u16) -> bool {
    usb_pid != fades_dn2::usb::devices::DIGITONE_II.pid
}

/// Why a snapshot does not go onto a deck's box.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The deck has no box playing yet.
    NoBox,
    /// The box is still being asked what it runs.
    NotKnownYet,
    /// The snapshot is of another device type.
    OtherType { snapshot: String, deck: String },
}

impl Refusal {
    /// In plain words, for the deck.
    pub fn text(&self) -> String {
        match self {
            Self::NoBox => crate::i18n::tr("The deck has no box playing.").to_string(),
            Self::NotKnownYet => {
                crate::i18n::tr("The box is still being asked what it runs: try again in a moment.")
                    .to_string()
            }
            Self::OtherType { snapshot, deck } => format!(
                "{} ({snapshot} → {deck})",
                crate::i18n::tr("This snapshot is for another kind of box")
            ),
        }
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
/// `facts`, `None` while unknown): the same model and the same device type
/// (Wishes onto Wishes, stock onto stock).
pub fn may_load(
    meta: &Meta,
    id: Option<&BoxId>,
    facts: Option<&Facts>,
) -> Result<LoadPlan, Refusal> {
    let id = id.ok_or(Refusal::NoBox)?;
    let facts = facts.ok_or(Refusal::NotKnownYet)?;
    let deck = device_type(id, facts.wishes);
    if meta.usb_pid != id.usb_pid || meta.device_type != deck {
        return Err(Refusal::OtherType {
            snapshot: meta.device_type.clone(),
            deck,
        });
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

/// The section's folders: one per device type with snapshots or of a box
/// plugged in, by name; each with its snapshots.
pub fn folders<'a>(entries: &'a [Entry], plugged: &[String]) -> Vec<(String, Vec<&'a Entry>)> {
    let mut types: Vec<String> = entries
        .iter()
        .map(|e| e.device_type.clone())
        .chain(plugged.iter().cloned())
        .collect();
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
            device_type: device_type(id, wishes),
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
    fn wishes_is_a_device_type_of_its_own() {
        assert_eq!(device_type(&dn2(), true), "Wishes");
        assert_eq!(device_type(&dn2(), false), "Digitone II");
        assert_eq!(
            device_type(&syntakt(), true),
            "Syntakt",
            "only a Digitone II runs it"
        );
        assert!(!untried(0x0b34) && untried(0x0b4a));
    }

    #[test]
    fn a_snapshot_goes_only_onto_its_own_device_type() {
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
        assert!(
            matches!(
                may_load(&meta(&dn2(), true, true), Some(&dn2()), Some(&stock)),
                Err(Refusal::OtherType { .. })
            ),
            "Wishes onto stock"
        );
        assert!(
            matches!(
                may_load(&meta(&dn2(), false, false), Some(&dn2()), Some(&wishes)),
                Err(Refusal::OtherType { .. })
            ),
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
        let f = folders(&entries, &["Syntakt".to_string(), "Wishes".to_string()]);
        let names: Vec<(&str, usize)> = f.iter().map(|(t, e)| (t.as_str(), e.len())).collect();
        assert_eq!(names, [("Digitone II", 1), ("Syntakt", 0), ("Wishes", 2)]);
    }
}

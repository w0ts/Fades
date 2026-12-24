use serde::{Deserialize, Serialize};

use crate::output::OutMapping;
use crate::session::PortMessages;
use crate::{Mapping, MappingSet, PairRange};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub brand: String,
    pub model: String,
    pub ports: Vec<String>,
    #[serde(default, deserialize_with = "crate::readable_rows")]
    pub mappings: Vec<Mapping>,
    #[serde(default, deserialize_with = "crate::readable_rows")]
    pub outputs: Vec<OutMapping>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pair_ranges: Vec<PairRange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub messages: Option<PortMessages>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<Audio>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pad_modes: Option<crate::pad_modes::PadModes>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tested: bool,
    /// A device with a life of its own (a sampler): it is set up as a
    /// controller only once the user said yes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub ask: bool,
}

const TESTED_NATIVE: &[&str] = &[crate::kontrol::s4mk2::NAME];

pub fn native_tested(name: &str) -> bool {
    TESTED_NATIVE.contains(&name)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Audio {
    pub device: String,
    pub master: (u16, u16),
    pub monitor: (u16, u16),
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub buffer_frames: Option<u32>,
    #[serde(default, skip_serializing_if = "Inputs::is_empty")]
    pub inputs: Inputs,
    /// A device that mixes the decks itself: the outputs each one plays on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decks: Option<[Option<(u16, u16)>; 4]>,
}

/// The device's own inputs: a stereo pair per deck and the return of an
/// external effect.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Inputs {
    pub decks: [Option<(u16, u16)>; 4],
    pub send: Option<(u16, u16)>,
}

impl Inputs {
    pub const NONE: Self = Self {
        decks: [None; 4],
        send: None,
    };

    pub fn is_empty(&self) -> bool {
        *self == Self::NONE
    }
}

pub fn card_named(name: &str, devices: &[String]) -> Option<String> {
    devices.iter().find(|d| d.contains(name)).cloned()
}

const FILES: &[&str] = &[
    include_str!("../profiles/alphatheta/ddj-flx2.json"),
    include_str!("../profiles/alphatheta/ddj-flx4.json"),
    include_str!("../profiles/alphatheta/ddj-grv6.json"),
    include_str!("../profiles/denon/mc7000.json"),
    include_str!("../profiles/hercules/djcontrol-inpulse-200.json"),
    include_str!("../profiles/hercules/djcontrol-inpulse-300.json"),
    include_str!("../profiles/hercules/djcontrol-inpulse-500.json"),
    include_str!("../profiles/numark/mixtrack-platinum-fx.json"),
    include_str!("../profiles/numark/mixtrack-pro-fx.json"),
    include_str!("../profiles/pioneer-dj/ddj-1000.json"),
    include_str!("../profiles/pioneer-dj/ddj-200.json"),
    include_str!("../profiles/pioneer-dj/ddj-400.json"),
    include_str!("../profiles/pioneer-dj/ddj-800.json"),
    include_str!("../profiles/pioneer-dj/ddj-ergo.json"),
    include_str!("../profiles/pioneer-dj/ddj-flx6.json"),
    include_str!("../profiles/pioneer-dj/ddj-rb.json"),
    include_str!("../profiles/pioneer-dj/ddj-rr.json"),
    include_str!("../profiles/pioneer-dj/ddj-rz.json"),
    include_str!("../profiles/pioneer-dj/ddj-rzx.json"),
    include_str!("../profiles/pioneer-dj/ddj-rev5.json"),
    include_str!("../profiles/pioneer-dj/ddj-rx.json"),
    include_str!("../profiles/pioneer-dj/ddj-sb.json"),
    include_str!("../profiles/pioneer-dj/ddj-sb2.json"),
    include_str!("../profiles/pioneer-dj/ddj-sp1.json"),
    include_str!("../profiles/pioneer-dj/ddj-sr.json"),
    include_str!("../profiles/pioneer-dj/ddj-sx.json"),
    include_str!("../profiles/pioneer-dj/ddj-sx2.json"),
    include_str!("../profiles/pioneer-dj/ddj-sz.json"),
    include_str!("../profiles/pioneer-dj/ddj-wego.json"),
    include_str!("../profiles/pioneer-dj/ddj-wego2.json"),
    include_str!("../profiles/pioneer-dj/ddj-wego3.json"),
    include_str!("../profiles/pioneer-dj/ddj-wego4.json"),
    include_str!("../profiles/pioneer-dj/ddj-xp1.json"),
    include_str!("../profiles/pioneer-dj/ddj-xp2.json"),
    include_str!("../profiles/reloop/buddy.json"),
    include_str!("../profiles/reloop/ready.json"),
    include_str!("../profiles/roland/sp-404mkii.json"),
];

pub fn all() -> Vec<Profile> {
    let mut all: Vec<Profile> = FILES
        .iter()
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect();
    all.sort_by(|a, b| (&a.brand, &a.model).cmp(&(&b.brand, &b.model)));
    all
}

impl Profile {
    pub fn name(&self) -> String {
        format!("{} {}", self.brand, self.model)
    }

    pub fn owns(&self, port: &str) -> bool {
        self.ports.iter().any(|p| p == port)
    }
}

/// The profile of the controller on `port`; on the bridge box's MIDI port,
/// the profile of the controller behind the box, by its product name.
pub fn for_port(port: &str) -> Option<Profile> {
    let all = all();
    let behind = || crate::tunnel::product_behind(port);
    let owner = |name: &str| all.iter().find(|p| p.owns(name)).cloned();
    owner(port).or_else(|| behind().and_then(|product| owner(&product)))
}

pub fn read_dir(dir: &std::path::Path) -> (Vec<Profile>, Vec<String>) {
    let (mut found, mut errors) = (Vec::new(), Vec::new());
    let Ok(entries) = std::fs::read_dir(dir) else {
        return (found, errors);
    };
    let mut paths: Vec<_> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .collect();
    paths.sort();
    for path in paths {
        let read = std::fs::read_to_string(&path).map_err(|e| e.to_string());
        match read.and_then(|t| read_profile(&t)) {
            Ok((p, skipped)) => {
                if skipped > 0 {
                    log::warn!(
                        "{}: left out {skipped} rows this version cannot read",
                        path.display()
                    );
                }
                found.push(p);
            }
            Err(e) => errors.push(format!("{}: {e}", path.display())),
        }
    }
    (found, errors)
}

/// A profile file and the number of its rows left out as unreadable.
fn read_profile(text: &str) -> Result<(Profile, usize), String> {
    let value: serde_json::Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let rows = |key: &str| {
        value
            .get(key)
            .and_then(serde_json::Value::as_array)
            .map_or(0, Vec::len)
    };
    let total = rows("mappings") + rows("outputs");
    let profile: Profile = serde_json::from_value(value).map_err(|e| e.to_string())?;
    let skipped = total.saturating_sub(profile.mappings.len() + profile.outputs.len());
    Ok((profile, skipped))
}

pub fn with_user(user: Vec<Profile>) -> Vec<Profile> {
    let mut list: Vec<Profile> = all()
        .into_iter()
        .filter(|s| {
            !user
                .iter()
                .any(|u| u.brand == s.brand && u.model == s.model)
        })
        .collect();
    list.extend(user);
    list.sort_by(|a, b| (&a.brand, &a.model).cmp(&(&b.brand, &b.model)));
    list
}

impl MappingSet {
    pub fn add_profile(&mut self, profile: &Profile, input: &str, output: &str) {
        self.remove_ports(input, output);
        self.add_device(crate::device::Device::midi(
            profile.name(),
            Some(input.to_owned()),
            Some(output.to_owned()),
        ));
        self.add_rows(profile, input, output, None);
    }

    /// Adds one more unit of `profile` next to the devices set up, even on
    /// a port another one uses: nothing is replaced. Returns its index.
    pub fn add_instance(&mut self, profile: &Profile, input: &str, output: &str) -> usize {
        self.sync_devices();
        let mut device = crate::device::Device::midi(
            profile.name(),
            Some(input.to_owned()),
            Some(output.to_owned()),
        );
        device.id = self.devices.iter().map(|d| d.id).max().unwrap_or(0) + 1;
        let id = device.id;
        self.devices.push(device);
        self.add_rows(profile, input, output, Some(id));
        self.devices.len() - 1
    }

    fn add_rows(&mut self, profile: &Profile, input: &str, output: &str, device: Option<u32>) {
        for m in &profile.mappings {
            self.mappings.push(Mapping {
                port: Some(input.to_owned()),
                device,
                ..m.clone()
            });
        }
        for o in &profile.outputs {
            self.outputs.push(OutMapping {
                port: Some(output.to_owned()),
                device,
                ..o.clone()
            });
        }
        for r in &profile.pair_ranges {
            self.set_pair_range(*r);
        }
        if let Some(m) = &profile.messages
            && !self.port_messages.iter().any(|p| p.port == output)
        {
            self.port_messages.push(PortMessages {
                port: output.to_owned(),
                ..m.clone()
            });
        }
        if !self.midi_inputs.iter().any(|p| p == input) {
            self.midi_inputs.push(input.to_owned());
        }
        if !self.midi_outputs.iter().any(|p| p == output) {
            self.midi_outputs.push(output.to_owned());
        }
    }

    pub fn remove_ports(&mut self, input: &str, output: &str) {
        self.mappings.retain(|m| m.port.as_deref() != Some(input));
        self.outputs.retain(|o| o.port.as_deref() != Some(output));
        self.port_messages.retain(|m| m.port != output);
    }

    pub fn has_port(&self, input: &str) -> bool {
        self.mappings
            .iter()
            .any(|m| m.port.as_deref() == Some(input))
    }
}

#[cfg(test)]
mod tests {
    use super::card_named;

    #[test]
    fn a_native_card_is_found_by_the_model_in_its_name() {
        let devices = vec![
            "Built-in Output".to_owned(),
            "Vendor Kontrol S4 MK3".to_owned(),
        ];
        assert_eq!(
            card_named("Kontrol S4 MK3", &devices).as_deref(),
            Some("Vendor Kontrol S4 MK3")
        );
        assert_eq!(card_named("Kontrol S2 MK3", &devices), None);
    }

    use super::*;
    use crate::{Action, Trigger};

    #[test]
    fn a_profile_naming_a_removed_action_loads_without_it() {
        let flx4 = for_port("DDJ-FLX4").unwrap();
        let mut value = serde_json::to_value(&flx4).unwrap();
        value["mappings"]
            .as_array_mut()
            .unwrap()
            .insert(1, crate::tests::removed_action_row());
        let read: Profile = serde_json::from_value(value.clone()).expect("still a profile");
        assert_eq!(read, flx4, "every other row kept");

        let dir = std::env::temp_dir().join(format!("fades-removed-action-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("flx4.json"), value.to_string()).unwrap();
        let (found, errors) = read_dir(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(errors, Vec::<String>::new());
        assert_eq!(found, [flx4]);
    }

    #[test]
    fn sp404_pads_play_two_decks() {
        let press = |bytes: [u8; 3]| stock("SP-404MKII", &[bytes]).remove(0);
        let is = |action| vec![(action, Trigger::Press)];
        assert_eq!(press([0xB0, 0x14, 0x7F]), is(Action::PlayPause { deck: 0 }));
        assert_eq!(press([0xB1, 0x14, 0x7F]), is(Action::PlayPause { deck: 1 }));
        assert_eq!(press([0xB0, 0x14, 0x00]), Vec::new(), "let go");
        assert_eq!(
            press([0xBF, 0x0D, 0x7F]),
            is(Action::LoadSelected { deck: 1 })
        );
        assert_eq!(
            press([0xB5, 0x1F, 0x7F]),
            is(Action::Hotcue { deck: 1, slot: 7 })
        );
        let (set, _) = model("SP-404MKII");
        let mut f = crate::feedback::Feedback::default();
        for (waits, action) in [
            (true, Action::LoopOut { deck: 0 }),
            (false, Action::LoopActive { deck: 0 }),
        ] {
            f.decks[0].loop_in_set = waits;
            let on: Vec<Action> = set
                .mappings
                .iter()
                .filter(|m| crate::output::message(&m.input, 0) == Some([0xB4, 0x32, 0]))
                .filter(|m| crate::state::hold(&m.gate.states, &f))
                .map(|m| m.action)
                .collect();
            assert_eq!(on, [action], "out after an in, else on and off");
        }
        assert_eq!(
            press([0xBF, 0x1C, 0x7F]),
            is(Action::SlipRoll {
                deck: 1,
                beats: 2.0
            })
        );
        assert_eq!(
            press([0xBF, 0x15, 0x00]),
            [(
                Action::SlipRoll {
                    deck: 0,
                    beats: 0.25
                },
                Trigger::Release
            )],
            "a roll ends when let go"
        );
        assert_eq!(
            press([0xBF, 0x1D, 0x7F]),
            [(Action::LoopMove { deck: 0 }, Trigger::Delta(-1.0))]
        );
        for (pad, step) in [(0x33, -1.0), (0x34, 1.0)] {
            assert_eq!(
                press([0xB4, pad, 0x7F]),
                [(Action::LoopSizeStep { deck: 0 }, Trigger::Delta(step))]
            );
        }
        for o in &for_port("SP-404MKII").unwrap().outputs {
            let (off, on) = o.midi_range;
            assert!(off == 0 || off == on + 16, "dim is 16 up: {:?}", o.action);
        }
        for (row, stem) in [3, 2, 1, 0].into_iter().enumerate() {
            let mute = Action::Stem {
                deck: 1,
                stem,
                part: crate::StemPart::Mute,
            };
            let pad = 0x57 + 2 * u8::try_from(row).unwrap();
            assert_eq!(press([0xB5, pad, 0x7F]), is(mute), "the deck's own order");
            let send = Action::Stem {
                deck: 1,
                stem,
                part: crate::StemPart::FxAmount,
            };
            assert_eq!(press([0xB5, pad + 1, 0x7F]), is(send), "its FX beside it");
        }
        let backwards = Action::Reverse { deck: 0 };
        assert_eq!(press([0xB0, 0x1C, 0x7F]), is(backwards));
        assert_eq!(
            press([0xB0, 0x1C, 0x00]),
            [(backwards, Trigger::Release)],
            "forwards again when let go"
        );
        for (value, step) in [(0x00, 1.0), (0x7F, -1.0)] {
            assert_eq!(
                press([0xBF, 0x0E, value]),
                [(Action::BrowserUpDown, Trigger::Delta(step))]
            );
        }
        let p = for_port("SP-404MKII").unwrap();
        assert!(p.ask, "a sampler too: never taken over by itself");
        assert_eq!(
            p.audio.unwrap().decks,
            Some([Some((0, 1)), Some((2, 3)), None, None])
        );
    }

    #[test]
    fn a_second_unit_of_a_model_keeps_the_first_one() {
        let flx4 = for_port("DDJ-FLX4").unwrap();
        let mut set = MappingSet::default();
        set.add_profile(&flx4, "DDJ-FLX4", "DDJ-FLX4");
        set.sync_devices();
        let rows = set.mappings.len();
        let second = set.add_instance(&flx4, "DDJ-FLX4 #2", "DDJ-FLX4 #2");
        let (first, second) = (set.devices[0].clone(), set.devices[second].clone());
        assert_eq!(
            (first.name.as_str(), second.name.as_str()),
            (flx4.name().as_str(), flx4.name().as_str())
        );
        assert_ne!(first.id, second.id);
        assert_eq!(set.mappings.len(), rows * 2);
        assert_eq!(set.mappings.iter().filter(|m| first.owns(m)).count(), rows);
        assert_eq!(set.mappings.iter().filter(|m| second.owns(m)).count(), rows);
        let shared = set.add_instance(&flx4, "DDJ-FLX4", "DDJ-FLX4");
        assert_eq!(set.devices.len(), 3, "a third on the first one's port");
        assert_eq!(set.mappings.iter().filter(|m| first.owns(m)).count(), rows);
        assert_eq!(set.devices[shared].in_port.as_deref(), Some("DDJ-FLX4"));
    }

    #[test]
    fn shipped_profiles_load_and_have_mappings() {
        for text in FILES {
            if let Err(e) = serde_json::from_str::<Profile>(text) {
                panic!("{e}");
            }
        }
        assert_eq!(all().len(), FILES.len());
        for p in all() {
            assert!(
                !p.mappings.is_empty() && !p.ports.is_empty(),
                "{}",
                p.name()
            );
            assert!(p.mappings.iter().all(|m| m.port.is_none()), "{}", p.name());
        }
    }

    fn flx4() -> (MappingSet, crate::relative::Source) {
        let mut set = MappingSet::default();
        set.add_profile(&for_port("DDJ-FLX4").unwrap(), "DDJ-FLX4", "DDJ-FLX4");
        (set, crate::relative::Source::for_port("DDJ-FLX4"))
    }

    fn send(
        set: &MappingSet,
        source: &mut crate::relative::Source,
        bytes: &[u8],
    ) -> Vec<(Action, Trigger)> {
        let event = crate::midi::parse(bytes).expect("MIDI");
        set.map_source(
            &event,
            source,
            &crate::feedback::Feedback::default(),
            &|_| None,
        )
    }

    /// What `port`'s stock mapping does with each of `messages` in turn.
    fn stock(port: &str, messages: &[[u8; 3]]) -> Vec<Vec<(Action, Trigger)>> {
        let mut set = MappingSet::default();
        set.add_profile(&for_port(port).unwrap(), port, port);
        let mut source = crate::relative::Source::for_port(port);
        messages
            .iter()
            .map(|bytes| send(&set, &mut source, bytes))
            .collect()
    }

    #[test]
    fn shift_and_the_headphone_cue_switch_the_stem_knobs() {
        let stems = |channel| vec![(Action::StemKnobs { channel }, Trigger::Press)];
        let cue = |channel| vec![(Action::MonitorCue { channel }, Trigger::Press)];
        // SHIFT sends a note of its own.
        for port in ["DDJ-400", "DDJ-FLX4", "DDJ-SB2", "DDJ-1000"] {
            let sent = stock(port, &[[0x90, 0x54, 0x7F], [0x91, 0x68, 0x7F]]);
            assert_eq!(sent, [cue(0), stems(1)], "{port}");
        }
        // The same note, with SHIFT held as a modifier.
        let mut set = MappingSet::default();
        let port = "DENON MC7000";
        set.add_profile(&for_port(port).unwrap(), port, port);
        let mut source = crate::relative::Source::for_port(port);
        let press = [0x90, 0x1B, 0x7F];
        assert_eq!(send(&set, &mut source, &press), cue(0));
        source.modifiers.0[0] = 1;
        assert_eq!(send(&set, &mut source, &press), stems(0));
    }

    #[test]
    fn every_switch_of_the_stem_knobs_has_its_headphone_cue() {
        for p in all() {
            let of = |wanted: fn(&Action) -> Option<usize>| -> std::collections::BTreeSet<usize> {
                p.mappings
                    .iter()
                    .filter_map(|m| wanted(&m.action))
                    .collect()
            };
            let stems = of(|a| match a {
                Action::StemKnobs { channel } => Some(*channel),
                _ => None,
            });
            let cues = of(|a| match a {
                Action::MonitorCue { channel } => Some(*channel),
                _ => None,
            });
            assert!(
                stems.is_empty() || stems == cues,
                "{}: {stems:?} {cues:?}",
                p.name()
            );
        }
    }

    #[test]
    fn ready_decks_and_pad_modes_keep_apart() {
        let mut set = MappingSet::default();
        let port = "Reloop Ready In";
        set.add_profile(&for_port(port).unwrap(), port, "Reloop Ready Out");
        let mut src = crate::relative::Source::for_port(port);
        assert_eq!(
            send(&set, &mut src, &[0x90, 0x0C, 0x7F]),
            [(Action::PlayPause { deck: 0 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x91, 0x0C, 0x7F]),
            [(Action::PlayPause { deck: 1 }, Trigger::Press)]
        );
        send(&set, &mut src, &[0x94, 0x11, 0x7F]);
        let pad_b = send(&set, &mut src, &[0x95, 0x20, 0x7F]);
        assert!(
            pad_b.contains(&(Action::Hotcue { deck: 1, slot: 0 }, Trigger::Press)),
            "{pad_b:?}"
        );
        let pad_a = send(&set, &mut src, &[0x94, 0x20, 0x7F]);
        assert!(
            !pad_a
                .iter()
                .any(|(a, _)| matches!(a, Action::Hotcue { .. })),
            "{pad_a:?}"
        );
    }

    #[test]
    fn flx4_messages_become_actions() {
        let (set, mut src) = flx4();
        assert_eq!(
            send(&set, &mut src, &[0x91, 0x0B, 0x7F]),
            [(Action::PlayPause { deck: 1 }, Trigger::Press)]
        );
        match send(&set, &mut src, &[0xB0, 0x22, 0x42])[..] {
            [(Action::JogTurn { deck: 0 }, Trigger::Delta(d))] => {
                assert!((d - 2.0 / 720.0).abs() < 1e-6, "{d}");
            }
            ref other => panic!("{other:?}"),
        }
        assert_eq!(send(&set, &mut src, &[0xB0, 0x00, 0x40]), Vec::new());
        match send(&set, &mut src, &[0xB0, 0x20, 0x00])[..] {
            [(Action::Tempo { deck: 0 }, Trigger::Set(v))] => {
                assert!((v - 0.5).abs() < 1e-6, "{v}");
            }
            ref other => panic!("{other:?}"),
        }
        assert_eq!(
            send(&set, &mut src, &[0x97, 0x02, 0x7F]),
            [(Action::Hotcue { deck: 0, slot: 2 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x98, 0x02, 0x7F]),
            [(Action::DeleteHotcue { deck: 0, slot: 2 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x97, 0x35, 0x7F]),
            [(
                Action::SampleCell {
                    deck: 2,
                    slot: 1,
                    cell: 1
                },
                Trigger::Press
            )]
        );
        assert_eq!(
            send(&set, &mut src, &[0x98, 0x35, 0x7F]),
            [(
                Action::SampleCellStopLoad {
                    deck: 2,
                    slot: 1,
                    cell: 1
                },
                Trigger::Press
            )]
        );
        assert_eq!(
            send(&set, &mut src, &[0x96, 0x00, 0x7F]),
            [(Action::MixerFxNext, Trigger::Press)],
            "SMART CFX"
        );
        assert_eq!(send(&set, &mut src, &[0xB0, 0x05, 0x40]), Vec::new());
        assert!(
            matches!(
                send(&set, &mut src, &[0xB0, 0x25, 0x00])[..],
                [(Action::TempoFaderMove { deck: 0 }, Trigger::Set(_))]
            ),
            "SHIFT + TEMPO moves the fader alone"
        );
        assert_eq!(send(&set, &mut src, &[0xB6, 0x05, 0x40]), Vec::new());
        match send(&set, &mut src, &[0xB6, 0x25, 0x00])[..] {
            [(Action::HardwareMasterVolume, Trigger::Set(v))] => {
                assert!((v - 0.5).abs() < 1e-3, "MASTER LEVEL {v}");
            }
            ref other => panic!("{other:?}"),
        }
        assert_eq!(
            send(&set, &mut src, &[0x90, 0x12, 0x7F]),
            [(Action::LoopSizeStep { deck: 0 }, Trigger::Delta(-1.0))],
            "1/2X while a loop plays"
        );
        assert_eq!(
            send(&set, &mut src, &[0x91, 0x13, 0x7F]),
            [(Action::LoopSizeStep { deck: 1 }, Trigger::Delta(1.0))],
            "2X"
        );
        let mut other = crate::relative::Source::for_port("Other");
        assert_eq!(send(&set, &mut other, &[0x91, 0x0B, 0x7F]), Vec::new());
    }

    #[test]
    fn flx4_beat_fx_reaches_both_units_and_their_time() {
        let (set, mut src) = flx4();
        let time = |unit| Action::FxTime { unit };
        let assign = |channel, unit| Action::FxAssign { channel, unit };
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x4B, 0x7F]),
            [(time(0), Trigger::Delta(8.0))],
            "BEAT ▶ lengthens the effect by 1/8"
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x4A, 0x7F]),
            [(time(0), Trigger::Delta(-8.0))]
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x66, 0x7F]),
            [(time(0), Trigger::Reset)],
            "SHIFT + BEAT ◀ resets it"
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x10, 0x7F]),
            [
                (assign(0, 0), Trigger::Set(1.0)),
                (assign(0, 1), Trigger::Set(1.0))
            ],
            "channel switch on 1 or 1&2: channel 1 on, for both units"
        );
        assert_eq!(
            send(&set, &mut src, &[0x95, 0x11, 0x00]),
            [
                (assign(1, 0), Trigger::Set(0.0)),
                (assign(1, 1), Trigger::Set(0.0))
            ],
            "channel switch off 2 and 1&2: channel 2 off"
        );
        assert_eq!(send(&set, &mut src, &[0x94, 0x11, 0x00]), Vec::new());
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x47, 0x7F]),
            [(Action::FxOn { unit: 0 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x43, 0x7F]),
            Vec::new(),
            "SHIFT + ON/OFF switches to FX2"
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x4B, 0x7F]),
            [(time(1), Trigger::Delta(8.0))]
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x47, 0x7F]),
            [(Action::FxOn { unit: 1 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x63, 0x7F]),
            [(Action::FxSelect { unit: 1, slot: 0 }, Trigger::Delta(1.0))]
        );
        send(&set, &mut src, &[0x94, 0x43, 0x7F]);
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x47, 0x7F]),
            [(Action::FxOn { unit: 0 }, Trigger::Press)],
            "and back to FX1"
        );
    }

    fn model(port: &str) -> (MappingSet, crate::relative::Source) {
        let mut set = MappingSet::default();
        set.add_profile(&for_port(port).unwrap(), port, port);
        (set, crate::relative::Source::for_port(port))
    }

    #[test]
    fn flx2_jogs_have_420_counts_and_it_keeps_alive() {
        let (set, mut src) = model("DDJ-FLX2");
        match send(&set, &mut src, &[0xB1, 0x22, 0x41])[..] {
            [(Action::JogTurn { deck: 1 }, Trigger::Delta(d))] => {
                assert!((d - 1.0 / 420.0).abs() < 1e-6, "{d}");
            }
            ref other => panic!("{other:?}"),
        }
        assert_eq!(
            send(&set, &mut src, &[0x97, 0x60, 0x7F]),
            [(
                Action::LoopSize {
                    deck: 0,
                    beats: 0.25
                },
                Trigger::Press
            )]
        );
        let m = &set.port_messages[0];
        assert_eq!(m.keep_alive[6..11], [0x04, 0x0D, 0x00, 0x50, 0x02]);
    }

    #[test]
    fn ddj400_loop_and_fx_controls() {
        let (set, mut src) = model("DDJ-400");
        assert_eq!(
            send(&set, &mut src, &[0x90, 0x4D, 0x7F]),
            [(Action::LoopActive { deck: 0 }, Trigger::Press)],
            "RELOOP/EXIT"
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x47, 0x7F]),
            [(Action::FxOn { unit: 0 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x96, 0x47, 0x7F]),
            [(Action::LoadSelected { deck: 1 }, Trigger::Press)]
        );
        assert_eq!(set.port_messages[0].dump[6..8], [0x02, 0x06]);
    }

    #[test]
    fn ddj1000_jogs_and_faders_over_midi_and_its_pad_modes() {
        let (set, mut src) = model("DDJ-1000");
        let (action, d) = turns(&set, &mut src, &[0xB2, 0x22, 0x41]);
        assert_eq!(action, Action::JogTurn { deck: 2 });
        assert!((d - 1.0 / 12960.0).abs() < 1e-9, "{d}");
        send(&set, &mut src, &[0xB1, 0x13, 0x7F]);
        assert_eq!(
            send(&set, &mut src, &[0xB1, 0x33, 0x7F]),
            [(Action::Volume { channel: 1 }, Trigger::Set(1.0))]
        );
        send(&set, &mut src, &[0xB6, 0x1F, 0x00]);
        assert_eq!(
            send(&set, &mut src, &[0xB6, 0x3F, 0x00]),
            [(Action::Crossfader, Trigger::Set(0.0))]
        );
        assert_eq!(
            send(&set, &mut src, &[0x97, 0x00, 0x7F]),
            [(Action::Hotcue { deck: 0, slot: 0 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x98, 0x19, 0x7F]),
            [(
                Action::PadFx {
                    deck: 0,
                    bank: 0,
                    pad: 9
                },
                Trigger::Press
            )]
        );
        assert_eq!(
            send(&set, &mut src, &[0x99, 0x60, 0x7F]),
            [(
                Action::LoopSize {
                    deck: 1,
                    beats: 0.25
                },
                Trigger::Press
            )]
        );
        assert_eq!(
            send(&set, &mut src, &[0x90, 0x26, 0x7F]),
            [(
                Action::BeatJumpPage {
                    deck: 0,
                    direction: -1.0,
                    far: false
                },
                Trigger::Press
            )]
        );
        assert_eq!(
            send(&set, &mut src, &[0x96, 0x49, 0x7F]),
            [(Action::LoadSelected { deck: 3 }, Trigger::Press)]
        );
        assert_eq!(send(&set, &mut src, &[0x94, 0x47, 0x7F]), Vec::new());
        let m = &set.port_messages[0];
        assert_eq!(m.dump[6..11], [0x02, 0x00, 0x00, 0x03, 0x01]);
        assert_eq!(m.keep_alive[6..11], [0x02, 0x00, 0x00, 0x50, 0x01]);
    }

    #[test]
    fn ddj800_is_the_1000_with_6480_counts() {
        let (set, mut src) = model("DDJ-800");
        let (action, d) = turns(&set, &mut src, &[0xB1, 0x22, 0x41]);
        assert_eq!(action, Action::JogTurn { deck: 1 });
        assert!((d - 1.0 / 6480.0).abs() < 1e-9, "{d}");
        assert_eq!(
            send(&set, &mut src, &[0x99, 0x08, 0x7F]),
            Vec::new(),
            "hot cue 9 is not the app's"
        );
        assert_eq!(
            send(&set, &mut src, &[0x96, 0x46, 0x7F]),
            [(Action::LoadSelected { deck: 0 }, Trigger::Press)]
        );
        assert_eq!(set.port_messages[0].dump[6..8], [0x02, 0x09]);
    }

    #[test]
    fn ddj200_jogs_over_midi_and_no_sound_card() {
        let (set, mut src) = model("DDJ-200");
        let (action, d) = turns(&set, &mut src, &[0xB1, 0x22, 0x41]);
        assert_eq!(action, Action::JogTurn { deck: 1 });
        assert!((d - 1.0 / 420.0).abs() < 1e-6, "{d}");
        assert_eq!(
            send(&set, &mut src, &[0x90, 0x36, 0x7F]),
            [(Action::JogTouch { deck: 0 }, Trigger::Press)]
        );
        assert_eq!(set.port_messages[0].dump[6..8], [0x02, 0x0A]);
        assert!(for_port("DDJ-200").unwrap().audio.is_none());
    }

    #[test]
    fn r_series_jogs_and_faders_over_midi() {
        for (port, counts, model_byte) in [
            ("DDJ-RB", 720.0, 0x0E),
            ("DDJ-RR", 720.0, 0x0D),
            ("DDJ-RZ", 3240.0, 0x04),
            ("DDJ-RZX", 3240.0, 0x14),
        ] {
            let (set, mut src) = model(port);
            let (action, d) = turns(&set, &mut src, &[0xB1, 0x22, 0x41]);
            assert_eq!(action, Action::JogTurn { deck: 1 }, "{port}");
            assert!((d - 1.0 / counts).abs() < 1e-6, "{port} {d}");
            send(&set, &mut src, &[0xB0, 0x13, 0x00]);
            assert_eq!(
                send(&set, &mut src, &[0xB0, 0x33, 0x00]),
                [(Action::Volume { channel: 0 }, Trigger::Set(0.0))],
                "{port}"
            );
            assert_eq!(
                send(&set, &mut src, &[0x96, 0x46, 0x7F]),
                [(Action::LoadSelected { deck: 0 }, Trigger::Press)],
                "{port}"
            );
            let m = &set.port_messages[0];
            assert_eq!(
                m.dump[6..11],
                [0x00, model_byte, 0x00, 0x03, 0x01],
                "{port}"
            );
        }
        let (rzx, _) = model("DDJ-RZX");
        assert_eq!(rzx.port_messages[0].quit[0][9..11], [0x50, 0x00]);
    }

    #[test]
    fn wego4_jogs_and_faders_over_midi() {
        let (set, mut src) = model("DDJ-WeGO4");
        let (action, d) = turns(&set, &mut src, &[0xB0, 0x22, 0x3F]);
        assert_eq!(action, Action::JogTurn { deck: 0 });
        assert!((d + 1.0 / 420.0).abs() < 1e-6, "{d}");
        send(&set, &mut src, &[0xB6, 0x15, 0x7F]);
        assert_eq!(
            send(&set, &mut src, &[0xB6, 0x35, 0x7F]),
            [(Action::Volume { channel: 1 }, Trigger::Set(1.0))]
        );
        assert_eq!(set.port_messages[0].dump[6..8], [0x01, 0x00]);
    }

    #[test]
    fn four_deck_models_drive_decks_3_and_4_and_follow_the_side() {
        let (set, mut src) = model("DDJ-FLX6");
        assert_eq!(
            send(&set, &mut src, &[0x92, 0x0B, 0x7F]),
            [(Action::PlayPause { deck: 2 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x93, 0x3C, 0x7F]),
            [(Action::DeckFocus { deck: 3 }, Trigger::Press)]
        );
        assert!(
            set.mappings
                .iter()
                .filter(|m| matches!(m.action, Action::Tempo { .. }))
                .all(|m| m.soft_takeover),
            "tempo takes over"
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x48, 0x7F]),
            [(Action::FxButton { unit: 0, button: 1 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x1E, 0x7F]),
            [(
                Action::FxAssignHeld {
                    channel: 2,
                    unit: 0
                },
                Trigger::Press
            )]
        );
        match send(&set, &mut src, &[0xB3, 0x22, 0x41])[..] {
            [(Action::JogTurn { deck: 3 }, Trigger::Delta(d))] => {
                assert!((d - 1.0 / 6480.0).abs() < 1e-9, "{d}");
            }
            ref other => panic!("{other:?}"),
        }
        for port in ["DDJ-XP1", "DDJ-XP2", "Pioneer DDJ-SP1"] {
            let (set, _) = model(port);
            assert!(
                set.mappings
                    .iter()
                    .any(|m| matches!(m.action, Action::Hotcue { .. })),
                "{port}"
            );
        }
        let (sr, _) = model("PIONEER DDJ-SR");
        assert_eq!(sr.port_messages[0].connect, [vec![0x9B, 0x08, 0x00]]);
    }

    #[test]
    fn every_model_plays_and_lights_play_on_its_first_deck() {
        let decks = all().into_iter().filter(|p| {
            p.mappings
                .iter()
                .any(|m| matches!(m.action, Action::PlayPause { .. }))
        });
        for p in decks {
            let port = &p.ports[0];
            let play = |action| action == Action::PlayPause { deck: 0 };
            let button = p
                .mappings
                .iter()
                .find(|m| {
                    play(m.action)
                        && m.input.midi_id().is_some()
                        && m.gate.conditions.iter().all(|c| c.value == 0)
                })
                .unwrap_or_else(|| panic!("{port}: no play button"));
            let (set, mut src) = model(port);
            let press = crate::output::message(&button.input, 0x7F).unwrap();
            assert_eq!(
                send(&set, &mut src, &press),
                [(Action::PlayPause { deck: 0 }, Trigger::Press)],
                "{port}"
            );
            let light = p
                .outputs
                .iter()
                .find(|o| play(o.action) && o.output == button.input)
                .unwrap_or_else(|| panic!("{port}: no play light"));
            let lit = crate::output::message(&light.output, light.midi_range.1).unwrap();
            let mut f = crate::feedback::Feedback::default();
            f.decks[0].playing = true;
            let out = crate::output::Sender::default().update(
                &set.outputs,
                &f,
                &crate::modifier::Modifiers::default(),
                &[],
                false,
            );
            assert!(out.contains(&lit), "{port}");
        }
    }

    fn turns(set: &MappingSet, src: &mut crate::relative::Source, bytes: &[u8]) -> (Action, f32) {
        match send(set, src, bytes)[..] {
            [(action, Trigger::Delta(d))] => (action, d),
            ref other => panic!("{other:?}"),
        }
    }

    #[test]
    fn inpulse_300_jogs_pads_and_vinyl() {
        let (set, mut src) = model("DJControl Inpulse 300");
        let (a, d) = turns(&set, &mut src, &[0xB1, 0x0A, 0x01]);
        assert_eq!(a, Action::JogTurn { deck: 0 });
        assert!((d - 1.0 / 248.0).abs() < 1e-6, "{d}");
        let (a, d) = turns(&set, &mut src, &[0xB5, 0x0A, 0x7F]);
        assert_eq!(a, Action::JogTurn { deck: 1 });
        assert!((d + 4.0 / 248.0).abs() < 1e-6, "{d}");
        assert_eq!(
            send(&set, &mut src, &[0x96, 0x02, 0x7F]),
            [(Action::Hotcue { deck: 0, slot: 2 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x97, 0x0A, 0x7F]),
            [(Action::DeleteHotcue { deck: 1, slot: 2 }, Trigger::Press)]
        );
        assert_eq!(
            send(&set, &mut src, &[0x96, 0x35, 0x7F]),
            [(
                Action::SampleCell {
                    deck: 2,
                    slot: 1,
                    cell: 1
                },
                Trigger::Press
            )]
        );
        let vinyl = |src: &mut crate::relative::Source| {
            let out = send(&set, src, &[0x91, 0x03, 0x7F]);
            send(&set, src, &[0x91, 0x03, 0x00]);
            out
        };
        let jog = |turntable| Action::JogMode { deck: 0, turntable };
        assert_eq!(vinyl(&mut src), [(jog(false), Trigger::Press)]);
        assert_eq!(vinyl(&mut src), [(jog(true), Trigger::Press)]);
    }

    #[test]
    fn inpulse_500_left_side_drives_deck_a_or_c() {
        let (set, mut src) = model("DJControl Inpulse 500");
        let play = |src: &mut crate::relative::Source| send(&set, src, &[0x91, 0x07, 0x7F]);
        assert_eq!(
            play(&mut src),
            [(Action::PlayPause { deck: 0 }, Trigger::Press)]
        );
        send(&set, &mut src, &[0x90, 0x16, 0x7F]);
        assert_eq!(
            play(&mut src),
            [(Action::PlayPause { deck: 2 }, Trigger::Press)]
        );
        let (a, d) = turns(&set, &mut src, &[0xB1, 0x0A, 0x01]);
        assert_eq!(a, Action::JogTurn { deck: 2 });
        assert!((d - 1.0 / 720.0).abs() < 1e-6, "{d}");
        assert_eq!(
            send(&set, &mut src, &[0x92, 0x07, 0x7F]),
            [(Action::PlayPause { deck: 1 }, Trigger::Press)]
        );
        send(&set, &mut src, &[0x90, 0x14, 0x7F]);
        assert_eq!(
            play(&mut src),
            [(Action::PlayPause { deck: 0 }, Trigger::Press)]
        );
    }

    #[test]
    fn mixtrack_pro_fx_shift_and_pad_modes_in_software() {
        let (set, mut src) = model("Mixtrack Pro FX");
        let (a, d) = turns(&set, &mut src, &[0xB1, 0x06, 0x02]);
        assert_eq!(a, Action::JogTurn { deck: 1 });
        assert!((d - 2.0 / 1024.0).abs() < 1e-6, "{d}");
        send(&set, &mut src, &[0x90, 0x20, 0x7F]);
        let (a, _) = turns(&set, &mut src, &[0xB1, 0x06, 0x7F]);
        assert_eq!(a, Action::JogSearch { deck: 1 });
        send(&set, &mut src, &[0x80, 0x20, 0x00]);
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x14, 0x7F]),
            [(Action::Hotcue { deck: 0, slot: 0 }, Trigger::Press)]
        );
        send(&set, &mut src, &[0x94, 0x0D, 0x7F]);
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x15, 0x7F]),
            [(
                Action::LoopSize {
                    deck: 0,
                    beats: 0.125
                },
                Trigger::Press
            )]
        );
        let start = set.port_messages[0].on_connect();
        assert_eq!(start.len(), 3);
        assert_eq!(start[1], [0xF0, 0x00, 0x20, 0x7F, 0x03, 0xF7]);
        let slot = Action::FxButton { unit: 1, button: 0 };
        assert_eq!(
            send(&set, &mut src, &[0xB9, 0x03, 0x02]),
            [(slot, Trigger::Set(1.0))]
        );
        assert_eq!(
            send(&set, &mut src, &[0xB9, 0x03, 0x00]),
            [(slot, Trigger::Set(0.0))]
        );
        assert_eq!(
            send(&set, &mut src, &[0x95, 0x15, 0x7F]),
            [(Action::Hotcue { deck: 1, slot: 1 }, Trigger::Press)]
        );
        let (set, mut src) = model("Mixtrack Platinum FX");
        send(&set, &mut src, &[0x96, 0x0B, 0x7F]);
        assert_eq!(
            send(&set, &mut src, &[0x96, 0x14, 0x7F]),
            [(
                Action::SampleCell {
                    deck: 2,
                    slot: 0,
                    cell: 0
                },
                Trigger::Press
            )]
        );
        assert_eq!(
            send(&set, &mut src, &[0x97, 0x14, 0x7F]),
            [(Action::Hotcue { deck: 3, slot: 0 }, Trigger::Press)]
        );
        let jog = |deck, turntable| (Action::JogMode { deck, turntable }, Trigger::Press);
        assert_eq!(send(&set, &mut src, &[0x92, 0x07, 0x7F]), [jog(2, false)]);
        assert_eq!(send(&set, &mut src, &[0x90, 0x07, 0x7F]), [jog(0, false)]);
        send(&set, &mut src, &[0x92, 0x08, 0x7F]);
        let assign = |unit| Action::FxAssign { channel: 2, unit };
        assert_eq!(
            send(&set, &mut src, &[0xB8, 0x03, 0x01]),
            [
                (assign(0), Trigger::Set(1.0)),
                (assign(1), Trigger::Set(1.0))
            ]
        );
    }

    #[test]
    fn mc7000_jogs_shift_and_pad_modes() {
        let (set, mut src) = model("DENON MC7000");
        let (a, d) = turns(&set, &mut src, &[0xB2, 0x06, 0x03]);
        assert_eq!(a, Action::JogTurn { deck: 2 });
        assert!((d - 3.0 / 894.0).abs() < 1e-6, "{d}");
        send(&set, &mut src, &[0x90, 0x32, 0x7F]);
        assert_eq!(
            turns(&set, &mut src, &[0xB2, 0x06, 0x01]).0,
            Action::JogSearch { deck: 2 }
        );
        assert_eq!(
            turns(&set, &mut src, &[0xB1, 0x06, 0x01]).0,
            Action::JogTurn { deck: 1 }
        );
        send(&set, &mut src, &[0x90, 0x32, 0x00]);
        send(&set, &mut src, &[0x94, 0x09, 0x7F]);
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x15, 0x7F]),
            [(
                Action::BeatJump {
                    deck: 0,
                    beats: 2.0
                },
                Trigger::Press
            )]
        );
        assert_eq!(
            send(&set, &mut src, &[0x94, 0x19, 0x7F]),
            [(
                Action::BeatJump {
                    deck: 0,
                    beats: -2.0
                },
                Trigger::Press
            )]
        );
        let jog = |deck| {
            (
                Action::JogMode {
                    deck,
                    turntable: false,
                },
                Trigger::Press,
            )
        };
        assert_eq!(send(&set, &mut src, &[0x92, 0x07, 0x7F]), [jog(2)]);
        assert_eq!(send(&set, &mut src, &[0x90, 0x07, 0x7F]), [jog(0)]);
        let side = Action::XfaderAssign { channel: 3 };
        assert_eq!(
            send(&set, &mut src, &[0x93, 0x1E, 0x01]),
            [(side, Trigger::Set(1.0))]
        );
        assert_eq!(
            send(&set, &mut src, &[0x93, 0x1E, 0x00]),
            [(side, Trigger::Set(0.5))]
        );
        assert_eq!(
            send(&set, &mut src, &[0x95, 0x15, 0x00]),
            [(Action::Hotcue { deck: 1, slot: 1 }, Trigger::Release)]
        );
    }

    #[test]
    fn flx4_pad_mode_buttons_light_the_chosen_mode() {
        let (set, mut src) = flx4();
        send(&set, &mut src, &[0x90, 0x20, 0x7F]);
        send(&set, &mut src, &[0x91, 0x6F, 0x7F]);
        assert_eq!(src.modifiers.0[2..4], [2, 7], "BEAT JUMP / KEY SHIFT");
        let out = crate::output::Sender::default().update(
            &set.outputs,
            &crate::feedback::Feedback::default(),
            &src.modifiers,
            &[],
            false,
        );
        assert!(out.contains(&[0x90, 0x20, 0x7F]) && out.contains(&[0x90, 0x1B, 0x00]));
        assert!(out.contains(&[0x91, 0x6F, 0x7F]) && out.contains(&[0x91, 0x1B, 0x00]));
        assert!(
            out.contains(&[0x90, 0x10, 0x7F]) && out.contains(&[0x90, 0x4C, 0x7F]),
            "loop IN / IN ADJ lit while no loop plays"
        );
    }

    #[test]
    fn flx4_leds_follow_the_decks() {
        let (set, _) = flx4();
        let mut f = crate::feedback::Feedback::default();
        f.decks[1].synced = true;
        f.decks[0].loaded = true;
        f.decks[1].loop_active = true;
        f.decks[0].hotcues[3] = crate::feedback::HotcueKind::Cue;
        let mut sent = crate::output::Sender::default();
        let out = sent.update(
            &set.outputs,
            &f,
            &crate::modifier::Modifiers::default(),
            &[],
            false,
        );
        assert!(out.contains(&[0x91, 0x58, 0x7F]), "deck B SYNC lit");
        assert!(out.contains(&[0x90, 0x58, 0x00]), "deck A SYNC off");
        assert!(
            out.contains(&[0x9F, 0x00, 0x7F]) && out.contains(&[0x9F, 0x01, 0x00]),
            "the controller learns which decks hold a track (its pad modes need it)"
        );
        assert!(
            out.contains(&[0x9F, 0x05, 0x7F]) && out.contains(&[0x9F, 0x04, 0x00]),
            "and which decks loop (CUE/LOOP CALL then size the loop)"
        );
        assert!(out.contains(&[0x97, 0x03, 0x7F]) && out.contains(&[0x98, 0x03, 0x7F]));
        assert!(out.contains(&[0x97, 0x04, 0x00]));
    }

    #[test]
    fn user_profiles_join_and_replace_the_shipped_ones() {
        let dir = std::env::temp_dir().join(format!("fades-user-profiles-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut mine = for_port("DDJ-FLX4").unwrap();
        mine.notes = "mine".into();
        std::fs::write(dir.join("flx4.json"), serde_json::to_string(&mine).unwrap()).unwrap();
        let other = Profile {
            brand: "Acme".into(),
            model: "One".into(),
            ..mine.clone()
        };
        std::fs::write(dir.join("one.json"), serde_json::to_string(&other).unwrap()).unwrap();
        std::fs::write(dir.join("bad.json"), "{").unwrap();
        std::fs::write(dir.join("notes.txt"), "x").unwrap();
        let (found, errors) = read_dir(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((found.len(), errors.len()), (2, 1));
        let list = with_user(found);
        assert_eq!(list.len(), all().len() + 1);
        assert_eq!(list[0].brand, "Acme");
        assert!(
            list.iter()
                .any(|p| p.model == "DDJ-FLX4" && p.notes == "mine")
        );
        assert_eq!(read_dir(std::path::Path::new("/nonexistent")).0, Vec::new());
    }

    #[test]
    fn adding_a_profile_ties_it_to_its_ports() {
        let p = for_port("DDJ-FLX4").expect("FLX4");
        let mut set = MappingSet::default();
        set.add_profile(&p, "DDJ-FLX4", "DDJ-FLX4");
        set.add_profile(&p, "DDJ-FLX4", "DDJ-FLX4");
        assert_eq!(set.mappings.len(), p.mappings.len(), "added once");
        assert!(set.has_port("DDJ-FLX4"));
        assert_eq!(set.midi_inputs, ["DDJ-FLX4"]);
        assert_eq!(set.port_messages.len(), 1);
        assert_eq!(set.port_messages[0].port, "DDJ-FLX4");
        set.remove_ports("DDJ-FLX4", "DDJ-FLX4");
        assert!(set.mappings.is_empty() && set.outputs.is_empty());
    }
}

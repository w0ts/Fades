//! A controller's configuration in a file of our own (`.fctl`; `.bsctl` under the app's earlier name): its
//! settings and the mapping in use. Read field by field; a mapping file
//! (`.fmap`, or `.bsmap`) or another app's `.tsi` still imports a mapping alone.

use fades_control::device::{Device, Kind};
use fades_control::table::{self, Owner, TableFile};
use serde_json::{Value, json};

use super::Controls;
use super::manager::Selected;
use super::tables::owns_fn;

pub(super) const EXTENSION: &str = "fctl";
/// The extension of controller files written under the app's earlier name.
pub(super) const EARLIER_EXTENSION: &str = "bsctl";
const FORMAT: &str = "fades-controller";
/// The format name in controller files written under the app's earlier name.
const EARLIER_FORMAT: &str = "backspn-controller";
const VERSION: u32 = 1;

/// The settings of a controller saved with its mapping.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Config {
    pub name: String,
    pub comment: String,
    pub target: Option<usize>,
    pub in_port: Option<String>,
    pub out_port: Option<String>,
    pub mapping: Option<TableFile>,
}

impl Config {
    fn of(device: &Device) -> Self {
        Self {
            name: device.name.clone(),
            comment: device.comment.clone(),
            target: device.target,
            in_port: device.in_port.clone(),
            out_port: device.out_port.clone(),
            mapping: None,
        }
    }
}

/// The file's text: the settings and the mapping (a mapping file's text).
pub(super) fn write(config: &Config, mapping: Option<&str>) -> String {
    let mapping = mapping.and_then(|text| serde_json::from_str::<Value>(text).ok());
    let file = json!({
        "format": FORMAT,
        "version": VERSION,
        "controller": {
            "name": config.name,
            "comment": config.comment,
            "target": config.target,
            "in_port": config.in_port,
            "out_port": config.out_port,
        },
        "mapping": mapping,
    });
    serde_json::to_string_pretty(&file).unwrap_or_default()
}

/// Reads a controller file; an unreadable setting keeps its default.
pub(super) fn parse(text: &str) -> Result<Config, String> {
    let file: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    let format = file.get("format").and_then(Value::as_str);
    if format != Some(FORMAT) && format != Some(EARLIER_FORMAT) {
        return Err("not a controller file".to_owned());
    }
    let version = file.get("version").and_then(Value::as_u64).unwrap_or(0);
    if version > u64::from(VERSION) {
        return Err(format!(
            "made by a newer version (format {version}; this one reads {VERSION})"
        ));
    }
    let controller = file.get("controller").unwrap_or(&Value::Null);
    let mapping = match file.get("mapping") {
        None | Some(Value::Null) => None,
        Some(m) => Some(table::parse(&m.to_string())?),
    };
    Ok(Config {
        name: read(controller, "name").unwrap_or_default(),
        comment: read(controller, "comment").unwrap_or_default(),
        target: read(controller, "target"),
        in_port: read(controller, "in_port"),
        out_port: read(controller, "out_port"),
        mapping,
    })
}

/// One field of the file; `None` when it is missing or unreadable.
fn read<T: serde::de::DeserializeOwned>(object: &Value, key: &str) -> Option<T> {
    serde_json::from_value(object.get(key)?.clone()).ok()
}

/// The file name a controller's configuration is offered under.
pub(super) fn file_name(name: &str) -> String {
    let mapping = table::file_name(name);
    let base = mapping
        .strip_suffix(table::EXTENSION)
        .unwrap_or(&mapping)
        .trim_end_matches('.');
    format!("{base}.{EXTENSION}")
}

/// Whether a port saved in a file can be used here: it is plugged in.
pub(super) fn usable(port: Option<&String>, present: &[String]) -> bool {
    port.is_none_or(|p| present.contains(p))
}

impl Controls {
    pub(super) fn export_config(&mut self) {
        let Some(owner) = self.selected_owner() else {
            return;
        };
        let config = match self.manager.selected {
            Some(Selected::Device(i)) => self.set.devices.get(i).map(Config::of),
            Some(Selected::Native(name)) => Some(Config {
                name: name.to_owned(),
                ..Config::default()
            }),
            None => None,
        };
        let Some(config) = config else {
            return;
        };
        let mapping = self.set.active_table(&owner).and_then(|i| {
            let owns = owns_fn(&self.devices, &owner);
            self.set.export_table(i, &owns)
        });
        let text = write(&config, mapping.as_deref());
        let name = config.name;
        let file = file_name(&name);
        self.dialog.open(
            move || {
                crate::native_dialog::FileDialog::new()
                    .add_filter("Controller", &[EXTENSION])
                    .set_file_name(file)
                    .save_file()
            },
            move |c: &mut Self, path| {
                c.message = Some(match std::fs::write(&path, text) {
                    Ok(()) => format!("Exported {name} to {}", path.display()),
                    Err(e) => format!("Cannot write {}: {e}", path.display()),
                });
            },
        );
    }

    pub(super) fn import_config(&mut self) {
        let Some(owner) = self.selected_owner() else {
            return;
        };
        self.dialog.open(
            || {
                crate::native_dialog::FileDialog::new()
                    .add_filter(
                        "Controller or mapping",
                        &[
                            EXTENSION,
                            EARLIER_EXTENSION,
                            table::EXTENSION,
                            table::EARLIER_EXTENSION,
                            "tsi",
                        ],
                    )
                    .pick_file()
            },
            move |c: &mut Self, path| c.import_config_from(&owner, &path),
        );
    }

    pub(super) fn import_config_from(&mut self, owner: &Owner, path: &std::path::Path) {
        let ours = path.extension().is_some_and(|e| {
            e.eq_ignore_ascii_case(EXTENSION) || e.eq_ignore_ascii_case(EARLIER_EXTENSION)
        });
        if !ours {
            self.import_table_from(owner, path);
            return;
        }
        let config = std::fs::read_to_string(path)
            .map_err(|e| e.to_string())
            .and_then(|text| parse(&text));
        match config {
            Ok(config) => self.apply_config(owner, config),
            Err(e) => self.message = Some(format!("Cannot read {}: {e}", path.display())),
        }
    }

    /// Gives the controller the file's settings (its ports only when they
    /// are plugged in here) and adds the file's mapping to its own.
    pub(super) fn apply_config(&mut self, owner: &Owner, config: Config) {
        if let Owner::Device(id) = owner
            && let Some(i) = self.set.devices.iter().position(|d| d.id == *id)
        {
            let names = self.profile_names();
            let d = &mut self.set.devices[i];
            d.comment.clone_from(&config.comment);
            d.target = config.target;
            if config.name != d.name {
                d.rename(&config.name, &names);
            }
            if d.kind == Kind::Midi {
                if usable(config.in_port.as_ref(), &self.input_ports()) {
                    self.move_in_port(i, config.in_port.as_deref());
                }
                if usable(config.out_port.as_ref(), &self.output_ports()) {
                    self.move_out_port(i, config.out_port.as_deref());
                }
            }
        }
        match config.mapping {
            Some(mapping) => self.add_imported(owner, vec![mapping]),
            None => self.message = Some("Settings imported; the file has no mapping".to_owned()),
        }
        self.resend_leds();
        self.save();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_control::MappingSet;
    use fades_control::table::For;

    fn knobs() -> Device {
        Device {
            comment: "left".into(),
            target: Some(2),
            ..Device::midi("Knobs", Some("K".into()), Some("K out".into()))
        }
    }

    #[test]
    fn a_controller_file_keeps_its_settings_and_mapping() {
        let mut set = MappingSet::default();
        set.devices.push(knobs());
        set.sync_tables(&[]);
        let i = set.devices.iter().position(|d| d.name == "Knobs").unwrap();
        let owner = set.owner_of(i).unwrap();
        let mapping = set.export_table(set.active_table(&owner).unwrap(), &table::no_native);
        let text = write(&Config::of(&set.devices[i]), mapping.as_deref());
        let read = parse(&text).unwrap();
        assert_eq!(read.name, "Knobs");
        assert_eq!(read.comment, "left");
        assert_eq!(read.target, Some(2));
        assert_eq!(read.in_port.as_deref(), Some("K"));
        assert_eq!(read.out_port.as_deref(), Some("K out"));
        assert_eq!(read.mapping.unwrap().target, For::Midi);
    }

    #[test]
    fn unreadable_settings_fall_back_and_other_files_are_refused() {
        let text = r#"{"format": "fades-controller", "version": 1,
            "controller": {"name": 3, "target": "left", "comment": "c"}}"#;
        let read = parse(text).unwrap();
        assert_eq!(
            (read.name.as_str(), read.target, read.comment.as_str()),
            ("", None, "c")
        );
        assert!(read.mapping.is_none());
        assert!(parse(r#"{"format": "fades-mapping"}"#).is_err());
        assert!(parse(r#"{"format": "fades-controller", "version": 9}"#).is_err());
        assert!(parse("[").is_err());
    }

    #[test]
    fn controller_files_of_the_earlier_name_are_read() {
        let text = r#"{"format": "backspn-controller", "version": 1,
            "controller": {"name": "Knobs", "target": 1}}"#;
        let read = parse(text).unwrap();
        assert_eq!((read.name.as_str(), read.target), ("Knobs", Some(1)));
    }

    #[test]
    fn the_file_is_named_after_the_controller() {
        assert_eq!(file_name("DDJ: left"), "DDJ- left.fctl");
        assert_eq!(file_name(""), "mapping.fctl");
    }

    #[test]
    fn saved_ports_are_used_only_when_plugged_in() {
        let present = vec!["K".to_owned()];
        assert!(usable(Some(&"K".to_owned()), &present));
        assert!(!usable(Some(&"Z".to_owned()), &present));
        assert!(usable(None, &present), "every port");
    }

    #[test]
    fn importing_a_controller_file_sets_the_controller_and_adds_its_mapping() {
        let mut c = Controls::detached();
        c.set.devices.push(knobs());
        c.sync_tables();
        let owner = c.set.owner_of(1).unwrap();
        let mapping = c
            .set
            .export_table(c.set.active_table(&owner).unwrap(), &table::no_native);
        let mut config = parse(&write(&Config::of(&c.set.devices[1]), mapping.as_deref())).unwrap();
        config.comment = "right".into();
        config.target = Some(1);
        config.in_port = Some("Not here".into());
        let tables = c.set.tables_of(&owner).len();
        c.apply_config(&owner, config);
        let d = &c.set.devices[1];
        assert_eq!((d.comment.as_str(), d.target), ("right", Some(1)));
        assert_eq!(d.in_port.as_deref(), Some("K"), "absent port not taken");
        assert_eq!(c.set.tables_of(&owner).len(), tables + 1);
    }
}

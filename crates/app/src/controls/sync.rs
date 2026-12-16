//! Wi-Fi sync of controller mappings: this device's mapping tables as `.fmap`
//! items, and the replacing of tables by the ones that arrived.
//!
//! A table is found by the controller it is for (a keyboard, a MIDI
//! controller by name, a native controller by model) and its own name, never
//! by a MIDI port: the `.fmap` text carries no port and no device number
//! (`MappingSet::export_table` strips them). A table is put under a
//! controller of that name that this device already has; otherwise it is
//! skipped and said so. Which controller is selected, and which table is in
//! use, are never touched. Stock tables (the rows the app ships) are not
//! synced: they come with the app.

use fades_control::Mapping;
use fades_control::device::Kind;
use fades_control::output::OutMapping;
use fades_control::table::{self, For, Owner};
use serde_json::Value;

use super::Controls;
use super::tables::owns_fn;

/// Separates the parts of an item's name: not a character a person types.
const SEP: char = '\u{1f}';

/// The item name of a table: what it is for, the controller's name, and the
/// table's own name.
pub(crate) fn key_of(target: &For, model: &str, name: &str) -> String {
    let (kind, model) = match target {
        For::Keyboard => ("keyboard", ""),
        For::Midi => ("midi", model),
        For::Native(native) => ("native", native.as_str()),
    };
    format!("{kind}{SEP}{model}{SEP}{name}")
}

/// The parts of an item name: what it is for, the controller, the table.
pub(crate) fn parts_of(key: &str) -> Option<(&str, &str, &str)> {
    let mut parts = key.splitn(3, SEP);
    Some((parts.next()?, parts.next()?, parts.next()?))
}

/// What a person reads: "Table (Controller)".
pub(crate) fn label_of(key: &str) -> String {
    match parts_of(key) {
        Some((_, "", name)) => format!("{name} (keyboard)"),
        Some((_, model, name)) => format!("{name} ({model})"),
        None => key.to_owned(),
    }
}

/// One table of this device, as it travels.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TableItem {
    pub key: String,
    /// The `.fmap` text: no port, no device number.
    pub text: String,
}

/// What replacing tables did, and what is needed to undo it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Replaced {
    /// The tables that were replaced, as they were before (`.fmap` texts).
    pub before: Vec<TableItem>,
    /// The tables that were added (keys): they did not exist here.
    pub added: Vec<String>,
    /// Tables not taken, with the reason.
    pub skipped: Vec<(String, String)>,
}

impl Replaced {
    pub fn changed(&self) -> bool {
        !self.before.is_empty() || !self.added.is_empty()
    }
}

impl Controls {
    /// The item key of the table at `index`.
    fn table_key(&self, index: usize) -> Option<String> {
        let table = self.set.tables.get(index)?;
        let model = match &table.owner {
            Owner::Native(_) => "",
            Owner::Device(id) => &self.set.devices.iter().find(|d| d.id == *id)?.name,
        };
        Some(key_of(&self.set.kind_of(&table.owner)?, model, &table.name))
    }

    /// The person's own tables (not the stock ones) with their keys. Of two
    /// with one key only the first travels: they cannot be told apart.
    fn own_tables(&self) -> Vec<(String, usize)> {
        let mut own: Vec<(String, usize)> = (0..self.set.tables.len())
            .filter(|&i| !self.set.tables[i].untouched)
            .filter_map(|i| Some((self.table_key(i)?, i)))
            .collect();
        own.sort();
        own.dedup_by(|b, a| a.0 == b.0);
        own
    }

    /// Whether a table's rows can be told from the others': the rows of a
    /// native controller's table in use are known by its driver.
    fn readable_table(&self, index: usize) -> bool {
        let table = &self.set.tables[index];
        match &table.owner {
            Owner::Native(name) => !table.active || self.devices.iter().any(|d| d.name() == name),
            Owner::Device(_) => true,
        }
    }

    fn table_item(&self, key: String, index: usize) -> Option<TableItem> {
        let owns = owns_fn(&self.devices, &self.set.tables[index].owner);
        let text = self.set.export_table(index, &owns)?;
        Some(TableItem { key, text })
    }

    /// Every table that is the person's own (not a stock one), as items.
    pub(crate) fn sync_items(&self) -> Vec<TableItem> {
        self.own_tables()
            .into_iter()
            .filter(|&(_, i)| self.readable_table(i))
            .filter_map(|(key, i)| self.table_item(key, i))
            .collect()
    }

    /// The person's own table of this key, as an item.
    pub(crate) fn sync_item(&self, key: &str) -> Option<TableItem> {
        self.own_tables()
            .into_iter()
            .find(|(k, i)| k == key && self.readable_table(*i))
            .and_then(|(key, i)| self.table_item(key, i))
    }

    /// The keys of the person's own tables that cannot be items now.
    pub(crate) fn sync_kept(&self) -> Vec<String> {
        self.own_tables()
            .into_iter()
            .filter(|&(_, i)| !self.readable_table(i))
            .map(|(key, _)| key)
            .collect()
    }

    /// The item key of the table at `index` when it is the person's own (a
    /// stock table is not sent: it comes with the app).
    pub(crate) fn sync_key_of(&self, index: usize) -> Option<String> {
        self.set.tables.get(index).filter(|t| !t.untouched)?;
        self.table_key(index)
    }

    fn owner_for(&self, target: &For) -> Option<Owner> {
        match target {
            For::Keyboard => self
                .set
                .devices
                .iter()
                .find(|d| d.kind == Kind::Keyboard)
                .map(|d| Owner::Device(d.id)),
            For::Midi => None,
            For::Native(model) => self
                .set
                .tables
                .iter()
                .any(|t| matches!(&t.owner, Owner::Native(m) if m == model))
                .then(|| Owner::Native(model.clone())),
        }
    }

    fn owner_of_file(&self, file: &table::TableFile) -> Option<Owner> {
        match &file.target {
            For::Midi => self
                .set
                .devices
                .iter()
                .find(|d| d.kind == Kind::Midi && d.name == file.model)
                .map(|d| Owner::Device(d.id)),
            other => self.owner_for(other),
        }
    }

    /// Puts the tables of `items` (item names with their `.fmap` text) here:
    /// a table of the same controller and name is replaced where it stands,
    /// a new one is added beside the others without being put in use. What
    /// cannot be placed is skipped with the reason. Saves the mappings.
    pub(crate) fn sync_replace(&mut self, items: &[TableItem]) -> Replaced {
        let mut done = Replaced::default();
        for item in items {
            let label = label_of(&item.key);
            let file = match table::parse(&item.text) {
                Ok(file) => file,
                Err(e) => {
                    done.skipped.push((label, format!("not readable: {e}")));
                    continue;
                }
            };
            let Some(owner) = self.owner_of_file(&file) else {
                done.skipped
                    .push((label, "no controller of that name on this device".into()));
                continue;
            };
            let existing = self
                .set
                .tables
                .iter()
                .position(|t| t.owner == owner && t.name == file.name);
            match existing {
                Some(index) if !self.readable_table(index) => done
                    .skipped
                    .push((label, "its controller's driver does not run".into())),
                Some(index) => {
                    let owns = owns_fn(&self.devices, &owner);
                    let old = self.set.export_table(index, &owns);
                    if self.set.replace_table(index, file, &owns) {
                        if let Some(text) = old {
                            done.before.push(TableItem {
                                key: item.key.clone(),
                                text,
                            });
                        }
                    } else {
                        done.skipped
                            .push((label, "it is a built-in table of this device".into()));
                    }
                }
                None => match self.set.add_table_unused(owner, file) {
                    Ok(_) => done.added.push(item.key.clone()),
                    Err(_) => done
                        .skipped
                        .push((label, "it is for another controller".into())),
                },
            }
        }
        if done.changed() {
            self.tables_changed();
        }
        done
    }

    /// Controls on a saved setup with its tables made, without ports,
    /// drivers or files.
    #[cfg(test)]
    pub(crate) fn detached_with_tables(set: fades_control::MappingSet) -> Self {
        let mut controls = Self::detached_with(set);
        controls.sync_tables();
        controls
    }

    /// Puts a mapping that another person shared in as a new table, named
    /// "Name (from Giver)", beside the others and not in use: the selected
    /// controller and the table in use never change. The text is checked
    /// again here (a sender is not trusted to have left out what is
    /// personal) and goes under a controller of that name that this device
    /// already has. Gives the table's new name.
    pub(crate) fn import_shared(&mut self, text: &str, from: &str) -> Result<String, String> {
        let text = for_sharing(text)?;
        let mut file = table::parse(&text).map_err(|e| format!("not readable: {e}"))?;
        let owner = self
            .owner_of_file(&file)
            .ok_or_else(|| "no controller of that name on this device".to_owned())?;
        let base = format!("{} (from {})", file.name, from.trim());
        let mut name = base.clone();
        let mut n = 2;
        while self
            .set
            .tables
            .iter()
            .any(|t| t.owner == owner && t.name == name)
        {
            name = format!("{base} {n}");
            n += 1;
        }
        file.name.clone_from(&name);
        self.set
            .add_table_unused(owner, file)
            .map_err(|_| "it is for another controller".to_owned())?;
        self.tables_changed();
        Ok(name)
    }

    /// For a table in use, another of its controller with the same rows: a
    /// renamed table arrives as a new one and a removal of the old one, and
    /// stays in use.
    fn twin_of(&self, index: usize) -> Option<usize> {
        let table = self.set.tables.get(index).filter(|t| t.active)?;
        let owns = owns_fn(&self.devices, &table.owner);
        let rows = |i: usize| {
            let file = table::parse(&self.set.export_table(i, &owns)?).ok()?;
            Some((file.mappings, file.outputs))
        };
        let own = rows(index)?;
        self.set.tables_of(&table.owner).into_iter().find(|&i| {
            i != index && !self.set.tables[i].untouched && rows(i).as_ref() == Some(&own)
        })
    }

    /// Puts back what `sync_replace` replaced and takes away what it added
    /// (a table that cannot be deleted, as the last one of its controller,
    /// stays).
    pub(crate) fn sync_restore(&mut self, undo: &Replaced) -> Replaced {
        let mut done = self.sync_replace(&undo.before);
        for key in &undo.added {
            let found =
                (0..self.set.tables.len()).find(|&i| self.table_key(i).as_ref() == Some(key));
            let Some(index) = found else {
                continue;
            };
            let owner = self.set.tables[index].owner.clone();
            let twin = self.twin_of(index);
            let owns = owns_fn(&self.devices, &owner);
            if let Some(twin) = twin {
                self.set.activate_table(twin, &owns);
            }
            if !self.set.delete_table(index, &owns) {
                done.skipped
                    .push((label_of(key), "it could not be removed".into()));
            }
        }
        if !undo.added.is_empty() {
            self.tables_changed();
        }
        done
    }
}

/// The text `now` of an edited table with the rows of `last` this version
/// cannot read put back at the end; `None` when there are none.
pub(crate) fn carried(now: &[u8], last: &[u8]) -> Option<Vec<u8>> {
    fn unread<T: serde::de::DeserializeOwned>(rows: Option<&Value>) -> Vec<Value> {
        rows.and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|row| T::deserialize(*row).is_err())
            .cloned()
            .collect()
    }
    let last: Value = serde_json::from_slice(last).ok()?;
    let lists = [
        ("mappings", unread::<Mapping>(last.get("mappings"))),
        ("outputs", unread::<OutMapping>(last.get("outputs"))),
    ];
    if lists.iter().all(|(_, rows)| rows.is_empty()) {
        return None;
    }
    let mut table: Value = serde_json::from_slice(now).ok()?;
    for (list, rows) in lists {
        if let Some(all) = table.get_mut(list).and_then(Value::as_array_mut) {
            all.extend(rows);
        }
    }
    serde_json::to_vec_pretty(&table).ok()
}

/// Why a table is not shared, or the text to share: the comments (free text
/// a person wrote) are taken out, and a table is refused when any text in it
/// looks like a path or an address of a person.
///
/// What a `.fmap` holds, and what was checked: the controller kind and
/// model, the table's name, the rows (inputs, actions, scales, encoder and
/// gate settings), LED outputs, 14-bit pair ranges and, per row, a free
/// `comment` and an optional `script`. Ports and device numbers are taken
/// out by the export. The comments are always removed; every text left
/// (names, key names, scripts) is refused when it holds a home folder, a
/// drive path, a `file://` link or an e-mail address.
pub(crate) fn for_sharing(text: &str) -> Result<String, String> {
    let mut value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    strip_comments(&mut value);
    if let Some(found) = personal_text(&value) {
        return Err(format!("it holds text that looks personal ({found})"));
    }
    serde_json::to_string_pretty(&value).map_err(|e| e.to_string())
}

fn strip_comments(value: &mut Value) {
    match value {
        Value::Object(map) => {
            map.remove("comment");
            map.values_mut().for_each(strip_comments);
        }
        Value::Array(items) => items.iter_mut().for_each(strip_comments),
        _ => {}
    }
}

/// The first text in the value that looks like a path or an address.
fn personal_text(value: &Value) -> Option<&'static str> {
    match value {
        Value::String(text) => looks_personal(text),
        Value::Array(items) => items.iter().find_map(personal_text),
        Value::Object(map) => map
            .iter()
            .find_map(|(k, v)| looks_personal(k).or_else(|| personal_text(v))),
        _ => None,
    }
}

fn looks_personal(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    let drive = text
        .as_bytes()
        .windows(3)
        .any(|w| w[0].is_ascii_alphabetic() && w[1] == b':' && (w[2] == b'\\' || w[2] == b'/'));
    if lower.contains("/users/") || lower.contains("/home/") || lower.contains("~/") {
        Some("a home folder")
    } else if lower.contains("\\users\\") || lower.contains("\\\\") || drive {
        Some("a Windows path")
    } else if lower.contains("file://") {
        Some("a file link")
    } else if lower.contains("/volumes/") || lower.contains("/mnt/") {
        Some("a drive path")
    } else if has_email(text) {
        Some("an e-mail address")
    } else {
        None
    }
}

fn has_email(text: &str) -> bool {
    text.split_whitespace().any(|word| {
        word.split_once('@')
            .is_some_and(|(a, b)| !a.is_empty() && b.contains('.') && !b.ends_with('.'))
    })
}

#[cfg(test)]
mod tests;

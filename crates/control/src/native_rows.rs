//! Whose row a native controller's mapping is. Models share the names of
//! their controls ("Left.Shift" is on most of them), so the rows in use
//! say which controller they are of: what is chosen, edited, learned or put
//! back to stock for one never touches another, and a control runs only its
//! own controller's rows.
//!
//! Files saved before this say nothing: their rows are shared out when
//! they are read ([`MappingSet::own_native_rows`]).

use serde::Serialize;

use crate::s4mk3::Layout;
use crate::table::Owner;
use crate::{Input, Mapping, MappingSet, kontrol};

/// The key of a saved row that names the other controllers with this very
/// row. An older version, which takes every row for every controller, then
/// finds it once and runs it once.
const SHARED_WITH: &str = "shared_with";

impl Mapping {
    /// Whether this row is for the controller `native` (`None`: not a
    /// native one). A row that names no controller is for all of them.
    pub fn is_for(&self, native: Option<&str>) -> bool {
        self.native.is_none() || self.native.as_deref() == native
    }

    pub(crate) fn of_native(mut self, native: Option<&str>) -> Self {
        self.native = native.map(str::to_owned);
        self
    }

    /// The same row, whoever's it is.
    fn same_row(&self, other: &Self) -> bool {
        self.input == other.input
            && self.action == other.action
            && self.clone().of_native(None) == other.clone().of_native(None)
    }
}

/// A native controller that may have rows among those that name none.
struct Claimant {
    layout: &'static Layout,
    /// The stock rows it uses; `None` with a mapping of the person's own.
    stock: Option<Vec<Mapping>>,
}

impl Claimant {
    fn has(&self, m: &Mapping) -> bool {
        matches!(&m.input, Input::Hid(name) if self.layout.has(name))
    }

    /// Whether `m` is surely one of its rows: any on its controls in a
    /// mapping of the person's own, the very stock row otherwise.
    fn claims(&self, m: &Mapping) -> bool {
        self.has(m) && self.stock.as_ref().is_none_or(|stock| stock.contains(m))
    }
}

impl MappingSet {
    /// Whether `m` can run: its controller is in the list (or it is no
    /// native controller's).
    pub fn in_use(&self, m: &Mapping) -> bool {
        match (&m.native, &self.natives) {
            (Some(name), Some(listed)) => listed.contains(name),
            _ => true,
        }
    }

    fn claimants(&self) -> Vec<Claimant> {
        let listed = self.natives.as_deref().unwrap_or_default();
        kontrol::all_layouts()
            .filter_map(|layout| {
                let table = self.active_table(&Owner::Native(layout.name.to_owned()));
                let own = table.is_some_and(|i| !self.tables[i].untouched);
                let in_list = listed.iter().any(|n| n == layout.name);
                (own || in_list).then(|| Claimant {
                    layout,
                    stock: (!own).then(|| (layout.default_mappings)()),
                })
            })
            .collect()
    }

    /// Gives the native controllers' rows that name no controller to the
    /// one they are of. Where several may have a row, each gets its own
    /// copy: no row is lost, and every mapping keeps the rows it had, in
    /// their order. A row nobody in the list can have stays as it is.
    /// Whether anything changed.
    pub fn own_native_rows(&mut self) -> bool {
        let unnamed = |m: &Mapping| m.native.is_none() && matches!(m.input, Input::Hid(_));
        if !self.mappings.iter().any(unnamed) {
            return false;
        }
        let claimants = self.claimants();
        let mut changed = false;
        let mut rows = Vec::with_capacity(self.mappings.len());
        for m in std::mem::take(&mut self.mappings) {
            if !unnamed(&m) {
                rows.push(m);
                continue;
            }
            let mut of: Vec<&Claimant> = claimants.iter().filter(|c| c.claims(&m)).collect();
            if of.is_empty() {
                of = claimants.iter().filter(|c| c.has(&m)).collect();
            }
            if of.is_empty() {
                rows.push(m);
                continue;
            }
            changed = true;
            rows.extend(of.iter().map(|c| m.clone().of_native(Some(c.layout.name))));
        }
        self.mappings = rows;
        changed
    }
}

/// A row as saved: the controller it names, and the others with the same.
#[derive(Serialize)]
struct SavedRow<'a> {
    #[serde(flatten)]
    row: &'a Mapping,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    shared_with: Vec<&'a str>,
}

/// The native controllers with rows in `rows`, in the order they come.
fn natives_of(rows: &[Mapping]) -> Vec<&str> {
    let mut names: Vec<&str> = Vec::new();
    for name in rows.iter().filter_map(|m| m.native.as_deref()) {
        if !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// `rows` with each row several controllers have written once; every
/// controller's rows stay in their order.
fn merged(rows: &[Mapping]) -> Vec<SavedRow<'_>> {
    let names = natives_of(rows);
    let first = names.first().copied();
    let mut out: Vec<SavedRow> = rows
        .iter()
        .filter(|m| m.is_for(first))
        .map(|row| SavedRow {
            row,
            shared_with: Vec::new(),
        })
        .collect();
    let start = out.iter().position(|s| s.row.native.is_some()).unwrap_or(0);
    for name in names.into_iter().skip(1) {
        let mut next = start;
        for row in rows.iter().filter(|m| m.native.as_deref() == Some(name)) {
            let same = (next..out.len())
                .find(|&i| out[i].row.native.is_some() && out[i].row.same_row(row));
            if let Some(i) = same {
                out[i].shared_with.push(name);
                next = i + 1;
            } else {
                let alone = SavedRow {
                    row,
                    shared_with: Vec::new(),
                };
                out.insert(next, alone);
                next += 1;
            }
        }
    }
    out
}

/// The rows in use as saved, when several controllers have some: `None`
/// when they are saved as they are.
pub(crate) fn saved(rows: &[Mapping]) -> serde_json::Result<Option<serde_json::Value>> {
    if natives_of(rows).len() < 2 {
        return Ok(None);
    }
    // Through the text, so every number keeps the digits it is written
    // with.
    let text = serde_json::to_string(&merged(rows))?;
    serde_json::from_str(&text).map(Some)
}

/// The row `m` read from `saved`, then a copy for each other controller
/// the saved row names.
pub(crate) fn read(m: Mapping, saved: &serde_json::Value) -> Vec<Mapping> {
    let others: Vec<Mapping> = saved
        .get(SHARED_WITH)
        .and_then(serde_json::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(serde_json::Value::as_str)
        .map(|name| m.clone().of_native(Some(name)))
        .collect();
    std::iter::once(m).chain(others).collect()
}

#[cfg(test)]
mod tests;

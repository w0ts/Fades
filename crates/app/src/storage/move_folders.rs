//! What a move means for the collections: which folder each of theirs
//! becomes, and that no track joins or leaves one by moving. Pure.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use super::move_log::{Pair, Shift, Step};
use super::move_plan::{Move, Sources};
use crate::collections::Collections;

/// The steps of a plan: each track with what is kept beside it. Left out:
/// what has a name no log can keep.
pub(crate) fn steps(moves: &[Move]) -> (Vec<Planned>, Vec<PathBuf>) {
    let mut out: Vec<Planned> = Vec::new();
    let mut odd = Vec::new();
    for m in moves {
        let pair = Pair {
            from: m.from.clone(),
            to: m.to.clone(),
            bytes: m.bytes,
            row: m.row.clone(),
        };
        if m.from.to_str().is_none() || m.to.to_str().is_none() {
            odd.push(m.from.clone());
        } else if let (true, Some(last)) = (m.beside, out.last_mut()) {
            last.step.beside.push(pair);
        } else {
            out.push(Planned {
                step: Step {
                    file: pair,
                    beside: Vec::new(),
                    source: m.source.clone(),
                    base: m.base.clone(),
                },
                as_is: m.as_is,
            });
        }
    }
    (out, odd)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Planned {
    pub step: Step,
    /// It keeps its place inside the folder.
    pub as_is: bool,
}

/// Each folder listed whose files move, with the folder they are in then.
pub(crate) fn shifts(collections: &Collections, steps: &[Planned]) -> Vec<Shift> {
    let listed: BTreeSet<&PathBuf> = collections
        .list()
        .iter()
        .flat_map(|c| &c.folders)
        .chain(collections.left_folders())
        .collect();
    let mut out: Vec<Shift> = Vec::new();
    for planned in steps {
        let step = &planned.step;
        for old in listed.iter().filter(|f| step.file.from.starts_with(f)) {
            // A folder inside the one that moves keeps its place in it.
            let new = match old.strip_prefix(&step.source) {
                Ok(inside) if planned.as_is && !inside.as_os_str().is_empty() => {
                    step.base.join(inside)
                }
                _ => step.base.clone(),
            };
            let known = out.iter().any(|s| s.old == **old && s.new == new);
            if !known && !new.starts_with(old) {
                out.push(Shift {
                    old: (*old).clone(),
                    added: !listed.contains(&new),
                    new,
                });
            }
        }
    }
    out
}

fn pairs(shifts: &[Shift]) -> Vec<(PathBuf, PathBuf)> {
    let pair = |s: &Shift| (s.old.clone(), s.new.clone());
    shifts.iter().map(pair).collect()
}

/// `collections` with the new folders beside the old: while files move,
/// those at either place belong to the same collections.
pub(crate) fn both(collections: &Collections, shifts: &[Shift]) -> Collections {
    collections.with_beside(&pairs(shifts))
}

/// [`both`], for the way back.
pub(crate) fn both_back(collections: &Collections, shifts: &[Shift]) -> Collections {
    let back: Vec<_> = pairs(shifts).into_iter().map(|(a, b)| (b, a)).collect();
    collections.with_beside(&back)
}

/// The steps that may be made: after them every track of the library
/// (`files`) is in the collections it was in, and in no other. Gives them,
/// the folders they need, and the files that stay because of it.
pub(crate) fn kept_apart(
    collections: &Collections,
    mut steps: Vec<Planned>,
    files: &[PathBuf],
) -> (Vec<Planned>, Vec<Shift>, Vec<PathBuf>) {
    let mut stay = Vec::new();
    loop {
        let shifts = shifts(collections, &steps);
        let after = both(collections, &shifts);
        let wrong = wrong(collections, &after, &steps, files);
        if wrong.is_empty() {
            return (steps, shifts, stay);
        }
        let (gone, left) = steps
            .into_iter()
            .enumerate()
            .partition::<Vec<_>, _>(|(n, _)| wrong.contains(n));
        stay.extend(gone.into_iter().map(|(_, p)| p.step.file.from));
        steps = left.into_iter().map(|(_, p)| p).collect();
    }
}

/// The steps after which a track is in other collections than before: its
/// own, or one that stays in a folder the step brings in.
fn wrong(
    before: &Collections,
    after: &Collections,
    steps: &[Planned],
    files: &[PathBuf],
) -> BTreeSet<usize> {
    let moved: HashMap<&Path, usize> = steps
        .iter()
        .enumerate()
        .map(|(n, p)| (p.step.file.from.as_path(), n))
        .collect();
    let mut bases: BTreeMap<&Path, Vec<usize>> = BTreeMap::new();
    for (n, p) in steps.iter().enumerate() {
        bases.entry(&p.step.base).or_default().push(n);
    }
    let mut out = BTreeSet::new();
    for file in files {
        let was = before.holders(file);
        let step = moved.get(file.as_path()).copied();
        let place = step.map_or(file, |n| &steps[n].step.file.to);
        if after.holders(place) == was {
            continue;
        }
        if let Some(n) = step {
            out.insert(n);
        } else {
            let here = bases.iter().filter(|(base, _)| file.starts_with(base));
            out.extend(here.flat_map(|(_, steps)| steps));
        }
    }
    out
}

/// The old folders of `shifts` nothing is left in, of those Fades made
/// itself (inside `sources`).
pub(crate) fn over(
    shifts: &[Shift],
    sources: &BTreeSet<&Path>,
    nothing_left: impl Fn(&Path) -> bool,
) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = shifts
        .iter()
        .map(|s| &s.old)
        .filter(|old| sources.iter().any(|s| old.starts_with(s)))
        .filter(|old| nothing_left(old))
        .cloned()
        .collect();
    out.sort();
    out.dedup();
    out
}

/// The marks for receiving that lie in folders of Fades' own: taken off,
/// since those collections follow the music folder now.
pub(crate) fn own_marks(collections: &Collections, sources: &Sources) -> BTreeMap<String, PathBuf> {
    collections
        .list()
        .iter()
        .filter_map(|c| Some((c.id.clone(), c.receive.clone()?)))
        .filter(|(_, mark)| sources.of(mark).is_some())
        .collect()
}

#[cfg(test)]
#[path = "move_folders_tests.rs"]
mod tests;

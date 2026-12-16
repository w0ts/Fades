//! The log of a move: everything that is to happen is written down, and on
//! the disk, before the first file moves. What happened is added line by
//! line. From it a move that was cut short goes on, and one that was made
//! is undone.

use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write as _};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The line format.
const VERSION: u32 = 1;
/// How long a move can be undone, in seconds.
const UNDO_FOR: u64 = 7 * 24 * 60 * 60;

/// The log of the move planned at `at` (seconds since 1970), in `dir`.
pub(crate) fn file_in(dir: &Path, at: u64) -> PathBuf {
    dir.join(format!("move-{at}.jsonl"))
}

/// Whether the move with the log `log` can be undone at `now`: its name says
/// when it was made.
pub(crate) fn can_undo(log: &Path, now: u64) -> bool {
    log.file_stem()
        .and_then(|n| n.to_str()?.strip_prefix("move-")?.parse::<u64>().ok())
        .is_some_and(|at| now < at.saturating_add(UNDO_FOR))
}

/// What the move is about.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Head {
    pub version: u32,
    /// When it was planned, in seconds since 1970.
    pub at: u64,
    pub root: PathBuf,
    /// Each folder listed whose files move, and where they are then.
    pub folders: Vec<Shift>,
    /// The folders marked for receiving that the move took off, by
    /// collection.
    pub marks: BTreeMap<String, PathBuf>,
    /// The copies made before.
    pub library_copy: PathBuf,
    pub settings_copy: PathBuf,
}

/// A folder in the collections whose files move to another.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Shift {
    pub old: PathBuf,
    pub new: PathBuf,
    /// The new one was in none of the collections of the old one before.
    pub added: bool,
}

/// One file and where it goes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Pair {
    pub from: PathBuf,
    pub to: PathBuf,
    pub bytes: u64,
    /// Its path as the library writes it, when it is a track.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub row: Option<String>,
}

/// A track and the files kept beside it, or any other file.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Step {
    pub file: Pair,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<Pair>,
    /// The folder of Fades' own it leaves, and the one it goes into: their
    /// empty folders go afterwards.
    pub source: PathBuf,
    pub base: PathBuf,
}

impl Step {
    pub fn pairs(&self) -> impl Iterator<Item = &Pair> {
        std::iter::once(&self.file).chain(&self.beside)
    }
}

/// How a step stands.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) enum State {
    #[default]
    Open,
    Moved,
    /// It stays where it was, and why.
    Failed(String),
    /// Moved, and put back.
    Back,
}

#[derive(Serialize, Deserialize)]
enum Line {
    Head(Head),
    Step(Step),
    /// Pair `1` of step `0` goes to another name: written before it does.
    To(usize, usize, PathBuf),
    /// On the way back, pair `1` of step `0` gets another name.
    BackTo(usize, usize, PathBuf),
    Moved(usize),
    Failed(usize, String),
    Back(usize),
}

/// A log read, with what was added to it.
#[derive(Debug)]
pub(crate) struct MoveLog {
    pub head: Head,
    pub steps: Vec<Step>,
    pub states: Vec<State>,
    file: File,
}

fn line(of: &Line) -> std::io::Result<String> {
    let mut text = serde_json::to_string(of)?;
    text.push('\n');
    Ok(text)
}

/// Writes the plan at `path`: there whole, or not at all.
pub(crate) fn write(path: &Path, head: Head, steps: &[Step]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let part = path.with_extension("part");
    let mut out = BufWriter::new(File::create(&part)?);
    let version = VERSION;
    out.write_all(line(&Line::Head(Head { version, ..head }))?.as_bytes())?;
    for step in steps {
        out.write_all(line(&Line::Step(step.clone()))?.as_bytes())?;
    }
    out.into_inner()
        .map_err(std::io::IntoInnerError::into_error)?
        .sync_all()?;
    fs::rename(&part, path)
}

impl MoveLog {
    /// Reads the log at `path`, to go on with it. A last line cut short
    /// says nothing: what it was about is told from the files.
    pub fn open(path: &Path) -> std::io::Result<Self> {
        // A line cut short can end inside a letter.
        let text = String::from_utf8_lossy(&fs::read(path)?).into_owned();
        let text = if crate::folder_choices::IOS {
            crate::dirs::rebase_container(&text, &crate::dirs::home().to_string_lossy())
        } else {
            text
        };
        let mut head = None;
        let mut steps: Vec<Step> = Vec::new();
        let mut said = Vec::new();
        for text in text.lines() {
            match serde_json::from_str(text) {
                Ok(Line::Head(h)) => head = Some(h),
                Ok(Line::Step(s)) => steps.push(s),
                Ok(other) => said.push(other),
                Err(_) if text.is_empty() => {}
                Err(e) => log::warn!("move: a line of the log cannot be read: {e}"),
            }
        }
        let mut states = vec![State::Open; steps.len()];
        let mut set = |n: usize, state: State| {
            if let Some(s) = states.get_mut(n) {
                *s = state;
            }
        };
        for line in said {
            match line {
                Line::To(n, pair, to) => {
                    if let Some(p) = steps.get_mut(n).and_then(|s| pair_mut(s, pair)) {
                        p.to = to;
                    }
                }
                Line::BackTo(n, pair, from) => {
                    if let Some(p) = steps.get_mut(n).and_then(|s| pair_mut(s, pair)) {
                        p.from = from;
                    }
                }
                Line::Moved(n) => set(n, State::Moved),
                Line::Failed(n, why) => set(n, State::Failed(why)),
                Line::Back(n) => set(n, State::Back),
                Line::Head(_) | Line::Step(_) => {}
            }
        }
        let head = head.ok_or_else(|| std::io::Error::other("the log has no beginning"))?;
        let mut file = OpenOptions::new().append(true).open(path)?;
        if !text_ends(path)? {
            file.write_all(b"\n")?;
        }
        Ok(Self {
            head,
            steps,
            states,
            file,
        })
    }

    fn add(&mut self, of: &Line) -> std::io::Result<()> {
        self.file.write_all(line(of)?.as_bytes())
    }

    /// Pair `pair` of step `n` goes to `to` after all: on the disk before
    /// the file is.
    pub fn renamed(&mut self, n: usize, pair: usize, to: PathBuf) -> std::io::Result<()> {
        self.add(&Line::To(n, pair, to.clone()))?;
        self.file.sync_data()?;
        if let Some(p) = pair_mut(&mut self.steps[n], pair) {
            p.to = to;
        }
        Ok(())
    }

    /// As [`renamed`](Self::renamed), on the way back.
    pub fn renamed_back(&mut self, n: usize, pair: usize, from: PathBuf) -> std::io::Result<()> {
        self.add(&Line::BackTo(n, pair, from.clone()))?;
        self.file.sync_data()?;
        if let Some(p) = pair_mut(&mut self.steps[n], pair) {
            p.from = from;
        }
        Ok(())
    }

    /// Step `n` stands like this now.
    pub fn set(&mut self, n: usize, state: State) -> std::io::Result<()> {
        let said = match &state {
            State::Open => return Ok(()),
            State::Moved => Line::Moved(n),
            State::Failed(why) => Line::Failed(n, why.clone()),
            State::Back => Line::Back(n),
        };
        self.add(&said)?;
        self.states[n] = state;
        Ok(())
    }

    pub fn sync(&self) -> std::io::Result<()> {
        self.file.sync_data()
    }

    /// How many steps stand like `wanted` says.
    pub fn count(&self, wanted: impl Fn(&State) -> bool) -> usize {
        self.states.iter().filter(|s| wanted(s)).count()
    }

    /// The files that stayed, and why.
    pub fn failed(&self) -> Vec<(PathBuf, String)> {
        self.steps
            .iter()
            .zip(&self.states)
            .filter_map(|(step, state)| match state {
                State::Failed(why) => Some((step.file.from.clone(), why.clone())),
                _ => None,
            })
            .collect()
    }
}

/// The pair `n` of a step: 0 is its file, then those beside it.
fn pair_mut(step: &mut Step, n: usize) -> Option<&mut Pair> {
    match n.checked_sub(1) {
        None => Some(&mut step.file),
        Some(n) => step.beside.get_mut(n),
    }
}

/// Whether the file ends with a whole line.
fn text_ends(path: &Path) -> std::io::Result<bool> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let mut file = File::open(path)?;
    if file.seek(SeekFrom::End(0))? == 0 {
        return Ok(true);
    }
    file.seek(SeekFrom::End(-1))?;
    let mut last = [0];
    file.read_exact(&mut last)?;
    Ok(last == *b"\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_cut_short_takes_no_other_with_it() {
        let dir = tempfile::tempdir().expect("a folder");
        let path = file_in(dir.path(), 5);
        let steps = vec![Step::default(), Step::default()];
        write(&path, Head::default(), &steps).expect("written");
        let mut log = MoveLog::open(&path).expect("read");
        log.set(0, State::Moved).expect("added");
        log.renamed(1, 0, PathBuf::from("/b (2).mp3"))
            .expect("added");
        drop(log);
        let mut file = OpenOptions::new().append(true).open(&path).expect("open");
        // Inside a letter of two bytes.
        file.write_all(b"{\"Failed\":[1,\"caf\xc3").expect("added");
        let mut log = MoveLog::open(&path).expect("read");
        assert_eq!(log.states, [State::Moved, State::Open]);
        assert_eq!(log.steps[1].file.to, Path::new("/b (2).mp3"));
        log.set(1, State::Moved).expect("added");
        let log = MoveLog::open(&path).expect("read");
        assert_eq!(log.states, [State::Moved, State::Moved]);
    }

    #[test]
    fn a_move_can_be_undone_for_a_week() {
        let log = file_in(Path::new("/logs"), 1000);
        assert!(can_undo(&log, 1000 + UNDO_FOR - 1));
        assert!(!can_undo(&log, 1000 + UNDO_FOR));
        assert!(!can_undo(Path::new("/logs/other.jsonl"), 0));
    }
}

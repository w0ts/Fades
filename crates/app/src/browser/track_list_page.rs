//! The track list of a recording or of a recorded set, shown in its place in
//! the right pane: when each track came into the master out and when it
//! left. A line of time per deck on top, so the mixes show as overlaps, the
//! tracks in a table under it. A click on a track shows it in the library.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};

use eframe::egui::{self, Rect, Sense, Ui, pos2, vec2};
use egui_extras::{Column, TableBuilder};

use super::{Browser, Source};
use crate::i18n::tr;
use crate::toolkit::ink::{Ink, rich};
use crate::toolkit::{Button, Icon, Space, page};
use crate::track_list::{self, ListedTrack, TrackList, time_text};
use crate::widgets::{self, Sorted};
use crate::{set_file, theme};

/// Under this width (a phone's) the table has the artist and title in one
/// column, and leaves out how long a track was in.
pub(super) const NARROW: f32 = 560.0;
/// The height of a deck's line of time.
const LANE: f32 = 10.0;
/// The narrowest a track's bar gets.
const BAR_MIN: f32 = 2.0;

/// Whose track list the page shows.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Of {
    /// The library's track of an audio recording.
    Recording(i64),
    /// A recorded set's file.
    Set(PathBuf),
}

/// What reading a list gave.
enum Read {
    Listed(TrackList),
    /// An audio recording with no list beside it.
    NotKept,
    Failed(String),
}

pub(super) struct TrackListPage {
    pub(super) of: Of,
    name: String,
    /// `None` while it is read.
    read: Option<Read>,
    reading: Receiver<Read>,
}

/// Reads a list, off the interface's thread: a long set is some megabytes.
fn read(of: &Of, path: PathBuf) -> Receiver<Read> {
    let (done, reading) = channel();
    let set = matches!(of, Of::Set(_));
    let spawned = std::thread::Builder::new()
        .name("track-list".into())
        .spawn(move || {
            let read = if set {
                set_file::read(&path).map(|set| Some(track_list::of_set(&set)))
            } else {
                track_list::file::read(&path)
            };
            drop(done.send(match read {
                Ok(Some(list)) => Read::Listed(list),
                Ok(None) => Read::NotKept,
                Err(e) => Read::Failed(e.to_string()),
            }));
        });
    if let Err(e) = spawned {
        log::warn!("track list: cannot read it: {e}");
    }
    reading
}

impl TrackListPage {
    fn open(of: Of, name: String, path: PathBuf) -> Self {
        Self {
            reading: read(&of, path),
            of,
            name,
            read: None,
        }
    }

    /// Takes the list once it is read; `true` while it is not.
    fn poll(&mut self) -> bool {
        if self.read.is_some() {
            return false;
        }
        self.read = match self.reading.try_recv() {
            Ok(read) => Some(read),
            Err(TryRecvError::Empty) => None,
            Err(TryRecvError::Disconnected) => {
                Some(Read::Failed(tr("It could not be read").to_owned()))
            }
        };
        self.read.is_none()
    }

    /// The list, when there is one with tracks in it.
    fn listed(&self) -> Option<&TrackList> {
        match &self.read {
            Some(Read::Listed(list)) if !list.tracks.is_empty() => Some(list),
            _ => None,
        }
    }

    /// The line under the title: the recording's name, its length and how
    /// many tracks it has.
    fn summary(&self) -> String {
        let Some(Read::Listed(list)) = &self.read else {
            return self.name.clone();
        };
        let tracks = match list.tracks.len() {
            1 => tr("1 track").to_owned(),
            n => format!("{n} {}", tr("tracks")),
        };
        format!("{} · {} · {tracks}", self.name, time_text(list.length_s))
    }
}

/// What the header's buttons asked for this frame.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pick {
    Back,
    Copy,
    /// Another recording's list.
    Turn(i64),
}

/// The table's heads.
fn heads(narrow: bool) -> &'static [&'static str] {
    if narrow {
        &["In", "Out", "Deck", "Track"]
    } else {
        &["In", "Out", "Length", "Deck", "Artist", "Title"]
    }
}

/// A track's cells, under [`heads`].
fn cells(t: &ListedTrack, narrow: bool) -> Vec<(String, Ink)> {
    let deck = fades_control::deck_letter(t.deck).to_string();
    let (time_in, time_out) = (time_text(t.in_s), time_text(t.out_s));
    let mut cells = vec![(time_in, Ink::Text), (time_out, Ink::Dim)];
    if narrow {
        cells.extend([(deck, Ink::Deck(t.deck)), (t.name(), Ink::Text)]);
        return cells;
    }
    // Of the times shown, so the three agree.
    let length = t.out_s.floor() - t.in_s.floor();
    let title = if t.title.is_empty() {
        t.name()
    } else {
        t.title.clone()
    };
    cells.extend([
        (time_text(length), Ink::Dim),
        (deck, Ink::Deck(t.deck)),
        (t.artist.clone(), Ink::Text),
        (title, Ink::Text),
    ]);
    cells
}

/// Where the bar of `t` is in its deck's line `lane`, `length_s` long.
fn bar(lane: Rect, t: &ListedTrack, length_s: f64) -> Rect {
    let x = |s: f64| {
        let share = (s / length_s.max(f64::MIN_POSITIVE)).clamp(0.0, 1.0) as f32;
        lane.left() + lane.width() * share
    };
    let left = x(t.in_s).min(lane.right() - BAR_MIN);
    let right = x(t.out_s).max(left + BAR_MIN);
    Rect::from_min_max(pos2(left, lane.top()), pos2(right, lane.bottom()))
}

/// A line of time per deck that played, a bar per track; the track under
/// the pointer is named. The track clicked.
fn timeline(ui: &mut Ui, list: &TrackList) -> Option<usize> {
    let mut decks: Vec<usize> = list.tracks.iter().map(|t| t.deck).collect();
    decks.sort_unstable();
    decks.dedup();
    let t = theme::get(ui.ctx());
    let height = decks.len() as f32 * (LANE + Space::XS);
    let size = vec2(ui.available_width(), height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let lane = |deck: usize| {
        let row = decks.iter().position(|&d| d == deck).unwrap_or(0);
        let top = rect.top() + row as f32 * (LANE + Space::XS);
        Rect::from_min_size(pos2(rect.left(), top), vec2(rect.width(), LANE))
    };
    for &deck in &decks {
        ui.painter().rect_filled(lane(deck), 0.0, t.well);
    }
    let mut under = None;
    for (i, track) in list.tracks.iter().enumerate() {
        let bar = bar(lane(track.deck), track, list.length_s);
        ui.painter().rect_filled(bar, Space::XS, t.deck(track.deck));
        if response.hover_pos().is_some_and(|p| bar.contains(p)) {
            under = Some(i);
        }
    }
    if let Some(track) = under.and_then(|i| list.tracks.get(i)) {
        let times = format!("{} – {}", time_text(track.in_s), time_text(track.out_s));
        response
            .clone()
            .on_hover_text(format!("{}\n{times}", track.name()));
    }
    under.filter(|_| response.clicked())
}

/// The tracks, a row each; the one clicked.
fn table(ui: &mut Ui, list: &TrackList, row: f32) -> Option<usize> {
    let width = ui.available_width();
    let narrow = width < NARROW;
    let mut clicked = None;
    let mut builder = TableBuilder::new(ui)
        .id_salt(("track-list", narrow))
        .striped(true)
        .resizable(true)
        .sense(Sense::click())
        .auto_shrink([false, false])
        // Never taller than the room under the lines of time.
        .min_scrolled_height(0.0)
        .cell_layout(egui::Layout::left_to_right(egui::Align::Center));
    for head in heads(narrow) {
        builder = builder.column(match *head {
            "Title" | "Track" => Column::remainder().clip(true),
            "Artist" => Column::initial(width * 0.3).clip(true),
            _ => Column::auto(),
        });
    }
    builder
        .header(row, |mut header| {
            for head in heads(narrow) {
                header.col(|ui| {
                    widgets::column_head(ui, tr(head), Sorted::No);
                });
            }
        })
        .body(|body| {
            body.rows(row, list.tracks.len(), |mut r| {
                let at = r.index();
                for (text, ink) in cells(&list.tracks[at], narrow) {
                    r.col(|ui| {
                        // Not selectable: a click on it falls to its row.
                        let label = egui::Label::new(rich(text, ink));
                        ui.add(label.selectable(false).truncate());
                    });
                }
                if r.response().clicked() {
                    clicked = Some(at);
                }
            });
        });
    clicked
}

impl Browser {
    /// Shows a recorded set's track list in place of the Sets table.
    pub(super) fn open_set_tracks(&mut self, path: PathBuf, name: String) {
        let page = TrackListPage::open(Of::Set(path.clone()), name, path);
        self.track_list = Some(page);
    }

    /// Shows the track list of the recording `id` in place of the list of
    /// recordings.
    pub(super) fn open_recording_tracks(&mut self, id: i64) {
        let Some(row) = self.row(id) else {
            return;
        };
        let path = PathBuf::from(fades_library::drives::file_part(&row.path));
        let page = TrackListPage::open(Of::Recording(id), row.title.clone(), path);
        self.track_list = Some(page);
        self.select_track(id);
    }

    /// The bar above the recordings: the way to a recording's track list
    /// that needs no right-click. It opens the selected one's, or the
    /// first's; the page turns to the others.
    pub(super) fn recordings_bar(&mut self, ui: &mut Ui) {
        if self.source != Source::Recordings || self.matching() || self.view.is_empty() {
            return;
        }
        let mut open = false;
        page::toolbar(
            ui,
            |ui| {
                ui.add_space(Space::M);
                open = ui
                    .add(Button::icon_text(Icon::Clock, "Track list"))
                    .on_hover_text(tr("When each track came in and left"))
                    .clicked();
            },
            |_| {},
        );
        let chosen = self.selection.rows().next().unwrap_or(0);
        if let Some(&id) = self.view.get(chosen).filter(|_| open) {
            self.open_recording_tracks(id);
        }
    }

    /// Whether a recording's track list stands in for the recordings.
    pub(super) fn recording_tracks_shown(&self) -> bool {
        let recording = |p: &TrackListPage| matches!(p.of, Of::Recording(_));
        self.source == Source::Recordings
            && !self.matching()
            && self.track_list.as_ref().is_some_and(recording)
    }

    /// The recording `step` places from `shown`, in the list's order.
    fn recording_beside(&self, shown: i64, step: isize) -> Option<i64> {
        let at = self.view.iter().position(|&id| id == shown)?;
        self.view.get(at.checked_add_signed(step)?).copied()
    }

    /// The page, in the place of what it was opened from.
    pub(super) fn track_list_page(&mut self, ui: &mut Ui) {
        let Some(mut page) = self.track_list.take() else {
            return;
        };
        if page.poll() {
            ui.ctx().request_repaint();
        }
        let mut pick = None;
        // From the right edge leftwards: the next one, the one before.
        let beside = match page.of {
            Of::Recording(id) => Some([1, -1].map(|step| self.recording_beside(id, step))),
            Of::Set(_) => None,
        };
        let copies = page.listed().is_some();
        page::toolbar(
            ui,
            |_| {},
            |ui| {
                if ui.add(Button::new("Back")).clicked() {
                    pick = Some(Pick::Back);
                }
                let copy = Button::icon_text(Icon::Copy, "Copy");
                if ui
                    .add_enabled(copies, copy)
                    .on_hover_text(tr("Copy the list as text"))
                    .clicked()
                {
                    pick = Some(Pick::Copy);
                }
                let turns = [
                    (Icon::ChevronRight, "The next recording"),
                    (Icon::ChevronLeft, "The recording before"),
                ];
                for (to, (icon, hint)) in beside.into_iter().flatten().zip(turns) {
                    let turn = ui.add_enabled(to.is_some(), Button::icon(icon));
                    if turn.on_hover_text(tr(hint)).clicked() {
                        pick = to.map(Pick::Turn);
                    }
                }
            },
        );
        let row = self.row_height;
        let clicked = page::content(ui, |ui| content(ui, &page, row));
        page::footer(ui, &page.summary(), false, |_| {});
        let track = clicked.and_then(|i| page.listed()?.tracks.get(i).cloned());
        let text = page.listed().map(|list| track_list::text(&list.tracks));
        self.track_list = Some(page);
        match pick {
            Some(Pick::Back) => self.track_list = None,
            Some(Pick::Copy) => crate::clipboard::copy(ui.ctx(), &text.unwrap_or_default()),
            Some(Pick::Turn(id)) => self.open_recording_tracks(id),
            None => {}
        }
        if let Some(track) = track {
            self.show_listed_track(&track);
        }
    }

    /// Shows a listed track in the library, found by its identity.
    fn show_listed_track(&mut self, track: &ListedTrack) {
        let found = track
            .uid
            .as_deref()
            .and_then(|uid| self.library()?.track_by_uid(uid).ok().flatten());
        let Some(id) = found else {
            let name = track.name();
            crate::toast::info(format!("{name}: {}", tr("not in the library")));
            return;
        };
        self.search.clear();
        self.show(Source::Collection);
        self.jump_to_track(id);
    }
}

#[cfg(test)]
impl Browser {
    /// Opens the list of recordings (tests).
    pub(crate) fn show_recordings(&mut self) {
        self.show(Source::Recordings);
        self.recompute();
    }

    /// Whether the track list shown is read (tests).
    pub(crate) fn track_list_read(&self) -> bool {
        self.track_list.as_ref().is_some_and(|p| p.read.is_some())
    }
}

/// What the page shows under its header; the track clicked.
fn content(ui: &mut Ui, page: &TrackListPage, row: f32) -> Option<usize> {
    if let Some(list) = page.listed() {
        let on_line = timeline(ui, list);
        ui.add_space(Space::L);
        return table(ui, list, row).or(on_line);
    }
    let failed;
    let why = match &page.read {
        None => "Reading the track list…",
        Some(Read::Listed(_)) => "No track was in the master out",
        Some(Read::NotKept) => "No track list was saved with this recording",
        Some(Read::Failed(e)) => {
            failed = format!("{} {e}", tr("Cannot read the track list:"));
            &failed
        }
    };
    page::empty(ui, Icon::Clock, why, None);
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(deck: usize, in_s: f64, out_s: f64) -> ListedTrack {
        ListedTrack {
            artist: "Ann".into(),
            title: "One".into(),
            deck,
            in_s,
            out_s,
            ..ListedTrack::default()
        }
    }

    #[test]
    fn a_row_says_when_where_and_what() {
        let texts = |t: &ListedTrack, narrow| -> Vec<String> {
            let cells = cells(t, narrow).into_iter();
            cells.map(|(text, _)| text).collect()
        };
        let t = track(1, 65.9, 3700.2);
        assert_eq!(
            texts(&t, false),
            ["1:05", "1:01:40", "1:00:35", "B", "Ann", "One"]
        );
        assert_eq!(texts(&t, true), ["1:05", "1:01:40", "B", "Ann - One"]);
        for narrow in [false, true] {
            assert_eq!(texts(&t, narrow).len(), heads(narrow).len());
        }
        let unknown = ListedTrack::default();
        assert_eq!(texts(&unknown, false)[5], "Unknown track");
    }

    #[test]
    fn a_bar_is_where_its_track_played_and_never_vanishes() {
        let lane = Rect::from_min_size(pos2(10.0, 0.0), vec2(100.0, LANE));
        let half = bar(lane, &track(0, 50.0, 100.0), 100.0);
        assert_eq!((half.left(), half.right()), (60.0, 110.0));
        let last = bar(lane, &track(0, 100.0, 100.0), 100.0);
        assert_eq!((last.left(), last.right()), (108.0, 110.0));
        let nothing = bar(lane, &track(0, 0.0, 0.0), 0.0);
        assert_eq!((nothing.left(), nothing.right()), (10.0, 12.0));
    }
}

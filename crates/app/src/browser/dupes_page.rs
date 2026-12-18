//! The Duplicates page, shown in place of the track list: a header, a
//! toolbar with the search's switch and Merge All, then one table of the
//! groups found: a line per group (what happens to the copies not kept, and
//! Apply), then a row per track, its dot marking the copy kept (the best
//! quality is picked first; a click anywhere in a row keeps that copy). The
//! status line sits at the bottom.

use eframe::egui::{self, Ui};
use egui_extras::{Column, TableBuilder};
use fades_library::TrackRow;

use super::Browser;
use super::dupes::{self, Group, Then};
use super::dupes_compare::{self, Mark};
use crate::columns::BrowserColumn;
use crate::i18n::tr;
use crate::key_view::KeyView;
use crate::toolkit::ink::{Ink, rich};
use crate::toolkit::{Button, Icon, Role, page};
use crate::widgets::{self, Sorted};

/// The table's columns after the dot of the copy kept.
const HEADS: [&str; 8] = [
    "Title",
    "Artist",
    "Format",
    "Bitrate",
    "Time",
    "Size",
    "Playlists",
    "Path",
];

/// A track's cells after its title and artist: kind of file (and whether it
/// is lossless), bitrate, length, size, how many playlists hold it, path.
pub(super) fn cells(track: &TrackRow, lists: usize) -> [String; 6] {
    let kind = fades_library::duplicates::extension(&track.path).to_uppercase();
    let kind = if fades_library::duplicates::is_lossless(track) {
        format!("{kind} · {}", tr("lossless"))
    } else {
        kind
    };
    let column = |c: BrowserColumn| c.text(0, track, KeyView::default());
    [
        kind,
        column(BrowserColumn::Bitrate),
        column(BrowserColumn::Time),
        column(BrowserColumn::FileSize),
        lists.to_string(),
        track.path.clone(),
    ]
}

/// A group's line in the table: its number, how many copies, what happens
/// to the copies not kept and Apply (in the widest column, the path's).
/// `true` when Apply was clicked.
fn group_line(
    body: &mut egui_extras::TableBody<'_>,
    row: f32,
    n: usize,
    group: &Group,
    then: &mut Then,
) -> bool {
    let mut apply = false;
    body.row(row, |mut r| {
        r.col(|ui| {
            ui.label(rich((n + 1).to_string(), Ink::Dim));
        });
        r.col(|ui| {
            let count = format!("{} {}", group.tracks.len(), tr("copies"));
            ui.label(rich(count, Ink::Dim).strong());
        });
        for _ in 0..6 {
            r.col(|_| {});
        }
        r.col(|ui| {
            for (choice, label, hint) in CHOICES {
                widgets::radio(ui, then, choice, label).on_hover_text(tr(hint));
            }
            apply = ui.add(Button::new("Apply").role(Role::Primary)).clicked();
        });
    });
    apply
}

/// A cell's ink: better green, worse red, different amber; alike, `plain`.
fn mark_ink(mark: Mark, plain: Ink) -> Ink {
    match mark {
        Mark::Better => Ink::Good,
        Mark::Worse => Ink::Danger,
        Mark::Different => Ink::Warn,
        Mark::Same => plain,
    }
}

/// The header's caption: what the search does now.
fn header_status(running: bool, reading: Option<(usize, usize)>) -> String {
    match (running, reading) {
        (true, Some((done, total))) => format!("{} {done} / {total}", tr("Reading files")),
        (true, None) => tr("Searching").to_owned(),
        (false, _) => String::new(),
    }
}

/// The choices for the tracks not kept, with what each does.
const CHOICES: [(Then, &str, &str); 3] = [
    (
        Then::Merge,
        "Merge, keep the files",
        "The copy kept takes the others' playlist places, plays, cues (when it has none), the highest rating and the comments. The others leave the collection; their files stay on the disk.",
    ),
    (
        Then::Trash,
        "Merge, files to the Trash",
        "As Merge, then the others' files go to the Trash.",
    ),
    (
        Then::Apart,
        "Not duplicates",
        "These tracks are not the same recording: the group is not proposed again.",
    ),
];

impl Browser {
    /// The page in the place of the track list.
    pub(super) fn dupes_page(&mut self, ui: &mut Ui) {
        let running = self.dupes_running();
        let reading = self.dupes_reading();
        self.dupes_header(ui, running, reading);
        page::progress_line(ui, reading.filter(|_| running));
        page::content(ui, |ui| self.dupes_content(ui, running));
        let line = match (&self.dupes.found, self.dupes.status.is_empty()) {
            (_, false) => self.dupes.status.clone(),
            (Some(found), true) => dupes::summary(found),
            (None, true) => String::new(),
        };
        page::footer(ui, &line, false, |_| {});
    }

    fn dupes_header(&mut self, ui: &mut Ui, running: bool, reading: Option<(usize, usize)>) {
        let (mut find, mut all) = (false, false);
        page::header(ui, "Duplicates", &header_status(running, reading), |_| {});
        let groups = self.dupes.found.as_ref().map_or(0, |f| f.groups.len());
        page::toolbar(
            ui,
            |ui| {
                let hint = if running {
                    "Stop the search."
                } else {
                    "Find the tracks that are one recording: exact copies, and the same audio in another quality. Artists and titles are not compared."
                };
                find = ui
                    .add(Button::icon_text(Icon::Copy, "Find Duplicates").lit(running))
                    .on_hover_text(tr(hint))
                    .clicked();
                all = ui
                    .add_enabled(!running && groups > 0, Button::new("Merge All"))
                    .on_hover_text(tr("Apply every group's choice, after a confirmation."))
                    .clicked();
            },
            |ui| {
                for (text, mark) in [
                    ("Different", Mark::Different),
                    ("Worse", Mark::Worse),
                    ("Better", Mark::Better),
                ] {
                    ui.label(rich(tr(text), mark_ink(mark, Ink::Text)));
                }
            },
        );
        if find {
            self.find_dupes();
        }
        if all {
            self.merge_all_dupes();
        }
    }

    fn dupes_content(&mut self, ui: &mut Ui, running: bool) {
        let Some(found) = &self.dupes.found else {
            if !running
                && page::empty(
                    ui,
                    Icon::Copy,
                    "Find the tracks that are one recording, to merge them.",
                    Some("Find Duplicates"),
                )
            {
                self.find_dupes();
            }
            return;
        };
        if found.groups.is_empty() {
            page::empty(ui, Icon::Copy, "No duplicates found.", None);
            return;
        }
        let groups = found.groups.clone();
        if let Some(n) = self.dupes_table(ui, &groups) {
            self.apply_dupes_group(n);
        }
    }

    /// Every group in one table; the group whose Apply was clicked.
    fn dupes_table(&mut self, ui: &mut Ui, groups: &[Group]) -> Option<usize> {
        let row = self.row_height;
        let width = ui.available_width();
        let mut apply = None;
        let mut picks = Vec::new();
        let mut builder = TableBuilder::new(ui)
            .id_salt("duplicates")
            .striped(true)
            .resizable(true)
            .sense(egui::Sense::click())
            .auto_shrink([false, false])
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .column(Column::auto())
            .column(Column::initial(width * 0.22).clip(true))
            .column(Column::initial(width * 0.16).clip(true));
        for _ in 0..5 {
            builder = builder.column(Column::auto().clip(true));
        }
        builder
            .column(Column::remainder().clip(true))
            .header(row, |mut header| {
                header.col(|ui| {
                    widgets::column_head(ui, tr("Keep"), Sorted::No);
                });
                for title in HEADS {
                    header.col(|ui| {
                        widgets::column_head(ui, tr(title), Sorted::No);
                    });
                }
            })
            .body(|mut body| {
                for (n, group) in groups.iter().enumerate() {
                    let mut then = group.then;
                    if group_line(&mut body, row, n, group, &mut then) {
                        apply = Some(n);
                    }
                    let mut keep = group.keep;
                    let shown: Vec<(i64, TrackRow, usize)> = group
                        .tracks
                        .iter()
                        .filter_map(|&id| {
                            let lists = group.lists.get(&id).copied().unwrap_or(0);
                            Some((id, self.row(id)?.clone(), lists))
                        })
                        .collect();
                    let rows: Vec<&TrackRow> = shown.iter().map(|(_, t, _)| t).collect();
                    let counts: Vec<usize> = shown.iter().map(|(_, _, n)| *n).collect();
                    let marks = dupes_compare::marks(&rows, &counts);
                    for ((id, track, lists), marks) in shown.iter().zip(marks) {
                        let id = *id;
                        let [kind, bitrate, time, size, lists, path] = cells(track, *lists);
                        let (title, artist) = (track.title.clone(), track.artist.clone());
                        let plain = if keep == id { Ink::Text } else { Ink::Dim };
                        body.row(row, |mut r| {
                            r.col(|ui| {
                                if widgets::choice(ui, keep == id, "")
                                    .on_hover_text(tr("Keep this copy"))
                                    .clicked()
                                {
                                    keep = id;
                                }
                            });
                            for (n, text) in [title, artist, kind, bitrate, time, size, lists]
                                .iter()
                                .enumerate()
                            {
                                r.col(|ui| {
                                    let shown = rich(text.as_str(), mark_ink(marks[n], plain));
                                    ui.label(if n == 0 { shown.strong() } else { shown });
                                });
                            }
                            r.col(|ui| {
                                ui.label(rich(path.as_str(), Ink::Faint))
                                    .on_hover_text(&path);
                            });
                            if r.response().clicked() {
                                keep = id;
                            }
                        });
                    }
                    picks.push((n, keep, then));
                }
            });
        if let Some(found) = self.dupes.found.as_mut() {
            for (n, keep, then) in picks {
                if let Some(g) = found.groups.get_mut(n) {
                    g.keep = keep;
                    g.then = then;
                }
            }
        }
        apply
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tracks_cells_say_what_tells_the_copies_apart() {
        let flac = TrackRow {
            path: "/m/a.flac".into(),
            bitrate: Some(900_000),
            duration_s: Some(332.4),
            filesize_kib: Some(30_720),
            ..TrackRow::default()
        };
        assert_eq!(
            cells(&flac, 2),
            [
                "FLAC · lossless",
                "900 kbps",
                "5:32",
                "30.0 MB",
                "2",
                "/m/a.flac"
            ]
            .map(String::from)
        );
        let bare = TrackRow {
            path: "/m/b.mp3".into(),
            ..TrackRow::default()
        };
        assert_eq!(cells(&bare, 0)[0], "MP3");
        assert_eq!(cells(&bare, 0)[4], "0");
    }

    #[test]
    fn the_header_says_what_the_search_does() {
        assert_eq!(header_status(false, None), "");
        assert_eq!(header_status(true, None), "Searching");
        assert_eq!(header_status(true, Some((3, 9))), "Reading files 3 / 9");
        let shown: Vec<Then> = CHOICES.into_iter().map(|c| c.0).collect();
        assert_eq!(shown.first(), Some(&Then::Merge), "merging first");
        assert_eq!(shown.last(), Some(&Then::Apart));
    }
}

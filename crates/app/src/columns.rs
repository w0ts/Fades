use crate::i18n::tr;
use crate::toolkit::Type;
use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use eframe::egui::{self, RichText, Ui};
use egui_extras::Column;
use fades_library::{TrackRow, duplicates};
use serde::{Deserialize, Serialize};

use crate::key_view::KeyView;
use crate::theme::Theme;

pub type Sorting = Vec<(BrowserColumn, bool)>;

pub const MAX_SORT_CRITERIA: usize = 2;

pub fn sort_clicked(sorting: &[(BrowserColumn, bool)], column: BrowserColumn) -> Sorting {
    match sorting.first() {
        Some(&(c, true)) if c == column => {
            let mut next = sorting.to_vec();
            next[0].1 = false;
            next
        }
        Some(&(c, false)) if c == column => Vec::new(),
        _ => std::iter::once((column, true))
            .chain(sorting.iter().copied().filter(|&(c, _)| c != column))
            .take(MAX_SORT_CRITERIA)
            .collect(),
    }
}

/// By each criterion of `sorting` in turn, as `compare` orders its column.
pub fn compare_with(
    sorting: &[(BrowserColumn, bool)],
    compare: impl Fn(BrowserColumn) -> Ordering,
) -> Ordering {
    sorting
        .iter()
        .map(|&(c, ascending)| {
            let o = compare(c);
            if ascending { o } else { o.reverse() }
        })
        .find(|o| o.is_ne())
        .unwrap_or(Ordering::Equal)
}

/// The narrowest and widest a free column gets, dragged or fitted.
pub const MIN_WIDTH: f32 = 24.0;
pub const MAX_WIDTH: f32 = 900.0;
/// The room a fitted column leaves after its widest text.
const FIT_MARGIN: f32 = 6.0;

/// How wide a column of the track list is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Width {
    /// Always this wide.
    Fixed(f32),
    /// `initial` until the User drags or fits it, never below `min` nor
    /// above [`MAX_WIDTH`].
    Free { initial: f32, min: f32 },
}

impl Width {
    /// The width a free column takes to fit its widest text (the header's
    /// included): that text and a margin, within the column's limits.
    /// None for a fixed column.
    pub fn fit(self, widest: f32) -> Option<f32> {
        match self {
            Self::Fixed(_) => None,
            Self::Free { min, .. } => Some((widest.max(0.0) + FIT_MARGIN).clamp(min, MAX_WIDTH)),
        }
    }
}

fn key_rank(track: &TrackRow) -> i16 {
    track
        .musical_key
        .and_then(fades_formats::nml::MusicalKey::from_value)
        .map_or(-1, |k| i16::from(k.sort_rank()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum BrowserColumn {
    Number,
    Title,
    Artist,
    Album,
    Genre,
    Label,
    Comment,
    Bpm,
    Key,
    Time,
    Rating,
    Plays,
    ImportDate,
    Modified,
    Loudness,
    Analyzed,
    Locked,
    FileName,
    Location,
    Remixer,
    Producer,
    Mix,
    CatalogNo,
    ReleaseDate,
    LastPlayed,
    Comment2,
    Bitrate,
    TrackNo,
    FileSize,
    Preview,
    Color,
    Cover,
    Stems,
    /// The tempo against the matched track's.
    BpmMatch,
    /// The key against the matched track's.
    KeyMatch,
    /// The comment of the playlist entry, only in a regular playlist.
    PlaylistComment,
    /// What an add-on says of its list's rows, only in such a list
    /// (`addon::ListRow`).
    Sync,
    /// The file's format and bitrate ([`quality`]); in an add-on's list,
    /// what the add-on says of it.
    Quality,
    /// The columns of an add-on's list that names its own
    /// (`addon::Addon::list_columns`), in their order; only in such a list.
    Own1,
    Own2,
    Own3,
    Own4,
}

impl BrowserColumn {
    /// The columns an add-on's list always shows, as the add-on fills them.
    pub const OF_ADDONS: [Self; 2] = [Self::Sync, Self::Quality];

    /// The columns an add-on's list names itself, at most this many.
    pub const OWN: [Self; 4] = [Self::Own1, Self::Own2, Self::Own3, Self::Own4];

    pub const ALL: [Self; 42] = [
        Self::Number,
        Self::BpmMatch,
        Self::KeyMatch,
        Self::Cover,
        Self::Color,
        Self::Preview,
        Self::Title,
        Self::Artist,
        Self::Remixer,
        Self::Producer,
        Self::Mix,
        Self::Album,
        Self::TrackNo,
        Self::CatalogNo,
        Self::ReleaseDate,
        Self::Genre,
        Self::Label,
        Self::Comment,
        Self::Comment2,
        Self::PlaylistComment,
        Self::Bpm,
        Self::Key,
        Self::Time,
        Self::Rating,
        Self::Plays,
        Self::LastPlayed,
        Self::ImportDate,
        Self::Modified,
        Self::Loudness,
        Self::Analyzed,
        Self::Locked,
        Self::Stems,
        Self::Bitrate,
        Self::FileSize,
        Self::FileName,
        Self::Location,
        Self::Sync,
        Self::Quality,
        Self::Own1,
        Self::Own2,
        Self::Own3,
        Self::Own4,
    ];

    pub fn defaults() -> Vec<Self> {
        vec![
            Self::Number,
            Self::Title,
            Self::Artist,
            Self::Bpm,
            Self::Key,
            Self::Time,
            Self::Rating,
            Self::Genre,
            Self::Comment,
        ]
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Number => "#",
            Self::Title => "Title",
            Self::Artist => "Artist",
            Self::Album => "Release",
            Self::Genre => "Genre",
            Self::Label => "Label",
            Self::Comment => "Comment",
            Self::Bpm => "BPM",
            Self::Key => "Key",
            Self::Time => "Time",
            Self::Rating => "Rating",
            Self::Plays => "Plays",
            Self::ImportDate => "Import Date",
            Self::Modified => "Modified",
            Self::Loudness => "Loudness",
            Self::Analyzed => "Analyzed",
            Self::Locked => "Lock",
            Self::FileName => "File Name",
            Self::Location => "Location",
            Self::Remixer => "Remixer",
            Self::Producer => "Producer",
            Self::Mix => "Mix",
            Self::CatalogNo => "Catalog No",
            Self::ReleaseDate => "Release Date",
            Self::LastPlayed => "Last Played",
            Self::Comment2 => "Comment 2",
            Self::Bitrate => "Bitrate",
            Self::TrackNo => "Track",
            Self::FileSize => "File Size",
            Self::Preview => "Preview",
            Self::Color => "Color",
            Self::Cover => "Cover Art",
            Self::Stems => "Stems",
            Self::BpmMatch => "✨ BPM",
            Self::KeyMatch => "✨ Key",
            Self::PlaylistComment => "Playlist comment",
            Self::Sync => "Sync",
            Self::Quality => "Quality",
            // Over the list, the add-on's own names (`Browser::column_title`).
            Self::Own1 => "Add-on 1",
            Self::Own2 => "Add-on 2",
            Self::Own3 => "Add-on 3",
            Self::Own4 => "Add-on 4",
        }
    }

    /// How wide the column is: fixed, or free for the User to drag or fit.
    pub fn width_rule(self) -> Width {
        let free = |initial| Width::Free {
            initial,
            min: MIN_WIDTH,
        };
        match self {
            Self::Bpm => Width::Fixed(60.0),
            Self::BpmMatch => Width::Fixed(90.0),
            Self::KeyMatch => Width::Fixed(68.0),
            Self::Key => Width::Fixed(44.0),
            Self::Time | Self::Plays => Width::Fixed(52.0),
            Self::Rating => Width::Fixed(70.0),
            Self::Analyzed => Width::Fixed(64.0),
            Self::Number | Self::Locked => Width::Fixed(40.0),
            Self::Preview => Width::Free {
                initial: 130.0,
                min: 60.0,
            },
            Self::Color => Width::Fixed(46.0),
            Self::Cover => free(40.0),
            Self::ImportDate | Self::ReleaseDate | Self::LastPlayed => Width::Fixed(86.0),
            Self::Modified => Width::Fixed(124.0),
            Self::TrackNo => Width::Fixed(48.0),
            Self::Bitrate | Self::FileSize => Width::Fixed(78.0),
            Self::CatalogNo => free(100.0),
            Self::Remixer | Self::Producer | Self::Mix => free(140.0),
            Self::Loudness => Width::Fixed(74.0),
            Self::Title => free(260.0),
            Self::Artist | Self::FileName => free(180.0),
            Self::Album | Self::Label | Self::Genre => free(150.0),
            Self::Comment
            | Self::Comment2
            | Self::PlaylistComment
            | Self::Location
            | Self::Sync
            | Self::Quality
            | Self::Own1
            | Self::Own2
            | Self::Own3
            | Self::Own4
            | Self::Stems => free(200.0),
        }
    }

    /// The column as the list lays it out: a free column at `kept`, the
    /// width the User left it at, when there is one.
    pub fn width(self, kept: Option<f32>) -> Column {
        match self.width_rule() {
            Width::Fixed(width) => Column::exact(width),
            Width::Free { initial, min } => {
                let width = kept.map_or(initial, |w| w.clamp(min, MAX_WIDTH));
                Column::initial(width).range(min..=MAX_WIDTH).clip(true)
            }
        }
    }

    /// Whether the column can be fitted to its text: not the columns that
    /// only paint (a cover, a waveform, stars, a colour).
    pub fn fits_text(self) -> bool {
        !matches!(
            self,
            Self::Preview | Self::Cover | Self::Rating | Self::Color
        )
    }

    pub fn sortable(self) -> bool {
        !matches!(
            self,
            Self::Number | Self::Preview | Self::Cover | Self::Stems | Self::PlaylistComment
        )
    }

    pub fn attribute(self) -> Option<u32> {
        Some(match self {
            Self::Artist => 2,
            Self::Bitrate => 3,
            Self::Bpm => 4,
            Self::CatalogNo => 5,
            Self::Color => 6,
            Self::Comment => 7,
            Self::Comment2 => 8,
            Self::Location => 9,
            Self::Genre => 10,
            Self::Label => 13,
            Self::Mix => 14,
            Self::Producer => 15,
            Self::Album => 16,
            Self::Remixer => 17,
            Self::Title => 18,
            Self::Key => 20,
            Self::FileName => 23,
            Self::Time => 24,
            Self::Analyzed => 26,
            Self::Locked => 27,
            Self::ReleaseDate => 28,
            Self::Rating => 29,
            Self::Plays => 30,
            Self::LastPlayed => 32,
            Self::ImportDate => 33,
            _ => return None,
        })
    }

    pub fn from_attribute(id: u32) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.attribute() == Some(id))
    }

    pub fn compare(self, a: &TrackRow, b: &TrackRow) -> Ordering {
        let text = |x: &str, y: &str| x.to_lowercase().cmp(&y.to_lowercase());
        let num = |x: Option<f64>, y: Option<f64>| x.unwrap_or(0.0).total_cmp(&y.unwrap_or(0.0));
        match self {
            Self::Number
            | Self::Preview
            | Self::Cover
            | Self::Stems
            | Self::BpmMatch
            | Self::KeyMatch
            | Self::Sync
            | Self::Own1
            | Self::Own2
            | Self::Own3
            | Self::Own4
            | Self::PlaylistComment => Ordering::Equal,
            Self::Quality => quality_rank(a).cmp(&quality_rank(b)),
            Self::Color => a.color.cmp(&b.color),
            Self::Title => text(&a.title, &b.title),
            Self::Artist => text(&a.artist, &b.artist),
            Self::Album => text(&a.album, &b.album),
            Self::Genre => text(&a.genre, &b.genre),
            Self::Label => text(&a.label, &b.label),
            Self::Comment => text(&a.comment, &b.comment),
            Self::Bpm => num(a.bpm, b.bpm),
            Self::Key => key_rank(a)
                .cmp(&key_rank(b))
                .then_with(|| a.key_text.cmp(&b.key_text)),
            Self::Time => num(a.duration_s, b.duration_s),
            Self::Rating => a.rating.cmp(&b.rating),
            Self::Plays => a.playcount.cmp(&b.playcount),
            Self::ImportDate => date_key(&a.import_date).cmp(&date_key(&b.import_date)),
            Self::Modified => date_key(&a.modified_date)
                .cmp(&date_key(&b.modified_date))
                .then(a.modified_time.cmp(&b.modified_time)),
            Self::Loudness => num(a.lufs, b.lufs),
            Self::Analyzed => a.analyzed.cmp(&b.analyzed),
            Self::Locked => a.locked.cmp(&b.locked),
            Self::FileName => text(file_name(&a.path), file_name(&b.path)),
            Self::Location => text(folder(&a.path), folder(&b.path)),
            Self::Remixer => text(&a.remixer, &b.remixer),
            Self::Producer => text(&a.producer, &b.producer),
            Self::Mix => text(&a.mix, &b.mix),
            Self::CatalogNo => text(&a.catalog_no, &b.catalog_no),
            Self::ReleaseDate => date_key(&a.release_date).cmp(&date_key(&b.release_date)),
            Self::LastPlayed => date_key(&a.last_played).cmp(&date_key(&b.last_played)),
            Self::Comment2 => text(&a.comment2, &b.comment2),
            Self::Bitrate => a.bitrate.cmp(&b.bitrate),
            Self::TrackNo => a.track_number.cmp(&b.track_number),
            Self::FileSize => a.filesize_kib.cmp(&b.filesize_kib),
        }
    }

    pub fn text(self, n: usize, track: &TrackRow, keys: KeyView) -> String {
        let check = |on: bool| if on { "✓" } else { "" }.to_owned();
        match self {
            Self::Number => (n + 1).to_string(),
            Self::Title => track.title.clone(),
            Self::Artist => track.artist.clone(),
            Self::Album => track.album.clone(),
            Self::Genre => track.genre.clone(),
            Self::Label => track.label.clone(),
            Self::Comment => track.comment.clone(),
            Self::Bpm => fades_library::grid::bpm_text(track),
            Self::Key => keys.text(track),
            Self::Time => track.duration_s.map_or_else(String::new, |d| {
                let s = d.round() as u64;
                format!("{}:{:02}", s / 60, s % 60)
            }),
            Self::Rating => stars(track.rating),
            Self::Plays if track.playcount == 0 => String::new(),
            Self::Plays => track.playcount.to_string(),
            Self::ImportDate => track.import_date.clone(),
            Self::Modified => modified_text(track),
            Self::Loudness => track.lufs.map_or_else(String::new, |l| format!("{l:.1}")),
            Self::Analyzed => check(track.analyzed),
            Self::Locked => check(track.locked),
            Self::FileName => file_name(&track.path).to_owned(),
            Self::Location => short_folder(&track.path),
            Self::Remixer => track.remixer.clone(),
            Self::Producer => track.producer.clone(),
            Self::Mix => track.mix.clone(),
            Self::CatalogNo => track.catalog_no.clone(),
            Self::ReleaseDate => track.release_date.clone(),
            Self::LastPlayed => track.last_played.clone(),
            Self::Comment2 => track.comment2.clone(),
            Self::Bitrate => track
                .bitrate
                .map_or_else(String::new, |b| format!("{} kbps", b / 1000)),
            Self::TrackNo => track
                .track_number
                .map_or_else(String::new, |n| n.to_string()),
            Self::FileSize => track
                .filesize_kib
                .map_or_else(String::new, |k| format!("{:.1} MB", k as f64 / 1024.0)),
            Self::Preview
            | Self::Cover
            | Self::Stems
            | Self::BpmMatch
            | Self::KeyMatch
            | Self::Sync
            | Self::Own1
            | Self::Own2
            | Self::Own3
            | Self::Own4
            | Self::PlaylistComment => String::new(),
            Self::Quality => quality(track),
            Self::Color => fades_library::smart::COLOR_NAMES[usize::from(track.color.min(7))]
                .replace("None", ""),
        }
    }

    pub fn cell(
        self,
        ui: &mut Ui,
        n: usize,
        track: &TrackRow,
        cx: &CellContext<'_>,
        t: &Theme,
    ) -> Option<egui::Rect> {
        if self == Self::Preview {
            return preview_cell(ui, track, cx, t);
        }
        if self == Self::Cover {
            let side = (ui.available_height() - 2.0)
                .min(ui.available_width())
                .max(0.0);
            let (rect, _) = ui.allocate_exact_size(egui::vec2(side, side), egui::Sense::hover());
            crate::covers::paint(ui.painter(), rect, cx.cover, t.text_dim);
            return None;
        }
        if self == Self::Rating {
            crate::star_rating::paint(ui, track.rating, t);
            return None;
        }
        if self == Self::Color {
            if let Some(colour) = track_colour(track.color) {
                let (rect, _) =
                    ui.allocate_exact_size(egui::vec2(26.0, 12.0), egui::Sense::hover());
                ui.painter().rect_filled(rect, 0.0, colour);
            }
            return None;
        }
        let rich = self.rich(n, track, cx, t)?;
        let label = ui.label(rich);
        if let (Self::Stems, Some(path)) = (self, cx.stems) {
            label.on_hover_text(path.display().to_string());
        }
        None
    }

    /// The text the cell shows, as drawn; None for a column that paints
    /// (a waveform, a cover, stars, a colour) or a cell with nothing.
    /// A track played lately (`cx.dimmed`) shows its plain texts dimmed.
    pub fn rich(
        self,
        n: usize,
        track: &TrackRow,
        cx: &CellContext<'_>,
        t: &Theme,
    ) -> Option<RichText> {
        use crate::toolkit::ink::Ink;
        let plain = if cx.dimmed { Ink::Dim } else { Ink::Text }.resolve(t);
        let (played, keys) = (cx.played, cx.keys);
        let text = self.text(n, track, keys);
        let rich = match self {
            Self::Preview | Self::Cover | Self::Rating | Self::Color => return None,
            Self::Stems => RichText::new(cx.stems?.display().to_string()).color(t.text_dim),
            Self::Number if played => RichText::new(format!("✓ {text}"))
                .color(Ink::Accent.color())
                .size(Type::CAPTION),
            Self::Number => RichText::new(text).color(t.text_dim).size(Type::CAPTION),
            Self::Location => RichText::new(text).color(t.text_dim),
            Self::Quality => {
                let from = cx.came_from.filter(|f| !text.starts_with(*f));
                let from = from.map_or_else(String::new, |f| format!(" {} {f}", tr("from")));
                RichText::new(format!("{text}{from}")).color(plain)
            }
            Self::Key => RichText::new(text)
                .monospace()
                .size(Type::CAPTION)
                .color(keys.colour(track).unwrap_or(t.text_dim)),
            Self::Analyzed | Self::Locked => RichText::new(text).color(Ink::Accent.color()),
            Self::Bpm
            | Self::Plays
            | Self::Loudness
            | Self::Bitrate
            | Self::TrackNo
            | Self::FileSize => RichText::new(text)
                .monospace()
                .size(Type::CAPTION)
                .color(plain),
            Self::ImportDate | Self::ReleaseDate | Self::LastPlayed | Self::Modified => {
                RichText::new(text).size(Type::CAPTION).color(plain)
            }
            _ => RichText::new(text).color(plain),
        };
        Some(rich)
    }
}

/// A file's quality in short: "FLAC" for one that keeps all its audio,
/// "MP3 320" for one that does not.
pub fn quality(track: &TrackRow) -> String {
    let lossless = duplicates::is_lossless(track);
    let format = match duplicates::extension(&track.path).as_str() {
        "aif" | "aiff" | "aifc" => "AIFF".to_owned(),
        "wav" | "wave" => "WAV".to_owned(),
        "m4a" | "mp4" if lossless => "ALAC".to_owned(),
        other => other.to_uppercase(),
    };
    match track.bitrate {
        Some(rate) if !lossless && !format.is_empty() => format!("{format} {}", rate / 1000),
        _ => format,
    }
}

/// The better file is the greater: lossless, then the higher bitrate.
fn quality_rank(track: &TrackRow) -> (bool, u32) {
    let lossless = duplicates::is_lossless(track);
    (lossless, track.bitrate.unwrap_or(0))
}

fn modified_text(track: &TrackRow) -> String {
    match track.modified_time {
        Some(t) if !track.modified_date.is_empty() => {
            format!("{} {:02}:{:02}", track.modified_date, t / 3600, t / 60 % 60)
        }
        _ => track.modified_date.clone(),
    }
}

pub fn track_colour(value: u8) -> Option<egui::Color32> {
    use egui::Color32 as C;
    Some(match value {
        1 => C::from_rgb(228, 72, 72),
        2 => C::from_rgb(240, 140, 48),
        3 => C::from_rgb(236, 206, 64),
        4 => C::from_rgb(88, 196, 96),
        5 => C::from_rgb(72, 132, 228),
        6 => C::from_rgb(148, 104, 220),
        7 => C::from_rgb(216, 84, 188),
        _ => return None,
    })
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CellContext<'a> {
    pub played: bool,
    /// Played lately (see `crate::played_window`): the texts show dimmed.
    pub dimmed: bool,
    pub keys: KeyView,
    pub preview_at: Option<f32>,
    pub cues: &'a [CueMark],
    pub cover: Option<egui::TextureId>,
    pub stems: Option<&'a std::path::Path>,
    /// The format the file was made from, when an add-on told
    /// (`addon::Host::came_from`).
    pub came_from: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CueMark {
    pub at: f32,
    /// A loop's length, as a share of the track like `at`; 0 otherwise.
    pub len: f32,
    pub hotcue: Option<usize>,
    pub kind: fades_formats::nml::CueKind,
}

pub fn cue_marks(cues: &[fades_library::CuePoint], duration_s: Option<f64>) -> Vec<CueMark> {
    let Some(length) = duration_s.filter(|d| *d > 0.0) else {
        return Vec::new();
    };
    cues.iter()
        .filter(|c| !c.is_hidden())
        .map(|c| CueMark {
            at: (c.start_s / length).clamp(0.0, 1.0) as f32,
            len: (c.len_s.max(0.0) / length).min(1.0) as f32,
            hotcue: c.hotcue.map(|h| usize::from(h) + 1),
            kind: fades_formats::nml::CueKind::from(c.kind),
        })
        .collect()
}

const MARK_WIDTH: f32 = 11.0;

pub fn cue_under(rect: egui::Rect, pos: egui::Pos2, marks: &[CueMark]) -> Option<f32> {
    if !rect.contains(pos) || pos.y > rect.top() + MARK_WIDTH {
        return None;
    }
    marks
        .iter()
        .rev()
        .find(|m| {
            let x = rect.left() + m.at * rect.width();
            (x..=x + MARK_WIDTH).contains(&pos.x)
        })
        .map(|m| m.at)
}

fn preview_cell(
    ui: &mut Ui,
    track: &TrackRow,
    cx: &CellContext<'_>,
    t: &Theme,
) -> Option<egui::Rect> {
    let size = egui::vec2(ui.available_width(), ui.available_height() - 4.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    if track.overview.is_empty() {
        return None;
    }
    let painter = ui.painter_at(rect);
    // The decks' overview look; a whole track has no spectrogram view.
    let style = crate::waveform::WaveStyle::overview(ui.ctx()).without_spectrogram();
    crate::waveform::paint_overview(&painter, rect, &track.overview, cx.preview_at, &style);
    let whole = (0.0, 1.0);
    for mark in cx.cues {
        let cue = crate::waveform::CueAt {
            start_s: f64::from(mark.at),
            len_s: f64::from(mark.len),
            kind: mark.kind,
            pad: mark.hotcue.and_then(|n| n.checked_sub(1)),
            edge: crate::waveform::Edge::Top,
        };
        crate::waveform::cue_point(
            &painter,
            rect,
            whole,
            cue,
            crate::theme::cue_type(mark.kind),
        );
    }
    if let Some(at) = cx.preview_at {
        let x = rect.left() + at * rect.width();
        crate::waveform::marker(&painter, rect, x, t.danger, 1.5);
    }
    Some(rect)
}

pub fn preview_fraction(rect: egui::Rect, pos: egui::Pos2) -> Option<f32> {
    rect.contains(pos)
        .then(|| ((pos.x - rect.left()) / rect.width()).clamp(0.0, 1.0))
}

/// What a regular playlist adds to a printed list: its note, shown under the
/// title, and the comment of each printed row.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlaylistExtras<'a> {
    pub note: &'a str,
    /// One per row, in the order printed (empty: no comments).
    pub comments: &'a [String],
}

pub fn html_list(
    title: &str,
    columns: &[BrowserColumn],
    rows: &[&TrackRow],
    keys: KeyView,
    extras: PlaylistExtras<'_>,
) -> String {
    fn escape(s: &str) -> String {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    }
    let mut html = format!(
        "<!DOCTYPE html>\n<html><head><meta charset=\"utf-8\"><title>{t}</title>\n\
         <style>body{{font-family:sans-serif}}table{{border-collapse:collapse}}\
         td,th{{padding:2px 8px;border-bottom:1px solid #ccc;text-align:left}}</style>\n\
         </head><body><h1>{t}</h1>\n",
        t = escape(title)
    );
    if !extras.note.is_empty() {
        let _ = writeln!(
            html,
            "<p style=\"white-space:pre-wrap\">{}</p>",
            escape(extras.note)
        );
    }
    html.push_str("<table>\n<tr>");
    for c in columns {
        let _ = write!(html, "<th>{}</th>", escape(c.name()));
    }
    html.push_str("</tr>\n");
    for (n, track) in rows.iter().enumerate() {
        html.push_str("<tr>");
        for c in columns {
            let text = if *c == BrowserColumn::PlaylistComment {
                extras.comments.get(n).cloned().unwrap_or_default()
            } else {
                c.text(n, track, keys)
            };
            let _ = write!(html, "<td>{}</td>", escape(&text));
        }
        html.push_str("</tr>\n");
    }
    html.push_str("</table>\n</body></html>\n");
    html
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "LayoutRepr")]
pub struct ColumnLayout {
    order: Vec<BrowserColumn>,
    hidden: Vec<BrowserColumn>,
    /// The widths, in whole points, the User dragged or fitted the free
    /// columns to: one width per column, in every list.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    widths: BTreeMap<BrowserColumn, u16>,
}

/// Saved column names are read one by one, so a name this version does not
/// know (a column removed since) is skipped instead of losing the layout.
#[derive(Deserialize)]
#[serde(untagged)]
enum LayoutRepr {
    Full {
        order: Vec<serde_json::Value>,
        #[serde(default)]
        hidden: Vec<serde_json::Value>,
        /// Files from before the widths were kept have none.
        #[serde(default)]
        widths: serde_json::Map<String, serde_json::Value>,
    },
    Shown(Vec<serde_json::Value>),
}

fn known(names: Vec<serde_json::Value>) -> Vec<BrowserColumn> {
    names
        .into_iter()
        .filter_map(|name| serde_json::from_value(name).ok())
        .collect()
}

/// The saved widths one by one: an unknown column or a width that is not
/// a whole number of points is skipped.
fn known_widths(
    widths: serde_json::Map<String, serde_json::Value>,
) -> BTreeMap<BrowserColumn, u16> {
    widths
        .into_iter()
        .filter_map(|(name, width)| {
            let column = serde_json::from_value(serde_json::Value::String(name)).ok()?;
            let width = u16::try_from(width.as_u64()?).ok()?;
            Some((column, width))
        })
        .collect()
}

impl From<LayoutRepr> for ColumnLayout {
    fn from(repr: LayoutRepr) -> Self {
        match repr {
            LayoutRepr::Full {
                order,
                hidden,
                widths,
            } => Self {
                order: known(order),
                hidden: known(hidden),
                widths: known_widths(widths),
            }
            .normalized(),
            LayoutRepr::Shown(shown) => Self::from_shown(&known(shown)),
        }
    }
}

/// The column drawn next to `column` on its left (or right), the one a
/// "Move left" (or "Move right") puts it beyond. `drawn` is the headers
/// in the order they are on screen.
pub fn neighbour(
    drawn: &[BrowserColumn],
    column: BrowserColumn,
    right: bool,
) -> Option<BrowserColumn> {
    let at = drawn.iter().position(|&c| c == column)?;
    if right {
        drawn.get(at + 1).copied()
    } else {
        at.checked_sub(1).map(|i| drawn[i])
    }
}

impl Default for ColumnLayout {
    fn default() -> Self {
        Self::from_shown(&BrowserColumn::defaults())
    }
}

impl ColumnLayout {
    pub fn from_shown(shown: &[BrowserColumn]) -> Self {
        Self {
            order: shown.to_vec(),
            hidden: Vec::new(),
            widths: BTreeMap::new(),
        }
        .normalized()
    }

    /// The width the User left free `column` at, if any.
    pub fn kept_width(&self, column: BrowserColumn) -> Option<f32> {
        self.widths.get(&column).map(|&w| f32::from(w))
    }

    /// Keeps `width` for `column` when the User changed it: a fixed column,
    /// or a free one still at its first width, keeps nothing.
    pub fn keep_width(&mut self, column: BrowserColumn, width: f32) {
        let Width::Free { initial, min } = column.width_rule() else {
            return;
        };
        let whole = width.clamp(min, MAX_WIDTH).round();
        let now = self.kept_width(column).unwrap_or(initial);
        if (whole - now).abs() >= 1.0 {
            self.widths.insert(column, whole as u16);
        }
    }

    fn normalized(mut self) -> Self {
        let mut seen = std::collections::HashSet::new();
        self.order.retain(|c| seen.insert(*c));
        for c in BrowserColumn::ALL {
            if !self.order.contains(&c) {
                self.order.push(c);
                if !self.hidden.contains(&c) {
                    self.hidden.push(c);
                }
            }
        }
        if self.visible().is_empty() {
            return Self::default();
        }
        self
    }

    pub fn visible(&self) -> Vec<BrowserColumn> {
        self.visible_with(&[])
    }

    /// The columns shown, with `always` in their places.
    pub fn visible_with(&self, always: &[BrowserColumn]) -> Vec<BrowserColumn> {
        self.order
            .iter()
            .copied()
            .filter(|c| !self.hidden.contains(c) || always.contains(c))
            .collect()
    }

    #[cfg(test)]
    pub fn all(&self) -> &[BrowserColumn] {
        &self.order
    }

    pub fn is_shown(&self, column: BrowserColumn) -> bool {
        !self.hidden.contains(&column)
    }

    pub fn set_shown(&mut self, column: BrowserColumn, shown: bool) {
        if shown {
            self.hidden.retain(|&c| c != column);
        } else if self.is_shown(column) && self.visible().len() > 1 {
            self.hidden.push(column);
        }
    }

    pub fn move_column(&mut self, column: BrowserColumn, target: BrowserColumn, after: bool) {
        if column == target {
            return;
        }
        self.order.retain(|&c| c != column);
        let at = self
            .order
            .iter()
            .position(|&c| c == target)
            .map_or(self.order.len(), |i| i + usize::from(after));
        self.order.insert(at, column);
    }
}

pub fn stars(rating: u8) -> String {
    let n = crate::star_rating::lit(rating);
    format!(
        "{}{}",
        "★".repeat(n),
        "☆".repeat(crate::star_rating::STARS - n)
    )
}

fn file_name(path: &str) -> &str {
    Path::new(path)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(path)
}

/// The last two folders of a file's place ("Tracks/2024-11 - Electronic
/// week"), not the whole path.
fn short_folder(path: &str) -> String {
    let parts: Vec<_> = Path::new(folder(path))
        .components()
        .filter_map(|c| match c {
            std::path::Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    parts[parts.len().saturating_sub(2)..].join("/")
}

fn folder(path: &str) -> &str {
    Path::new(path)
        .parent()
        .and_then(Path::to_str)
        .unwrap_or("")
}

fn date_key(date: &str) -> (u32, u32, u32) {
    let mut parts = date.split('/').map(|p| p.trim().parse().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_location_is_the_last_two_folders() {
        assert_eq!(
            super::short_folder(
                "/Users/someone/Music/Tracks/2024-11 - Electronic week (sam)/a.mp3"
            ),
            "Tracks/2024-11 - Electronic week (sam)"
        );
        assert_eq!(super::short_folder("/Music/a.mp3"), "Music");
        assert_eq!(super::short_folder("a.mp3"), "");
    }

    #[test]
    fn the_quality_says_the_format_and_what_a_lossy_file_keeps() {
        let track = |path: &str, bitrate| TrackRow {
            path: path.into(),
            bitrate,
            ..TrackRow::default()
        };
        let mp3 = track("/m/a.mp3", Some(320_000));
        let low = track("/m/b.MP3", Some(128_000));
        let flac = track("/m/c.flac", None);
        for (t, says) in [
            (&mp3, "MP3 320"),
            (&low, "MP3 128"),
            (&flac, "FLAC"),
            (&track("/m/d.aif", Some(1_411_000)), "AIFF"),
            (&track("/m/e.m4a", Some(957_000)), "ALAC"),
            (&track("/m/f.m4a", Some(256_000)), "M4A 256"),
            (&track("/m/g.mp3", None), "MP3"),
            (&track("", None), ""),
        ] {
            let text = BrowserColumn::Quality.text(0, t, KeyView::default());
            assert_eq!(text, says, "{}", t.path);
        }
        let order = |a, b| BrowserColumn::Quality.compare(a, b);
        assert!(order(&low, &mp3).is_lt() && order(&mp3, &flac).is_lt());
    }

    #[test]
    fn the_quality_says_what_a_file_was_made_from() {
        let mp3 = TrackRow {
            path: "/m/a.mp3".into(),
            bitrate: Some(320_000),
            ..TrackRow::default()
        };
        let says = |came_from| {
            let cx = CellContext {
                came_from,
                ..CellContext::default()
            };
            let cell = BrowserColumn::Quality.rich(0, &mp3, &cx, &crate::theme::DARK);
            cell.expect("a text").text().to_owned()
        };
        assert_eq!(says(Some("FLAC")), "MP3 320 from FLAC");
        assert_eq!(says(Some("MP3")), "MP3 320");
        assert_eq!(says(None), "MP3 320");
    }

    #[test]
    fn printed_lists_escape_and_follow_the_columns() {
        let t = TrackRow {
            title: "A & <B>".into(),
            bpm: Some(128.0),
            ..TrackRow::default()
        };
        let html = html_list(
            "Set",
            &[BrowserColumn::Title, BrowserColumn::Bpm],
            &[&t],
            KeyView::default(),
            PlaylistExtras::default(),
        );
        assert!(html.contains("<th>Title</th><th>BPM</th>"));
        assert!(html.contains("<td>A &amp; &lt;B&gt;</td><td>128.00</td>"));
        assert!(!html.contains("<p "), "no note, no paragraph");
    }

    #[test]
    fn a_printed_playlist_has_its_note_and_comments() {
        let t = TrackRow {
            title: "A".into(),
            ..TrackRow::default()
        };
        let comments = vec!["drop <here>".to_owned()];
        let html = html_list(
            "Set",
            &[BrowserColumn::Title, BrowserColumn::PlaylistComment],
            &[&t],
            KeyView::default(),
            PlaylistExtras {
                note: "Plan\n& more",
                comments: &comments,
            },
        );
        assert!(
            html.contains("<h1>Set</h1>\n<p style=\"white-space:pre-wrap\">Plan\n&amp; more</p>")
        );
        assert!(html.contains("<th>Playlist comment</th>"));
        assert!(html.contains("<td>A</td><td>drop &lt;here&gt;</td>"));
    }

    use super::*;

    fn track(path: &str) -> TrackRow {
        TrackRow {
            path: path.into(),
            ..TrackRow::default()
        }
    }

    #[test]
    fn dates_sort_by_value_not_text() {
        let mut a = track("/a.mp3");
        let mut b = track("/b.mp3");
        a.import_date = "2024/9/30".into();
        b.import_date = "2024/10/2".into();
        assert_eq!(BrowserColumn::ImportDate.compare(&a, &b), Ordering::Less);
    }

    #[test]
    fn file_name_and_location_split_the_path() {
        let a = track("/Music/Techno/Track.mp3");
        assert_eq!(file_name(&a.path), "Track.mp3");
        assert_eq!(folder(&a.path), "/Music/Techno");
    }

    #[test]
    fn header_clicks_stack_up_to_two_criteria() {
        use BrowserColumn::{Artist, Bpm, Title};
        let s = sort_clicked(&[], Artist);
        assert_eq!(s, [(Artist, true)]);
        let s = sort_clicked(&s, Bpm);
        assert_eq!(s, [(Bpm, true), (Artist, true)]);
        let s = sort_clicked(&s, Bpm);
        assert_eq!(s, [(Bpm, false), (Artist, true)]);
        let s = sort_clicked(&s, Title);
        assert_eq!(s, [(Title, true), (Bpm, false)]);
        let s = sort_clicked(&s, Bpm);
        assert_eq!(s, [(Bpm, true), (Title, true)]);
        let s = sort_clicked(&sort_clicked(&s, Bpm), Bpm);
        assert_eq!(s, []);
    }

    #[test]
    fn ties_go_to_the_next_criterion() {
        let row = |artist: &str, title: &str| TrackRow {
            artist: artist.into(),
            title: title.into(),
            ..TrackRow::default()
        };
        let (a, b) = (row("Ann", "B"), row("Ann", "A"));
        let s = [(BrowserColumn::Artist, true), (BrowserColumn::Title, false)];
        assert_eq!(compare_with(&s, |c| c.compare(&a, &b)), Ordering::Less);
        let first = compare_with(&s[..1], |c| c.compare(&a, &b));
        assert_eq!(first, Ordering::Equal);
    }

    #[test]
    fn every_column_has_a_distinct_name() {
        let names: std::collections::HashSet<_> =
            BrowserColumn::ALL.iter().map(|c| c.name()).collect();
        assert_eq!(names.len(), BrowserColumn::ALL.len());
        assert!(
            BrowserColumn::defaults()
                .iter()
                .all(|c| BrowserColumn::ALL.contains(c))
        );
    }

    #[test]
    fn star_strings() {
        assert_eq!(stars(0), "☆☆☆☆☆");
        assert_eq!(stars(255), "★★★★★");
        assert_eq!(stars(153), "★★★☆☆");
    }

    use BrowserColumn::{Artist, Bpm, Genre, Key, Time, Title};

    #[test]
    fn a_hidden_column_comes_back_in_its_place() {
        let mut layout = ColumnLayout::from_shown(&[Title, Bpm, Key, Time]);
        layout.set_shown(Key, false);
        assert_eq!(layout.visible(), [Title, Bpm, Time]);
        layout.set_shown(Key, true);
        assert_eq!(layout.visible(), [Title, Bpm, Key, Time]);
    }

    #[test]
    fn the_last_shown_column_stays() {
        let mut layout = ColumnLayout::from_shown(&[Title]);
        layout.set_shown(Title, false);
        assert_eq!(layout.visible(), [Title]);
    }

    #[test]
    fn older_settings_and_new_columns_load() {
        let old: ColumnLayout = serde_json::from_str(r#"["Title","Genre"]"#).unwrap();
        assert_eq!(old.visible(), [Title, Genre]);
        let full: ColumnLayout =
            serde_json::from_str(r#"{"order":["Title","Title","Bpm"],"hidden":[]}"#).unwrap();
        assert_eq!(full.visible(), [Title, Bpm]);
        assert!(!full.is_shown(Artist));
        let text = serde_json::to_string(&full).unwrap();
        assert_eq!(serde_json::from_str::<ColumnLayout>(&text).unwrap(), full);
    }

    #[test]
    fn a_layout_with_nothing_shown_falls_back_to_the_defaults() {
        let empty: ColumnLayout = serde_json::from_str("[]").unwrap();
        assert_eq!(empty.visible(), BrowserColumn::defaults());
    }

    #[test]
    fn cue_marks_skip_grid_markers_and_their_flags_are_clickable() {
        use fades_library::CuePoint;
        let cue = |kind, start_s, hotcue| CuePoint {
            kind,
            name: String::new(),
            start_s,
            len_s: 0.0,
            hotcue,
            display_order: 0,
            repeats: -1,
            color: None,
        };
        let cues = [
            cue(CuePoint::GRID, 0.0, None),
            cue(CuePoint::CUE, 25.0, Some(0)),
            cue(CuePoint::LOAD, 50.0, None),
            CuePoint {
                len_s: 10.0,
                ..cue(CuePoint::LOOP, 60.0, None)
            },
        ];
        let marks = cue_marks(&cues, Some(100.0));
        assert_eq!(marks.len(), 3, "no grid marker");
        assert_eq!((marks[0].at, marks[0].hotcue), (0.25, Some(1)));
        assert_eq!(marks[0].len, 0.0);
        assert!((marks[2].len - 0.1).abs() < 1e-6, "the loop's band");
        assert!(cue_marks(&cues, None).is_empty(), "no length, no places");
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(100.0, 20.0));
        assert_eq!(cue_under(rect, egui::pos2(30.0, 5.0), &marks), Some(0.25));
        assert_eq!(
            cue_under(rect, egui::pos2(30.0, 15.0), &marks),
            None,
            "below the flag"
        );
        assert_eq!(cue_under(rect, egui::pos2(40.0, 5.0), &marks), None);
    }

    #[test]
    fn the_cover_column_is_a_picture_and_joins_old_layouts_hidden() {
        use BrowserColumn::{Cover, Title};
        assert_eq!(Cover.name(), "Cover Art");
        assert!(!Cover.sortable());
        assert_eq!(Cover.attribute(), None);
        assert_eq!(Cover.text(0, &TrackRow::default(), KeyView::default()), "");
        let old: ColumnLayout = serde_json::from_str(r#"["Title"]"#).unwrap();
        assert_eq!(old.visible(), [Title]);
        assert!(!old.is_shown(Cover));
    }

    #[test]
    fn a_dragged_column_lands_beside_the_one_it_is_dropped_on() {
        use BrowserColumn::{Artist, Bpm, Key, Title};
        let mut layout = ColumnLayout::from_shown(&[Title, Artist, Bpm, Key]);
        layout.move_column(Key, Artist, false);
        assert_eq!(layout.visible(), [Title, Key, Artist, Bpm]);
        layout.move_column(Title, Bpm, true);
        assert_eq!(layout.visible(), [Key, Artist, Bpm, Title]);
        layout.move_column(Bpm, Bpm, true);
        assert_eq!(layout.visible(), [Key, Artist, Bpm, Title], "onto itself");
    }

    #[test]
    fn move_left_and_right_step_over_the_drawn_neighbour() {
        use BrowserColumn::{Artist, Bpm, Comment, Key, Title};
        let mut layout = ColumnLayout::from_shown(&[Title, Artist, Comment, Bpm, Key]);
        layout.set_shown(Comment, false);
        let drawn = layout.visible();
        assert_eq!(neighbour(&drawn, Title, false), None, "already first");
        assert_eq!(neighbour(&drawn, Key, true), None, "already last");
        assert_eq!(neighbour(&drawn, Comment, true), None, "not drawn");
        let to = neighbour(&drawn, Bpm, false).unwrap();
        assert_eq!(to, Artist, "the hidden column in between is skipped");
        layout.move_column(Bpm, to, false);
        assert_eq!(layout.visible(), [Title, Bpm, Artist, Key]);
        let drawn = layout.visible();
        layout.move_column(Title, neighbour(&drawn, Title, true).unwrap(), true);
        assert_eq!(layout.visible(), [Bpm, Title, Artist, Key]);
    }

    #[test]
    fn a_saved_order_skips_unknown_names_and_appends_new_columns() {
        use BrowserColumn::{Bpm, Key, Title};
        let saved = r#"{"order":["Key","Gone","Title","Bpm"],"hidden":["Bpm","Gone"]}"#;
        let layout: ColumnLayout = serde_json::from_str(saved).unwrap();
        assert_eq!(layout.visible(), [Key, Title]);
        assert_eq!(&layout.all()[..3], [Key, Title, Bpm]);
        assert_eq!(
            layout.all().len(),
            BrowserColumn::ALL.len(),
            "new ones appended"
        );
        assert!(!layout.is_shown(BrowserColumn::Artist), "and hidden");
        let old: ColumnLayout = serde_json::from_str(r#"["Bpm","Gone","Title"]"#).unwrap();
        assert_eq!(old.visible(), [Bpm, Title]);
        let no_hidden: ColumnLayout = serde_json::from_str(r#"{"order":["Title"]}"#).unwrap();
        assert_eq!(no_hidden.visible(), [Title]);
    }

    #[test]
    fn a_fitted_column_takes_its_widest_text_within_its_limits() {
        let title = BrowserColumn::Title.width_rule();
        assert_eq!(title.fit(120.0), Some(120.0 + FIT_MARGIN));
        assert_eq!(title.fit(2.0), Some(MIN_WIDTH), "never narrower");
        assert_eq!(title.fit(5000.0), Some(MAX_WIDTH), "never wider");
        assert_eq!(title.fit(f32::NAN), Some(MIN_WIDTH));
        let preview = BrowserColumn::Preview.width_rule();
        assert_eq!(preview.fit(10.0), Some(60.0), "its own minimum");
        assert_eq!(BrowserColumn::Bpm.width_rule().fit(300.0), None, "fixed");
    }

    #[test]
    fn widths_are_kept_for_free_columns_once_changed_and_load_back() {
        use BrowserColumn::{Artist, Bpm, Title};
        let mut layout = ColumnLayout::from_shown(&[Title, Artist, Bpm]);
        layout.keep_width(Title, 260.2);
        assert_eq!(layout.kept_width(Title), None, "still the first width");
        layout.keep_width(Title, 311.6);
        layout.keep_width(Bpm, 90.0);
        layout.keep_width(Artist, 5000.0);
        assert_eq!(layout.kept_width(Title), Some(312.0));
        assert_eq!(layout.kept_width(Bpm), None, "a fixed column");
        assert_eq!(layout.kept_width(Artist), Some(MAX_WIDTH));
        let text = serde_json::to_string(&layout).unwrap();
        let back: ColumnLayout = serde_json::from_str(&text).unwrap();
        assert_eq!(back, layout);
        assert_eq!(back.kept_width(Title), Some(312.0));
    }

    #[test]
    fn saved_widths_are_read_one_by_one() {
        use BrowserColumn::{Artist, Title};
        let saved = r#"{"order":["Title","Artist"],"hidden":[],
            "widths":{"Title":300,"Gone":120,"Artist":-4,"Genre":"wide"}}"#;
        let layout: ColumnLayout = serde_json::from_str(saved).unwrap();
        assert_eq!(layout.visible(), [Title, Artist]);
        assert_eq!(layout.kept_width(Title), Some(300.0));
        assert_eq!(layout.kept_width(Artist), None);
        assert_eq!(layout.kept_width(BrowserColumn::Genre), None);
        let before: ColumnLayout =
            serde_json::from_str(r#"{"order":["Title"],"hidden":[]}"#).unwrap();
        assert_eq!(before.kept_width(Title), None, "files from before load");
        let text = serde_json::to_string(&before).unwrap();
        assert!(!text.contains("widths"), "nothing kept, nothing written");
    }

    #[test]
    fn a_layout_saved_with_the_score_column_still_loads() {
        use BrowserColumn::{BpmMatch, Number, Title};
        // The Next list once had a Score column; its wash replaced it.
        let saved = r#"{"order":["Number","Score","BpmMatch","Title"],"hidden":["Score"]}"#;
        let layout: ColumnLayout = serde_json::from_str(saved).unwrap();
        assert_eq!(layout.visible(), [Number, BpmMatch, Title]);
        let old: ColumnLayout = serde_json::from_str(r#"["Number","Score","Title"]"#).unwrap();
        assert_eq!(old.visible(), [Number, Title]);
    }
}

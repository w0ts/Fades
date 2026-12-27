//! A flat button: grey at rest, filled with its colour when lit, half lit
//! (dimmed colour) for a state that is on but not settled.

use eframe::egui::{
    Align2, Color32, CornerRadius, FontId, Painter, Pos2, Rect, Response, Sense, Shape, Stroke, Ui,
    Vec2, Widget, pos2, text::LayoutJob, vec2,
};

use super::{darker, ink_on, palette, sans};

mod add;
pub mod carried;
mod icons;
mod pad_icons;
mod pane_icons;
mod role;

pub use add::add_button;
pub use role::Role;

pub(crate) const RADIUS: u8 = 2;
/// A button's text size unless it asks for another.
pub const TEXT_SIZE: f32 = 11.5;
/// The room between a button's edge and its icon or text.
pub(crate) const PADDING: f32 = 8.0;
/// How much a half-lit button's colour is dimmed.
const HALF: f32 = 0.55;
/// The square the Elektron mark is drawn in, as an icon.
const ELEKTRON_SIDE: f32 = 16.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Lit {
    Off,
    /// On but not settled (synced, phase not yet aligned; loop size picked
    /// but no loop playing).
    Half,
    On,
}

impl From<bool> for Lit {
    fn from(on: bool) -> Self {
        if on { Self::On } else { Self::Off }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Icon {
    Play,
    Pause,
    /// An upright bar, a solid triangle pointing left against it: back to
    /// the start.
    ToStart,
    /// The same, mirrored: on to the end (or the next one).
    ToEnd,
    Headphones,
    /// Two arrows chasing each other round: start again in step.
    Sync,
    /// Two chain links, the second down and right of the first: the
    /// network tempo session.
    Link,
    /// One line splitting into four: a track separated into its stems.
    Stems,
    /// A circle struck through: switched off.
    Off,
    /// A wand with a spark at its tip: done for you.
    Wand,
    /// A horseshoe magnet: points snap to beats.
    Magnet,
    /// Three grid lines, a block sitting on the middle one: in time with
    /// the beat.
    Quantize,
    /// A metronome: a narrow upright trapezoid, its arm leaning right.
    Metronome,
    /// A metronome ticking: a narrow upright trapezoid on its foot, the
    /// pendulum arm leaning left with its weight near the top.
    MetronomeTick,
    /// The tempo fader: an upright slot, a wide cap across it above the
    /// middle.
    Fader,
    /// A musical note: a round head, its stem rising on the right to a
    /// flag.
    Note,
    /// An hourglass: two triangles meeting at their tips, sand in the
    /// lower one.
    Hourglass,
    /// A clock face: a circle, one hand up and one to the right.
    Clock,
    /// Four dots in a row running up to an upright end line.
    Beats,
    /// A cue flag: an upright pole, a pennant at its top pointing right.
    Flag,
    /// A sine wave across, two periods.
    Wave,
    LanePairs,
    /// A deck outline with a bar inside along its top: the waveform in the
    /// deck.
    WaveInDeck,
    /// A thick bar over a short deck outline: a strip above the decks.
    WaveAbove,
    /// A solid lens over a short deck outline: a whole waveform above the
    /// decks.
    WholeWaveAbove,
    /// Three bars side by side, tall, middle and short: low, mid and high.
    Bands,
    /// Six thin bars standing on a line, rising then falling: a spectrum.
    Spectrum,
    /// A solid six-sided lens: a waveform in one colour.
    Mono,
    /// Five bars across, centred, the middle one longest and each further
    /// out shorter: frequencies stacked inside a waveform.
    Spectrogram,
    /// A 4 x 3 grid of small squares, some solid, some outlined: a
    /// picture of time against frequency.
    FullSpectrogram,
    /// A short outlined box on the baseline: a small deck.
    BoxSmall,
    /// An outlined box half the icon's height on the baseline.
    BoxMedium,
    /// An outlined box the icon's full height: a full deck.
    BoxLarge,
    /// A record: an outer ring around a solid label.
    Record,
    /// A line stepping up between two dots over a time line: the set's
    /// moves, recorded to play back.
    Moves,
    /// Four solid squares in a 2 x 2 grid: sample pads.
    Pads,
    /// A microphone: a rounded capsule, a cup under it and a stand.
    Mic,
    /// A turntable: a platter ring around its spindle, a tone arm coming
    /// in from the top right.
    Turntable,
    /// Four upright boxes in a row, the last two only outlined: decks C
    /// and D.
    FourDecks,
    /// A bin: a lid with a handle over a box narrowing to its foot.
    Trash,
    /// A short bar across: take out.
    Minus,
    /// A cross of two bars: add.
    Plus,
    /// Two overlapping squares, the front one whole: copy.
    Copy,
    /// Three corner squares and a dot: a QR code.
    Qr,
    /// Three lines growing longer downwards: put in order.
    Order,
    /// Three quarters of a circle ending in an arrow head on its left:
    /// back to the start.
    Undo,
    /// Three lines across, each with a small knob at another place:
    /// settings.
    Sliders,
    /// A padlock: a solid body under a closed shackle.
    Lock,
    /// A padlock with its shackle lifted open on the right.
    Unlock,
    /// A magnifying glass: a ring with a handle down to the right.
    Magnifier,
    /// A label tag: a pentagon pointing left, a hole near its point.
    Tag,
    /// A lightning bolt: quick.
    Bolt,
    /// A picture: a frame with a mountain and a sun inside.
    Image,
    /// A folder: a box with a tab on its top left.
    Folder,
    /// A page with its top right corner folded.
    File,
    /// A pencil leaning right, its tip down on the left.
    Pencil,
    /// A five-pointed star, solid.
    Star,
    /// An arrow pointing down into an open tray: fetch.
    Download,
    /// An arrow rising out of an open box: share.
    Share,
    /// A memory stick standing up: a body with a plug on its top, two
    /// holes in the plug.
    Drive,
    /// The crossfader: a slot across, an upright cap on it left of the
    /// middle.
    Crossfader,
    /// Two rings overlapping side by side: left and right, the stereo
    /// spread.
    Stereo,
    /// One ring: one FX unit.
    OneUnit,
    /// Two rings side by side: two FX units.
    TwoUnits,
    /// Four rings in a 2 x 2 grid: four FX units.
    FourUnits,
    /// A line across with an arrow head at each end: move along the track
    /// (the deck's move panel).
    MoveArrows,
    /// An upright line with a solid triangle on its top pointing down into
    /// it: a cue point on the waveform (the deck's cue panel).
    CueMarker,
    /// Four upright lines over a baseline, the first taller: beats and the
    /// bar's downbeat (the deck's grid panel).
    BeatGrid,
    /// A chevron pointing left: fold the pane away.
    ChevronLeft,
    /// A chevron pointing right: bring the pane back.
    ChevronRight,
    /// A chevron pointing down: a list to pick from.
    ChevronDown,
    /// Two cards, one behind the other: the matching cards.
    Cards,
    /// A crate, three records standing in it: a collection.
    Crate,
    /// Three lines of a list, a note at its foot: a playlist.
    Playlist,
    /// Three lines of a list, a ring at its foot: a smartlist (its tracks
    /// chosen by rules).
    Smartlist,
    /// A circle nearly closed, an arrow at its end: a loop.
    Loop,
    /// A laptop: a screen over its base.
    Computer,
    /// A calendar page: its two rings, a line under its head.
    Calendar,
    /// A four-pointed spark and a small one: suggested for you.
    Sparkle,
    /// A box with a row of steps under a display line: a step sequencer.
    Sequencer,
    /// The Elektron mark: an Overbridge box (the User, 2026-12-22).
    Elektron,
    /// The icon of a deck's pad mode.
    Pad(PadIcon),
}

/// The icons of the deck's pad modes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PadIcon {
    /// A cue marker, three short bars beside it: hot cues and the stems.
    HotcuesStems,
    /// Two cue markers side by side: hot cues.
    Hotcues,
    /// A curved arrow hopping over a baseline: beat jump.
    BeatJump,
    /// A circling arrow: loops.
    Loops,
    /// A snowflake: freeze.
    Freeze,
    /// Two arrows, one each way, one over the other: move.
    Move,
}

/// The smallest icon button: a tab that stands on the border between two
/// panes, narrow enough to leave both their contents clear.
pub const TAB: Vec2 = vec2(16.0, 18.0);
/// The room between two tabs stacked on the same border.
pub const TAB_GAP: f32 = 4.0;

/// The text size of a panel's rows (the right-click panels).
pub(crate) const PANEL_TEXT: f32 = 11.5;
/// The height of a panel's row.
pub(crate) const PANEL_ROW: f32 = 22.0;

/// Half the width of an icon, to place a text after it.
pub(crate) const ICON_HALF: f32 = 8.0;
/// The room between an icon and its text.
pub(crate) const ICON_GAP: f32 = 3.0;
/// Where a menu row's text starts, with an icon before it or not.
pub(crate) const ROW_TEXT_X: f32 = PADDING + 2.0 * ICON_HALF + ICON_GAP;

#[derive(Debug)]
#[must_use]
pub struct Button<'a> {
    text: &'a str,
    icon: Option<Icon>,
    /// Three colours shown where the icon goes (a palette's sample).
    swatch: Option<[Color32; 3]>,
    lit: Lit,
    color: Color32,
    size: Option<Vec2>,
    text_size: f32,
    sense: Sense,
    role: Role,
    italic: bool,
    /// Icon and text from the left edge (a menu row), room for the icon
    /// kept when there is none.
    left: bool,
    /// The widest text this button will show (`steady`).
    widest: Option<&'a str>,
}

impl<'a> Button<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            text,
            icon: None,
            swatch: None,
            lit: Lit::Off,
            color: palette().lit,
            size: None,
            text_size: TEXT_SIZE,
            sense: Sense::click(),
            role: Role::Plain,
            italic: false,
            left: false,
            widest: None,
        }
    }

    /// A button whose text changes while it shows (a running time): as wide
    /// as with the text `widest`, every text starting at the same place.
    pub fn steady(mut self, widest: &'a str) -> Self {
        self.widest = Some(widest);
        self
    }

    /// A button showing an icon and a short text after it.
    pub fn icon_text(icon: Icon, text: &'a str) -> Self {
        Self {
            icon: Some(icon),
            ..Self::new(text)
        }
    }

    /// A button showing a sample of three colours and a short text after
    /// it, as wide as one with an icon.
    pub fn swatch_text(colors: [Color32; 3], text: &'a str) -> Self {
        Self {
            swatch: Some(colors),
            ..Self::new(text)
        }
    }

    /// A button showing an icon instead of text.
    pub fn icon(icon: Icon) -> Self {
        Self {
            icon: Some(icon),
            ..Self::new("")
        }
    }

    /// Lit: filled with its colour.
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = lit.into();
        self
    }

    /// Off, half lit or lit.
    pub fn state(mut self, lit: Lit) -> Self {
        self.lit = lit;
        self
    }

    /// The colour when lit (default: the palette's mode blue).
    pub fn color(mut self, color: Color32) -> Self {
        self.color = color;
        self
    }

    /// A fixed size; by default the button fits its text.
    pub fn size(mut self, size: Vec2) -> Self {
        self.size = Some(size);
        self
    }

    pub fn text_size(mut self, size: f32) -> Self {
        self.text_size = size;
        self
    }

    /// A row of a right-click panel `width` wide: every icon and every text
    /// of a column starts at the same place, whatever the row says.
    pub fn panel_row(self, width: f32) -> Self {
        self.left()
            .text_size(PANEL_TEXT)
            .size(vec2(width, PANEL_ROW))
    }

    /// A popup's or a page's primary action, or one that destroys
    /// something: an outline and text in the role's colour while unlit.
    pub fn role(mut self, role: Role) -> Self {
        self.role = role;
        self
    }

    /// Its text slanted: what was set for the user rather than by them
    /// (an auto hotcue's pad).
    pub fn italic(mut self, italic: bool) -> Self {
        self.italic = italic;
        self
    }

    /// Draws from the left edge, as a menu's row does, keeping the icon's
    /// room when there is no icon so the texts of a menu line up.
    pub fn left(mut self) -> Self {
        self.left = true;
        self
    }

    /// What the button reacts to: a click by default; press-and-hold buttons
    /// (cue, reverse) also need the drag.
    pub fn sense(mut self, sense: Sense) -> Self {
        self.sense = sense;
        self
    }
}

/// The fill of a button in each state.
pub fn fill(lit: Lit, color: Color32, hovered: bool, pressed: bool) -> Color32 {
    let p = palette();
    let base = match lit {
        Lit::On => color,
        Lit::Half => darker(color, HALF),
        Lit::Off => {
            return match (pressed, hovered) {
                (true, _) => p.control_press,
                (false, true) => p.control_hover,
                (false, false) => p.control,
            };
        }
    };
    match (pressed, hovered) {
        (true, _) => darker(base, 0.25),
        (false, true) => darker(base, 0.1),
        (false, false) => base,
    }
}

/// The id under which a column of buttons asks for one common width.
fn fill_id() -> eframe::egui::Id {
    eframe::egui::Id::unique("toolkit button fill width")
}

/// Runs `add` with every button in it as wide as `size.x` and at least
/// `size.y` tall (a column of buttons that all match, big enough to hit).
pub fn fill_size<R>(ui: &mut Ui, size: Vec2, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.data_mut(|d| d.insert_temp(fill_id(), size));
    let out = add(ui);
    ui.data_mut(|d| d.remove_temp::<Vec2>(fill_id()));
    out
}

/// Runs `add`, the last button of a wrapped group under [`fill_size`], as
/// wide as what its row has left: the group ends flush with the column, its
/// last row never half empty. Elsewhere it changes nothing.
pub fn fill_row<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    let Some(cell) = filled_size(ui) else {
        return add(ui);
    };
    let left = ui.available_size_before_wrap().x;
    let wide = if left >= cell.x {
        left
    } else {
        ui.max_rect().width()
    };
    ui.data_mut(|d| d.insert_temp(fill_id(), vec2(wide, cell.y)));
    let out = add(ui);
    ui.data_mut(|d| d.insert_temp(fill_id(), cell));
    out
}

/// The common size a column asked for, if one is open.
pub fn filled_size(ui: &Ui) -> Option<Vec2> {
    ui.data(|d| d.get_temp::<Vec2>(fill_id()))
}

/// The width a text button needs, for layouts that reserve room for it.
pub fn width(ui: &Ui, text: &str, text_size: f32) -> f32 {
    let text = crate::i18n::tr(text);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), sans(text_size), palette().text);
    galley.size().x + 2.0 * PADDING
}

/// The width a button with an icon and a text needs.
pub fn icon_text_width(ui: &Ui, text: &str, text_size: f32) -> f32 {
    width(ui, text, text_size) + 2.0 * ICON_HALF + ICON_GAP
}

/// A menu's row (`left`) in a justified column (a menu) is as wide as the
/// column, so its fill never stops after the words; elsewhere `natural`.
fn row_width(ui: &Ui, left: bool, natural: f32) -> f32 {
    if left && ui.layout().horizontal_justify() {
        natural.max(ui.available_width())
    } else {
        natural
    }
}

impl Widget for Button<'_> {
    fn ui(self, ui: &mut Ui) -> Response {
        let p = palette();
        let font = sans(self.text_size);
        let text = crate::i18n::tr(self.text);
        let reserved = self.widest.unwrap_or(self.text);
        let natural =
            if (self.icon.is_some() || self.swatch.is_some() || self.left) && !text.is_empty() {
                icon_text_width(ui, reserved, self.text_size)
            } else {
                width(ui, reserved, self.text_size)
            };
        let size = self
            .size
            .unwrap_or_else(|| vec2(row_width(ui, self.left, natural), self.text_size + 10.0));
        let size = filled_size(ui).map_or(size, |f| vec2(f.x, size.y.max(f.y)));
        let (rect, response) = ui.allocate_exact_size(size, self.sense);
        let pressed = response.is_pointer_button_down_on();
        let fill = fill(self.lit, self.color, response.hovered(), pressed);
        let enabled = ui.is_enabled();
        let fill = if enabled { fill } else { p.control };
        let ink = match self.lit {
            _ if !enabled => p.text_faint,
            Lit::On | Lit::Half => ink_on(fill),
            Lit::Off if response.hovered() => p.text,
            Lit::Off => p.text_dim,
        };
        let (outline, ink) = match self.lit {
            Lit::Off => role::look(self.role, enabled, ink),
            Lit::On | Lit::Half => (None, ink),
        };
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, CornerRadius::same(RADIUS), fill);
        if let Some(outline) = outline {
            painter.rect_stroke(
                rect,
                CornerRadius::same(RADIUS),
                Stroke::new(1.0, outline),
                eframe::egui::StrokeKind::Inside,
            );
        }
        if let Some(colors) = self.swatch {
            let at = pos2(rect.left() + PADDING + ICON_HALF, rect.center().y);
            let sample = Rect::from_center_size(at, vec2(2.0 * ICON_HALF, 2.0 * ICON_HALF - 4.0));
            crate::waveform::paint_swatch(&painter, sample, colors);
            let after = pos2(at.x + ICON_HALF + ICON_GAP, rect.center().y);
            paint_text(
                &painter,
                after,
                Align2::LEFT_CENTER,
                (text, font, ink, self.italic),
            );
            return response;
        }
        match self.icon {
            // An icon with a text: the icon on the left, the text after it,
            // the pair centred in a button wider than they are.
            Some(icon) if !text.is_empty() => {
                let group = icon_text_width(ui, reserved, self.text_size) - 2.0 * PADDING;
                let left = if self.left {
                    rect.left() + PADDING
                } else {
                    (rect.center().x - group / 2.0).max(rect.left() + PADDING)
                };
                let at = pos2(left + ICON_HALF, rect.center().y);
                paint_icon(&painter, at, icon, ink);
                let after = pos2(at.x + ICON_HALF + ICON_GAP, rect.center().y);
                let label = (text, font, ink, self.italic);
                paint_text(&painter, after, Align2::LEFT_CENTER, label);
            }
            Some(icon) => paint_icon(&painter, rect.center(), icon, ink),
            None if self.left => {
                let x = rect.left() + ROW_TEXT_X;
                let label = (text, font, ink, self.italic);
                paint_text(
                    &painter,
                    pos2(x, rect.center().y),
                    Align2::LEFT_CENTER,
                    label,
                );
            }
            None if self.widest.is_some() => {
                let group = width(ui, reserved, self.text_size) - 2.0 * PADDING;
                let left = (rect.center().x - group / 2.0).max(rect.left() + PADDING);
                let label = (text, font, ink, self.italic);
                let at = pos2(left, rect.center().y);
                paint_text(&painter, at, Align2::LEFT_CENTER, label);
            }
            None => {
                let label = (text, font, ink, self.italic);
                paint_text(&painter, rect.center(), Align2::CENTER_CENTER, label);
            }
        }
        response
    }
}

/// Draws `text` anchored at `at`, slanted when `italic`. egui slants the
/// glyphs of any font, so the app's own faces need no italic cut.
pub fn paint_text(
    painter: &Painter,
    at: Pos2,
    anchor: Align2,
    (text, font, ink, italic): (&str, FontId, Color32, bool),
) {
    // As `Painter::text` lays it out, with the slant on top.
    let mut job = LayoutJob::simple(text.to_owned(), font, ink, f32::INFINITY);
    for section in &mut job.sections {
        section.format.italics = italic;
    }
    let galley = painter.layout_job(job);
    let rect = anchor.anchor_size(at, galley.size());
    painter.galley(rect.min, galley, ink);
}

/// Draws an icon centred on `c`.
pub fn paint_icon(painter: &Painter, c: Pos2, icon: Icon, ink: Color32) {
    match icon {
        Icon::Play => icons::play(painter, c, ink),
        Icon::Pause => icons::pause(painter, c, ink),
        Icon::ToStart => icons::to_edge(painter, c, ink, -1.0),
        Icon::ToEnd => icons::to_edge(painter, c, ink, 1.0),
        Icon::Headphones => paint_headphones(painter, c, ink),
        Icon::Sync => paint_sync(painter, c, ink),
        Icon::Link => paint_link(painter, c, ink),
        Icon::Stems => paint_stems(painter, c, ink),
        Icon::Off => {
            painter.circle_stroke(c, 6.0, Stroke::new(1.6, ink));
            let d = 6.0 * std::f32::consts::FRAC_1_SQRT_2;
            painter.line_segment(
                [pos2(c.x - d, c.y + d), pos2(c.x + d, c.y - d)],
                Stroke::new(1.6, ink),
            );
        }
        Icon::Wand => paint_wand(painter, c, ink),
        Icon::Magnet => paint_magnet(painter, c, ink),
        Icon::Quantize => paint_quantize(painter, c, ink),
        Icon::Metronome => icons::metronome(painter, c, ink),
        Icon::MetronomeTick => icons::metronome_tick(painter, c, ink),
        Icon::Fader => icons::fader(painter, c, ink),
        Icon::Note => icons::note(painter, c, ink),
        Icon::Hourglass => icons::hourglass(painter, c, ink),
        Icon::Clock => icons::clock(painter, c, ink),
        Icon::Beats => icons::beats(painter, c, ink),
        Icon::Flag => icons::flag(painter, c, ink),
        Icon::Wave => icons::wave(painter, c, ink),
        Icon::LanePairs => icons::lane_pairs(painter, c, ink),
        Icon::WaveInDeck => icons::wave_in_deck(painter, c, ink),
        Icon::WaveAbove => icons::wave_above(painter, c, ink, 6.0),
        Icon::WholeWaveAbove => icons::whole_wave_above(painter, c, ink),
        Icon::Bands => icons::bands(painter, c, ink),
        Icon::Spectrum => icons::spectrum(painter, c, ink),
        Icon::Mono => icons::mono(painter, c, ink),
        Icon::Spectrogram => icons::spectrogram(painter, c, ink),
        Icon::FullSpectrogram => icons::full_spectrogram(painter, c, ink),
        Icon::BoxSmall => icons::deck_box(painter, c, ink, 4.0),
        Icon::BoxMedium => icons::deck_box(painter, c, ink, 8.0),
        Icon::BoxLarge => icons::deck_box(painter, c, ink, 13.0),
        Icon::Record => icons::record(painter, c, ink),
        Icon::Moves => icons::moves(painter, c, ink),
        Icon::Pads => icons::pads(painter, c, ink),
        Icon::Mic => icons::mic(painter, c, ink),
        Icon::Turntable => icons::turntable(painter, c, ink),
        Icon::FourDecks => icons::four_decks(painter, c, ink),
        Icon::Trash => icons::trash(painter, c, ink),
        Icon::Minus => icons::minus(painter, c, ink),
        Icon::Plus => icons::plus(painter, c, ink),
        Icon::Copy => icons::copy(painter, c, ink),
        Icon::Qr => icons::qr(painter, c, ink),
        Icon::Order => icons::order(painter, c, ink),
        Icon::Undo => icons::undo(painter, c, ink),
        Icon::Sliders => icons::sliders(painter, c, ink),
        Icon::Lock => icons::lock(painter, c, ink),
        Icon::Unlock => icons::unlock(painter, c, ink),
        Icon::Magnifier => icons::magnifier(painter, c, ink),
        Icon::Tag => icons::tag(painter, c, ink),
        Icon::Bolt => icons::bolt(painter, c, ink),
        Icon::Image => icons::image(painter, c, ink),
        Icon::Folder => icons::folder(painter, c, ink),
        Icon::File => icons::file(painter, c, ink),
        Icon::Pencil => icons::pencil(painter, c, ink),
        Icon::Star => icons::star(painter, c, ink),
        Icon::Download => icons::download(painter, c, ink),
        Icon::Share => icons::share(painter, c, ink),
        Icon::Drive => icons::drive(painter, c, ink),
        Icon::Crossfader => icons::crossfader(painter, c, ink),
        Icon::OneUnit => icons::units(painter, c, ink, &[(0.0, 0.0)]),
        Icon::TwoUnits => icons::units(painter, c, ink, &[(-3.5, 0.0), (3.5, 0.0)]),
        Icon::Stereo => icons::stereo(painter, c, ink),
        Icon::FourUnits => icons::units(
            painter,
            c,
            ink,
            &[(-3.5, -3.5), (3.5, -3.5), (-3.5, 3.5), (3.5, 3.5)],
        ),
        Icon::MoveArrows => icons::move_arrows(painter, c, ink),
        Icon::CueMarker => icons::cue_marker(painter, c, ink),
        Icon::BeatGrid => icons::beat_grid(painter, c, ink),
        Icon::ChevronLeft => icons::chevron(painter, c, ink, -1.0),
        Icon::ChevronRight => icons::chevron(painter, c, ink, 1.0),
        Icon::ChevronDown => icons::chevron_down(painter, c, ink),
        Icon::Cards => icons::cards(painter, c, ink),
        Icon::Crate => pane_icons::crate_of_records(painter, c, ink),
        Icon::Playlist => pane_icons::playlist(painter, c, ink),
        Icon::Smartlist => pane_icons::smartlist(painter, c, ink),
        Icon::Loop => pane_icons::loop_arrow(painter, c, ink),
        Icon::Computer => pane_icons::computer(painter, c, ink),
        Icon::Calendar => pane_icons::calendar(painter, c, ink),
        Icon::Sparkle => pane_icons::sparkle(painter, c, ink),
        Icon::Sequencer => pane_icons::sequencer(painter, c, ink),
        Icon::Elektron => {
            let rect = eframe::egui::Rect::from_center_size(c, vec2(ELEKTRON_SIDE, ELEKTRON_SIDE));
            crate::covers::mark::paint(painter, rect, ink);
        }
        Icon::Pad(icon) => pad_icons::paint(painter, c, icon, ink),
    }
}

/// A U opening upwards, its two tips squared off.
fn paint_magnet(painter: &Painter, c: Pos2, ink: Color32) {
    let r = 5.0;
    let top = c.y - 6.0;
    let bend = c.y + 1.0;
    let arc: Vec<Pos2> = (0..=12)
        .map(|n| {
            let a = std::f32::consts::PI * f32::from(u8::try_from(n).unwrap_or(0)) / 12.0;
            pos2(c.x + r * a.cos(), bend + r * a.sin())
        })
        .collect();
    let stroke = Stroke::new(2.4, ink);
    painter.add(Shape::line(arc, stroke));
    for x in [c.x - r, c.x + r] {
        painter.line_segment([pos2(x, top + 3.0), pos2(x, bend)], stroke);
        painter.rect_filled(
            Rect::from_center_size(pos2(x, top + 1.5), vec2(3.4, 3.0)),
            0.0,
            ink,
        );
    }
}

/// Three upright grid lines, a small block centred on the middle one.
fn paint_quantize(painter: &Painter, c: Pos2, ink: Color32) {
    for dx in [-6.0, 0.0, 6.0] {
        painter.line_segment(
            [pos2(c.x + dx, c.y - 7.0), pos2(c.x + dx, c.y + 7.0)],
            Stroke::new(1.2, ink),
        );
    }
    painter.rect_filled(
        Rect::from_center_size(pos2(c.x, c.y + 1.0), vec2(5.0, 6.0)),
        1.0,
        ink,
    );
}

/// A stick rising to the right, a four-pointed spark beyond its tip.
fn paint_wand(painter: &Painter, c: Pos2, ink: Color32) {
    painter.line_segment(
        [pos2(c.x - 7.0, c.y + 7.0), pos2(c.x + 1.0, c.y - 1.0)],
        Stroke::new(2.2, ink),
    );
    let spark = pos2(c.x + 4.0, c.y - 4.0);
    for (dx, dy) in [(4.0, 0.0), (0.0, 4.0)] {
        painter.line_segment(
            [
                pos2(spark.x - dx, spark.y - dy),
                pos2(spark.x + dx, spark.y + dy),
            ],
            Stroke::new(1.3, ink),
        );
    }
    painter.circle_filled(spark, 1.4, ink);
}

/// A line from the left that fans out into four, each ending in a dot.
fn paint_stems(painter: &Painter, c: Pos2, ink: Color32) {
    let root = pos2(c.x - 7.0, c.y);
    let fork = pos2(c.x - 2.0, c.y);
    painter.line_segment([root, fork], Stroke::new(1.6, ink));
    for dy in [-6.0, -2.0, 2.0, 6.0] {
        let end = pos2(c.x + 6.0, c.y + dy);
        painter.line_segment([fork, end], Stroke::new(1.4, ink));
        painter.circle_filled(end, 1.6, ink);
    }
}

/// Two rounded links, 9 x 6 each, the second 5 right and 4 down.
fn paint_link(painter: &Painter, c: Pos2, ink: Color32) {
    let size = vec2(9.0, 6.0);
    for offset in [vec2(-2.5, -2.0), vec2(2.5, 2.0)] {
        painter.rect_stroke(
            Rect::from_center_size(c + offset, size),
            CornerRadius::same(3),
            Stroke::new(1.6, ink),
            eframe::egui::StrokeKind::Middle,
        );
    }
}

/// A headband over two ear cups, about 16 px wide.
fn paint_sync(painter: &Painter, c: Pos2, ink: Color32) {
    let r = 5.5;
    let at = |deg: f32| {
        let a = deg.to_radians();
        pos2(c.x + r * a.cos(), c.y + r * a.sin())
    };
    // Two arcs, each ending in an arrow head pointing on round the circle.
    for start in [200.0_f32, 20.0] {
        let arc: Vec<Pos2> = (0..=10)
            .map(|n| at(start + 13.0 * f32::from(u8::try_from(n).unwrap_or(0))))
            .collect();
        painter.add(Shape::line(arc, Stroke::new(1.6, ink)));
        let end = start + 130.0;
        let tip = at(end + 18.0);
        let a = end.to_radians();
        let (out, back) = (vec2(a.cos(), a.sin()) * 2.8, vec2(-a.sin(), a.cos()) * -1.0);
        let base = at(end);
        painter.add(Shape::convex_polygon(
            vec![tip, base + out + back, base - out + back],
            ink,
            Stroke::NONE,
        ));
    }
}

fn paint_headphones(painter: &Painter, c: Pos2, ink: Color32) {
    let r = 6.5;
    let band: Vec<Pos2> = (0..=16)
        .map(|n| {
            let a = std::f32::consts::PI * (1.0 + f32::from(u8::try_from(n).unwrap_or(0)) / 16.0);
            pos2(c.x + r * a.cos(), c.y + 1.0 + r * a.sin())
        })
        .collect();
    painter.add(Shape::line(band, Stroke::new(1.6, ink)));
    for dx in [-r, r] {
        painter.rect_filled(
            Rect::from_center_size(pos2(c.x + dx, c.y + 3.5), vec2(3.6, 6.5)),
            CornerRadius::same(1),
            ink,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_lit_button_keeps_its_colour_and_darkens_under_the_pointer() {
        let c = Color32::from_rgb(200, 100, 0);
        assert_eq!(fill(Lit::On, c, false, false), c);
        assert_eq!(fill(Lit::On, c, true, false), darker(c, 0.1));
        assert_eq!(fill(Lit::On, c, true, true), darker(c, 0.25));
    }

    #[test]
    fn half_lit_is_the_colour_dimmed() {
        let c = Color32::from_rgb(200, 100, 0);
        assert_eq!(fill(Lit::Half, c, false, false), darker(c, HALF));
        assert_ne!(
            fill(Lit::Half, c, false, false),
            fill(Lit::On, c, false, false)
        );
    }

    #[test]
    fn an_unlit_button_uses_the_control_greys() {
        let p = palette();
        let c = Color32::RED;
        assert_eq!(fill(Lit::Off, c, false, false), p.control);
        assert_eq!(fill(Lit::Off, c, true, false), p.control_hover);
        assert_eq!(fill(Lit::Off, c, true, true), p.control_press);
        assert_eq!(Lit::from(true), Lit::On);
    }

    /// The User, 2026-12-27: the icons and texts of a right-click panel
    /// line up, whatever each row says and shows.
    #[test]
    fn the_texts_of_a_panel_s_rows_start_at_the_same_place() {
        let ctx = eframe::egui::Context::default();
        ctx.set_fonts(crate::theme::fonts());
        let mut output = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
            for button in [
                Button::icon_text(Icon::Off, "Off"),
                Button::icon_text(Icon::Wave, "Full spectrogram"),
                Button::swatch_text([Color32::RED; 3], "Fire"),
                Button::new("No icon"),
            ] {
                ui.add(button.panel_row(160.0));
            }
        });
        output.textures_delta.clear();
        let starts: Vec<f32> = output
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                eframe::egui::Shape::Text(t) => Some(t.pos.x),
                _ => None,
            })
            .collect();
        assert_eq!(starts.len(), 4);
        assert!(
            starts.iter().all(|x| (x - starts[0]).abs() < 0.5),
            "{starts:?}"
        );
    }

    /// The width a short menu row gets, drawn in a 200-wide column laid
    /// out `layout`.
    fn menu_row_width(layout: eframe::egui::Layout) -> f32 {
        let ctx = eframe::egui::Context::default();
        ctx.set_fonts(crate::theme::fonts());
        let mut width = 0.0;
        let mut output = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
            ui.allocate_ui_with_layout(vec2(200.0, 100.0), layout, |ui| {
                ui.set_width(200.0);
                width = ui.add(Button::new("MP3").left()).rect.width();
            });
        });
        output.textures_delta.clear();
        width
    }

    #[test]
    fn a_menu_row_fills_a_justified_column_and_keeps_its_width_elsewhere() {
        use eframe::egui::{Align, Layout};
        assert_eq!(
            menu_row_width(Layout::top_down_justified(Align::Min)),
            200.0
        );
        assert!(menu_row_width(Layout::top_down(Align::Min)) < 100.0);
    }

    /// The shapes of the metronome's icon button drawn alone, `on` or not,
    /// lit in red.
    fn metronome_button(on: bool) -> Vec<eframe::egui::Shape> {
        let ctx = eframe::egui::Context::default();
        ctx.set_fonts(crate::theme::fonts());
        let mut output = ctx.run_ui(eframe::egui::RawInput::default(), |ui| {
            ui.add(
                Button::icon(Icon::MetronomeTick)
                    .lit(on)
                    .color(Color32::RED)
                    .size(vec2(30.0, 22.0)),
            );
        });
        output.textures_delta.clear();
        output.shapes.into_iter().map(|c| c.shape).collect()
    }

    fn red_fill(shapes: &[eframe::egui::Shape]) -> bool {
        shapes.iter().any(|s| match s {
            eframe::egui::Shape::Rect(r) => r.fill == Color32::RED,
            _ => false,
        })
    }

    #[test]
    fn the_metronome_button_draws_its_icon_and_keeps_its_lit_state() {
        let on = metronome_button(true);
        let off = metronome_button(false);
        // The fill, the body, the foot, the arm and the weight.
        assert!(on.len() >= 5, "lit: {on:?}");
        assert!(off.len() >= 5, "unlit: {off:?}");
        assert!(red_fill(&on), "lit, the button is filled with its colour");
        assert!(!red_fill(&off), "unlit, it is grey");
    }
}

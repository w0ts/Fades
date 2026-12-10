//! The scales of the interface: gaps ([`Space`]), type sizes ([`Type`]) and
//! field widths ([`Width`]). A view never writes a pixel literal for these;
//! it picks a step, and the scale grows only by editing this file (the
//! `ui_scan` test counts the literals left).

/// Gaps between things, in points.
pub struct Space;

impl Space {
    /// No gap of its own: only the item spacing the layout adds.
    pub const NONE: f32 = 0.0;
    /// A hair: between lines of one block.
    pub const XS: f32 = 2.0;
    /// Inside a group of related controls.
    pub const S: f32 = 4.0;
    /// The default gap (the theme's item spacing).
    pub const M: f32 = 6.0;
    /// Between controls of a row, between a title and its content.
    pub const L: f32 = 8.0;
    /// Between blocks of a page.
    pub const XL: f32 = 12.0;
    /// Between sections.
    pub const XXL: f32 = 16.0;
    /// Before a page's content, around an empty state.
    pub const PAGE: f32 = 24.0;
    /// Gaps of a form grid (label column and control column).
    pub const FORM: [f32; 2] = [12.0, 8.0];
    /// Gaps of a dense list grid.
    pub const DENSE: [f32; 2] = [12.0, 4.0];
}

/// Font sizes, in points: seven steps. `SMALL`, `CAPTION`, `BODY` and
/// `HEADING` are the sizes of the theme's text styles.
pub struct Type;

impl Type {
    /// Lane and axis labels.
    pub const MICRO: f32 = 9.5;
    /// Units, footnotes (the `Small` text style).
    pub const SMALL: f32 = 10.5;
    /// Table cells, captions and buttons (the `Button` text style).
    pub const CAPTION: f32 = 11.5;
    /// Running text (the `Body` text style).
    pub const BODY: f32 = 13.5;
    /// A name above its content.
    pub const TITLE: f32 = 16.0;
    /// A page's heading (the `Heading` text style).
    pub const HEADING: f32 = 18.0;
    /// A figure to read at a glance.
    pub const DISPLAY: f32 = 22.0;
}

/// Widths of text fields: a number, a name, a longer text, a path or a token.
pub struct Width;

impl Width {
    /// A number or a short code.
    pub const NUMBER: f32 = 60.0;
    /// A name or a short text.
    pub const FIELD: f32 = 160.0;
    /// A longer text.
    pub const WIDE: f32 = 220.0;
    /// A path, a token, a comment.
    pub const LONG: f32 = 300.0;
}

//! What the Launchpad's lights should show (one frame) and what a press
//! is, model-free: every RGB Launchpad has the same 8x8 pads, 8 top
//! buttons, 8 side buttons and the same 128-colour palette.

/// The lights in one list: the pads `row * 8 + column` (row 0 the
/// bottom), then the top buttons, the side buttons and the logo.
pub const PAD0: usize = 0;
/// 8 top buttons, left to right: up, down, left, right, then four each
/// model names its own way (session, note, custom, capture on the X).
pub const TOP0: usize = 64;
/// 8 side (scene) buttons, top (scene 1) to bottom (scene 8).
pub const SIDE0: usize = 72;
pub const LOGO: usize = 80;
pub const LEDS: usize = 81;

/// How a light shows its colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LedMode {
    #[default]
    Static,
    /// Flips between `alt` and `color`.
    Flash,
    Pulse,
}

/// One light: a palette index (0 off).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Led {
    /// The colour; for `Flash` the flashing one.
    pub color: u8,
    /// `Flash` only: the static colour it flips with.
    pub alt: u8,
    pub mode: LedMode,
}

impl Led {
    pub fn on(color: u8) -> Self {
        Self {
            color,
            ..Self::default()
        }
    }
}

/// Every light of the Launchpad.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub led: [Led; LEDS],
}

impl Default for Frame {
    fn default() -> Self {
        Self {
            led: [Led::default(); LEDS],
        }
    }
}

impl Frame {
    /// The pad at column `x` (0 left) and row `y` (0 bottom).
    pub fn pad(&mut self, x: usize, y: usize) -> &mut Led {
        &mut self.led[PAD0 + y * 8 + x]
    }
}

/// What a press or release is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EvKind {
    #[default]
    None,
    Pad,
    Top,
    Side,
}

/// A pad or button, decoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Ev {
    pub kind: EvKind,
    /// `Pad`: 0..7, row 0 the bottom.
    pub row: u8,
    pub col: u8,
    /// `Top`, `Side`: 0..7 as the lights above.
    pub idx: u8,
    /// 0 released, else the velocity (a button: 127).
    pub value: u8,
}

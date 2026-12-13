//! The single-colour waveform's look (the full mix in its one colour, and
//! each stem's lane in the stem's colour): light along the centre line,
//! fading to a darker shade of the same hue at the peaks; brighter where the
//! track is loud for itself, darker and greyer where quiet; the hue leaning
//! a little with the sound, against what is usual for that track.

use eframe::egui::Color32;

/// What a column is compared with: the track's loudest level and its usual
/// band balance, worked out once with its peaks.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Reference {
    pub peak: f32,
    pub balance: f32,
}

impl Reference {
    /// Of a track's columns, each as its level and its three band means:
    /// the loudest level, and the balance weighted by level (so the quiet
    /// stretches do not set it).
    pub fn of(columns: impl Iterator<Item = (f32, [f32; 3])>) -> Self {
        let (mut peak, mut sum, mut weight) = (0.0f32, 0.0f32, 0.0f32);
        for (level, bands) in columns {
            peak = peak.max(level);
            if let Some(b) = balance(bands) {
                sum += b * level;
                weight += level;
            }
        }
        Self {
            peak,
            balance: if weight > 0.0 { sum / weight } else { 0.0 },
        }
    }

    /// The same with a column as loud as `level` more.
    #[must_use]
    pub fn louder(self, level: f32) -> Self {
        Self {
            peak: self.peak.max(level),
            ..self
        }
    }
}

/// How much higher than low a sound is, from its three band levels: the
/// log of (mids + highs) over lows; `None` in silence (or where the peaks
/// keep no bands: stems still being separated).
pub fn balance([low, mid, high]: [f32; 3]) -> Option<f32> {
    const FLOOR: f32 = 1e-4;
    (low + mid + high > FLOOR).then(|| ((mid + high + FLOOR) / (low + FLOOR)).ln())
}

/// The furthest the hue leans either way, in turns (80 degrees).
pub const LEAN: f32 = 80.0 / 360.0;
/// How far from the usual balance a column leans the whole way.
const LEAN_SPAN: f32 = 0.45;
/// The darkest a quiet column gets (of its value) and the greyest (of its
/// saturation).
const QUIET_VALUE: f32 = 0.15;
const QUIET_SATURATION: f32 = 0.35;
/// The centre line's brightness: at least this much of the colour's own.
const CENTRE_VALUE: f32 = 0.75;
/// How light the centre line gets at the loudest: near white on the hits.
const CENTRE_LIGHT: f32 = 0.8;
/// The peaks' shade, of the column's colour: kept bright so thin lanes
/// still show their colour.
const EDGE_VALUE: f32 = 0.7;
/// Hues from here up to red turn the other way: a higher sound moves them
/// down, toward violet.
const VIOLET: f32 = 0.7;

/// A column's level against the track's loudest, 0..1, eased so quiet parts
/// still show; 1 where the loudest is not known.
pub fn intensity(level: f32, reference: Reference) -> f32 {
    if reference.peak <= 0.0 {
        return 1.0;
    }
    (level / reference.peak).clamp(0.0, 1.0)
}

/// How far, -1 (lower) to 1 (higher), a column's balance is from the
/// track's usual one; 0 where it is not known.
pub fn lean(balance: Option<f32>, reference: Reference) -> f32 {
    balance.map_or(0.0, |b| ((b - reference.balance) / LEAN_SPAN).tanh())
}

/// `colour` in hue, saturation and value (gamma space, 0..1).
fn hsv(colour: Color32) -> (f32, f32, f32) {
    let [r, g, b, _] = colour.to_array();
    let part = |v: u8| f32::from(v) / 255.0;
    eframe::egui::ecolor::hsv_from_rgb([part(r), part(g), part(b)])
}

fn from_hsv((hue, sat, val): (f32, f32, f32), alpha: u8) -> Color32 {
    let [red, green, blue] = eframe::egui::ecolor::rgb_from_hsv((hue.rem_euclid(1.0), sat, val));
    let byte = |part: f32| (part.clamp(0.0, 1.0) * 255.0).round() as u8;
    Color32::from_rgba_premultiplied(byte(red), byte(green), byte(blue), alpha)
}

/// `colour` as loud as `intensity` (0..1): darker and greyer when quiet.
pub fn shade(colour: Color32, intensity: f32) -> Color32 {
    let (hue, sat, val) = hsv(colour);
    let loud = intensity.clamp(0.0, 1.0);
    let sat = sat * (QUIET_SATURATION + (1.0 - QUIET_SATURATION) * loud);
    let val = val * (QUIET_VALUE + (1.0 - QUIET_VALUE) * loud);
    from_hsv((hue, sat, val), colour.a())
}

/// `colour` with its hue turned by `lean` (-1..1) of `LEAN`: a higher sound
/// moves orange toward yellow, green toward cyan, cyan toward blue and
/// magenta toward violet; a lower one the other way (deeper red, green,
/// pink). A grey stays grey.
pub fn tint(colour: Color32, lean: f32) -> Color32 {
    let (hue, sat, val) = hsv(colour);
    let towards_cool = if hue < VIOLET { 1.0 } else { -1.0 };
    let turn = lean.clamp(-1.0, 1.0) * LEAN * towards_cool;
    from_hsv((hue + turn, sat, val), colour.a())
}

/// `colour` `amount` (0..1) of the way to white, as opaque as it was.
pub fn lighten(colour: Color32, amount: f32) -> Color32 {
    let (hue, sat, val) = hsv(colour);
    let k = amount.clamp(0.0, 1.0);
    let top = f32::from(colour.a()) / 255.0;
    from_hsv((hue, sat * (1.0 - k), val + (top - val) * k), colour.a())
}

/// A column's two colours, `(centre, edge)`: at the centre line and at its
/// peaks, for a waveform in `colour`. `level`: the column's height (0..1),
/// `balance`: its band balance.
pub fn colours(
    colour: Color32,
    (level, balance): (f32, Option<f32>),
    reference: Reference,
) -> (Color32, Color32) {
    let loud = intensity(level, reference);
    let leaned = tint(colour, lean(balance, reference));
    let centre = lighten(
        shade(leaned, CENTRE_VALUE + (1.0 - CENTRE_VALUE) * loud),
        CENTRE_LIGHT * loud * loud,
    );
    let (hue, sat, val) = hsv(shade(leaned, loud));
    let edge = from_hsv((hue, sat, val * EDGE_VALUE), colour.a());
    (centre, edge)
}

#[cfg(test)]
mod tests;

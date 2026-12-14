//! Where a grid's tempo jumps, and the mark that shows it on a waveform
//! with the new tempo. A slow drift (the tempo moving a little from pin to
//! pin) is no jump, and a short stretch where two tempos are joined (the
//! bar between them) is passed over: the mark sits where the new tempo
//! starts.

use eframe::egui::{self, Rect, pos2, vec2};
use fades_formats::tempo::TempoMap;

use crate::theme::Theme;
use crate::toolkit::{self, Type};

/// Tempos of two stretches further apart than this share make a jump.
pub const JUMP_SHARE: f64 = 0.01;
/// A stretch of fewer beats than this joins two others; it is no tempo of
/// its own.
pub const MIN_BEATS: i64 = 8;

/// A tempo jump: where the new tempo starts, s, and the tempo, BPM.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Jump {
    pub time_s: f64,
    pub bpm: f64,
}

/// The jumps of `map`, in time order.
pub fn jumps(map: &TempoMap) -> Vec<Jump> {
    let anchors = map.anchors();
    let lasting = (0..anchors.len()).filter(|&i| {
        anchors
            .get(i + 1)
            .is_none_or(|next| next.beat - anchors[i].beat >= MIN_BEATS)
    });
    let mut out = Vec::new();
    let mut before: Option<f64> = None;
    for i in lasting {
        let bpm = 60.0 / map.period_from(i);
        if let Some(b) = before
            && (bpm / b - 1.0).abs() > JUMP_SHARE
        {
            out.push(Jump {
                time_s: anchors[i].time_s,
                bpm,
            });
        }
        before = Some(bpm);
    }
    out
}

/// The text of a jump's mark.
pub fn label(jump: &Jump) -> String {
    format!("{:.1}", jump.bpm)
}

/// Marks the jumps of `map` within `window` (s) on `rect`: a line, and the
/// new tempo on a tag at its top.
pub fn paint(
    painter: &egui::Painter,
    (rect, window): (Rect, (f64, f64)),
    map: &TempoMap,
    t: &Theme,
) {
    for jump in jumps(map)
        .iter()
        .filter(|j| j.time_s >= window.0 && j.time_s <= window.1)
    {
        let x = crate::waveform::x_of(rect, window, jump.time_s);
        crate::waveform::marker(painter, rect, x, t.accent, 2.0);
        let font = toolkit::sans(Type::CAPTION);
        let ink = toolkit::ink_on(t.accent);
        let galley = painter.layout_no_wrap(label(jump), font, ink);
        let pad = vec2(3.0, 1.0);
        let tag = Rect::from_min_size(pos2(x, rect.top()), galley.size() + 2.0 * pad);
        painter.rect_filled(tag, 0.0, t.accent);
        painter.galley(tag.min + pad, galley, ink);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fades_formats::tempo::Anchor;

    fn pin(time_s: f64, beat: i64) -> Anchor {
        Anchor { time_s, beat }
    }

    #[test]
    fn a_jump_is_marked_where_the_new_tempo_starts_past_the_join() {
        // 135 BPM, a join bar, then 80 BPM (the analysis of a track whose
        // tempo jumps).
        let map = TempoMap::new(
            vec![
                pin(-1.754, 0),
                pin(115.579, 264),
                pin(117.919, 268),
                pin(345.919, 572),
            ],
            135.0,
        )
        .unwrap();
        let found = jumps(&map);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!((found[0].time_s - 117.919).abs() < 1e-9);
        assert!((found[0].bpm - 80.0).abs() < 0.01);
        assert_eq!(label(&found[0]), "80.0");
    }

    #[test]
    fn one_tempo_or_a_slow_drift_has_no_jump() {
        assert_eq!(jumps(&TempoMap::constant(124.0, 0.3).unwrap()), Vec::new());
        let drift = TempoMap::new(
            vec![pin(0.0, 0), pin(32.0, 64), pin(63.9, 128), pin(95.7, 192)],
            120.0,
        )
        .unwrap();
        assert_eq!(jumps(&drift), Vec::new());
    }
}

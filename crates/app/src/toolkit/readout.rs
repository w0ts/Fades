//! The deck header: cover, title, artist and release on the left; remaining
//! and elapsed time, tempo and the deck letter on the right.

use eframe::egui::{Align2, Color32, CornerRadius, Rect, Response, Sense, Ui, pos2, vec2};

use super::{digits, palette, sans};

const HEIGHT: f32 = 52.0;
const COVER: f32 = 46.0;
const TIME_COLUMN: f32 = 72.0;
const BPM_COLUMN: f32 = 66.0;
const LETTER_COLUMN: f32 = 34.0;

#[derive(Debug, Clone, PartialEq)]
pub struct DeckInfo {
    pub title: String,
    pub artist: String,
    pub release: String,
    pub elapsed_s: f64,
    pub duration_s: f64,
    pub bpm: Option<f64>,
    /// Playback speed as a ratio: 1.0 is the track's own tempo.
    pub speed: f64,
    pub letter: char,
    pub color: Color32,
}

/// Minutes and seconds, `-` in front for time left: `-05:03`, `12:40`.
pub fn clock(seconds: f64, left: bool) -> String {
    let whole = seconds.max(0.0).floor() as u64;
    let sign = if left { "-" } else { "" };
    format!("{sign}{:02}:{:02}", whole / 60, whole % 60)
}

/// A speed ratio as a signed percentage: `+0.0%`, `-3.5%`.
pub fn tempo_percent(speed: f64) -> String {
    let percent = (speed - 1.0) * 100.0;
    let percent = if percent.abs() < 0.05 { 0.0 } else { percent };
    format!("{percent:+.1}%")
}

pub fn deck_header(ui: &mut Ui, info: &DeckInfo) -> Response {
    let p = palette();
    let (rect, response) =
        ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), Sense::hover());
    let painter = ui.painter_at(rect);
    let cover = Rect::from_min_size(
        rect.left_top() + vec2(0.0, (HEIGHT - COVER) / 2.0),
        vec2(COVER, COVER),
    );
    painter.rect_filled(cover, CornerRadius::same(2), p.well);

    let right = rect.right();
    let letter_x = right - LETTER_COLUMN;
    let bpm_x = letter_x - BPM_COLUMN;
    let time_x = bpm_x - TIME_COLUMN;
    let text_left = cover.right() + 10.0;
    let text_area = Rect::from_min_max(
        pos2(text_left, rect.top()),
        pos2(time_x - 8.0, rect.bottom()),
    );
    let text = painter.with_clip_rect(text_area);
    let lines = [
        (info.title.as_str(), 15.0, p.text, 4.0),
        (info.artist.as_str(), 12.0, p.text_dim, 24.0),
        (info.release.as_str(), 12.0, p.text_dim, 39.0),
    ];
    for (line, size, color, y) in lines {
        text.text(
            pos2(text_left, rect.top() + y),
            Align2::LEFT_CENTER,
            line,
            sans(size),
            color,
        );
    }

    let column = |x: f32, top: String, bottom: String| {
        painter.text(
            pos2(x + 2.0, rect.top() + 14.0),
            Align2::RIGHT_CENTER,
            top,
            digits(15.0),
            p.text,
        );
        painter.text(
            pos2(x + 2.0, rect.top() + 33.0),
            Align2::RIGHT_CENTER,
            bottom,
            digits(11.5),
            p.text_dim,
        );
    };
    let left = info.duration_s - info.elapsed_s;
    column(bpm_x, clock(left, true), clock(info.elapsed_s, false));
    let bpm = info
        .bpm
        .map_or_else(|| "--.--".to_owned(), |b| format!("{:.2}", b * info.speed));
    column(letter_x - 6.0, bpm, tempo_percent(info.speed));
    painter.text(
        pos2(right - LETTER_COLUMN / 2.0, rect.top() + 18.0),
        Align2::CENTER_CENTER,
        info.letter.to_string(),
        sans(30.0),
        info.color,
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks_show_minutes_and_seconds() {
        assert_eq!(clock(303.9, true), "-05:03");
        assert_eq!(clock(760.0, false), "12:40");
        assert_eq!(clock(-2.0, true), "-00:00");
        assert_eq!(clock(4_500.0, false), "75:00");
    }

    #[test]
    fn tempo_is_a_signed_percentage() {
        assert_eq!(tempo_percent(1.0), "+0.0%");
        assert_eq!(tempo_percent(1.08), "+8.0%");
        assert_eq!(tempo_percent(0.965), "-3.5%");
        assert_eq!(tempo_percent(0.9996), "+0.0%");
    }
}

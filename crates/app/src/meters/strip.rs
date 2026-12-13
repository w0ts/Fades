//! The meter strip itself: which meters there are, what they say, and how
//! they sit on a wide and on a narrow screen.

use eframe::egui::{self, Ui};

use super::series::Series;
use crate::device_test::ui::times;
use crate::i18n::tr;
use crate::toolkit::meter::Meter;
use crate::toolkit::{Space, Width};

/// The narrowest a meter is drawn: more across than fit and they wrap.
const CARD_MIN: f32 = Width::FIELD;

/// How many meters go across `width` (at least one, at most `count`).
fn columns(width: f32, count: usize) -> usize {
    let fit = ((width + Space::XL) / (CARD_MIN + Space::XL)).floor();
    (fit as usize).clamp(1, count.max(1))
}

/// A size in MiB as text: `812 MB`, `1.4 GB`.
fn size_text(mib: f32) -> String {
    if mib >= 1024.0 {
        format!("{:.1} GB", mib / 1024.0)
    } else {
        format!("{mib:.0} MB")
    }
}

/// A percentage as text, `37 %`.
fn percent_text(percent: f32) -> String {
    format!("{percent:.0} %")
}

struct Entry {
    label: String,
    text: String,
    fraction: f32,
    history: Vec<f32>,
}

/// A meter of a percentage series (0 to 100); `None` while it has no value.
fn percent_entry(
    label: &str,
    ring: &super::ring::Ring<{ super::series::SAMPLES }>,
) -> Option<Entry> {
    let now = ring.last()?;
    Some(Entry {
        label: tr(label).to_owned(),
        text: percent_text(now),
        fraction: now / 100.0,
        history: ring.iter().map(|v| v / 100.0).collect(),
    })
}

/// The memory meter: against what the app may use, or the largest it has
/// been when that is not known.
fn memory_entry(series: &Series) -> Option<Entry> {
    let now = series.memory.last()?;
    let full = series
        .memory_limit
        .filter(|&l| l > 0.0)
        .or_else(|| series.memory.max())
        .filter(|&m| m > 0.0)?;
    let text = match series.memory_limit {
        Some(limit) => format!("{} / {}", size_text(now), size_text(limit)),
        None => size_text(now),
    };
    Some(Entry {
        label: tr("Memory").to_owned(),
        text,
        fraction: now / full,
        history: series.memory.iter().map(|v| v / full).collect(),
    })
}

/// The graphics processor meter: always there. It is the share of each
/// second inside the model's run, not the graphics processor's true
/// utilisation (Apple has no per-process figure), and it counts only while
/// the model runs there; otherwise it rests at 0 with an empty graph.
fn gpu_entry(series: &Series) -> Entry {
    series
        .stems_gpu
        .then(|| percent_entry("GPU", &series.stems))
        .flatten()
        .unwrap_or_else(|| Entry {
            label: tr("GPU").to_owned(),
            text: percent_text(0.0),
            fraction: 0.0,
            history: vec![0.0; series.stems.iter().count()],
        })
}

/// The stemming meter: how many times faster than real time one deck's
/// stems are made, with the bar showing the share of real time a window
/// uses (over the top zone it cannot keep up).
fn stemming_entry(series: &Series) -> Entry {
    // Always there: without a window finished lately it rests at a dash.
    let text = series.stem_speed.map_or_else(
        || "\u{2014}".to_owned(),
        |speed| format!("{} {}", times(speed), tr("real time")),
    );
    let load = series
        .stem_speed
        .and(series.stem_load.last())
        .unwrap_or(0.0);
    Entry {
        label: tr("Stemming").to_owned(),
        text,
        fraction: load / 100.0,
        history: series.stem_load.iter().map(|v| v / 100.0).collect(),
    }
}

/// The meters that have something to show, in the order they are drawn,
/// in two lines: the machine (memory, processor, graphics processor), then
/// the audio load and the stemming.
fn entries(series: &Series) -> [Vec<Entry>; 2] {
    [
        [
            memory_entry(series),
            percent_entry("CPU", &series.cpu),
            Some(gpu_entry(series)),
        ]
        .into_iter()
        .flatten()
        .collect(),
        [
            percent_entry("Audio load", &series.audio),
            Some(stemming_entry(series)),
        ]
        .into_iter()
        .flatten()
        .collect(),
    ]
}

/// One line of meters, wrapped to the columns that fit.
fn line(ui: &mut Ui, entries: &[Entry]) {
    if entries.is_empty() {
        return;
    }
    // Room on the right: the page's scroll bar and edge sit there.
    let width = (ui.available_width() - Space::XXL).max(0.0);
    let across = columns(width, entries.len());
    let gap = Space::XL;
    let card = (width - gap * (across - 1) as f32) / across as f32;
    for row in entries.chunks(across) {
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = gap;
            for e in row {
                ui.allocate_ui(
                    egui::vec2(card, Meter::<std::vec::IntoIter<f32>>::HEIGHT),
                    |ui| {
                        Meter {
                            label: &e.label,
                            text: &e.text,
                            fraction: e.fraction,
                            history: e.history.iter().copied(),
                        }
                        .show(ui, card);
                    },
                );
            }
        });
        ui.add_space(Space::L);
    }
}

/// The iPad column's small pair: the audio load, resting at a dash until
/// the engine reports one, then the graphics processor.
fn column_entries(series: &Series) -> [Entry; 2] {
    let audio = percent_entry("Audio load", &series.audio).unwrap_or_else(|| Entry {
        label: tr("Audio load").to_owned(),
        text: "\u{2014}".to_owned(),
        fraction: 0.0,
        history: Vec::new(),
    });
    [audio, gpu_entry(series)]
}

/// The audio load and the graphics processor, one over the other, `width`
/// wide.
/// With `compact` (a phone), each meter without its history line.
pub fn column(ui: &mut Ui, series: &Series, width: f32, compact: bool) {
    crate::toolkit::meter::warm(ui);
    for e in column_entries(series) {
        let meter = Meter {
            label: &e.label,
            text: &e.text,
            fraction: e.fraction,
            history: e.history.iter().copied(),
        };
        if compact {
            meter.show_compact(ui, width);
        } else {
            meter.show(ui, width);
        }
    }
}

/// Draws the strip and asks for a frame a second from now, so it moves.
pub fn strip(ui: &mut Ui, series: &Series) {
    ui.ctx()
        .request_repaint_after(std::time::Duration::from_secs(1));
    for entries in entries(series) {
        line(ui, &entries);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_narrow_screen_stacks_and_a_wide_one_goes_across() {
        assert_eq!(columns(150.0, 4), 1);
        assert_eq!(columns(340.0, 4), 2);
        assert_eq!(columns(700.0, 4), 4);
        assert_eq!(columns(2000.0, 3), 3);
        assert_eq!(columns(100.0, 0), 1);
    }

    #[test]
    fn sizes_read_in_mb_and_gb() {
        assert_eq!(size_text(812.4), "812 MB");
        assert_eq!(size_text(1536.0), "1.5 GB");
    }

    #[test]
    fn the_ipad_column_shows_the_audio_load_then_the_gpu() {
        let mut series = Series::default();
        let [audio, gpu] = column_entries(&series);
        assert_eq!(
            (audio.label.as_str(), audio.text.as_str()),
            ("Audio load", "\u{2014}")
        );
        assert_eq!((gpu.label.as_str(), gpu.text.as_str()), ("GPU", "0 %"));
        series.audio.push(42.0);
        assert_eq!(column_entries(&series)[0].text, "42 %");
    }

    fn labels(line: &[Entry]) -> Vec<&str> {
        line.iter().map(|e| e.label.as_str()).collect()
    }

    #[test]
    fn only_meters_with_a_reading_are_listed() {
        let mut series = Series::default();
        let [machine, work] = entries(&series);
        assert_eq!(labels(&machine), ["GPU"], "the GPU meter is always there");
        assert_eq!(
            labels(&work),
            ["Stemming"],
            "the stemming meter is always there"
        );
        series.memory.push(512.0);
        series.memory_limit = Some(2048.0);
        series.cpu.push(40.0);
        series.audio.push(12.0);
        let [machine, work] = entries(&series);
        assert_eq!(labels(&machine), ["Memory", "CPU", "GPU"]);
        assert_eq!(machine[0].text, "512 MB / 2.0 GB");
        assert_eq!(machine[0].fraction, 0.25);
        assert_eq!(machine[1].text, "40 %");
        assert_eq!(labels(&work), ["Audio load", "Stemming"]);
    }

    #[test]
    fn the_gpu_meter_is_always_there_and_rests_at_zero_off_the_gpu() {
        let mut series = Series::default();
        series.stems.push(40.0);
        let [machine, _] = entries(&series);
        assert_eq!(labels(&machine), ["GPU"], "there with nothing else");
        assert_eq!(machine[0].text, "0 %", "the model did not run on it");
        assert_eq!(machine[0].history, vec![0.0], "a flat line, not nothing");
        series.stems_gpu = true;
        let [machine, _] = entries(&series);
        assert_eq!(machine[0].text, "40 %");
        // On the GPU with no reading yet: still there, still at rest.
        let idle = Series {
            stems_gpu: true,
            ..Series::default()
        };
        assert_eq!(entries(&idle)[0][0].text, "0 %");
    }

    #[test]
    fn stemming_shows_the_speed_and_rests_at_a_dash_without_a_reading() {
        let mut series = Series::default();
        let [_, work] = entries(&series);
        assert_eq!(labels(&work), ["Stemming"], "always there");
        assert_eq!((work[0].text.as_str(), work[0].fraction), ("\u{2014}", 0.0));
        series.stem_speed = Some(4.5);
        series.stem_load.push(100.0 / 4.5);
        let [_, work] = entries(&series);
        assert_eq!(labels(&work), ["Stemming"]);
        assert_eq!(work[0].text, "4.5\u{d7} real time");
        assert!((work[0].fraction - 1.0 / 4.5).abs() < 1e-6);
        series.stem_speed = None;
        let [_, work] = entries(&series);
        assert_eq!((work[0].text.as_str(), work[0].fraction), ("\u{2014}", 0.0));
    }

    #[test]
    fn the_strip_draws_without_panicking() {
        let ctx = egui::Context::default();
        let mut series = Series::default();
        for i in 0..30 {
            series.memory.push(400.0 + i as f32);
            series.cpu.push(i as f32);
            series.audio.push(95.0);
            series.stems.push(50.0);
            series.stem_load.push(25.0);
        }
        series.stems_gpu = true;
        series.stem_speed = Some(4.0);
        series.memory_limit = Some(2048.0);
        for width in [200.0, 420.0, 900.0] {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(width, 600.0),
                )),
                ..egui::RawInput::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                strip(ui, &series);
                strip(ui, &Series::default());
            });
            output.textures_delta.clear();
        }
    }
}

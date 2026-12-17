//! The Stats page: every matching dimension ranked by how much it varies
//! across the collection (a toggle each), the correlation map with its
//! threshold and Auto-pick, and the distributions, Key first.

use crate::toolkit::{Space, Type};
use std::time::{Duration, Instant};

use eframe::egui::{self, Color32, RichText, Sense, Ui, pos2, vec2};
use fades_library::matching::stats::{
    self, Pick, Spread, auto_pick, correlations, key_counts, key_spread, numeric_dims, related,
};
use fades_library::matching::{DIMS, Dim, Kind, Pool};

use super::Matching;
use super::cards::hsl;
use super::map_fit::{self, MAP_LEFT, MAP_TOP, MapFit};
use crate::i18n::tr;
use crate::theme::{self, Theme};

/// How long a pick's preview stays on the rows.
const PREVIEW: Duration = Duration::from_millis(2500);
/// The rank list's width; the correlation map takes the rest.
const RANK_WIDTH: f32 = 480.0;
/// The rank list's rows.
const ROW: f32 = 22.0;
/// A distribution card.
const CARD: egui::Vec2 = vec2(250.0, 110.0);

/// The numbers the page shows, made once per collection.
struct Figures {
    made_from: (u64, usize),
    dims: Vec<&'static Dim>,
    spreads: Vec<Option<Spread>>,
    keys: [usize; 24],
    matrix: Vec<Vec<f64>>,
}

impl Figures {
    /// The bar of the rank list for `dim`, 0..100: the spread of a number,
    /// how evenly the keys use the wheel, none for the relational ones.
    fn rank_score(&self, dim: &Dim) -> Option<f64> {
        if dim.kind == Kind::Key {
            return Some(key_spread(&self.keys));
        }
        let at = self.dims.iter().position(|d| d.key == dim.key)?;
        Some(self.spreads[at].as_ref().map_or(0.0, |s| s.score))
    }
}

#[derive(Default)]
pub struct StatsView {
    /// Asked for with the Stats button: the page shows in place of
    /// Next's list, under its bar.
    pub open: bool,
    figures: Option<Figures>,
    preview: Option<(Pick, Instant)>,
    /// The pair whose points are shown.
    scatter: Option<(usize, usize)>,
}

fn figures(pool: &Pool, made_from: (u64, usize)) -> Figures {
    let dims = numeric_dims();
    Figures {
        made_from,
        spreads: dims.iter().map(|d| stats::spread(pool, d)).collect(),
        keys: key_counts(pool),
        matrix: correlations(pool, &dims),
        dims,
    }
}

/// Every dimension, the best spread first; those without one last, in
/// their order.
fn rank_order(f: &Figures) -> Vec<&'static Dim> {
    let mut order: Vec<&'static Dim> = DIMS.iter().collect();
    order.sort_by(|a, b| {
        let (sa, sb) = (f.rank_score(a), f.rank_score(b));
        sa.is_none()
            .cmp(&sb.is_none())
            .then(sb.unwrap_or(0.0).total_cmp(&sa.unwrap_or(0.0)))
    });
    order
}

impl Matching {
    /// The page's content, where the browser left room for it.
    pub(crate) fn stats_page(&mut self, ui: &mut Ui) {
        let Some(data) = &self.data else { return };
        let made_from = (data.rows, data.measures.len());
        if self
            .stats
            .figures
            .as_ref()
            .is_none_or(|f| f.made_from != made_from)
        {
            self.stats.figures = Some(figures(&data.pool, made_from));
        }
        let t = theme::get(ui.ctx());
        egui::ScrollArea::vertical()
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                // The bottom of the page as first shown: the correlation
                // map fits above it.
                let floor = ui.max_rect().top() + viewport.height();
                self.stats_body(ui, &t, floor);
            });
        if self
            .stats
            .preview
            .as_ref()
            .is_some_and(|(_, at)| at.elapsed() > PREVIEW)
        {
            self.stats.preview = None;
        } else if self.stats.preview.is_some() {
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
    }

    fn stats_body(&mut self, ui: &mut Ui, t: &Theme, floor: f32) {
        let Some(f) = self.stats.figures.take() else {
            return;
        };
        ui.horizontal_top(|ui| {
            ui.allocate_ui(vec2(RANK_WIDTH, 0.0), |ui| {
                ui.set_width(RANK_WIDTH);
                ui.vertical(|ui| self.rank_list(ui, &f, t));
            });
            ui.add_space(Space::XXL);
            ui.vertical(|ui| self.correlation_part(ui, &f, t, floor));
        });
        ui.add_space(Space::L);
        crate::toolkit::text::caption(ui, "DISTRIBUTIONS");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(10.0, 10.0);
            key_card(ui, &f.keys, t);
            for (d, s) in f.dims.iter().zip(&f.spreads) {
                if let Some(s) = s {
                    histogram(ui, d, s, t);
                }
            }
        });
        self.stats.figures = Some(f);
    }

    fn rank_list(&mut self, ui: &mut Ui, f: &Figures, t: &Theme) {
        crate::toolkit::text::caption(
            ui,
            "MATCHING METRICS  ·  CLICK TO USE / DROP  ·  BAR = SPREAD",
        );
        ui.label(
            RichText::new(tr(
                "Tick a dimension to match on it; untick to ignore it. The bar shows how much it varies across the collection: low bars barely separate tracks. Core dimensions are always on.",
            ))
            .color(t.text_faint),
        );
        let wash = self.stats.preview.as_ref().map(|(p, _)| p.clone());
        for d in rank_order(f) {
            ui.allocate_ui(vec2(ui.available_width(), ROW), |ui| {
                ui.horizontal(|ui| {
                    let mut shown = self.settings.card(d.key).shown;
                    let mut toggled = ui
                        .add_enabled(!d.locked(), egui::Checkbox::new(&mut shown, ""))
                        .on_hover_text(d.about)
                        .changed();
                    let tint = wash.as_ref().and_then(|p| {
                        if p.keep.contains(&d.key) {
                            Some(Color32::from_rgb(0x00, 0xe6, 0x76))
                        } else if p.drop.contains(&d.key) {
                            Some(t.danger)
                        } else {
                            None
                        }
                    });
                    let ink = if shown { t.text } else { t.text_faint };
                    let name = RichText::new(d.name()).color(tint.unwrap_or(ink));
                    let left = egui::Layout::left_to_right(egui::Align::Center);
                    // The name and the bar tick the box too.
                    let sense = if d.locked() {
                        Sense::hover()
                    } else {
                        Sense::click()
                    };
                    let label = ui.allocate_ui_with_layout(vec2(130.0, 16.0), left, |ui| {
                        ui.set_width(130.0);
                        ui.add(egui::Label::new(name).truncate().sense(sense))
                    });
                    let width = (ui.available_width() - 40.0).max(60.0);
                    let (rect, bar_click) = ui.allocate_exact_size(vec2(width, 10.0), sense);
                    if label.inner.clicked() || bar_click.clicked() {
                        shown = !shown;
                        toggled = true;
                    }
                    if toggled {
                        self.settings.card_mut(d.key).shown = shown;
                    }
                    if let Some(score) = f.rank_score(d) {
                        ui.painter().rect_filled(rect, 0.0, t.control);
                        let w = rect.width() * (score / 100.0) as f32;
                        let bar = egui::Rect::from_min_size(rect.min, vec2(w, rect.height()));
                        let saturation = if shown { 0.55 } else { 0.15 };
                        ui.painter()
                            .rect_filled(bar, 0.0, hsl(d.hue, saturation, 0.5, 1.0));
                        ui.label(
                            RichText::new(format!("{score:.0}"))
                                .small()
                                .color(t.text_dim),
                        );
                    }
                });
            });
        }
    }

    fn correlation_part(&mut self, ui: &mut Ui, f: &Figures, t: &Theme, floor: f32) {
        crate::toolkit::text::caption(ui, "CORRELATION  ·  WARM = MOVE TOGETHER, BLUE = OPPOSITE");
        let keys: Vec<&'static str> = f.dims.iter().map(|d| d.key).collect();
        let spread = |k: &str| {
            keys.iter()
                .position(|x| *x == k)
                .and_then(|i| f.spreads[i].as_ref())
                .map_or(0.0, |s| s.score)
        };
        let locked = |k: &str| f.dims.iter().any(|d| d.key == k && d.locked());
        let mut changed = false;
        let mut plan = auto_pick(&keys, &f.matrix, spread, locked, self.settings.related_at);
        ui.horizontal(|ui| {
            ui.label(RichText::new("|r| ≥").color(t.text_dim));
            changed = ui
                .add(egui::Slider::new(&mut self.settings.related_at, 0.50..=0.99))
                .changed();
            if changed {
                plan = auto_pick(&keys, &f.matrix, spread, locked, self.settings.related_at);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let picked = ui
                    .add_enabled(!plan.drop.is_empty(), egui::Button::new(tr("Auto-pick")))
                    .on_hover_text(tr(
                        "Keep one card of each group that moves together: the one that spreads most, or the always-on one",
                    ))
                    .clicked();
                if picked {
                    for k in &plan.keep {
                        self.settings.card_mut(k).shown = true;
                    }
                    for k in &plan.drop {
                        self.settings.card_mut(k).shown = false;
                    }
                    self.stats.preview = Some((plan.clone(), Instant::now()));
                }
            });
        });
        if changed {
            self.stats.preview = Some((plan, Instant::now()));
        }
        for (i, j, r) in related(&keys, &f.matrix, self.settings.related_at)
            .into_iter()
            .take(12)
        {
            ui.label(format!(
                "{} ↔ {}  {r:+.2}",
                f.dims[i].name(),
                f.dims[j].name()
            ));
        }
        let room = vec2(ui.available_width(), floor - ui.cursor().top());
        let fit = map_fit::fit(room, f.dims.len());
        let threshold = self.settings.related_at;
        let map = |ui: &mut Ui| heatmap(ui, f, fit, threshold, t);
        let size = fit.size(f.dims.len());
        let clicked = if size.x > room.x || size.y > room.y {
            // Even the smallest cells do not fit: the map scrolls.
            egui::ScrollArea::both()
                .id_salt("correlation map")
                .show(ui, map)
                .inner
        } else {
            map(ui)
        };
        if clicked.is_some() {
            self.stats.scatter = clicked;
        }
        ui.label(
            RichText::new(tr(
                "r runs from −1 to +1: how closely two dimensions rise and fall together across the collection. Near 0 they are independent; near ±1 they measure the same thing, so matching on both counts it twice: keep one. Click a cell to plot the pair. Ringed cells pass the threshold.",
            ))
            .color(t.text_faint),
        );
        if let Some((a, b)) = self.stats.scatter {
            scatter(
                ui,
                self.data.as_ref().map(|d| &d.pool),
                f.dims[a],
                f.dims[b],
                t,
            );
        }
    }
}

fn histogram(ui: &mut Ui, dim: &Dim, spread: &Spread, t: &Theme) {
    let (rect, response) = ui.allocate_exact_size(CARD, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.surface);
    painter.rect_stroke(rect, 0.0, (1.0, t.border), egui::StrokeKind::Inside);
    painter.text(
        rect.left_top() + vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        dim.name(),
        egui::FontId::proportional(Type::CAPTION),
        hsl(dim.hue, 0.55, 0.66, 1.0),
    );
    painter.text(
        rect.right_top() + vec2(-8.0, 6.0),
        egui::Align2::RIGHT_TOP,
        format!("{} {:.0}", tr("spread"), spread.score),
        egui::FontId::proportional(Type::SMALL),
        t.text_dim,
    );
    let top = spread.counts.iter().copied().max().unwrap_or(1).max(1) as f32;
    let plot = egui::Rect::from_min_max(rect.min + vec2(8.0, 26.0), rect.max - vec2(8.0, 18.0));
    let width = plot.width() / spread.counts.len() as f32;
    for (bin, count) in spread.counts.iter().enumerate() {
        let height = plot.height() * *count as f32 / top;
        let left = plot.left() + width * bin as f32;
        let bar = egui::Rect::from_min_max(
            pos2(left, plot.bottom() - height),
            pos2(left + width - 1.0, plot.bottom()),
        );
        painter.rect_filled(bar, 0.0, hsl(dim.hue, 0.55, 0.5, 0.9));
    }
    let foot = egui::FontId::proportional(Type::SMALL);
    painter.text(
        pos2(plot.left(), rect.bottom() - 4.0),
        egui::Align2::LEFT_BOTTOM,
        format!("{:.3}", spread.min),
        foot.clone(),
        t.text_faint,
    );
    painter.text(
        pos2(plot.right(), rect.bottom() - 4.0),
        egui::Align2::RIGHT_BOTTOM,
        format!("{:.3}", spread.max),
        foot,
        t.text_faint,
    );
    response.on_hover_text(format!(
        "{}\n{}\n\n{} {}  ·  {} {:.3}  ·  {} {:.3}",
        dim.label,
        dim.about,
        spread.n,
        tr("tracks"),
        tr("mean"),
        spread.mean,
        tr("median"),
        spread.median,
    ));
}

/// Key: tracks per place on the wheel, minor then major; the gaps are the
/// keys a set has nowhere to go in.
fn key_card(ui: &mut Ui, counts: &[usize; 24], t: &Theme) {
    let (rect, response) = ui.allocate_exact_size(CARD, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.surface);
    painter.rect_stroke(rect, 0.0, (1.0, t.border), egui::StrokeKind::Inside);
    painter.text(
        rect.left_top() + vec2(8.0, 6.0),
        egui::Align2::LEFT_TOP,
        tr("Key"),
        egui::FontId::proportional(Type::CAPTION),
        hsl(150, 0.55, 0.66, 1.0),
    );
    painter.text(
        rect.right_top() + vec2(-8.0, 6.0),
        egui::Align2::RIGHT_TOP,
        format!("{} {:.0}", tr("spread"), key_spread(counts)),
        egui::FontId::proportional(Type::SMALL),
        t.text_dim,
    );
    let plot = egui::Rect::from_min_max(rect.min + vec2(8.0, 26.0), rect.max - vec2(8.0, 18.0));
    let top = counts.iter().copied().max().unwrap_or(1).max(1) as f32;
    let width = plot.width() / 24.0;
    for (place, count) in counts.iter().enumerate() {
        let height = (plot.height() * *count as f32 / top).max(1.0);
        let left = plot.left() + width * place as f32;
        let colour = if place < 12 { t.decks[0] } else { t.decks[1] };
        let colour = if *count == 0 { t.control } else { colour };
        painter.rect_filled(
            egui::Rect::from_min_max(
                pos2(left, plot.bottom() - height),
                pos2(left + width - 1.0, plot.bottom()),
            ),
            0.0,
            colour,
        );
        if place % 6 == 0 {
            painter.text(
                pos2(left, rect.bottom() - 4.0),
                egui::Align2::LEFT_BOTTOM,
                format!("{}{}", place % 12 + 1, if place < 12 { "m" } else { "M" }),
                egui::FontId::proportional(Type::SMALL),
                t.text_faint,
            );
        }
    }
    response.on_hover_text(tr(
        "How the collection sits on the wheel of fifths: minor keys, then major. Gaps are keys you have nothing in.",
    ));
}

/// A correlation's colour: warm when the two rise together, blue when one
/// falls as the other rises, dark when they are independent.
fn cell_colour(r: f32) -> Color32 {
    let strength = r.abs().min(1.0);
    let hue = if r >= 0.0 { 18 } else { 210 };
    hsl(hue, 0.7 * strength, 0.16 + 0.34 * strength, 1.0)
}

/// `label` cut to `width` points at `font`, with … when cut.
fn fitted(
    ui: &Ui,
    label: &str,
    font: &egui::FontId,
    width: f32,
    colour: Color32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(label.to_owned(), font.clone(), colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

/// The map's row labels on the left and slanted column labels on top of
/// the cells starting at `origin`.
fn map_labels(ui: &Ui, painter: &egui::Painter, f: &Figures, fit: MapFit, origin: egui::Pos2) {
    let font = egui::FontId::proportional(fit.label);
    let cell = fit.cell;
    for (i, dim) in f.dims.iter().enumerate() {
        let colour = hsl(dim.hue, 0.55, 0.66, 1.0);
        let row = fitted(ui, dim.name(), &font, MAP_LEFT - 8.0, colour);
        let y = origin.y + cell * i as f32 + (cell - row.size().y) / 2.0;
        painter.galley(pos2(origin.x - 6.0 - row.size().x, y), row, colour);
        let column = fitted(ui, dim.name(), &font, MAP_TOP * 1.3, colour);
        let at = pos2(origin.x + cell * i as f32 + cell / 2.0, origin.y - 6.0);
        painter.add(
            egui::epaint::TextShape::new(at, column, colour)
                .with_angle(-std::f32::consts::FRAC_PI_4),
        );
    }
}

/// One cell of the map: its colour, its number when `number`, and a ring
/// when it passes `threshold`.
fn paint_cell(
    painter: &egui::Painter,
    at: egui::Rect,
    r: f64,
    number: bool,
    threshold: f64,
    t: &Theme,
) {
    painter.rect_filled(at, 0.0, cell_colour(r as f32));
    if number {
        let ink = if r.abs() >= 0.45 {
            t.text
        } else {
            t.text_faint
        };
        let text = format!("{r:+.1}").replace("+0.0", "0").replace("-0.0", "0");
        painter.text(
            at.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(Type::SMALL),
            ink,
        );
    }
    if r.abs() >= threshold {
        let ring = if r >= 0.0 {
            Color32::from_rgb(0xff, 0xd2, 0x4a)
        } else {
            Color32::from_rgb(0x6d, 0xb8, 0xff)
        };
        painter.circle_stroke(at.center(), at.width() / 2.0 - 1.0, (2.0, ring));
    }
}

/// The correlation map at `fit`'s size; the pair clicked, if any.
fn heatmap(
    ui: &mut Ui,
    f: &Figures,
    fit: MapFit,
    threshold: f64,
    t: &Theme,
) -> Option<(usize, usize)> {
    let count = f.dims.len();
    if count == 0 {
        return None;
    }
    let cell = fit.cell;
    let (rect, _) = ui.allocate_exact_size(fit.size(count), Sense::hover());
    let painter = ui.painter_at(rect.expand(2.0));
    let origin = rect.min + vec2(MAP_LEFT, MAP_TOP);
    map_labels(ui, &painter, f, fit, origin);
    let mut clicked = None;
    for row in 0..count {
        for col in 0..count {
            let at = egui::Rect::from_min_size(
                origin + vec2(cell * col as f32, cell * row as f32),
                vec2(cell, cell),
            )
            .shrink(1.0);
            if row == col {
                painter.rect_filled(at, 0.0, t.well);
                continue;
            }
            let r = f.matrix[row][col];
            paint_cell(&painter, at, r, fit.numbers, threshold, t);
            let id = ui.scope_id().with(("heat", row, col));
            let response = ui.interact(at, id, Sense::click());
            if response.clicked() {
                clicked = Some((row, col));
            }
            response.on_hover_text(format!(
                "{} ↔ {}: {r:+.2}",
                f.dims[row].name(),
                f.dims[col].name(),
            ));
        }
    }
    clicked
}

fn scatter(ui: &mut Ui, pool: Option<&Pool>, across: &Dim, up: &Dim, t: &Theme) {
    let Some(pool) = pool else { return };
    let (xs, ys) = (stats::values(pool, across), stats::values(pool, up));
    let points: Vec<(f64, f64)> = xs.iter().zip(&ys).filter_map(|(x, y)| x.zip(*y)).collect();
    ui.label(format!(
        "{} → {}  ↑ {}",
        tr("Points:"),
        across.name(),
        up.name()
    ));
    let (rect, _) =
        ui.allocate_exact_size(vec2(ui.available_width().min(420.0), 240.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 0.0, t.well);
    let (x_low, x_high) = range(points.iter().map(|p| p.0));
    let (y_low, y_high) = range(points.iter().map(|p| p.1));
    for (x, y) in points {
        let at = pos2(
            rect.left() + 4.0 + (rect.width() - 8.0) * unit(x, x_low, x_high),
            rect.bottom() - 4.0 - (rect.height() - 8.0) * unit(y, y_low, y_high),
        );
        painter.circle_filled(at, 1.5, hsl(across.hue, 0.55, 0.6, 0.7));
    }
}

/// The lowest and highest of `values`.
fn range(values: impl Iterator<Item = f64>) -> (f64, f64) {
    values.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), v| {
        (low.min(v), high.max(v))
    })
}

/// Where `value` sits between `low` and `high`, 0..1 (the middle when
/// they are the same).
fn unit(value: f64, low: f64, high: f64) -> f32 {
    if high > low {
        ((value - low) / (high - low)) as f32
    } else {
        0.5
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_dimension_is_ranked_key_included_and_the_relational_ones_last() {
        let f = Figures {
            made_from: (0, 0),
            dims: numeric_dims(),
            spreads: numeric_dims().iter().map(|_| None).collect(),
            keys: {
                let mut k = [0; 24];
                k[0] = 3;
                k[13] = 3;
                k
            },
            matrix: Vec::new(),
        };
        let order = rank_order(&f);
        assert_eq!(order.len(), DIMS.len());
        assert_eq!(order[0].key, "key", "the only one with a spread");
        let first_relational = order
            .iter()
            .position(|d| f.rank_score(d).is_none())
            .unwrap();
        assert!(
            order[first_relational..]
                .iter()
                .all(|d| d.kind != Kind::Scalar && d.kind != Kind::Tempo && d.kind != Kind::Key)
        );
    }
}

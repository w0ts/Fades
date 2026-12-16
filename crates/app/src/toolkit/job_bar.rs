//! The background jobs' bars: one per running job ([`crate::background_jobs`]),
//! each a bar filled as far as the job is (a full line, half as bright, when
//! that is not known) with its text over it (name, done/total, the time left
//! or "paced", the track it is on), and a Stop button when it can stop. The
//! status row lists them; the layouts without one show them over the foot
//! of the screen ([`overlay`]).

use std::time::Instant;

use eframe::egui::{self, Align2, FontId, Response, Sense, Ui, vec2};

use super::ink::Ink;
use super::{Button, Space, Type, Width};
use crate::background_jobs::{Job, JobKind};
use crate::i18n::tr;
use crate::theme;

/// A bar's height.
const HEIGHT: f32 = 18.0;
/// How bright the filled part is against the accent.
const FILL: f32 = 0.7;
/// The room a Stop button and the gap after a bar take beside it.
const BESIDE: f32 = 52.0;

/// What was clicked among the bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Clicked {
    /// A bar: show what the background jobs are doing.
    Bar,
    /// The Stop button of a job of this kind.
    Stop(JobKind),
}

/// One job's bar, then its Stop button (in the direction the layout
/// goes). `Some` when one of them was clicked.
pub fn job_bar(ui: &mut Ui, job: &Job) -> Option<Clicked> {
    sized(ui, job, Width::LONG)
}

/// [`job_bar`] with a bar `width` wide.
fn sized(ui: &mut Ui, job: &Job, width: f32) -> Option<Clicked> {
    let mut clicked = None;
    let right_to_left = ui.layout().prefer_right_to_left();
    let mut stop = |ui: &mut Ui| clicked = stop_button(ui, job).or(clicked);
    if right_to_left {
        stop(ui);
    }
    let bar = bar(ui, job, width, Instant::now());
    if !right_to_left {
        stop(ui);
    }
    if bar.clicked() {
        clicked = Some(Clicked::Bar);
    }
    clicked
}

/// The Stop button of a job that can stop.
fn stop_button(ui: &mut Ui, job: &Job) -> Option<Clicked> {
    let stopped = job.stoppable
        && ui
            .add(Button::new(tr("Stop")))
            .on_hover_text(tr("Stop this job"))
            .clicked();
    stopped.then_some(Clicked::Stop(job.kind))
}

/// The jobs one under the other, each bar as wide as its Stop button leaves.
pub fn job_list(ui: &mut Ui, jobs: &[Job]) -> Option<Clicked> {
    let mut clicked = None;
    for job in jobs {
        let row = vec2(ui.available_width(), ui.spacing().interact_size.y);
        let layout = egui::Layout::right_to_left(egui::Align::Center);
        ui.allocate_ui_with_layout(row, layout, |ui| {
            clicked = stop_button(ui, job).or(clicked);
            if bar(ui, job, ui.available_width(), Instant::now()).clicked() {
                clicked = Some(Clicked::Bar);
            }
        });
    }
    clicked
}

/// How far the `jobs` are together: the mean of those that can tell.
fn together(jobs: &[Job]) -> Option<f32> {
    let known: Vec<f32> = jobs.iter().filter_map(Job::fraction).collect();
    (!known.is_empty()).then(|| known.iter().sum::<f32>() / known.len() as f32)
}

/// The jobs as one line of a touch screen's column, `width` wide: how many
/// run and how far they are together. Whether it was tapped; nothing while
/// none runs.
pub fn column(ui: &mut Ui, jobs: &[Job], width: f32) -> bool {
    if jobs.is_empty() {
        return false;
    }
    let count = jobs.len().to_string();
    super::meter::progress(ui, (tr("Tasks"), &count), together(jobs), width).clicked()
}

/// Every job's bar, the first nearest the start of the layout, sharing
/// the room left in the row (each as wide as [`Width::LONG`] at most).
pub fn job_bars(ui: &mut Ui, jobs: &[Job]) -> Option<Clicked> {
    let width = bar_width(ui.available_width(), jobs.len());
    let mut clicked = None;
    for job in jobs {
        clicked = sized(ui, job, width).or(clicked);
        ui.add_space(Space::S);
    }
    clicked
}

/// The jobs over the foot of the screen, one bar per line, for the
/// layouts with no status row. Nothing while none runs.
pub fn overlay(ctx: &egui::Context, jobs: &[Job]) -> Option<Clicked> {
    if jobs.is_empty() {
        return None;
    }
    egui::Area::new(egui::Id::unique("background jobs overlay"))
        .order(egui::Order::Tooltip)
        .anchor(Align2::CENTER_BOTTOM, vec2(0.0, -28.0))
        .show(ctx, |ui| {
            theme::card(&theme::get(ctx))
                .show(ui, |ui| {
                    let mut clicked = None;
                    for job in jobs {
                        clicked = ui.horizontal(|ui| job_bar(ui, job)).inner.or(clicked);
                    }
                    clicked
                })
                .inner
        })
        .inner
}

/// How wide each of `jobs` bars is in a row with `room` left: their
/// share of it, between [`Width::NUMBER`] and [`Width::LONG`].
fn bar_width(room: f32, jobs: usize) -> f32 {
    let each = room / jobs.max(1) as f32 - BESIDE;
    each.clamp(Width::NUMBER, Width::LONG)
}

/// The bar itself: clickable, its whole text on hover.
fn bar(ui: &mut Ui, job: &Job, width: f32, now: Instant) -> Response {
    let t = theme::get(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(vec2(width, HEIGHT), Sense::click());
    let text = job.text(now);
    if ui.is_rect_visible(rect) {
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 2.0, t.well);
        let (share, colour) = match job.fraction() {
            Some(part) => (part, t.accent.gamma_multiply(FILL)),
            None => (1.0, t.accent.gamma_multiply(FILL / 2.0)),
        };
        let mut filled = rect;
        filled.set_width(rect.width() * share.clamp(0.0, 1.0));
        painter.rect_filled(filled, 2.0, colour);
        painter.text(
            rect.left_center() + vec2(Space::M, 0.0),
            Align2::LEFT_CENTER,
            &text,
            FontId::proportional(Type::CAPTION),
            Ink::OnWell.resolve(&t),
        );
    }
    response
        .on_hover_cursor(egui::CursorIcon::PointingHand)
        .on_hover_text(format!(
            "{text}\n{}",
            tr("Click: what the background jobs are doing")
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
        match shape {
            egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect(s, out)),
            egui::epaint::Shape::Text(text) => out.push(text.galley.text().to_owned()),
            _ => {}
        }
    }

    fn texts(ctx: &egui::Context, jobs: &[Job]) -> Vec<String> {
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            ui.horizontal(|ui| job_bars(ui, jobs));
        });
        output.textures_delta.clear();
        let mut out = Vec::new();
        for clipped in &output.shapes {
            collect(&clipped.shape, &mut out);
        }
        out
    }

    #[test]
    fn the_bars_share_the_room_of_the_row() {
        assert_eq!(bar_width(2000.0, 1), Width::LONG, "never wider");
        assert_eq!(bar_width(904.0, 4), 226.0 - BESIDE);
        assert_eq!(bar_width(100.0, 8), Width::NUMBER, "never narrower");
    }

    #[test]
    fn every_job_shows_its_text_and_only_a_stoppable_one_a_stop() {
        let ctx = egui::Context::default();
        let jobs = [
            Job::new(JobKind::Analysis, "Analysing")
                .counted(1, 4)
                .stoppable(),
            Job::new(JobKind::FolderImport, "Importing music folders"),
        ];
        let shown = texts(&ctx, &jobs);
        assert!(
            shown.iter().any(|t| t.starts_with("Analysing 1/4")),
            "{shown:?}"
        );
        assert!(
            shown.iter().any(|t| t == "Importing music folders"),
            "{shown:?}"
        );
        assert_eq!(
            shown.iter().filter(|t| *t == "Stop").count(),
            1,
            "{shown:?}"
        );
    }
}

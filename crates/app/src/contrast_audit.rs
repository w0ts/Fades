//! A detector for text that cannot be read: dark ink on a dark fill, or any
//! ink too close to what is painted under it.
//!
//! It works on what egui paints, not on the code: a screen is run headlessly
//! (any closure that runs one frame and returns the `FullOutput`), every text
//! run is found in the shapes, the colour it is drawn in is read from its
//! galley (a `Color32::PLACEHOLDER` section takes the shape's override or
//! fallback colour) and the fill under it is the stack of rect, circle and
//! path fills painted before it, inside its clip, down to the first opaque
//! one (the panel colour when there is none). The pair is judged by the WCAG
//! contrast ratio of the two relative luminances.
//!
//! [`Audit::screen`] also drives the states: idle, the pointer hovering each
//! interactive widget, and the pointer pressed on it (released away from it,
//! so nothing is clicked). Add-ons (Fades-Plus) reuse it by calling
//! [`Audit::screen`] with their own frame closure and ending with
//! [`Audit::assert_clean`].
//!
//! What it cannot see: text over an image, a waveform or any other mesh or
//! paint callback (counted as `unresolved`, never judged), the pixels
//! custom-painted by shaders, and rounded corners (a rect counts as a
//! rectangle). The metric is WCAG 2.x: ratio >= [`MIN_RATIO`] (3.0, the
//! level for UI text and large text); the body text colours of the theme
//! reach 4.5 and more, only `text_faint` (hints) sits near 3.

use std::collections::BTreeMap;

use eframe::egui::{
    self, Color32, Context, Event, FullOutput, PointerButton, Pos2, RawInput, Rect, Shape, Vec2,
    epaint::ClippedShape,
};

/// The lowest contrast ratio any text may have against its background.
pub(crate) const MIN_RATIO: f32 = 3.0;

/// Seconds of egui time between two audited frames.
const FRAME_GAP_S: f64 = 1.0;

/// Most widgets driven through the hover and the press states per screen.
const MAX_WIDGETS: usize = 30;

/// Texts that are low on purpose. A data list (not an attribute): `screen` is a
/// prefix of the screen name, `text` a prefix of the painted text; `reason`
/// says why it is fine.
/// (screen prefix, text prefix, reason). Empty: nothing is excused.
pub(crate) const ALLOWED: &[(&str, &str, &str)] = &[];

/// One text that reads badly.
#[derive(Debug, Clone)]
pub(crate) struct Finding {
    pub at: Pos2,
    pub screens: Vec<String>,
    pub states: Vec<String>,
    pub text: String,
    pub ink: Color32,
    pub background: Color32,
    pub ratio: f32,
}

#[derive(Default)]
pub(crate) struct Audit {
    findings: BTreeMap<String, Finding>,
    pub texts_checked: usize,
    pub unresolved: usize,
    pub frames: usize,
    pub screens: usize,
    pub states: usize,
}

use crate::toolkit::ink::{over, ratio};

/// A leaf shape in paint order with the clip it is painted in.
struct Leaf<'a> {
    clip: Rect,
    shape: &'a Shape,
}

fn flatten<'a>(clip: Rect, shape: &'a Shape, out: &mut Vec<Leaf<'a>>) {
    match shape {
        Shape::Vec(inner) => inner.iter().for_each(|s| flatten(clip, s, out)),
        other => out.push(Leaf { clip, shape: other }),
    }
}

enum Under {
    Colour(Color32),
    /// An image, a gradient, a callback: not judged.
    Unknown,
}

/// What is painted under `point` before leaf `index`.
fn under(leaves: &[Leaf], index: usize, point: Pos2, panel: Color32) -> Under {
    let mut stack = Vec::new();
    let mut base = panel;
    for leaf in leaves[..index].iter().rev() {
        if !leaf.clip.contains(point) {
            continue;
        }
        let (rect, fill) = match leaf.shape {
            Shape::Rect(r) if r.brush.is_none() => (r.rect, r.fill),
            Shape::Circle(c) => (
                Rect::from_center_size(c.center, Vec2::splat(c.radius * 2.0)),
                c.fill,
            ),
            Shape::Path(p) if p.closed => (p.visual_bounding_rect(), p.fill),
            Shape::Mesh(m) => {
                if m.calc_bounds().contains(point) {
                    return Under::Unknown;
                }
                continue;
            }
            Shape::Callback(c) => {
                if c.rect.contains(point) {
                    return Under::Unknown;
                }
                continue;
            }
            _ => continue,
        };
        if fill.a() == 0 || !rect.contains(point) {
            continue;
        }
        if fill.a() == 255 {
            base = fill;
            break;
        }
        stack.push(fill);
    }
    Under::Colour(
        stack
            .into_iter()
            .rev()
            .fold(base, |below, top| over(top, below)),
    )
}

/// The colours a text shape paints its glyphs in.
fn inks(t: &egui::epaint::TextShape) -> Vec<Color32> {
    if let Some(c) = t.override_text_color {
        return vec![c];
    }
    let mut out: Vec<Color32> = Vec::new();
    for section in &t.galley.job.sections {
        let c = if section.format.color == Color32::PLACEHOLDER {
            t.fallback_color
        } else {
            section.format.color
        };
        if !out.contains(&c) {
            out.push(c);
        }
    }
    out
}

impl Audit {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// Judges every text of one frame's `shapes`.
    fn scan(&mut self, screen: &str, state: &str, shapes: &[ClippedShape], panel: Color32) {
        let mut leaves = Vec::new();
        for clipped in shapes {
            flatten(clipped.clip_rect, &clipped.shape, &mut leaves);
        }
        for (i, leaf) in leaves.iter().enumerate() {
            let Shape::Text(text) = leaf.shape else {
                continue;
            };
            if text.galley.text().trim().is_empty() {
                continue;
            }
            let rect = text.galley.rect.translate(text.pos.to_vec2());
            if !rect.is_positive() || !leaf.clip.intersects(rect) || text.angle != 0.0 {
                continue;
            }
            let mut worst: Option<(f32, Color32, Color32)> = None;
            let mut unknown = false;
            for fraction in [0.15, 0.5, 0.85] {
                let point = Pos2::new(rect.left() + rect.width() * fraction, rect.center().y);
                if !leaf.clip.contains(point) {
                    continue;
                }
                let background = match under(&leaves, i, point, panel) {
                    Under::Colour(c) => c,
                    Under::Unknown => {
                        unknown = true;
                        continue;
                    }
                };
                for ink in inks(text) {
                    let ink = over(ink.gamma_multiply(text.opacity_factor), background);
                    let r = ratio(ink, background);
                    if worst.is_none_or(|(w, _, _)| r < w) {
                        worst = Some((r, ink, background));
                    }
                }
            }
            match worst {
                None => self.unresolved += usize::from(unknown),
                Some((r, ink, background)) => {
                    self.texts_checked += 1;
                    if r < MIN_RATIO {
                        self.record(
                            screen,
                            state,
                            text.galley.text(),
                            (r, ink, background),
                            rect.center(),
                        );
                    }
                }
            }
        }
    }

    fn record(
        &mut self,
        screen: &str,
        state: &str,
        text: &str,
        pair: (f32, Color32, Color32),
        at: Pos2,
    ) {
        let (r, ink, bg) = pair;
        if ALLOWED
            .iter()
            .any(|(s, t, _reason)| screen.starts_with(s) && text.starts_with(t))
        {
            return;
        }
        let text: String = text.chars().take(40).collect();
        // One finding per text (the worst pair): a colour fading is not another.
        let key = text.clone();
        let entry = self.findings.entry(key).or_insert_with(|| Finding {
            at,
            screens: Vec::new(),
            states: Vec::new(),
            text,
            ink,
            background: bg,
            ratio: r,
        });
        if !entry.states.iter().any(|s| s == state) {
            entry.states.push(state.to_owned());
        }
        if !entry.screens.iter().any(|s| s == screen) {
            entry.screens.push(screen.to_owned());
        }
        if r < entry.ratio {
            entry.ink = ink;
            entry.background = bg;
            entry.ratio = r;
        }
    }

    /// Runs `screen` in its states and judges every frame. `run` runs one
    /// frame of the screen with the given input; `ctx` is the context it
    /// paints in (theme already applied) and `size` the window.
    pub(crate) fn screen(
        &mut self,
        name: &str,
        ctx: &Context,
        size: Vec2,
        run: &mut dyn FnMut(RawInput) -> FullOutput,
    ) {
        self.screens += 1;
        let mut frame = |audit: &mut Self, state: &str, events: Vec<Event>, judge: bool| {
            // A second passes between frames: fades and slides that run on
            // egui's clock (a popup or a toast fading in, a hover colour
            // easing) are over by the next frame, so a text is judged in the
            // colour it settles on and not in the first frames of a fade.
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                time: Some(ctx.input(|i| i.time) + FRAME_GAP_S),
                events,
                ..RawInput::default()
            };
            let output = run(input);
            audit.frames += 1;
            if judge {
                let panel = ctx.global_style().visuals.panel_fill;
                audit.scan(name, state, &output.shapes, panel);
            }
        };
        for _ in 0..3 {
            frame(self, "idle", Vec::new(), false);
        }
        frame(self, "idle", Vec::new(), true);
        self.states += 1;
        let widgets = interactive(ctx, size);
        let step = widgets.len().div_ceil(MAX_WIDGETS).max(1);
        let away = Pos2::new(size.x - 1.0, size.y - 1.0);
        for pos in widgets.into_iter().step_by(step) {
            frame(self, "hover", vec![Event::PointerMoved(pos)], false);
            frame(self, "hover", vec![Event::PointerMoved(pos)], true);
            let button = |pos, pressed| Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            frame(self, "pressed", vec![button(pos, true)], false);
            frame(self, "pressed", Vec::new(), true);
            frame(self, "idle", vec![Event::PointerMoved(away)], false);
            frame(
                self,
                "idle",
                vec![button(away, false), Event::PointerGone],
                false,
            );
            self.states += 2;
        }
        frame(self, "idle", Vec::new(), false);
    }

    /// Fails, listing every offending text, unless there is none.
    pub(crate) fn assert_clean(&self) {
        if self.findings.is_empty() {
            return;
        }
        let mut lines: Vec<&Finding> = self.findings.values().collect();
        lines.sort_by(|a, b| a.ratio.total_cmp(&b.ratio));
        let list: Vec<String> = lines
            .iter()
            .map(|f| {
                format!(
                    "  {:?} at ({:.0}, {:.0}) [{}] in {}: ink {:?} on {:?}, ratio {:.2} < {MIN_RATIO}",
                    f.text,
                    f.at.x,
                    f.at.y,
                    f.screens.join(", "),
                    f.states.join("+"),
                    f.ink.to_array(),
                    f.background.to_array(),
                    f.ratio,
                )
            })
            .collect();
        panic!(
            "{} unreadable text(s) ({} texts judged, {} over images skipped, {} screens, {} frames):\n{}",
            list.len(),
            self.texts_checked,
            self.unresolved,
            self.screens,
            self.frames,
            list.join("\n"),
        );
    }

    /// The findings so far, for a caller that wants to print them.
    pub(crate) fn findings(&self) -> impl Iterator<Item = &Finding> {
        self.findings.values()
    }
}

/// The centres of the widgets that took input in the last frame, one per
/// widget, those under another widget left out.
fn interactive(ctx: &Context, size: Vec2) -> Vec<Pos2> {
    let screen = Rect::from_min_size(Pos2::ZERO, size);
    ctx.viewport(|v| {
        let mut out: Vec<Pos2> = Vec::new();
        for (_, widgets) in v.prev_pass.widgets.layers() {
            for w in widgets {
                if !w.sense.interactive() || !w.enabled {
                    continue;
                }
                let rect = w.interact_rect.intersect(screen);
                if !rect.is_positive() {
                    continue;
                }
                let centre = rect.center();
                if !out.iter().any(|p| p.distance(centre) < 3.0) {
                    out.push(centre);
                }
            }
        }
        out
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_ink_on_a_dark_fill_is_found_and_light_ink_is_not() {
        let ctx = Context::default();
        crate::theme::apply(&ctx);
        let mut audit = Audit::new();
        let mut run = |input: RawInput| {
            let mut output = ctx.run_ui(input, |ui| {
                egui::CentralPanel::default().show(ui, |ui| {
                    ui.label(egui::RichText::new("bad").color(Color32::from_gray(0x15)));
                    ui.label(egui::RichText::new("good").color(Color32::from_gray(0xF0)));
                });
            });
            output.textures_delta.clear();
            output
        };
        audit.screen("self", &ctx, egui::vec2(300.0, 200.0), &mut run);
        let texts: Vec<&str> = audit.findings().map(|f| f.text.as_str()).collect();
        assert_eq!(texts, ["bad"]);
    }
}

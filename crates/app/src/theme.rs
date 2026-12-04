#![allow(clippy::unreadable_literal)]

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Id, Margin, Shadow,
    Stroke, TextStyle, ThemePreference, Visuals, style::HandleShape, vec2,
};
use fades_engine::CueKind;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub base: Color32,
    pub surface: Color32,
    pub well: Color32,
    pub control: Color32,
    pub control_hover: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub accent: Color32,
    pub accent_ink: Color32,
    pub invert: Color32,
    pub invert_fg: Color32,
    pub decks: [Color32; 4],
    pub decks_ink: [Color32; 4],
    pub play: Color32,
    pub cue: Color32,
    pub sync: Color32,
    pub master: Color32,
    pub danger: Color32,
    pub meter: [Color32; 3],
    pub wave: [Color32; 3],
    pub playhead: Color32,
    pub beat: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

const fn mix(from: u32, to: u32, percent: i32) -> Color32 {
    const fn channel(from: u32, to: u32, shift: u32, percent: i32) -> u8 {
        let a = ((from >> shift) & 0xFF) as i32;
        let b = ((to >> shift) & 0xFF) as i32;
        (a + (b - a) * percent / 100) as u8
    }
    Color32::from_rgb(
        channel(from, to, 16, percent),
        channel(from, to, 8, percent),
        channel(from, to, 0, percent),
    )
}

const DARK_BG: u32 = 0x1E1E20;
const DARK_INK: u32 = 0xF2F1EE;
/// Deck fills A, B, C, D: shared by every theme and kept apart from the UI's
/// own hues (accent blue, cue orange, play green, master yellow, danger red).
/// Deck A blue, B yellow, C pink, D green.
pub const DECKS: [Color32; 4] = [rgb(0x1E88E5), rgb(0xB28F23), rgb(0xE0218A), rgb(0x43A047)];
/// The deck colours as text on a dark background.
const DECKS_INK_DARK: [Color32; 4] = [rgb(0x5AAEF0), rgb(0xE2C156), rgb(0xFF6FB5), rgb(0x7CCF7F)];

pub const DARK: Theme = Theme {
    dark: true,
    base: rgb(DARK_BG),
    surface: rgb(DARK_BG),
    well: rgb(0x060607),
    control: mix(DARK_BG, DARK_INK, 8),
    control_hover: mix(DARK_BG, DARK_INK, 14),
    // Dark seams: the panels read as raised blocks with gaps between them.
    border: rgb(0x0A0A0B),
    border_strong: mix(DARK_BG, DARK_INK, 40),
    text: rgb(DARK_INK),
    text_dim: mix(DARK_BG, DARK_INK, 60),
    text_faint: mix(DARK_BG, DARK_INK, 38),
    accent: crate::toolkit::BLUE,
    accent_ink: rgb(0x74AAFF),
    invert: rgb(0xFFFFFF),
    invert_fg: rgb(0x0B0B0C),
    decks: DECKS,
    decks_ink: DECKS_INK_DARK,
    play: crate::toolkit::BLUE,
    cue: crate::toolkit::ORANGE,
    sync: crate::toolkit::BLUE,
    master: crate::toolkit::BLUE,
    danger: rgb(0xFF6259),
    meter: [rgb(0x3D8BFF), rgb(0xFF8A1F), rgb(0xFF6259)],
    wave: [rgb(0x3568C9), rgb(0x2FD39C), rgb(DARK_INK)],
    playhead: rgb(0xFFFFFF),
    beat: mix(DARK_BG, DARK_INK, 15),
};

/// The colour of each cue type, wherever a cue point shows: pads, marks on
/// the waveforms and in the browser, the cue list and the controller pads.
/// Always by type: the colour a cue carries in its data is kept, not shown.
/// Seven hues far apart on screen and on the controllers' pad lights
/// (`fades_control::s4mk3::colour::pad`); the grid marker stays neutral.
pub const CUE_TYPE: Color32 = crate::toolkit::BLUE;
pub const LOOP_TYPE: Color32 = crate::toolkit::LOOP;
pub const LOAD_TYPE: Color32 = rgb(0x2FE0D0);
pub const FADE_IN_TYPE: Color32 = crate::toolkit::ORANGE;
pub const FADE_OUT_TYPE: Color32 = rgb(0xC070FF);
pub const GRID_TYPE: Color32 = rgb(0xA3A3A9);
/// A dusty brick red: where the bass comes in. Pads light red.
pub const DROP_TYPE: Color32 = rgb(0xAA4946);
/// A dusty ochre: where the bass goes out. Pads light yellow.
pub const BREAK_TYPE: Color32 = rgb(0xB0A75A);

/// A cue point's colour, by its type.
pub fn cue_type(kind: CueKind) -> Color32 {
    match kind {
        CueKind::Cue | CueKind::Other(_) => CUE_TYPE,
        CueKind::Loop => LOOP_TYPE,
        CueKind::Load => LOAD_TYPE,
        CueKind::FadeIn => FADE_IN_TYPE,
        CueKind::FadeOut => FADE_OUT_TYPE,
        CueKind::Grid => GRID_TYPE,
        CueKind::Drop => DROP_TYPE,
        CueKind::Break => BREAK_TYPE,
    }
}

/// [`cue_type`] as the controllers take it.
pub fn cue_type_rgb(kind: CueKind) -> [u8; 3] {
    let [r, g, b, _] = cue_type(kind).to_array();
    [r, g, b]
}

impl Theme {
    pub fn deck(&self, deck: usize) -> Color32 {
        self.decks[deck % 4]
    }

    pub fn deck_ink(&self, deck: usize) -> Color32 {
        self.decks_ink[deck % 4]
    }

    pub fn on(fill: Color32) -> Color32 {
        if luma(fill) > 150.0 {
            Color32::from_rgb(12, 14, 18)
        } else {
            Color32::WHITE
        }
    }

    pub fn pressed(&self) -> Color32 {
        self.invert.lerp_to_gamma(self.base, 0.2)
    }

    pub fn faded(&self, color: Color32, pressed: bool) -> Color32 {
        color.lerp_to_gamma(self.base, if pressed { 0.2 } else { 0.1 })
    }
}

fn luma(c: Color32) -> f32 {
    let [r, g, b, _] = c.to_array();
    0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)
}

fn theme_id() -> Id {
    Id::unique("fades-theme")
}

pub fn get(ctx: &egui::Context) -> Theme {
    ctx.data(|d| d.get_temp(theme_id())).unwrap_or(DARK)
}

pub const SANS: &str = "inter";
pub const MONO: &str = "geist-mono";

pub fn fonts() -> FontDefinitions {
    let mut defs = FontDefinitions::default();
    for (name, bytes, family) in [
        (
            SANS,
            &include_bytes!("../fonts/Inter-Regular.ttf")[..],
            FontFamily::Proportional,
        ),
        (
            MONO,
            &include_bytes!("../fonts/GeistMono-Medium.ttf")[..],
            FontFamily::Monospace,
        ),
    ] {
        defs.font_data
            .insert(name.to_owned(), Arc::new(FontData::from_static(bytes)));
        defs.families
            .entry(family)
            .or_default()
            .insert(0, name.to_owned());
    }
    defs
}

pub fn set_tooltips(ctx: &egui::Context, on: bool) {
    ctx.all_styles_mut(|style| {
        style.interaction.tooltip_delay = if on { TOOLTIP_DELAY_S } else { f32::INFINITY };
    });
}

const TOOLTIP_DELAY_S: f32 = 0.5;

/// The fill under a selected row.
pub const SELECTED_ROW: Color32 = Color32::from_rgb(0x22, 0x3A, 0x5C);

pub fn apply(ctx: &egui::Context) {
    let theme = DARK;
    ctx.data_mut(|d| d.insert_temp(theme_id(), theme));
    ctx.set_theme(if theme.dark {
        ThemePreference::Dark
    } else {
        ThemePreference::Light
    });
    ctx.all_styles_mut(|style| {
        style.visuals = visuals(&theme);
        // Lists scroll at once, never animated.
        style.scroll_animation = egui::style::ScrollAnimation::none();
        let s = &mut style.spacing;
        s.item_spacing = vec2(6.0, 6.0);
        s.button_padding = vec2(10.0, 4.0);
        s.interact_size.y = 24.0;
        s.window_margin = Margin::same(14);
        s.menu_margin = Margin::same(6);
        s.slider_rail_height = 4.0;
        style.text_styles = [
            (
                TextStyle::Heading,
                FontId::new(18.0, FontFamily::Proportional),
            ),
            (TextStyle::Body, FontId::new(13.5, FontFamily::Proportional)),
            (TextStyle::Button, FontId::new(11.5, FontFamily::Monospace)),
            (TextStyle::Small, FontId::new(10.5, FontFamily::Monospace)),
            (
                TextStyle::Monospace,
                FontId::new(12.5, FontFamily::Monospace),
            ),
        ]
        .into();
    });
}

fn visuals(t: &Theme) -> Visuals {
    let mut v = if t.dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };
    v.panel_fill = t.base;
    v.window_fill = t.surface;
    v.window_stroke = Stroke::new(1.0, t.border_strong);
    v.window_corner_radius = CornerRadius::ZERO;
    v.menu_corner_radius = CornerRadius::ZERO;
    v.window_shadow = Shadow::NONE;
    v.popup_shadow = Shadow::NONE;
    v.extreme_bg_color = t.well;
    v.text_edit_bg_color = Some(t.well);
    v.faint_bg_color = t.control;
    v.code_bg_color = t.well;
    v.hyperlink_color = t.accent_ink;
    v.warn_fg_color = t.cue;
    v.error_fg_color = t.danger;
    // A soft dark blue under selected rows (tree, track list, menus), no
    // outline: the white text reads on it, and it does not compete with
    // the lit blue of modes that are on.
    v.selection.bg_fill = SELECTED_ROW;
    v.selection.stroke = Stroke::new(0.0, t.text);
    v.slider_trailing_fill = true;
    v.handle_shape = HandleShape::Rect { aspect_ratio: 0.5 };

    let w = &mut v.widgets;
    w.noninteractive.bg_fill = t.surface;
    w.noninteractive.weak_bg_fill = t.surface;
    w.noninteractive.bg_stroke = Stroke::new(1.0, t.border);
    w.noninteractive.fg_stroke = Stroke::new(1.0, t.text);
    w.noninteractive.corner_radius = CornerRadius::ZERO;
    for (state, fill, outline, text) in [
        (&mut w.inactive, t.control, t.border, t.text),
        (&mut w.hovered, t.invert, t.invert, t.invert_fg),
        (&mut w.active, t.control_hover, t.border_strong, t.text),
        (&mut w.open, t.control, t.border_strong, t.text),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.bg_stroke = Stroke::new(1.0, outline);
        state.fg_stroke = Stroke::new(1.0, text);
        state.corner_radius = CornerRadius::ZERO;
        state.expansion = 0.0;
    }
    w.hovered.bg_fill = t.control_hover;
    v.interact_cursor = Some(egui::CursorIcon::PointingHand);
    v
}

pub fn accent_hover<R>(ui: &mut egui::Ui, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    let accent = get(ui.ctx()).accent;
    ui.scope(|ui| {
        ui.visuals_mut().widgets.hovered.fg_stroke.color = accent;
        add(ui)
    })
    .inner
}

pub fn collapsing<R>(
    ui: &mut egui::Ui,
    header: egui::CollapsingHeader,
    body: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::CollapsingResponse<R> {
    let t = get(ui.ctx());
    let hovered = ui.visuals().widgets.hovered;
    ui.visuals_mut().widgets.hovered.fg_stroke.color = t.accent;
    let response = header.show(ui, |ui| {
        ui.visuals_mut().widgets.hovered = hovered;
        body(ui)
    });
    ui.visuals_mut().widgets.hovered = hovered;
    response
}

pub const CARD_CHROME: f32 = 22.0;

pub const BORDER: f32 = 1.0;

pub fn card(t: &Theme) -> egui::Frame {
    egui::Frame::new()
        .fill(t.surface)
        .stroke(Stroke::new(BORDER, t.border))
        .inner_margin(Margin::same(10))
}

pub trait WindowExt {
    fn show_closable<R>(
        self,
        ctx: &egui::Context,
        open: &mut bool,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<Option<R>>>;
}

impl WindowExt for egui::Window<'_> {
    fn show_closable<R>(
        self,
        ctx: &egui::Context,
        open: &mut bool,
        add_contents: impl FnOnce(&mut egui::Ui) -> R,
    ) -> Option<egui::InnerResponse<Option<R>>> {
        let shown = self.show(ctx, add_contents)?;
        let window = &shown.response;
        let rect = close_rect(ctx, window.rect);
        let mut ui = egui::Ui::new(
            ctx.clone(),
            window.id.with("close"),
            egui::UiBuilder::new()
                .layer_id(window.layer_id)
                .max_rect(rect),
        );
        if crate::widgets::close_button(&mut ui, rect).clicked() {
            *open = false;
        }
        Some(shown)
    }
}

fn close_rect(ctx: &egui::Context, window: egui::Rect) -> egui::Rect {
    let style = ctx.global_style();
    let line = style.visuals.window_stroke.width;
    let margin = style.spacing.window_margin;
    let side = ctx.fonts_mut(|f| f.row_height(&egui::TextStyle::Heading.resolve(&style)));
    egui::Rect::from_min_size(
        egui::pos2(
            window.right() - line - f32::from(margin.right) - side,
            window.top() + line + f32::from(margin.top),
        ),
        vec2(side, side),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const TYPES: [CueKind; 8] = [
        CueKind::Cue,
        CueKind::Loop,
        CueKind::Load,
        CueKind::FadeIn,
        CueKind::FadeOut,
        CueKind::Grid,
        CueKind::Drop,
        CueKind::Break,
    ];

    #[test]
    fn every_cue_type_has_a_colour_of_its_own_far_from_the_others() {
        let distance = |a: Color32, b: Color32| -> i32 {
            let (a, b) = (a.to_array(), b.to_array());
            (0..3)
                .map(|i| (i32::from(a[i]) - i32::from(b[i])).pow(2))
                .sum()
        };
        // Drops and breaks are muted, so they sit a little closer to the
        // rest in RGB; their hue and dullness still set them apart.
        let muted = |k| matches!(k, CueKind::Drop | CueKind::Break);
        for (i, &a) in TYPES.iter().enumerate() {
            for &b in &TYPES[i + 1..] {
                let d = distance(cue_type(a), cue_type(b));
                let least = if muted(a) || muted(b) { 50 } else { 60 };
                assert!(d > least * least, "{a:?} and {b:?} look alike ({d})");
            }
            assert!(
                distance(cue_type(a), DARK.well) > 120 * 120,
                "{a:?} reads on the waveform"
            );
        }
        for kind in [CueKind::Drop, CueKind::Break] {
            for (deck, &colour) in DECKS.iter().enumerate() {
                let d = distance(cue_type(kind), colour);
                assert!(d > 50 * 50, "{kind:?} looks like deck {deck} ({d})");
            }
        }
        assert_eq!(cue_type(CueKind::Other(9)), cue_type(CueKind::Cue));
        assert_eq!(cue_type_rgb(CueKind::Load), [0x2F, 0xE0, 0xD0]);
        assert_eq!(cue_type_rgb(CueKind::Drop), [0xAA, 0x49, 0x46]);
        assert_eq!(cue_type_rgb(CueKind::Break), [0xB0, 0xA7, 0x5A]);
    }

    #[test]
    fn drops_and_breaks_are_dusty_and_stand_out_less_than_cues_and_loops() {
        // Hue in degrees, saturation and lightness from 0 to 1 (HSL).
        let hsl = |kind| {
            let [r, g, b] = cue_type_rgb(kind).map(|c| f32::from(c) / 255.0);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let (span, lightness) = (max - min, f32::midpoint(max, min));
            let saturation = span / (1.0 - (2.0 * lightness - 1.0).abs());
            let hue = if (max - r).abs() < f32::EPSILON {
                (60.0 * (g - b) / span).rem_euclid(360.0)
            } else if (max - g).abs() < f32::EPSILON {
                60.0 * (b - r) / span + 120.0
            } else {
                60.0 * (r - g) / span + 240.0
            };
            (hue, saturation, lightness)
        };
        let (_, cue_s, cue_l) = hsl(CueKind::Cue);
        let (_, loop_s, loop_l) = hsl(CueKind::Loop);
        for kind in [CueKind::Drop, CueKind::Break] {
            let (_, s, l) = hsl(kind);
            assert!((0.35..=0.45).contains(&s), "{kind:?}: saturation {s}");
            assert!((0.44..=0.56).contains(&l), "{kind:?}: lightness {l}");
            assert!(s < cue_s && s < loop_s, "{kind:?} duller than cue and loop");
            assert!(l < cue_l && l < loop_l, "{kind:?} darker than cue and loop");
        }
        let (drop, _, _) = hsl(CueKind::Drop);
        assert!(drop < 8.0 || drop > 352.0, "drop is a red ({drop})");
        let (brk, _, _) = hsl(CueKind::Break);
        assert!((52.0..=60.0).contains(&brk), "break is a yellow ({brk})");
        let (fade_in, _, _) = hsl(CueKind::FadeIn);
        assert!((brk - fade_in).abs() > 25.0, "break is no orange");
    }

    #[test]
    fn the_controller_pads_light_each_cue_type_in_a_colour_of_its_own() {
        use fades_control::s4mk3::colour;
        let lit: Vec<u8> = TYPES
            .iter()
            .map(|&k| colour::pad(cue_type_rgb(k)))
            .collect();
        assert_eq!(
            lit,
            [
                colour::BLUE,
                colour::LIME,
                colour::CYAN,
                colour::ORANGE,
                colour::PURPLE,
                colour::WHITE,
                colour::RED,
                colour::YELLOW
            ]
        );
    }

    #[test]
    fn a_collapsing_header_body_and_what_follows_keep_the_inverted_hover() {
        let ctx = egui::Context::default();
        let t = DARK;
        apply(&ctx);
        let (mut body, mut after) = (None, None);
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                let header = egui::CollapsingHeader::new("Sets").default_open(true);
                collapsing(ui, header, |ui| {
                    body = Some(ui.visuals().widgets.hovered.fg_stroke.color);
                });
                after = Some(ui.visuals().widgets.hovered.fg_stroke.color);
            });
        });
        output.textures_delta.clear();
        assert_eq!(body, Some(t.invert_fg));
        assert_eq!(after, Some(t.invert_fg));
    }

    fn button_rect(ctx: &egui::Context, pointer: egui::Pos2) -> egui::Rect {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                vec2(400.0, 200.0),
            )),
            events: vec![egui::Event::PointerMoved(pointer)],
            ..Default::default()
        };
        let mut rect = egui::Rect::NOTHING;
        let mut output = ctx.run_ui(input, |ui| {
            egui::CentralPanel::default().show(ui, |ui| {
                rect = ui.button("RELOOP").rect;
            });
        });
        output.textures_delta.clear();
        rect
    }

    #[test]
    fn mix_composites_in_gamma_space() {
        assert_eq!(
            mix(0x000000, 0xFFFFFF, 50),
            Color32::from_rgb(127, 127, 127)
        );
        assert_eq!(mix(0x121316, 0xF2F1EE, 0), rgb(0x121316));
        assert_eq!(mix(0x121316, 0xF2F1EE, 100), rgb(0xF2F1EE));
    }

    #[test]
    fn the_close_button_closes_the_window() {
        let ctx = egui::Context::default();
        apply(&ctx);
        let mut open = true;
        let mut window = egui::Rect::NOTHING;
        let frame = |events: Vec<egui::Event>, open: &mut bool, window: &mut egui::Rect| {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    vec2(800.0, 600.0),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                if let Some(shown) = egui::Window::new("Preferences")
                    .fixed_pos(egui::pos2(100.0, 100.0))
                    .show_closable(ui.ctx(), open, |ui| ui.label("x"))
                {
                    *window = shown.response.rect;
                }
            });
            output.textures_delta.clear();
        };
        frame(vec![], &mut open, &mut window);
        let center = close_rect(&ctx, window).center();
        assert!(window.contains(center));
        let click = |pressed| egui::Event::PointerButton {
            pos: center,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        frame(
            vec![egui::Event::PointerMoved(center)],
            &mut open,
            &mut window,
        );
        frame(vec![click(true)], &mut open, &mut window);
        assert!(open);
        frame(vec![click(false)], &mut open, &mut window);
        assert!(!open);
    }

    #[test]
    fn hover_inverts_the_control() {
        {
            let t = DARK;
            let w = visuals(&t).widgets;
            assert_eq!(w.hovered.weak_bg_fill, t.invert);
            assert_eq!(w.hovered.bg_fill, t.control_hover);
            assert_eq!(w.hovered.fg_stroke.color, t.invert_fg);
            assert_ne!(w.active.weak_bg_fill, w.hovered.weak_bg_fill);
            assert_eq!(w.inactive.bg_fill, t.control);
            assert_eq!(visuals(&t).strong_text_color(), t.text);
            assert_eq!(w.open.weak_bg_fill, t.control);
            for state in [
                &w.noninteractive,
                &w.inactive,
                &w.hovered,
                &w.active,
                &w.open,
            ] {
                assert_eq!(state.corner_radius, CornerRadius::ZERO);
                assert_eq!(state.bg_stroke.width, 1.0);
                assert_eq!(state.expansion, 0.0);
            }
            let v = visuals(&t);
            assert_eq!(v.window_shadow, Shadow::NONE);
            assert_eq!(v.popup_shadow, Shadow::NONE);
            assert_eq!(v.window_corner_radius, CornerRadius::ZERO);
            assert_eq!(v.menu_corner_radius, CornerRadius::ZERO);
            assert_eq!(v.interact_cursor, Some(egui::CursorIcon::PointingHand));
        }
    }

    #[test]
    fn hovering_a_button_does_not_resize_it() {
        {
            let ctx = egui::Context::default();
            apply(&ctx);
            let away = button_rect(&ctx, egui::pos2(390.0, 190.0));
            let _ = button_rect(&ctx, away.center());
            let over = button_rect(&ctx, away.center());
            assert_eq!(away, over);
        }
    }

    #[test]
    fn the_theme_has_readable_text() {
        {
            let t = DARK;
            let contrast = |a: Color32, b: Color32| (luma(a) - luma(b)).abs();
            assert!(contrast(t.text, t.surface) > 120.0);
            assert!(contrast(t.text_dim, t.surface) > 50.0);
            assert!(contrast(t.text_faint, t.surface) > 40.0);
            assert!(contrast(t.invert_fg, t.invert) > 120.0);
            assert!(contrast(t.accent_ink, t.surface) > 60.0);
            for deck in 0..4 {
                assert!(contrast(t.deck_ink(deck), t.surface) > 60.0);
            }
            assert_eq!(t.dark, contrast(t.text, Color32::BLACK) > 120.0);
            assert_eq!(t.base, t.surface, "cards share the background colour");
        }
    }

    #[test]
    fn label_colour_follows_fill() {
        assert_eq!(
            Theme::on(Color32::from_rgb(250, 250, 250)),
            Color32::from_rgb(12, 14, 18)
        );
        assert_eq!(Theme::on(DARK.base), Color32::WHITE);
    }

    #[test]
    fn bundled_fonts_come_first_and_parse() {
        let defs = fonts();
        assert_eq!(defs.families[&FontFamily::Proportional][0], SANS);
        assert_eq!(defs.families[&FontFamily::Monospace][0], MONO);
        for name in [SANS, MONO] {
            let data = &defs.font_data[name];
            assert!(
                ab_glyph::FontRef::try_from_slice(data.bytes()).is_ok(),
                "{name}"
            );
        }
        assert!(defs.families[&FontFamily::Proportional].len() > 1);
    }
}

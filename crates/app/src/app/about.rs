//! The About box: the app's icon, its version, the day it was built and a
//! link to the website. Opened from the app menu on macOS and from
//! Preferences everywhere.

use eframe::egui::{self, Context, Ui, Vec2};

use crate::App;
use crate::i18n::tr;
use crate::toolkit::popup::{self, Popup};
use crate::toolkit::{Space, text};

/// The icon's side in the box.
const ICON_SIDE: f32 = 96.0;

#[derive(Default)]
pub(crate) struct About {
    pub(crate) open: bool,
    /// Made the first time the box shows.
    icon: Option<egui::TextureHandle>,
}

impl About {
    fn icon(&mut self, ctx: &Context) -> Option<&egui::TextureHandle> {
        if self.icon.is_none() {
            let data = crate::icon::app_icon()?;
            let size = [data.width as usize, data.height as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &data.rgba);
            self.icon = Some(ctx.load_texture("about-icon", image, egui::TextureOptions::LINEAR));
        }
        self.icon.as_ref()
    }
}

/// The box's lines under the name: the version, then the build's day.
pub(crate) fn lines(version: &str, built: &str) -> [String; 2] {
    [
        tr("Version {v}").replace("{v}", version),
        tr("Built {date}").replace("{date}", built),
    ]
}

impl App {
    /// Draws the About box while it is open.
    pub(crate) fn about_box(&mut self, ctx: &Context) {
        if !self.about.open {
            return;
        }
        let icon = self.about.icon(ctx).cloned();
        let shown = Popup::new("about", "About Fades")
            .order(egui::Order::Foreground)
            .cancel("Close")
            .show(ctx, |ui| body(ui, icon.as_ref()));
        if shown.answer.is_some() {
            self.about.open = false;
        }
    }
}

fn body(ui: &mut Ui, icon: Option<&egui::TextureHandle>) {
    let [version, built] = lines(crate::support::version(), crate::support::build_date());
    ui.vertical_centered(|ui| {
        if let Some(icon) = icon {
            ui.add(egui::Image::new(icon).fit_to_exact_size(Vec2::splat(ICON_SIDE)));
            ui.add_space(Space::M);
        }
        text::heading(ui, "Fades");
        ui.add_space(Space::S);
        popup::lead(ui, &version);
        popup::hint(ui, &built);
        ui.add_space(Space::L);
        ui.hyperlink_to(tr("Fades Website"), crate::support::WEBSITE);
        ui.add_space(Space::S);
        popup::hint(
            ui,
            &tr("© w0ts · Licence {licence}").replace("{licence}", env!("CARGO_PKG_LICENSE")),
        );
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_box_names_the_version_and_the_build_day() {
        assert_eq!(
            lines("0.1.0", "2026-12-14"),
            ["Version 0.1.0", "Built 2026-12-14"]
        );
    }
}

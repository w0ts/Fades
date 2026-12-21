use eframe::egui::IconData;
use image::RgbaImage;

const LOGO_PNG: &[u8] = include_bytes!("../icon/fades.png");
const APP_PNG: &[u8] = include_bytes!("../icon/fades-app.png");

fn decode(png: &[u8]) -> Option<RgbaImage> {
    Some(image::load_from_memory(png).ok()?.into_rgba8())
}

pub fn app_icon() -> Option<IconData> {
    icon_data(APP_PNG)
}

/// The window's own icon (title bar, taskbar): on Windows the bare logo,
/// filling the square as Windows icons do (the User, 2026-12-21); elsewhere
/// the app tile.
pub fn window_icon() -> Option<IconData> {
    icon_data(if cfg!(windows) { LOGO_PNG } else { APP_PNG })
}

fn icon_data(png: &[u8]) -> Option<IconData> {
    let image = decode(png)?;
    let (width, height) = image.dimensions();
    Some(IconData {
        rgba: image.into_raw(),
        width,
        height,
    })
}

pub fn logo_rgba(px: u32) -> Option<RgbaImage> {
    Some(image::imageops::resize(
        &decode(LOGO_PNG)?,
        px,
        px,
        image::imageops::FilterType::Lanczos3,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_icon_decodes_square_with_transparency() {
        let icon = app_icon().expect("icon decodes");
        assert_eq!((icon.width, icon.height), (512, 512));
        assert_eq!(icon.rgba.len(), 512 * 512 * 4);
        let alphas = icon.rgba.iter().skip(3).step_by(4);
        assert!(alphas.clone().any(|&a| a == 0), "transparent corners");
        assert!(alphas.clone().any(|&a| a == 255), "opaque body");
    }

    #[test]
    fn the_window_icon_decodes_square() {
        let icon = window_icon().expect("window icon decodes");
        assert_eq!(icon.width, icon.height);
        assert_eq!(icon.rgba.len(), (icon.width * icon.height * 4) as usize);
    }
}

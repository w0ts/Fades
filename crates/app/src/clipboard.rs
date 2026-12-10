//! Copy and paste of a short text (a device ID) through the system
//! clipboard. eframe's own clipboard covers the desktop; the iOS build has
//! none, so there these go to the system pasteboard.

use eframe::egui;

/// Puts `text` on the system clipboard.
pub fn copy(ctx: &egui::Context, text: &str) {
    #[cfg(target_os = "ios")]
    {
        let _ = ctx;
        crate::native_dialog::pasteboard::write(text);
    }
    #[cfg(not(target_os = "ios"))]
    ctx.copy_text(text.to_owned());
}

/// Asks for the clipboard's text. On iOS it is there at once (none: no
/// text); on the desktop it arrives as a paste in a coming frame, for
/// [`take_paste`].
pub fn request_paste(ctx: &egui::Context) -> Option<String> {
    // No text field takes the paste: the page that asked for it does.
    ctx.memory_mut(egui::Memory::stop_text_input);
    #[cfg(target_os = "ios")]
    {
        crate::native_dialog::pasteboard::read()
    }
    #[cfg(not(target_os = "ios"))]
    {
        ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
        None
    }
}

/// Takes the text pasted in this frame out of the input, if there is one.
pub fn take_paste(ctx: &egui::Context) -> Option<String> {
    ctx.input_mut(|i| {
        let at = i
            .events
            .iter()
            .position(|e| matches!(e, egui::Event::Paste(_)))?;
        match i.events.remove(at) {
            egui::Event::Paste(text) => Some(text),
            _ => None,
        }
    })
}

//! What a button does in a popup's footer or a page: a plain action, the
//! one primary action, or an action that destroys something. The role only
//! changes an unlit button: a 1 px outline and its text in the role's
//! colour. A lit button keeps its fill.

use eframe::egui::Color32;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Role {
    /// Grey, like every unlit button.
    #[default]
    Plain,
    /// The action Enter presses: a blue outline and blue text.
    Primary,
    /// Deletes, overwrites or discards: a red outline and red text.
    Danger,
}

/// The outline and the text colour of an unlit button with `role`, `None`
/// for the outline when it has none. A disabled button shows no role.
pub fn look(role: Role, enabled: bool, plain_ink: Color32) -> (Option<Color32>, Color32) {
    if !enabled {
        return (None, plain_ink);
    }
    match role {
        Role::Plain => (None, plain_ink),
        Role::Primary => (Some(super::super::BLUE), crate::theme::DARK.accent_ink),
        Role::Danger => (
            Some(super::super::palette().danger),
            super::super::palette().danger,
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn primary_is_blue_and_danger_red_and_plain_stays_grey() {
        let grey = Color32::GRAY;
        assert_eq!(look(Role::Plain, true, grey), (None, grey));
        let (outline, ink) = look(Role::Primary, true, grey);
        assert_eq!(outline, Some(crate::toolkit::BLUE));
        assert_eq!(ink, crate::theme::DARK.accent_ink);
        let danger = crate::toolkit::palette().danger;
        assert_eq!(look(Role::Danger, true, grey), (Some(danger), danger));
    }

    #[test]
    fn a_disabled_button_shows_no_role() {
        let faint = Color32::DARK_GRAY;
        assert_eq!(look(Role::Primary, false, faint), (None, faint));
        assert_eq!(look(Role::Danger, false, faint), (None, faint));
    }
}

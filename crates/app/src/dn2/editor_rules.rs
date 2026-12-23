//! The rules of a Digitone II deck's editor (the box's own editor, drawn
//! in a popup of Fades): when its button shows and can be pressed, what
//! becomes of an editor when the deck or its box changes, and who gets the
//! keyboard while the pointer is over it.

use eframe::egui::{self, Id, LayerId};
#[cfg(any(target_os = "macos", windows))]
use fades_dn2::usb::BoxId;

use super::{Link, Look, Path, path_for};

/// Whether a deck's box has the editor: a Digitone II, whose sound comes
/// through the daemon (macOS and Windows, as that path).
pub fn offered(look: &Look) -> bool {
    cfg!(any(target_os = "macos", windows))
        && look
            .chosen
            .as_ref()
            .is_some_and(|id| path_for(id) == Path::Dn2d)
}

/// Whether the editor can open now: the box has it and its sound comes in
/// (the daemon runs and has the box).
pub fn ready(look: &Look) -> bool {
    offered(look) && look.link == Link::Playing
}

/// What becomes of an editor made for `made_for` once the deck looks so.
#[cfg(any(target_os = "macos", windows))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Next {
    /// It goes on.
    Keep,
    /// The box's sound stopped for a while: the editor's connection is let
    /// go, its popup, page and undo history stay for when it comes back.
    Rest,
    /// The deck is no longer a DN2 deck, or its box changed or went:
    /// everything of the editor goes.
    Drop,
}

/// What becomes of an editor made for the box `made_for` while its deck
/// looks like `look` (`None`: no longer a DN2 deck).
#[cfg(any(target_os = "macos", windows))]
pub fn next(made_for: &BoxId, look: Option<&Look>) -> Next {
    let Some(look) = look else {
        return Next::Drop;
    };
    let same = look.chosen.as_ref().is_some_and(|c| c.matches(made_for));
    let plugged = look.boxes.iter().any(|b| b.matches(made_for));
    if !same || !plugged || !offered(look) {
        Next::Drop
    } else if ready(look) {
        Next::Keep
    } else {
        Next::Rest
    }
}

/// Whether the keyboard belongs to the editor: the pointer is over its
/// popup or one of its windows (`hovered`, the layer under the pointer).
pub fn keys_go_to(hovered: Option<LayerId>, editor: &[LayerId]) -> bool {
    hovered.is_some_and(|layer| editor.contains(&layer))
}

fn layers_id() -> Id {
    Id::unique("dn2-editor-layers")
}

/// The editor's popup and windows as drawn this frame (empty while it is
/// closed): the next frame's keys go by them.
#[cfg(any(target_os = "macos", windows))]
pub fn set_layers(ctx: &egui::Context, layers: Vec<LayerId>) {
    ctx.data_mut(|d| d.insert_temp(layers_id(), layers));
}

/// Whether the editor has the keyboard: Fades' own keys (the mappings,
/// the library's list, undo) leave them to it.
pub fn has_keys(ctx: &egui::Context) -> bool {
    let layers: Vec<LayerId> = ctx.data(|d| d.get_temp(layers_id())).unwrap_or_default();
    if layers.is_empty() {
        return false;
    }
    let hovered = ctx.pointer_hover_pos().and_then(|pos| ctx.layer_id_at(pos));
    keys_go_to(hovered, &layers)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(any(target_os = "macos", windows))]
    fn dn2() -> BoxId {
        BoxId {
            serial: "A1".into(),
            ..BoxId::digitone_ii()
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn syntakt() -> BoxId {
        let model = fades_dn2::usb::devices::DEVICES
            .iter()
            .find(|d| d.name == "Syntakt")
            .expect("a Syntakt in the table");
        BoxId {
            usb_pid: model.pid,
            serial: String::new(),
            name: model.name.to_string(),
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    fn look(chosen: BoxId, link: Link) -> Look {
        Look {
            boxes: vec![chosen.clone()],
            chosen: Some(chosen),
            link,
            ..Look::default()
        }
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn only_a_digitone_ii_has_the_editor_and_it_opens_once_its_sound_comes_in() {
        let starting = look(dn2(), Link::Starting("Opening".into()));
        assert!(offered(&starting));
        assert!(!ready(&starting), "not before the sound comes in");
        assert!(ready(&look(dn2(), Link::Playing)));
        assert!(!ready(&look(
            dn2(),
            Link::Trouble("Wishes holds the DN2".into())
        )));
        let other = look(syntakt(), Link::Playing);
        assert!(!offered(&other), "another box plays through Fades' own USB");
        assert!(!ready(&other));
        assert!(!offered(&Look::default()), "no box chosen");
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn the_editor_goes_with_its_deck_and_its_box_and_rests_while_the_sound_is_away() {
        let id = dn2();
        assert_eq!(
            next(&id, Some(&look(id.clone(), Link::Playing))),
            Next::Keep
        );
        assert_eq!(
            next(&id, Some(&look(id.clone(), Link::Starting(String::new())))),
            Next::Rest
        );
        assert_eq!(next(&id, None), Next::Drop, "no longer a DN2 deck");
        let other_dn2 = BoxId {
            serial: "B2".into(),
            ..BoxId::digitone_ii()
        };
        assert_eq!(
            next(&id, Some(&look(other_dn2, Link::Playing))),
            Next::Drop,
            "another box"
        );
        assert_eq!(next(&id, Some(&look(syntakt(), Link::Playing))), Next::Drop);
        let unplugged = Look {
            boxes: Vec::new(),
            ..look(id.clone(), Link::Trouble(String::new()))
        };
        assert_eq!(next(&id, Some(&unplugged)), Next::Drop, "the box went");
    }

    #[test]
    fn the_keys_go_to_the_editor_only_with_the_pointer_over_it() {
        let popup = LayerId::new(egui::Order::Middle, Id::unique("popup"));
        let window = LayerId::new(egui::Order::Middle, Id::unique("presets"));
        let library = LayerId::background();
        let editor = [popup, window];
        assert!(keys_go_to(Some(popup), &editor));
        assert!(keys_go_to(Some(window), &editor));
        assert!(!keys_go_to(Some(library), &editor));
        assert!(!keys_go_to(None, &editor));
        assert!(!keys_go_to(Some(popup), &[]), "closed");
    }
}

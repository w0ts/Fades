//! The roles both sides picked, on the page: a difference shows on the
//! device card with the one button that makes it agree; a device added is
//! listed once its role is picked; a device that lists this one as someone else's can
//! only be accepted so.

use super::*;
use crate::sync_host::guests::Role;

/// Device `bytes` greets this one, saying how it lists it.
fn greets(p: &mut Page, bytes: u8, role: Role) {
    p.handle.borrow_mut().hear(&fades_bep::NodeEvent::Greeted {
        peer: fades_bep::DeviceId::from_bytes([bytes; 32]),
        role: role.word().into(),
    });
    // What the app does each frame: what it heard is kept in the settings.
    let said = p.handle.borrow().learned_roles(&p.s.fades_sync);
    if let Some(said) = said {
        p.s.fades_sync = said;
    }
    p.frames(2);
}

#[test]
fn roles_that_differ_show_on_the_card_and_the_button_makes_them_agree() {
    for size in [PHONE, FULL] {
        let mut p = Page::new(size, "roles-differ");
        let id = p.add_device(9);
        p.s.fades_sync = p.s.fades_sync.with_name(&id, "Salim");
        p.connect(9);
        assert!(
            !p.shows("Roles differ"),
            "nothing said yet: {:?}",
            p.texts()
        );
        greets(&mut p, 9, Role::Me);
        assert!(!p.shows("Roles differ"), "they agree: {:?}", p.texts());
        assert!(p.node("Make someone else's").is_none());
        greets(&mut p, 9, Role::Someone);
        assert!(p.shows("Roles differ"), "{size:?}: {:?}", p.texts());
        assert!(p.shows("Salim lists this device as someone else's"));
        assert!(!p.shows("Someone else ·"), "not called someone else's yet");
        p.click("Make someone else's");
        assert_eq!(p.s.fades_sync.devices.len(), 1, "the sharing terms first");
        p.click("Cancel");
        assert_eq!(p.s.fades_sync.devices.len(), 1, "as it was");
        p.click("Make someone else's");
        p.click("I agree");
        assert!(p.s.fades_sync.devices.is_empty(), "{:?}", p.texts());
        assert_eq!(p.s.fades_sync.guests.len(), 1);
        assert_eq!(p.s.fades_sync.guests[0].name, "Salim");
        assert!(p.s.fades_sync.sharing().is_empty(), "nothing shared");
        p.frames(2);
        assert!(!p.shows("Roles differ"), "{:?}", p.texts());
        assert!(p.shows("Someone else ·"), "{:?}", p.texts());
        assert!(
            p.handle
                .borrow()
                .log()
                .text()
                .contains("Made someone else's")
        );
    }
}

#[test]
fn a_guest_that_lists_this_device_as_its_own_shows_it_without_a_button() {
    let mut p = Page::new(PHONE, "roles-guest");
    let sam = fades_bep::DeviceId::from_bytes([9; 32]);
    let own = p.own();
    p.s.fades_sync =
        p.s.fades_sync
            .with_guest_accepted(sam, "Sam", own)
            .expect("guest");
    greets(&mut p, 9, Role::Me);
    assert!(
        p.shows("Sam lists this device as its own"),
        "{:?}",
        p.texts()
    );
    assert!(
        p.node("Make someone else's").is_none(),
        "already someone else's"
    );
}

#[test]
fn a_device_that_cannot_be_added_is_said_before_its_role_is_asked() {
    let mut p = Page::new(PHONE, "roles-add");
    p.click("Add a device by its device ID.");
    let id = fades_bep::DeviceId::from_bytes([9; 32]).to_string();
    for wrong in ["not an ID".to_owned(), p.own().to_string()] {
        p.handle.borrow_mut().typed_id.clone_from(&wrong);
        p.frames(2);
        p.key(egui::Key::Enter);
        assert!(p.handle.borrow().notice.is_some(), "{wrong}: said why");
        assert!(p.node("Someone else's").is_none(), "{:?}", p.texts());
    }
    p.handle.borrow_mut().typed_id.clone_from(&id);
    p.frames(2);
    p.key(egui::Key::Enter);
    assert!(p.handle.borrow().scope.adding, "still open");
    assert!(p.s.fades_sync.devices.is_empty() && p.s.fades_sync.guests.is_empty());
    p.click("Someone else's");
    p.click("I agree");
    assert!(!p.handle.borrow().scope.adding, "added");
    assert_eq!(p.s.fades_sync.guests.len(), 1);
}

#[test]
fn a_request_from_a_device_that_says_someone_else_offers_only_that() {
    let mut p = Page::new(PHONE, "roles-request");
    let other = fades_bep::DeviceId::from_bytes([9; 32]);
    let settings = p.s.fades_sync.clone();
    for event in [
        fades_bep::NodeEvent::Greeted {
            peer: other,
            role: Role::Someone.word().into(),
        },
        fades_bep::NodeEvent::PendingDevice {
            device: other,
            name: "Salim".into(),
            address: "127.0.0.2:50000".into(),
        },
    ] {
        p.handle.borrow_mut().hear_request(&event, &settings);
    }
    p.frames(2);
    assert!(p.shows("wants to connect"), "{:?}", p.texts());
    assert!(p.shows("It lists this device as someone else's."));
    assert!(
        p.node("Accept as my own device").is_none(),
        "{:?}",
        p.texts()
    );
    p.click("Accept as someone else's");
    p.click("I agree");
    assert!(p.s.fades_sync.devices.is_empty(), "not one of my own");
    assert_eq!(p.s.fades_sync.guests.len(), 1);
}

/// One of own devices is never asked for the sharing terms.
#[test]
fn an_own_device_is_added_without_the_sharing_terms() {
    let mut p = Page::new(PHONE, "roles-own");
    p.click("Add a device by its device ID.");
    let id = fades_bep::DeviceId::from_bytes([9; 32]).to_string();
    p.handle.borrow_mut().typed_id.clone_from(&id);
    p.frames(2);
    p.key(egui::Key::Enter);
    p.click("My own device");
    assert!(p.handle.borrow().scope.agreeing.is_none());
    assert!(p.node("I agree").is_none(), "{:?}", p.texts());
    assert_eq!(p.s.fades_sync.devices.len(), 1, "added at once");
}

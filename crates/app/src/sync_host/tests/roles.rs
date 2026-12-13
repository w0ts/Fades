//! Both sides of a pairing tell each other the role they picked, over
//! loopback: one side lists the other as its own device while the other
//! lists it as someone else's. The own side then shares nothing of the
//! library, the settings or the music with it, and what the other side
//! shares arrives as an offer to accept, never merged by itself.

use super::share::{answer, entries, playlist, question_of};
use super::*;
use crate::sync_host::guests::Role;

/// The folders `side` shares with device `peer` now.
fn shared_with(side: &Side, peer: DeviceId) -> Vec<String> {
    side.host.running.as_ref().map_or_default(|r| {
        r.folders
            .iter()
            .filter(|f| f.devices.contains(&peer))
            .map(|f| f.id.clone())
            .collect()
    })
}

#[test]
fn an_own_device_whose_side_says_someone_else_gets_only_offers() {
    let (mut salim, mut mac) = (side("Salim"), side("Mac"));
    let (s_id, m_id) = (salim.id(), mac.id());
    let one = salim.add_file_track("home", "v1", "Vari one");
    let key = playlist(&salim, "vari bpm", &[one]);
    salim.add_file_track("home", "v2", "Private");
    mac.add_track("m1", "Mac only");
    // Salim lists the Mac as someone else's and shares a playlist with it.
    salim.settings = salim
        .settings
        .with_guest_accepted(m_id, "Mac", s_id)
        .expect("guest")
        .with_share(&m_id.to_string(), &key);
    salim.tick();
    let port = salim.host.listen_port().expect("salim listens");
    // The Mac lists Salim's laptop as one of its own, everything chosen.
    mac.settings = mac
        .settings
        .with_device(&s_id.to_string(), m_id)
        .and_then(|s| s.with_address(&s_id.to_string(), &format!("127.0.0.1:{port}")))
        .expect("salim on the mac")
        .with_music(Music::All)
        .with_name(&s_id.to_string(), "Salim");
    mac.settings.settings = fades_syncdata::Switches {
        mappings: true,
        kits: true,
        prefs: true,
    };

    run_until(&mut salim, &mut mac, |_, m| question_of(m).is_some());
    assert_eq!(question_of(&mac).as_deref(), Some("Salim shares vari bpm"));
    let salim_here = s_id.to_string();
    assert_eq!(mac.settings.devices[0].peer_role, Some(Role::Someone));
    assert_eq!(mac.settings.roles_differ(&salim_here), Some(Role::Me));
    let view = mac.host.view(&mac.settings);
    assert_eq!(view.devices[0].roles_differ, Some(Role::Me), "shown");
    // Nothing of the Mac's own goes to Salim: no library, settings, list of
    // playlists or music; only the folders of what is shared.
    let folders = shared_with(&mac, s_id);
    for own in [
        fades_syncdata::FOLDER_LIBRARY,
        fades_syncdata::FOLDER_SETTINGS,
        fades_syncdata::FOLDER_CATALOG,
        &audio::send_folder(m_id),
    ] {
        assert!(!folders.iter().any(|f| f == own), "{own} in {folders:?}");
    }
    assert!(!folders.is_empty(), "the offer's folders: {folders:?}");
    // Nothing came in before the answer, and nothing went the other way.
    assert!(mac.list_names().is_empty(), "{:?}", mac.list_names());
    assert_eq!(mac.titles(), ["Mac only"]);
    // Salim hears the Mac's new greeting: someone else's on both sides.
    run_until(&mut salim, &mut mac, |s, _| {
        s.settings.guests[0].peer_role == Some(Role::Someone)
    });
    assert_eq!(salim.settings.roles_differ(&m_id.to_string()), None);
    assert!(!salim.titles().contains(&"Mac only".to_owned()));

    // Accepting makes Salim someone else's here, and the playlist comes.
    answer(&mut mac, true);
    assert!(mac.settings.devices.is_empty(), "someone else's now");
    assert_eq!(mac.settings.roles_differ(&salim_here), None);
    run_until(&mut salim, &mut mac, |_, m| {
        entries(m, "vari bpm") == ["Vari one"]
    });
    assert_eq!(entries(&mac, "vari bpm"), ["Vari one"]);
    assert!(
        !mac.titles().contains(&"Private".to_owned()),
        "only the share"
    );
}

use super::*;

#[test]
fn who_leads() {
    let mut t = Transport::new();
    assert!(!t.dn2_leads(true), "TRANSPORT has not answered");
    assert_eq!(t.press(true, 0), None);
    assert_eq!(t.on_dn2(TR_STOPPED, true, 0), None);
    assert!(t.dn2_leads(true) && !t.dn2_leads(false));
    t.set_peers(true);
    assert!(!t.dn2_leads(true), "peers: the network leads");
    t.set_peers(false);
    t.set_command(false);
    assert!(!t.dn2_leads(true), "refused");
    t.set_command(true);
    assert!(!t.dn2_leads(true), "a refusal forgets the answer");
    t.on_dn2(TR_STOPPED, true, 0);
    assert!(t.dn2_leads(true));
    t.lost();
    assert!(
        !t.dn2_leads(true),
        "live control lost: it must answer again"
    );
}

#[test]
fn a_press_while_the_digitone_leads() {
    let mut t = Transport::new();
    t.on_dn2(TR_STOPPED, true, 0);
    assert_eq!(t.press(true, 100), Some(TR_PLAY));
    assert!(t.lit(true), "lit at once");
    assert_eq!(t.on_dn2(TR_STOPPED, false, 300), None);
    assert!(t.lit(true), "an older status within the hold: not taken");
    t.on_dn2(TR_PLAYING, false, 700);
    assert_eq!(t.press(true, 800), Some(TR_STOP));
    assert!(!t.lit(true));
    t.on_dn2(TR_PAUSED, true, 900); // TRANSPORT's own answer is always taken
    assert!(!t.lit(true));
    assert_eq!(t.press(true, 1000), Some(TR_PLAY), "paused: PLAY continues");
    t.on_dn2(TR_PLAYING, false, 2000);
    t.set_host(false, 2000);
    assert!(t.lit(true), "the light is the Digitone's, not the host's");
    assert_eq!(t.on_dn2(TR_STOPPED, false, 3000), None, "its STOP key");
    assert!(!t.lit(true));
    assert_eq!(t.on_dn2(7, false, 3100), None, "not a state");
    assert!(!t.lit(true));
}

#[test]
fn with_peers_the_digitones_keys_move_the_host() {
    let mut t = Transport::new();
    t.set_peers(true);
    t.on_dn2(TR_STOPPED, true, 0);
    assert_eq!(t.press(true, 10), None, "the button: the host's transport");
    assert_eq!(
        t.on_dn2(TR_PLAYING, false, 5000),
        Some(true),
        "its PLAY key"
    );
    t.set_host(true, 5050);
    assert_eq!(t.on_dn2(TR_PLAYING, false, 5100), None);
    t.set_host(false, 9000); // a peer stops the host; its Stop reaches the Digitone
    assert_eq!(t.on_dn2(TR_STOPPED, false, 9200), None, "it agrees");
    t.set_host(true, 12000); // the host starts, the Digitone follows
    assert_eq!(t.on_dn2(TR_PLAYING, false, 12300), None);
    assert_eq!(
        t.on_dn2(TR_STOPPED, false, 12500),
        None,
        "a bounce in the guard"
    );
    assert_eq!(t.on_dn2(TR_PLAYING, false, 12600), None);
    assert_eq!(
        t.on_dn2(TR_STOPPED, false, 20000),
        Some(false),
        "its STOP key"
    );
    assert_eq!(
        t.on_dn2(TR_PLAYING, false, 20100),
        None,
        "right after: the guard"
    );
    t.set_host(false, 20200);
    assert_eq!(
        t.on_dn2(TR_PAUSED, false, 30000),
        None,
        "paused while stopped"
    );
    assert!(!t.lit(true), "the light: the host's");
}

#[test]
fn the_light_is_the_hosts_until_the_digitone_leads() {
    let mut t = Transport::new();
    t.set_host(true, 0);
    assert!(t.lit(true), "TRANSPORT not answered yet");
    t.on_dn2(TR_STOPPED, true, 0);
    assert!(!t.lit(true), "the Digitone's now");
    assert!(t.lit(false), "live control down: the host's");
}

#[test]
fn a_stop_follows_the_hosts_midi_stop() {
    let mut t = Transport::new();
    assert!(!t.stop_follows(true));
    t.set_peers(true);
    assert!(!t.stop_follows(true), "TRANSPORT not answered");
    assert_eq!(t.on_dn2(TR_PLAYING, true, 0), None);
    assert!(t.stop_follows(true));
    assert!(!t.stop_follows(false), "live control down");
    t.set_peers(false);
    assert!(
        !t.stop_follows(true),
        "no peers: the host's clock never reached it"
    );
    t.set_peers(true);
    t.cmd.ok = false;
    assert!(!t.stop_follows(true), "refused");
    t.cmd.ok = true;
    t.lost();
    assert!(
        !t.stop_follows(true),
        "another connection: it must answer again"
    );
}

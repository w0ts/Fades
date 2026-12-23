use super::*;

fn changed() -> Prefs {
    Prefs {
        layout: Layout::Chords,
        horizontal: false,
        absolute: true,
        octave: 5,
        track_pads: TrackPads::Trigger,
        step_kind: Kind::Drum,
        mix_view: View::Solo,
        follow: true,
        fixed_vel: true,
    }
}

/// `body` with its checksum after it.
fn sealed(body: &[u8]) -> Vec<u8> {
    let mut b = body.to_vec();
    b.push(checksum(body));
    b
}

#[test]
fn the_defaults() {
    let d = Prefs::default();
    assert_eq!(d.layout, Layout::Diatonic);
    assert!(d.horizontal && !d.absolute && !d.follow && !d.fixed_vel);
    assert_eq!((d.octave, d.track_pads), (3, TrackPads::Off));
    assert_eq!((d.step_kind, d.mix_view), (Kind::Melodic, View::Overview));
}

#[test]
fn bytes_round_trip() {
    let p = changed();
    let b = p.to_bytes();
    assert_eq!((b.len(), b[0]), (SIZE, VERSION));
    assert_eq!(Prefs::from_bytes(&b), p);
    let select = Prefs {
        track_pads: TrackPads::Select,
        ..p
    };
    assert_eq!(Prefs::from_bytes(&select.to_bytes()), select);
}

#[test]
fn split_is_stored_after_the_older_track_pad_modes() {
    let p = changed();
    let split = Prefs {
        track_pads: TrackPads::Split,
        ..p
    };
    let b = split.to_bytes();
    assert_eq!(b[5], 3);
    assert_eq!(Prefs::from_bytes(&b), split);
    for (code, mode) in [
        (0, TrackPads::Off),
        (1, TrackPads::Trigger),
        (2, TrackPads::Select),
    ] {
        let mut body = p.to_bytes()[..SIZE - 1].to_vec();
        body[5] = code;
        assert_eq!(
            Prefs::from_bytes(&sealed(&body)).track_pads,
            mode,
            "a stored {code} keeps its meaning"
        );
    }
}

#[test]
fn a_version_1_blob_is_read_with_fixed_velocity_off() {
    let v1 = sealed(&[1, 2, 0, 1, 5, 1, 1, 6, 1]);
    let q = Prefs::from_bytes(&v1);
    assert_eq!(q.layout, Layout::Chords);
    assert!(q.absolute && q.follow && !q.fixed_vel);
    assert_eq!(
        (q.octave, q.step_kind, q.mix_view),
        (5, Kind::Drum, View::Solo)
    );
    let mut longer = v1.clone();
    longer.push(0);
    assert_eq!(Prefs::from_bytes(&longer), Prefs::default());
}

#[test]
fn a_blob_that_is_not_ours_is_all_defaults() {
    let b = changed().to_bytes();
    let d = Prefs::default();
    assert_eq!(Prefs::from_bytes(&b[..SIZE - 1]), d);
    let mut long = b.clone();
    long.push(0);
    assert_eq!(Prefs::from_bytes(&long), d);
    assert_eq!(Prefs::from_bytes(&[]), d);
    let mut v0 = b[..SIZE - 1].to_vec();
    v0[0] = 0;
    assert_eq!(Prefs::from_bytes(&sealed(&v0)), d);
    for i in 1..SIZE {
        let mut c = b.clone();
        c[i] ^= 0x10;
        assert_eq!(Prefs::from_bytes(&c), d, "byte {i}");
    }
}

#[test]
fn a_value_out_of_range_takes_that_settings_default_only() {
    const LIMIT: [u8; 9] = [2, 1, 1, 6, 3, 1, 8, 1, 1];
    let p = changed();
    let body = &p.to_bytes()[..SIZE - 1];
    for (field, limit) in LIMIT.iter().enumerate() {
        let mut b = body.to_vec();
        b[1 + field] = limit + 1;
        let q = Prefs::from_bytes(&sealed(&b));
        let mut want = p;
        let d = Prefs::default();
        match field {
            0 => want.layout = d.layout,
            1 => want.horizontal = d.horizontal,
            2 => want.absolute = d.absolute,
            3 => want.octave = d.octave,
            4 => want.track_pads = d.track_pads,
            5 => want.step_kind = d.step_kind,
            6 => want.mix_view = d.mix_view,
            7 => want.follow = d.follow,
            _ => want.fixed_vel = d.fixed_vel,
        }
        assert_eq!(q, want, "field {field}");
        b[1 + field] = *limit;
        let q = Prefs::from_bytes(&sealed(&b));
        assert_eq!(sealed(&b), q.to_bytes(), "field {field} at its limit");
    }
}

#[test]
fn a_later_version_with_more_settings_keeps_the_known_ones() {
    let mut body = changed().to_bytes()[..SIZE - 1].to_vec();
    body[0] = VERSION + 1;
    body.push(7);
    let q = Prefs::from_bytes(&sealed(&body));
    assert_eq!(q, changed());
}

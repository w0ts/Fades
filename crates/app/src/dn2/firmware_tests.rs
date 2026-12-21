//! The detection against scripted firmwares, and the same firmwares asked by
//! the Wishes editor's own driver: both must say the same.

use std::time::{Duration, Instant};

use dn2ui::wedit_io::WeditDriver;
use wishmidi::frame::{Reply, unpack7};
use wishmidi::{Error, LiveRequest, LiveWire, Wire};

use super::*;

/// A firmware as it answers LIVE STATUS and HELLO (`None`: silence).
#[derive(Debug, Clone, Copy)]
struct Fw {
    live: Option<u8>,
    hello: Option<u8>,
}

/// LIVE STATUS's data: live protocol 19, live control off, no lease.
const LIVE_DATA: [u8; 3] = [19, 0, 0];
/// HELLO's data: link protocol 3, then the build's numbers.
const HELLO_DATA: [u8; 10] = [0, 3, 0, 0, 0, 0, 0, 0, 0, 0];

impl Fw {
    fn answer(self, seq: u16, cmd: u8) -> Option<Reply> {
        let (status, data) = match cmd {
            CMD_LIVE => (self.live?, LIVE_DATA.to_vec()),
            CMD_HELLO => {
                let status = self.hello?;
                (
                    status,
                    if status == 0 {
                        HELLO_DATA.to_vec()
                    } else {
                        Vec::new()
                    },
                )
            }
            _ => return None,
        };
        Some(Reply {
            seq,
            cmd,
            status,
            data,
        })
    }
}

impl LiveWire for Fw {
    fn exchange_live(&mut self, r: &LiveRequest) -> Result<Option<Reply>, Error> {
        Ok(self.answer(r.seq(), r.cmd()))
    }
}

impl Wire for Fw {
    fn exchange(&mut self, r: &wishmidi::Request) -> Result<Option<Reply>, Error> {
        Ok(self.answer(r.seq(), r.cmd()))
    }

    fn pause(&mut self, _d: Duration) {}
}

/// Runs the detection against `fw`: what it found, the commands it asked.
fn detect(fw: Fw) -> (Firmware, Vec<u8>) {
    settle(|seq, cmd| fw.answer(seq, cmd))
}

/// What the Wishes editor's driver says of `fw`.
fn editor_says(mut fw: Fw) -> Option<bool> {
    let mut driver = WeditDriver::with_pause(|_| {});
    driver.start(&mut fw, Instant::now());
    driver.view().wishes
}

const FIRMWARES: [(&str, Fw); 6] = [
    (
        "Wishes with live control",
        Fw {
            live: Some(0),
            hello: Some(0),
        },
    ),
    (
        "Wishes with the box's remote control off",
        Fw {
            live: Some(7),
            hello: Some(0),
        },
    ),
    (
        "Wishes from before live control",
        Fw {
            live: Some(2),
            hello: Some(0),
        },
    ),
    (
        "stock answering every command with 2",
        Fw {
            live: Some(2),
            hello: Some(2),
        },
    ),
    (
        "stock, silent",
        Fw {
            live: None,
            hello: None,
        },
    ),
    (
        "status 2, then silence",
        Fw {
            live: Some(2),
            hello: None,
        },
    ),
];

#[test]
fn fades_and_the_wishes_editor_agree_on_every_firmware() {
    for (name, fw) in FIRMWARES {
        let (ours, _) = detect(fw);
        let theirs = editor_says(fw);
        assert_eq!(
            Some(ours == Firmware::Wishes),
            theirs,
            "{name}: Fades says {ours:?}, the editor {theirs:?}"
        );
    }
}

#[test]
fn hello_is_asked_only_after_live_status_answered_two() {
    let (fw, sent) = detect(FIRMWARES[0].1);
    assert_eq!((fw, sent), (Firmware::Wishes, vec![CMD_LIVE]));
    let (fw, sent) = detect(FIRMWARES[4].1);
    assert_eq!(
        (fw, sent),
        (Firmware::Stock, vec![CMD_LIVE]),
        "silence to LIVE STATUS is stock at once"
    );
    let (fw, sent) = detect(FIRMWARES[2].1);
    assert_eq!((fw, sent), (Firmware::Wishes, vec![CMD_LIVE, CMD_HELLO]));
    let (fw, sent) = detect(FIRMWARES[5].1);
    assert_eq!(fw, Firmware::Stock);
    assert_eq!(
        sent,
        [vec![CMD_LIVE], vec![CMD_HELLO; TRIES as usize]].concat(),
        "an unanswered HELLO is asked again as Wishes asks it"
    );
}

#[test]
fn answers_to_other_questions_are_left_alone() {
    let mut d = Detect::new();
    let now = Instant::now();
    let bytes = d.tick(now).unwrap();
    let body = unpack7(&bytes[6..bytes.len() - 1]);
    let seq = u16::from_be_bytes([body[0], body[1]]);
    let stray = |seq, cmd| Reply {
        seq,
        cmd,
        status: 0,
        data: LIVE_DATA.to_vec(),
    };
    d.on_reply(&stray(seq.wrapping_add(1), CMD_LIVE));
    d.on_reply(&stray(seq, CMD_HELLO));
    assert_eq!(d.firmware(), Firmware::Asking);
    assert_eq!(
        d.tick(now + Duration::from_millis(100)),
        None,
        "still waits"
    );
    d.on_reply(&stray(seq, CMD_LIVE));
    assert_eq!(d.firmware(), Firmware::Wishes);
    assert_eq!(d.tick(now + Duration::from_secs(5)), None, "nothing more");
}

#[test]
fn what_the_box_runs_is_known_once_its_build_is() {
    assert_eq!(facts(Firmware::Asking, true, None), None);
    assert_eq!(facts(Firmware::Stock, false, None), Some(Facts::default()));
    assert_eq!(facts(Firmware::Wishes, false, None), None, "BUILDINFO due");
    let build = BuildInfo {
        version: "2.0".into(),
        ..BuildInfo::default()
    };
    assert_eq!(
        facts(Firmware::Wishes, true, Some(&build)),
        Some(Facts {
            wishes: true,
            build: Some(build),
        })
    );
    assert_eq!(
        facts(Firmware::Wishes, true, None),
        Some(Facts {
            wishes: true,
            build: None,
        }),
        "a Wishes without BUILDINFO"
    );
}

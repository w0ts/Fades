//! Whether anything reads the device's inputs now. The engine opens them
//! only then (`Engine::want_inputs`): no input stream, and on the iPad a
//! session that only plays, while nothing listens.

use fades_engine::loop_recorder::Source;

/// Opening the inputs drops the output for a moment: the iPhone and iPad
/// switch their audio session to record.
#[cfg(target_os = "ios")]
pub(crate) const OPENING_DROPS_OUTPUT: bool = true;
#[cfg(not(target_os = "ios"))]
pub(crate) const OPENING_DROPS_OUTPUT: bool = false;

/// What could read the inputs this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct InputReaders {
    /// A deck plays a live input or follows a timecode record (DVS).
    pub(crate) deck: bool,
    /// The external mixer is on: its FX send comes back on `send`.
    pub(crate) external_mixer: bool,
    /// The input pair of the FX send's return (`InputRouting::send`).
    pub(crate) send: Option<(u16, u16)>,
    /// What the loop recorder records: Ext reads `send`.
    pub(crate) loop_source: Source,
    /// Whether a Preferences page with the input meters or the timecode
    /// calibration is open.
    pub(crate) input_page: InputPage,
}

/// A Preferences page that shows the inputs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum InputPage {
    /// None is open.
    #[default]
    Closed,
    /// One is open.
    Open,
    /// One is open, but opening the inputs would cut the playing music for
    /// a moment (the iPhone and iPad switch their audio session to record).
    OpenWouldCutMusic,
}

impl InputPage {
    /// The page for `open`, when opening the inputs drops the output
    /// (`drops`) and a deck plays (`playing`).
    pub(crate) fn of(open: bool, drops: bool, playing: bool) -> Self {
        match (open, drops && playing) {
            (false, _) => Self::Closed,
            (true, false) => Self::Open,
            (true, true) => Self::OpenWouldCutMusic,
        }
    }
}

/// Whether the inputs are to be open for `readers`.
pub(crate) fn inputs_wanted(readers: &InputReaders) -> bool {
    let send_read =
        readers.send.is_some() && (readers.external_mixer || readers.loop_source == Source::Ext);
    // A page only looks: it never cuts the music.
    readers.deck || send_read || readers.input_page == InputPage::Open
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_reading_keeps_the_inputs_closed() {
        assert!(!inputs_wanted(&InputReaders::default()));
        let routed_but_unread = InputReaders {
            send: Some((2, 3)),
            ..InputReaders::default()
        };
        assert!(!inputs_wanted(&routed_but_unread), "a send pair alone");
    }

    #[test]
    fn each_reader_opens_them() {
        let none = InputReaders::default();
        for readers in [
            InputReaders { deck: true, ..none },
            InputReaders {
                input_page: InputPage::Open,
                ..none
            },
            InputReaders {
                external_mixer: true,
                send: Some((6, 7)),
                ..none
            },
            InputReaders {
                loop_source: Source::Ext,
                send: Some((6, 7)),
                ..none
            },
        ] {
            assert!(inputs_wanted(&readers), "{readers:?}");
        }
    }

    #[test]
    fn a_page_does_not_cut_the_music_to_open_them() {
        assert_eq!(InputPage::of(false, true, true), InputPage::Closed);
        assert_eq!(InputPage::of(true, false, true), InputPage::Open, "no drop");
        assert_eq!(InputPage::of(true, true, false), InputPage::Open, "silent");
        let playing = InputReaders {
            input_page: InputPage::of(true, true, true),
            ..InputReaders::default()
        };
        assert!(!inputs_wanted(&playing), "a deck plays");
        let deck = InputReaders {
            deck: true,
            ..playing
        };
        assert!(
            inputs_wanted(&deck),
            "a deck that reads them still opens them"
        );
    }

    #[test]
    fn the_send_is_read_only_with_a_pair_to_read() {
        let readers = InputReaders {
            external_mixer: true,
            loop_source: Source::Ext,
            ..InputReaders::default()
        };
        assert!(!inputs_wanted(&readers));
        let cue = InputReaders {
            send: Some((0, 1)),
            loop_source: Source::Cue,
            ..InputReaders::default()
        };
        assert!(!inputs_wanted(&cue), "the loop recorder records the cue");
    }
}

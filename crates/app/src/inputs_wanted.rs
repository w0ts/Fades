//! Whether anything reads the device's inputs now. The engine opens them
//! only then (`Engine::want_inputs`): no input stream, and on the iPad a
//! session that only plays, while nothing listens.

use fades_engine::loop_recorder::Source;

/// What opening the inputs does to the output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Opening {
    /// Nothing.
    KeepsOutput,
    /// Drops it for a moment: the iPhone and iPad switch their audio
    /// session to record.
    DropsOutput,
}

impl Opening {
    /// On this device.
    #[cfg(target_os = "ios")]
    pub(crate) const HERE: Self = Self::DropsOutput;
    #[cfg(not(target_os = "ios"))]
    pub(crate) const HERE: Self = Self::KeepsOutput;
}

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
    /// Whether Preferences need the inputs.
    pub(crate) input_page: InputPage,
}

/// What of Preferences is on the screen, as far as the inputs go.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct PrefsShown {
    /// A page about the inputs: Audio or DVS.
    pub(crate) page: bool,
    /// The open list of the input pairs (Input FX Send).
    pub(crate) pairs: bool,
}

/// Whether Preferences need the inputs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum InputPage {
    /// They do not.
    #[default]
    Closed,
    /// They do.
    Open,
    /// They do, but opening the inputs would cut the playing music for a
    /// moment (the iPhone and iPad switch their audio session to record).
    OpenWouldCutMusic,
}

impl InputPage {
    /// What `shown` needs, when opening the inputs does `opening` to the
    /// output and a deck plays (`playing`). Where it drops the output it
    /// also takes the device from another app: a page alone does not, only
    /// the list of the pairs, which are not known before.
    pub(crate) fn of(shown: PrefsShown, opening: Opening, playing: bool) -> Self {
        let drops = opening == Opening::DropsOutput;
        let needed = if drops { shown.pairs } else { shown.page };
        match (needed, drops && playing) {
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

    const PAGE: PrefsShown = PrefsShown {
        page: true,
        pairs: false,
    };
    const PAIRS: PrefsShown = PrefsShown {
        page: true,
        pairs: true,
    };

    #[test]
    fn a_page_alone_does_not_take_the_device_where_that_drops_the_output() {
        for playing in [false, true] {
            assert_eq!(
                InputPage::of(PAGE, Opening::DropsOutput, playing),
                InputPage::Closed
            );
            assert_eq!(
                InputPage::of(PAGE, Opening::KeepsOutput, playing),
                InputPage::Open
            );
        }
    }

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
        let none = PrefsShown::default();
        assert_eq!(
            InputPage::of(none, Opening::DropsOutput, true),
            InputPage::Closed
        );
        assert_eq!(
            InputPage::of(PAIRS, Opening::KeepsOutput, true),
            InputPage::Open
        );
        assert_eq!(
            InputPage::of(PAIRS, Opening::DropsOutput, false),
            InputPage::Open
        );
        let playing = InputReaders {
            input_page: InputPage::of(PAIRS, Opening::DropsOutput, true),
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

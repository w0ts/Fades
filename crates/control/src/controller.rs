use std::sync::mpsc::Sender;

use crate::display::Frame;
use crate::feedback::Feedback;
use crate::relative::Source;
use crate::{Action, Input, InputEvent, Mapping, MappingSet, Trigger};

pub type EventSender = Sender<(String, InputEvent)>;
pub type Waker = Box<dyn Fn() + Send + 'static>;

pub trait ScreenSink {
    fn size(&self) -> (usize, usize);
    fn count(&self) -> usize;
    fn connected(&self) -> bool;
    fn problem(&self) -> Option<String>;
    /// The interface to set up before the screens can be reached, when the
    /// system gives it to another driver (Windows only).
    fn missing_driver(&self) -> Option<crate::screen_driver::Interface> {
        None
    }
    fn send(&self, frames: Vec<Frame>);
}

pub trait Controller {
    fn name(&self) -> &'static str;
    fn source(&self) -> &'static str;
    fn connected(&self) -> bool;
    /// Whether the controller is plugged in, held by the app or not.
    fn present(&self) -> bool {
        self.connected()
    }
    /// Whether the controller is connected through the bridge box.
    fn through_bridge(&self) -> bool {
        false
    }
    /// Takes the controller when it is plugged in, or lets it go: its
    /// lights out, its device closed, free for others. A controller starts
    /// let go of.
    fn hold(&mut self, _on: bool) {}
    fn default_mappings(&self) -> Vec<Mapping>;
    fn upgrade_mapping(&self, _mapping: &Mapping) -> Option<Mapping> {
        None
    }
    fn owns_input(&self, _input: &Input) -> bool {
        false
    }
    fn translate(&mut self, set: &MappingSet, event: &InputEvent) -> Vec<(Action, Trigger)> {
        self.peek(set, event)
    }
    /// What `translate` would give for `event` now, without changing the
    /// driver's state (the direct path checks its routes with it).
    fn peek(&self, set: &MappingSet, event: &InputEvent) -> Vec<(Action, Trigger)> {
        set.map_source(
            event,
            &mut Source::for_native(self.name()),
            &Feedback::default(),
            &|_| None,
        )
    }
    /// Shows the app's state on the device; `set` tells what each control
    /// does now, for lights that follow it.
    fn show(&mut self, _feedback: &Feedback, _set: &MappingSet) {}
    fn tick(&mut self) -> Vec<(Action, Trigger)> {
        Vec::new()
    }
    /// Whether the knobs of `deck`'s mixer channel are set to the deck's
    /// stems now (the app resets the channel's EQ and filter on a load
    /// then); `false` for a controller without that mode.
    fn stem_knobs(&self, _deck: usize) -> bool {
        false
    }
    fn held_stem(&self, _deck: usize) -> Option<usize> {
        None
    }
    fn held_slot(&self, _deck: usize) -> Option<(usize, bool)> {
        None
    }
    /// What the pads of a controller with pad modes of its own show on
    /// `deck`; `None` without them or when the deck is not on a side.
    fn controller_pads(&self, _deck: usize) -> Option<crate::pad_modes::ControllerPads> {
        None
    }
    /// The pad mode the controller's own pad modes are in on `deck`;
    /// `None` without them. The app holds the deck's pad mode: it follows
    /// a change seen here and sends its own with [`Self::set_pad_mode`].
    fn pad_mode(&self, _deck: usize) -> Option<crate::pad_modes::PadMode> {
        None
    }
    /// Puts the controller's pads of `deck` in `mode` (picked in the app).
    fn set_pad_mode(&mut self, _deck: usize, _mode: crate::pad_modes::PadMode) {}
    /// How often the lights change on their own (a pulse), when they do:
    /// the app shows the state again that often.
    fn animation(&self) -> Option<std::time::Duration> {
        None
    }
    fn busy(&self) -> bool {
        false
    }
    fn deck_layers(&self) -> Option<[usize; 2]> {
        None
    }
    fn screen_decks(&self) -> Option<[usize; 2]> {
        self.deck_layers()
    }
    fn motor_jogs(&self) -> bool {
        false
    }
    /// Whether MAIN sets the level of the controller's own sound card in
    /// hardware.
    fn hardware_main(&self) -> bool {
        false
    }
    fn calibration_groups(&self) -> &'static [crate::calibration::Group] {
        &[]
    }
    fn calibrate(&self, _group: usize, _step: crate::calibration::Step) -> bool {
        false
    }
    fn audio(&self) -> Option<crate::profile::Audio> {
        None
    }
    fn screens(&self) -> Option<&dyn ScreenSink> {
        None
    }
    fn status(&self) -> Vec<String> {
        Vec::new()
    }
}

#[derive(Debug)]
pub struct Model {
    pub name: &'static str,
    pub start: fn(EventSender, Waker) -> Result<Box<dyn Controller>, String>,
}

pub fn models() -> &'static [Model] {
    &[
        Model {
            name: crate::s4mk3::NAME,
            start: crate::s4mk3::driver::start,
        },
        Model {
            name: crate::kontrol::s2mk3::NAME,
            start: crate::kontrol::s2mk3::start,
        },
        Model {
            name: crate::kontrol::s3::NAME,
            start: crate::kontrol::s3::start,
        },
        Model {
            name: crate::kontrol::mx2::NAME,
            start: crate::kontrol::mx2::start,
        },
        Model {
            name: crate::kontrol::z1::NAME,
            start: crate::kontrol::z1::start,
        },
        Model {
            name: crate::kontrol::s4mk2::NAME,
            start: crate::kontrol::s4mk2::start,
        },
        Model {
            name: crate::kontrol::s4mk1::NAME,
            start: crate::kontrol::s4mk1::start,
        },
        Model {
            name: crate::kontrol::s2mk2::NAME,
            start: crate::kontrol::s2mk2::start,
        },
        Model {
            name: crate::kontrol::x1mk2::NAME,
            start: crate::kontrol::x1mk2::start,
        },
        Model {
            name: crate::kontrol::x1mk3::NAME,
            start: crate::kontrol::x1mk3::start,
        },
        Model {
            name: crate::kontrol::f1::NAME,
            start: crate::kontrol::f1::start,
        },
        Model {
            name: crate::kontrol::z2::NAME,
            start: crate::kontrol::z2::start,
        },
        Model {
            name: crate::kontrol::s8::NAME,
            start: crate::kontrol::s8::start,
        },
        Model {
            name: crate::kontrol::s5::NAME,
            start: crate::kontrol::s5::start,
        },
        Model {
            name: crate::kontrol::d2::NAME,
            start: crate::kontrol::d2::start,
        },
    ]
}

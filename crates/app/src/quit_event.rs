//! The Mac's quit request from outside the window: the Dock's Quit, a
//! script's quit (`NSRunningApplication.terminate`, `AppleScript`), logout.
//! It arrives as the `quit` Apple Event, and the system's own answer ends
//! the app at once, without the close request the window could hold back:
//! the event loop's application delegate cannot refuse a termination. So
//! the app answers that event itself. While quitting would ask
//! (`app::quit`: a deck plays or tasks run), the request becomes the
//! window's own close, which asks the same question as the close button;
//! otherwise the app ends at once, as before, so logout and the restart
//! script are not held up.

#![allow(
    unsafe_code,
    reason = "the Apple Event handler is registered and removed through objc2 messages, and its class is declared with objc2's macro"
)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use eframe::egui::{Context, ViewportCommand};
use objc2::rc::Retained;
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::NSApplication;
use objc2_foundation::{NSAppleEventDescriptor, NSAppleEventManager, NSObject, NSObjectProtocol};

/// `kCoreEventClass`, the class of the system's core events.
const CORE_EVENTS: u32 = u32::from_be_bytes(*b"aevt");
/// `kAEQuitApplication`.
const QUIT: u32 = u32::from_be_bytes(*b"quit");

/// What the handler holds: the flag the frames keep, and the window's
/// context to send the close to.
struct Ivars {
    asks: Arc<AtomicBool>,
    ctx: Context,
}

define_class!(
    /// Answers the `quit` Apple Event.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FadesQuitEventHandler"]
    #[ivars = Ivars]
    struct Handler;

    unsafe impl NSObjectProtocol for Handler {}

    impl Handler {
        #[unsafe(method(handleQuit:withReplyEvent:))]
        fn handle_quit(
            &self,
            _event: Option<&NSAppleEventDescriptor>,
            _reply: Option<&NSAppleEventDescriptor>,
        ) {
            let ivars = self.ivars();
            if !route(ivars.asks.load(Ordering::Relaxed), &ivars.ctx) {
                log::info!("quit asked from outside the window: nothing to ask, quitting");
                NSApplication::sharedApplication(self.mtm()).terminate(None);
            }
        }
    }
);

/// Sends the quit to the window when it must ask first (`true`); `false`:
/// the app ends at once.
fn route(asks: bool, ctx: &Context) -> bool {
    if asks {
        log::info!("quit asked from outside the window while playing or busy: asking");
        ctx.send_viewport_cmd(ViewportCommand::Close);
        crate::app::show_window(ctx);
    }
    asks
}

/// The handler while it is installed; dropping it gives the event back.
pub struct QuitEvents {
    _handler: Retained<Handler>,
}

impl QuitEvents {
    /// Takes the `quit` Apple Event over from the system's answer. Once,
    /// on the main thread, after the application has finished launching
    /// (it installs its own handler then).
    pub fn install(mtm: MainThreadMarker, asks: Arc<AtomicBool>, ctx: Context) -> Self {
        let this = Handler::alloc(mtm).set_ivars(Ivars { asks, ctx });
        // SAFETY: `init` is `NSObject`'s initialiser, the superclass's, called
        // once on a freshly allocated object whose ivars are set.
        let handler: Retained<Handler> = unsafe { msg_send![super(this), init] };
        let manager = NSAppleEventManager::sharedAppleEventManager();
        // SAFETY: the selector is the handler's own method above, with the
        // signature the manager calls (two event descriptors, no result).
        // The manager does not retain the handler: `QuitEvents` keeps it
        // alive and removes it from the manager before letting it go.
        // Both are on the main thread, where Apple Events are dispatched.
        unsafe {
            let () = msg_send![
                &manager,
                setEventHandler: &*handler,
                andSelector: sel!(handleQuit:withReplyEvent:),
                forEventClass: CORE_EVENTS,
                andEventID: QUIT
            ];
        }
        Self { _handler: handler }
    }
}

impl Drop for QuitEvents {
    fn drop(&mut self) {
        let manager = NSAppleEventManager::sharedAppleEventManager();
        // SAFETY: removes the registration made in `install`, before the
        // handler it names is released; takes two plain integers.
        unsafe {
            let () = msg_send![
                &manager,
                removeEventHandlerForEventClass: CORE_EVENTS,
                andEventID: QUIT
            ];
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::{RawInput, ViewportId};

    use super::*;

    fn commands_after(asks: bool) -> (bool, Vec<ViewportCommand>) {
        let ctx = Context::default();
        let asked = route(asks, &ctx);
        let output = ctx.run_logic(&RawInput::default(), |_| {});
        let commands = output
            .viewport_commands
            .get(&ViewportId::ROOT)
            .cloned()
            .unwrap_or_default();
        (asked, commands)
    }

    #[test]
    fn a_quit_while_it_would_ask_goes_to_the_window() {
        let (asked, commands) = commands_after(true);
        assert!(asked, "the app does not end at once");
        assert!(commands.contains(&ViewportCommand::Close), "{commands:?}");
        assert!(commands.contains(&ViewportCommand::Minimized(false)));
    }

    #[test]
    fn a_quit_with_nothing_to_ask_ends_at_once() {
        let (asked, commands) = commands_after(false);
        assert!(!asked);
        assert!(commands.is_empty(), "{commands:?}");
    }

    /// The messages `install` and `drop` send match what the system
    /// declares: an object, a selector and two four-letter codes.
    #[test]
    fn the_registration_messages_take_what_is_sent() {
        use objc2::ClassType;
        let manager = NSAppleEventManager::class();
        for (selector, codes_from) in [
            (
                sel!(setEventHandler:andSelector:forEventClass:andEventID:),
                4,
            ),
            (sel!(removeEventHandlerForEventClass:andEventID:), 2),
        ] {
            let method = manager
                .instance_method(selector)
                .expect("the manager's method");
            assert_eq!(&*method.return_type().to_string_lossy(), "v");
            for index in codes_from..method.arguments_count() {
                let kind = method.argument_type(index).expect("an argument");
                assert_eq!(&*kind.to_string_lossy(), "I", "{selector:?} #{index}");
            }
        }
        let handler = Handler::class();
        let method = handler
            .instance_method(sel!(handleQuit:withReplyEvent:))
            .expect("the handler's method");
        assert_eq!(method.arguments_count(), 4);
    }

    #[test]
    fn the_event_codes_are_the_systems() {
        assert_eq!(CORE_EVENTS, 0x6165_7674);
        assert_eq!(QUIT, 0x7175_6974);
    }
}

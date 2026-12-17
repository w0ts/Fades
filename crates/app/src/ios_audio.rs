//! The iPad's audio session. A session that only plays has no inputs; a
//! USB audio interface's inputs (a DJ controller's line and phono inputs)
//! show up only while the session plays and records, and the first capture
//! makes iPadOS ask for access to the audio inputs
//! (`NSMicrophoneUsageDescription` in the app's `Info.plist`, written by
//! `scripts/ios-bundle.sh`). The engine switches between the two
//! (`set_inputs`): play and record only while something reads the inputs.

#![allow(
    unsafe_code,
    reason = "AVAudioSession through objc2: the category constant and the getters are unsafe calls"
)]

use objc2_avf_audio::{
    AVAudioSession, AVAudioSessionCategoryOptions, AVAudioSessionCategoryPlayAndRecord,
    AVAudioSessionCategoryPlayback, AVAudioSessionPortDescription, AVAudioSessionPortUSBAudio,
    AVAudioSessionSetActiveOptions,
};
use objc2_foundation::NSArray;

/// Sets the session to play only and activates it; the engine's start
/// switches it to play and record when the inputs are wanted
/// (`set_inputs`), before its streams open. Starting in play and record
/// would switch it back once the streams run: a route change, which
/// reopens the device. Call before the engine opens its streams, and after
/// the log opens.
pub(crate) fn prepare() {
    set_inputs(false);
    activate();
    log::info!("audio route: {}", route());
}

/// Activates the session: other apps' music stops. Before a stream opens;
/// active already, it stays so. It can wait on the system: not for the UI
/// thread. A failure is logged: the streams then open as they can.
pub(crate) fn activate() {
    // SAFETY: the shared session is the process's singleton.
    let result = unsafe {
        AVAudioSession::sharedInstance()
            .setActive_error(true)
            .map_err(|e| e.to_string())
    };
    if let Err(why) = result {
        log::warn!("audio session: cannot activate it: {why}");
    }
}

/// Asks the session for a buffer of `frames` at `rate` and says how many
/// frames it gives: the system may round it or keep a floor of its own.
/// Called by the engine before the output opens (`Config::session_buffer`).
/// A refusal is logged: the session keeps the buffer it had.
pub(crate) fn set_buffer(frames: u32, rate: u32) -> u32 {
    let wanted = f64::from(frames) / f64::from(rate.max(1));
    // SAFETY: the shared session is the process's singleton.
    let (result, got) = unsafe {
        let session = AVAudioSession::sharedInstance();
        let result = session
            .setPreferredIOBufferDuration_error(wanted)
            .map_err(|e| e.to_string());
        (result, session.IOBufferDuration() * session.sampleRate())
    };
    if let Err(why) = result {
        log::warn!("audio session: cannot set a buffer of {frames} frames: {why}");
    }
    // A duration from a whole number of frames: rounded, not cut.
    let got = got.round().clamp(1.0, f64::from(u32::MAX)) as u32;
    log::info!("audio session: asked for {frames} frames at {rate} Hz, got {got}");
    got
}

/// Lets go of the session once the streams are closed: another app's music
/// may go on. Not for the UI thread. A failure is logged: the session then
/// stays with the app.
pub(crate) fn release() {
    // SAFETY: the shared session is the process's singleton.
    let result = unsafe {
        AVAudioSession::sharedInstance()
            .setActive_withOptions_error(
                false,
                AVAudioSessionSetActiveOptions::NotifyOthersOnDeactivation,
            )
            .map_err(|e| e.to_string())
    };
    match result {
        Ok(()) => log::info!("audio session: let go of"),
        Err(why) => log::warn!("audio session: cannot let go of it: {why}"),
    }
}

/// Plays and records (`on`), sound out of the speaker when no interface is
/// plugged in, a USB interface's inputs preferred; or only plays. Nothing
/// changes when the session is already so. Called by the engine on the
/// thread that opens the streams (`Config::input_session`). A failure is
/// logged: the inputs then stay as they were.
pub(crate) fn set_inputs(on: bool) {
    // SAFETY: the shared session is the process's singleton, and the
    // category constants are valid, immutable AVFoundation symbols.
    let result = unsafe {
        let session = AVAudioSession::sharedInstance();
        let (category, options) = if on {
            (
                AVAudioSessionCategoryPlayAndRecord,
                AVAudioSessionCategoryOptions::DefaultToSpeaker,
            )
        } else {
            (
                AVAudioSessionCategoryPlayback,
                AVAudioSessionCategoryOptions::empty(),
            )
        };
        match category {
            Some(category) if *session.category() == *category => Ok(false),
            Some(category) => session
                .setCategory_withOptions_error(category, options)
                .map(|()| true)
                .map_err(|e| e.to_string()),
            None => Err("the category is missing".to_owned()),
        }
    };
    match result {
        Ok(false) => {}
        Ok(true) if on => log::info!("audio session: play and record"),
        Ok(true) => log::info!("audio session: play only"),
        Err(why) => log::warn!("audio session: {why}"),
    }
    if on {
        prefer_usb_input();
    }
}

/// Makes a plugged-in USB audio interface the session's input: the iPad
/// would otherwise keep its own microphone when both are available. Nothing
/// happens without such a port.
pub(crate) fn prefer_usb_input() {
    // SAFETY: the shared session is a singleton; the port constant is an
    // immutable AVFoundation symbol; the arrays are read on this thread.
    let result = unsafe {
        let session = AVAudioSession::sharedInstance();
        let usb = session
            .availableInputs()
            .as_deref()
            .and_then(|ports| first_usb(ports));
        match usb {
            Some(port) => session
                .setPreferredInput_error(Some(&port))
                .map(|()| Some(port.portName().to_string()))
                .map_err(|e| e.to_string()),
            None => Ok(None),
        }
    };
    match result {
        Ok(Some(name)) => log::info!("audio session: preferred input {name}"),
        Ok(None) => {}
        Err(why) => log::warn!("audio session: cannot prefer the USB input: {why}"),
    }
}

/// SAFETY: call on the thread that owns `ports`; the port type constant is
/// an immutable AVFoundation symbol.
unsafe fn first_usb(
    ports: &NSArray<AVAudioSessionPortDescription>,
) -> Option<objc2::rc::Retained<AVAudioSessionPortDescription>> {
    let usb = unsafe { AVAudioSessionPortUSBAudio }?;
    ports
        .iter()
        .find(|port| *unsafe { port.portType() } == *usb)
}

/// The session's current route in one line: the sample rate, then every
/// input and output port with its name, type and channel count. The log
/// line and the change check both use it.
pub(crate) fn route() -> String {
    // SAFETY: the shared session is a singleton and its getters only read.
    unsafe {
        let session = AVAudioSession::sharedInstance();
        let route = session.currentRoute();
        let ports = |list: &NSArray<AVAudioSessionPortDescription>| {
            list.iter()
                .map(|p| {
                    format!(
                        "{} [{}] {}ch",
                        p.portName(),
                        p.portType(),
                        p.channels().map_or(0, |c| c.len())
                    )
                })
                .collect::<Vec<_>>()
        };
        super::route_watch::describe(
            session.sampleRate(),
            (
                u16::try_from(session.inputNumberOfChannels()).unwrap_or(0),
                &ports(&route.inputs()),
            ),
            (
                u16::try_from(session.outputNumberOfChannels()).unwrap_or(0),
                &ports(&route.outputs()),
            ),
        )
    }
}

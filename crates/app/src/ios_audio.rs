//! The iPad's audio session. A new session only plays; a USB audio
//! interface's inputs (a DJ controller's line and phono inputs) show up
//! only once the session is set to play and record, and the first capture
//! makes iPadOS ask for the microphone (`NSMicrophoneUsageDescription` in
//! the app's `Info.plist`, written by `scripts/ios-bundle.sh`).

#![allow(
    unsafe_code,
    reason = "AVAudioSession through objc2: the category constant and the getters are unsafe calls"
)]

use objc2_avf_audio::{
    AVAudioSession, AVAudioSessionCategoryOptions, AVAudioSessionCategoryPlayAndRecord,
    AVAudioSessionPortDescription, AVAudioSessionPortUSBAudio,
};
use objc2_foundation::NSArray;

/// Sets the session to play and record, sound out of the speaker when no
/// interface is plugged in, and activates it. Call before the engine opens
/// its streams, and after the log opens. A failure is logged: the app then
/// plays as before, without inputs.
pub(crate) fn prepare() {
    // SAFETY: the shared session is the process's singleton, and the
    // category constant is a valid, immutable AVFoundation symbol.
    let result = unsafe {
        let session = AVAudioSession::sharedInstance();
        match AVAudioSessionCategoryPlayAndRecord {
            Some(category) => session
                .setCategory_withOptions_error(
                    category,
                    AVAudioSessionCategoryOptions::DefaultToSpeaker,
                )
                .and_then(|()| session.setActive_error(true))
                .map_err(|e| e.to_string()),
            None => Err("the play-and-record category is missing".to_owned()),
        }
    };
    match result {
        Ok(()) => log::info!("audio session: play and record"),
        Err(why) => log::warn!("audio session: {why}"),
    }
    prefer_usb_input();
    log::info!("audio route: {}", route());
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

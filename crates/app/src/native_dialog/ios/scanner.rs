//! The camera, to read a QR code: a full-screen view of the back camera
//! with a line of help and a Cancel button. The first QR code it sees ends
//! it, and its text goes back to the page that asked; the page checks it.
//!
//! The first time, the system asks the person whether Fades may use the
//! camera (`NSCameraUsageDescription` in the bundle). A refusal, no camera
//! or a camera that cannot start each come back as their own answer.

#![allow(
    unsafe_code,
    reason = "AVFoundation and UIKit through objc2: the delegate class, and the capture calls"
)]

use std::cell::RefCell;
use std::sync::mpsc;

use block2::RcBlock;
use dispatch2::DispatchQueue;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, Bool, ProtocolObject};
use objc2::{DefinedClass, MainThreadMarker, MainThreadOnly, define_class, msg_send, sel};
use objc2_av_foundation::{
    AVAuthorizationStatus, AVCaptureConnection, AVCaptureDevice, AVCaptureDeviceInput,
    AVCaptureMetadataOutput, AVCaptureMetadataOutputObjectsDelegate, AVCaptureSession,
    AVCaptureVideoPreviewLayer, AVLayerVideoGravityResizeAspectFill, AVMediaTypeVideo,
    AVMetadataMachineReadableCodeObject, AVMetadataObject, AVMetadataObjectTypeQRCode,
};
use objc2_core_foundation::CGRect;
use objc2_foundation::{NSArray, NSObject, NSObjectProtocol, NSString};
use objc2_ui_kit::{
    NSTextAlignment, UIButton, UIButtonType, UIColor, UIControlEvents, UIControlState, UILabel,
    UIModalPresentationStyle, UIView, UIViewController,
};

use super::picker::top_controller;
use crate::camera_scan::Scan;
use crate::i18n::tr;

/// The session and the screen of a scan in progress.
struct Running {
    session: Retained<AVCaptureSession>,
    controller: Retained<UIViewController>,
}

/// Where the answer goes, and what to close when it is given.
struct State {
    answer: mpsc::Sender<Scan>,
    running: RefCell<Option<Running>>,
}

define_class!(
    /// Gets the codes the camera reads and the Cancel button's tap.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "FadesScanDelegate"]
    #[ivars = State]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl AVCaptureMetadataOutputObjectsDelegate for Delegate {
        #[unsafe(method(captureOutput:didOutputMetadataObjects:fromConnection:))]
        fn did_output_codes(
            &self,
            _output: &AVCaptureMetadataOutput,
            objects: &NSArray<AVMetadataObject>,
            _connection: &AVCaptureConnection,
        ) {
            let text = objects.iter().find_map(|object| {
                let code = object.downcast::<AVMetadataMachineReadableCodeObject>().ok()?;
                // SAFETY: a plain property read on a code the camera read.
                unsafe { code.stringValue() }
            });
            if let Some(text) = text {
                self.finish(Scan::Code(text.to_string()));
            }
        }
    }

    impl Delegate {
        #[unsafe(method(cancel:))]
        fn cancel(&self, _sender: Option<&AnyObject>) {
            self.finish(Scan::Cancelled);
        }
    }
);

impl Delegate {
    /// Stops the camera, closes its screen and gives the answer, once.
    fn finish(&self, scan: Scan) {
        let Some(running) = self.ivars().running.borrow_mut().take() else {
            return;
        };
        // SAFETY: the session was started on this (the main) thread.
        unsafe { running.session.stopRunning() };
        running
            .controller
            .dismissViewControllerAnimated_completion(true, None);
        let _ = self.ivars().answer.send(scan);
    }
}

thread_local! {
    /// The delegate of the last scan, kept alive while the camera runs (the
    /// capture output and the button hold it weakly). The next scan
    /// replaces it.
    static CURRENT: RefCell<Option<Retained<Delegate>>> = const { RefCell::new(None) };
}

/// Opens the camera, asking for permission the first time; the answer
/// arrives on the receiver.
pub fn scan_qr() -> mpsc::Receiver<Scan> {
    let (answer, wait) = mpsc::channel();
    DispatchQueue::main().exec_async(move || ask_then_open(answer));
    wait
}

fn failed(why: &str) -> Scan {
    Scan::Failed(why.to_owned())
}

/// On the main thread: opens the camera when Fades may use it, asks the
/// person when the system has not asked yet.
fn ask_then_open(answer: mpsc::Sender<Scan>) {
    // SAFETY: a constant of the framework.
    let Some(video) = (unsafe { AVMediaTypeVideo }) else {
        let _ = answer.send(failed("no video capture on this system"));
        return;
    };
    // SAFETY: `video` is one of the two media types the call accepts.
    match unsafe { AVCaptureDevice::authorizationStatusForMediaType(video) } {
        AVAuthorizationStatus::Authorized => open(&answer),
        AVAuthorizationStatus::NotDetermined => {
            // Called on any queue: the camera opens on the main one.
            let reply = RcBlock::new(move |granted: Bool| {
                let answer = answer.clone();
                DispatchQueue::main().exec_async(move || {
                    if granted.as_bool() {
                        open(&answer);
                    } else {
                        let _ = answer.send(Scan::Denied);
                    }
                });
            });
            // SAFETY: as above; the block lives as long as the system needs it.
            unsafe { AVCaptureDevice::requestAccessForMediaType_completionHandler(video, &reply) };
        }
        _ => {
            let _ = answer.send(Scan::Denied);
        }
    }
}

fn open(answer: &mpsc::Sender<Scan>) {
    let Some(mtm) = MainThreadMarker::new() else {
        let _ = answer.send(failed("not on the main thread"));
        return;
    };
    if let Err(scan) = start(mtm, answer.clone()) {
        let _ = answer.send(scan);
    }
}

/// The capture session from the back camera to a QR code reader.
fn session() -> Result<
    (
        Retained<AVCaptureSession>,
        Retained<AVCaptureMetadataOutput>,
    ),
    Scan,
> {
    // SAFETY: framework constants and calls with valid arguments, on the
    // main thread.
    unsafe {
        let video = AVMediaTypeVideo.ok_or_else(|| failed("no video capture on this system"))?;
        let device = AVCaptureDevice::defaultDeviceWithMediaType(video).ok_or(Scan::NoCamera)?;
        let input = AVCaptureDeviceInput::deviceInputWithDevice_error(&device)
            .map_err(|e| Scan::Failed(e.localizedDescription().to_string()))?;
        let session = AVCaptureSession::new();
        let output = AVCaptureMetadataOutput::new();
        if !session.canAddInput(&input) || !session.canAddOutput(&output) {
            return Err(failed("the camera is in use"));
        }
        session.addInput(&input);
        session.addOutput(&output);
        let qr = AVMetadataObjectTypeQRCode;
        if !output.availableMetadataObjectTypes().containsObject(qr) {
            return Err(failed("this camera cannot read QR codes"));
        }
        output.setMetadataObjectTypes(Some(&NSArray::from_slice(&[qr])));
        Ok((session, output))
    }
}

fn start(mtm: MainThreadMarker, answer: mpsc::Sender<Scan>) -> Result<(), Scan> {
    let top = top_controller(mtm).ok_or_else(|| failed("no window to show the camera over"))?;
    let (session, output) = session()?;
    let this = Delegate::alloc(mtm).set_ivars(State {
        answer,
        running: RefCell::new(None),
    });
    // SAFETY: NSObject's plain initialiser.
    let delegate: Retained<Delegate> = unsafe { msg_send![super(this), init] };
    // SAFETY: the main queue is serial, as the call needs, and the delegate
    // is main-thread only.
    unsafe {
        output.setMetadataObjectsDelegate_queue(
            Some(ProtocolObject::from_ref(&*delegate)),
            Some(DispatchQueue::main()),
        );
    }
    let controller = camera_screen(mtm, &session, &top, &delegate);
    *delegate.ivars().running.borrow_mut() = Some(Running {
        session: session.clone(),
        controller: controller.clone(),
    });
    CURRENT.with(|current| *current.borrow_mut() = Some(delegate));
    top.presentViewController_animated_completion(&controller, true, None);
    // SAFETY: the session is set up; it starts on this thread (a short
    // pause while the camera starts).
    unsafe { session.startRunning() };
    Ok(())
}

/// The screen: the camera's picture over all of it, a line of help at the
/// top and Cancel at the bottom.
fn camera_screen(
    mtm: MainThreadMarker,
    session: &AVCaptureSession,
    top: &UIViewController,
    delegate: &Delegate,
) -> Retained<UIViewController> {
    let controller = UIViewController::new(mtm);
    controller.setModalPresentationStyle(UIModalPresentationStyle::FullScreen);
    let Some(view) = controller.view() else {
        return controller;
    };
    let bounds = top.view().map_or_else(|| view.bounds(), |v| v.bounds());
    view.setBackgroundColor(Some(&UIColor::blackColor()));
    // SAFETY: a preview of a valid session, with a framework constant.
    let preview = unsafe { AVCaptureVideoPreviewLayer::layerWithSession(session) };
    preview.setFrame(bounds);
    // SAFETY: as above.
    if let Some(fill) = unsafe { AVLayerVideoGravityResizeAspectFill } {
        unsafe { preview.setVideoGravity(fill) };
    }
    view.layer().addSublayer(&preview);
    add_help(mtm, &view, bounds);
    add_cancel(mtm, &view, bounds, delegate);
    controller
}

fn add_help(mtm: MainThreadMarker, view: &UIView, bounds: CGRect) {
    let label = UILabel::new(mtm);
    label.setText(Some(&NSString::from_str(tr(
        "Point the camera at the QR code on the other device's Fades Sync page.",
    ))));
    // SAFETY: a plain property write.
    unsafe { label.setTextColor(Some(&UIColor::whiteColor())) };
    label.setTextAlignment(NSTextAlignment::Center);
    label.setNumberOfLines(0);
    let mut frame = bounds;
    frame.origin.x = 24.0;
    frame.origin.y = 60.0;
    frame.size.width = (bounds.size.width - 48.0).max(0.0);
    frame.size.height = 80.0;
    label.setFrame(frame);
    view.addSubview(&label);
}

fn add_cancel(mtm: MainThreadMarker, view: &UIView, bounds: CGRect, delegate: &Delegate) {
    let button = UIButton::buttonWithType(UIButtonType::System, mtm);
    button.setTitle_forState(
        Some(&NSString::from_str(tr("Cancel"))),
        UIControlState::Normal,
    );
    button.setTitleColor_forState(Some(&UIColor::whiteColor()), UIControlState::Normal);
    let mut frame = bounds;
    frame.size.width = 160.0;
    frame.size.height = 48.0;
    frame.origin.x = (bounds.size.width - frame.size.width) / 2.0;
    frame.origin.y = bounds.size.height - 120.0;
    button.setFrame(frame);
    // SAFETY: `cancel:` is a method of the delegate, which outlives the
    // button (`CURRENT`).
    unsafe {
        button.addTarget_action_forControlEvents(
            Some(delegate),
            sel!(cancel:),
            UIControlEvents::TouchUpInside,
        );
    }
    view.addSubview(&button);
}

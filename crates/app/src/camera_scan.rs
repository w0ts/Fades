//! Reading a QR code with the camera: on iOS the camera opens full screen
//! (`native_dialog::scan_qr`). The desktop builds have no scanner (this
//! module is in them only for the tests); the Fades Sync page offers paste
//! there instead.

/// What the camera gives back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scan {
    /// The text of the first QR code it saw.
    Code(String),
    /// The person closed the camera.
    Cancelled,
    /// The system does not let Fades use the camera.
    Denied,
    /// This device has no camera.
    NoCamera,
    /// The camera could not start, with why.
    Failed(String),
}

/// Opens the camera; its answer arrives on the receiver, once.
#[cfg(target_os = "ios")]
pub fn start() -> std::sync::mpsc::Receiver<Scan> {
    crate::native_dialog::scan_qr()
}

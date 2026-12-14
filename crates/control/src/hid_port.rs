//! What a native driver needs of a HID device, wherever the device is: on
//! the system's HID stack, or behind the bridge box (`tunnel`). Reports go
//! with their id first, as the HID stack hands them over.

/// A HID request that did not go through.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortError(pub String);

pub trait HidPort {
    /// Sends an output report.
    fn write(&self, report: &[u8]) -> Result<usize, PortError>;
    /// Sends a feature report.
    fn send_feature_report(&self, report: &[u8]) -> Result<(), PortError>;
    /// Reads the feature report whose id is `buf[0]`; returns its length.
    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize, PortError>;
    /// Reads the input report whose id is `buf[0]`; returns its length.
    fn get_input_report(&self, buf: &mut [u8]) -> Result<usize, PortError>;
    /// The next input report, waiting up to `timeout_ms`; 0 when none came.
    /// An error means the device is gone.
    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, PortError>;
}

#[cfg(not(target_os = "ios"))]
fn hid_error(e: &hidapi::HidError) -> PortError {
    PortError(e.to_string())
}

#[cfg(not(target_os = "ios"))]
impl HidPort for hidapi::HidDevice {
    fn write(&self, report: &[u8]) -> Result<usize, PortError> {
        hidapi::HidDevice::write(self, report).map_err(|e| hid_error(&e))
    }

    fn send_feature_report(&self, report: &[u8]) -> Result<(), PortError> {
        hidapi::HidDevice::send_feature_report(self, report).map_err(|e| hid_error(&e))
    }

    fn get_feature_report(&self, buf: &mut [u8]) -> Result<usize, PortError> {
        hidapi::HidDevice::get_feature_report(self, buf).map_err(|e| hid_error(&e))
    }

    fn get_input_report(&self, buf: &mut [u8]) -> Result<usize, PortError> {
        hidapi::HidDevice::get_input_report(self, buf).map_err(|e| hid_error(&e))
    }

    fn read_timeout(&self, buf: &mut [u8], timeout_ms: i32) -> Result<usize, PortError> {
        hidapi::HidDevice::read_timeout(self, buf, timeout_ms).map_err(|e| hid_error(&e))
    }
}

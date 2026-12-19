//! USB bulk endpoints a driver talks to, the same way whether the device is
//! plugged into the computer or sits behind the bridge box.

use std::time::Duration;

use crate::hid_port::PortError;

pub trait BulkPort {
    /// Starts reading an IN endpoint, for the ports that read only when
    /// asked to (the bridge box); a no-op elsewhere.
    ///
    /// # Errors
    /// When the endpoint cannot be read.
    fn start_reading(&self, _endpoint: u8) -> Result<(), PortError> {
        Ok(())
    }

    /// Sends one transfer to an OUT endpoint.
    ///
    /// # Errors
    /// When the device is gone or does not take it.
    fn write_bulk(&self, endpoint: u8, data: &[u8]) -> Result<(), PortError>;

    /// Reads one transfer from an IN endpoint into `buf`; Ok(0) when nothing
    /// came within `timeout`.
    ///
    /// # Errors
    /// When the device is gone.
    fn read_bulk(
        &self,
        endpoint: u8,
        buf: &mut [u8],
        timeout: Duration,
    ) -> Result<usize, PortError>;
}

#[cfg(not(target_os = "ios"))]
mod local {
    use std::time::Duration;

    use super::BulkPort;
    use crate::hid_port::PortError;

    const WRITE_TIMEOUT: Duration = Duration::from_millis(200);

    impl BulkPort for rusb::DeviceHandle<rusb::GlobalContext> {
        fn write_bulk(&self, endpoint: u8, data: &[u8]) -> Result<(), PortError> {
            rusb::DeviceHandle::write_bulk(self, endpoint, data, WRITE_TIMEOUT)
                .map(drop)
                .map_err(|e| PortError(e.to_string()))
        }

        fn read_bulk(
            &self,
            endpoint: u8,
            buf: &mut [u8],
            timeout: Duration,
        ) -> Result<usize, PortError> {
            match rusb::DeviceHandle::read_bulk(self, endpoint, buf, timeout) {
                Ok(n) => Ok(n),
                Err(rusb::Error::Timeout) => Ok(0),
                Err(e) => Err(PortError(e.to_string())),
            }
        }
    }
}

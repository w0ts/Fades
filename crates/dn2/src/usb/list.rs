// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The supported boxes plugged in, by listing the USB devices: nothing is
//! opened or claimed, so it works whichever driver holds a box (on
//! Windows, the maker's).

use nusb::MaybeFuture;

use super::{BoxId, supported_boxes};

/// Every supported box on USB now. Empty (and logged) when the list cannot
/// be read.
pub fn boxes_on_usb() -> Vec<BoxId> {
    match nusb::list_devices().wait() {
        Ok(devs) => {
            let devs: Vec<nusb::DeviceInfo> = devs.collect();
            supported_boxes(
                devs.iter()
                    .map(|d| (d.vendor_id(), d.product_id(), d.serial_number())),
            )
        }
        Err(e) => {
            log::warn!("Overbridge: cannot list USB devices: {e}");
            Vec::new()
        }
    }
}

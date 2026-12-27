// SPDX-License-Identifier: AGPL-3.0-or-later OR GPL-3.0-or-later
//! The supported boxes plugged in, by listing the USB devices: nothing is
//! opened or claimed, so it works whichever driver holds a box (on
//! Windows, the maker's).

use nusb::MaybeFuture;

use super::{BoxId, fm1, supported_boxes};

/// Every supported box on USB now. Empty (and logged) when the list cannot
/// be read.
pub fn boxes_on_usb() -> Vec<BoxId> {
    match nusb::list_devices().wait() {
        Ok(devs) => {
            let devs: Vec<nusb::DeviceInfo> = devs.collect();
            let mut boxes = supported_boxes(
                devs.iter()
                    .map(|d| (d.vendor_id(), d.product_id(), d.serial_number())),
            );
            boxes.extend(devs.iter().filter_map(fm1_of).map(|f| f.id));
            boxes
        }
        Err(e) => {
            log::warn!("Overbridge: cannot list USB devices: {e}");
            Vec::new()
        }
    }
}

fn fm1_of(d: &nusb::DeviceInfo) -> Option<fm1::Plugged> {
    fm1::found(
        (d.vendor_id(), d.product_id()),
        d.product_string(),
        d.serial_number(),
        d.interfaces().map(|i| (i.class(), i.subclass())),
    )
}

/// The FM-1 `id` on USB now.
pub fn fm1_on_usb(id: &BoxId) -> Option<fm1::Plugged> {
    nusb::list_devices()
        .wait()
        .map_err(|e| log::warn!("FM-1: cannot list USB devices: {e}"))
        .ok()?
        .filter_map(|d| fm1_of(&d))
        .find(|f| f.id.matches(id))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lists only: nothing is opened.
    #[test]
    #[ignore = "needs an FM-1 on USB"]
    fn a_real_fm1_is_listed() {
        let boxes = boxes_on_usb();
        println!("{boxes:?}");
        let fm1 = boxes.iter().find(|b| b.is_fm1()).expect("an FM-1");
        let plugged = fm1_on_usb(fm1).expect("found again by its id");
        println!("{plugged:?}");
        assert!(fm1::is_label(&plugged.label));
    }
}

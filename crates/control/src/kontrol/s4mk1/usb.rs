//! The S4 MK1 plugged into the computer, opened through libusb.

use super::link::INPUT;
use crate::s4mk3::Layout;

pub(crate) type Handle = rusb::DeviceHandle<rusb::GlobalContext>;

#[cfg(target_os = "macos")]
const IN_USE: &str = "in use by another driver (quit the manufacturer's hardware \
     service; see the Controllers page on the website)";
#[cfg(windows)]
const IN_USE: &str = "in use by another driver; it needs the WinUSB driver on its \
     control interface (see the Controllers page on the website)";
#[cfg(not(any(target_os = "macos", windows)))]
const IN_USE: &str = "no permission: install the udev rules \
     (packaging/linux/99-fades.rules) and plug the controller in again";

/// The interface that carries the control endpoints.
fn interface_of(device: &rusb::Device<rusb::GlobalContext>) -> Option<u8> {
    let config = device.active_config_descriptor().ok()?;
    config.interfaces().find_map(|interface| {
        interface.descriptors().find_map(|d| {
            d.endpoint_descriptors()
                .any(|e| e.address() == INPUT)
                .then(|| d.interface_number())
        })
    })
}

/// The device, when it is plugged in; not opened.
pub(crate) fn find(layout: &Layout) -> Option<rusb::Device<rusb::GlobalContext>> {
    crate::usb::exclusive(|| {
        rusb::devices().ok().and_then(|list| {
            list.iter().find(|d| {
                d.device_descriptor().is_ok_and(|desc| {
                    desc.vendor_id() == layout.vendor_id && desc.product_id() == layout.product_id
                })
            })
        })
    })
}

/// Opens the device, or says why it can't be used.
pub(crate) fn open(
    device: &rusb::Device<rusb::GlobalContext>,
) -> Result<(Handle, u8), Option<&'static str>> {
    let interface = interface_of(device).ok_or(Some("its control interface is missing"))?;
    let handle = device.open().map_err(|e| Some(claim_problem(e)))?;
    let _ = handle.set_auto_detach_kernel_driver(true);
    handle
        .claim_interface(interface)
        .map_err(|e| Some(claim_problem(e)))?;
    Ok((handle, interface))
}

fn claim_problem(error: rusb::Error) -> &'static str {
    match error {
        rusb::Error::Access | rusb::Error::Busy => IN_USE,
        #[cfg(windows)]
        rusb::Error::NotSupported | rusb::Error::NotFound => IN_USE,
        _ => "it can't be opened",
    }
}

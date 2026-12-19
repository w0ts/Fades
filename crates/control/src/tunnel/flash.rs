//! Writes new firmware into the bridge box from the desktop: asks the
//! running box to restart into its loader, waits for the loader, writes the
//! blocks and starts the new firmware. Every board looks the same in its
//! loader, so the caller asks the user before calling [`flash`].

use std::time::{Duration, Instant};

use hidapi::{HidApi, HidDevice};

use super::firmware::{self, Image};

const BOX_VENDOR: u16 = 0x16C0;
const LOADER_PRODUCT: u16 = 0x0478;
/// The box's own interface that takes the restart request.
const RESTART_USAGE_PAGE: u16 = 0xFFC9;
const RESTART_REPORT: [u8; 5] = [0, 0xA9, 0x45, 0xC2, 0x6B];
/// The loader erases the whole flash on the first writes.
const FIRST_WRITES: usize = 4;
const ERASE_WAIT: Duration = Duration::from_secs(45);
const WRITE_WAIT: Duration = Duration::from_millis(500);
const LOADER_WAIT: Duration = Duration::from_secs(10);
/// How long a board that is not a box yet is waited for, while the user
/// presses its button.
const BUTTON_WAIT: Duration = Duration::from_secs(120);

/// How far a flash went, for a progress bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Restarting,
    /// No box answered: waiting for the user to press the board's button.
    PressButton,
    /// The block just written, of all of them.
    Writing(usize, usize),
    Starting,
}

/// Whether a box in its loader is plugged in now.
#[must_use]
pub fn loader_present(api: &HidApi) -> bool {
    api.device_list()
        .any(|d| d.vendor_id() == BOX_VENDOR && d.product_id() == LOADER_PRODUCT)
}

/// Asks a running box to restart into its loader; false when no box was
/// found. The box may restart before it acknowledges, so a failed send is
/// not a refusal: waiting for the loader tells.
#[must_use]
pub fn request_restart(api: &HidApi) -> bool {
    let boxes: Vec<_> = api
        .device_list()
        .filter(|d| d.vendor_id() == BOX_VENDOR && d.usage_page() == RESTART_USAGE_PAGE)
        .collect();
    for d in &boxes {
        if let Ok(dev) = d.open_device(api) {
            drop(dev.send_feature_report(&RESTART_REPORT));
        }
    }
    !boxes.is_empty()
}

fn wait_for_loader(api: &mut HidApi, wait: Duration) -> Result<HidDevice, String> {
    let until = Instant::now() + wait;
    loop {
        drop(api.refresh_devices());
        if loader_present(api)
            && let Ok(device) = api.open(BOX_VENDOR, LOADER_PRODUCT)
        {
            return Ok(device);
        }
        if Instant::now() > until {
            return Err("the board did not start its loader: press the button on the board".into());
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Writes one block, retrying while the loader is busy (it does not answer
/// while it erases or writes the flash).
fn write(device: &HidDevice, data: &[u8], wait: Duration) -> Result<(), String> {
    let mut report = Vec::with_capacity(data.len() + 1);
    report.push(0);
    report.extend_from_slice(data);
    let until = Instant::now() + wait;
    loop {
        match device.write(&report) {
            Ok(_) => return Ok(()),
            Err(e) if Instant::now() > until => {
                return Err(format!("the loader stopped answering: {e}"));
            }
            Err(_) => std::thread::sleep(Duration::from_millis(10)),
        }
    }
}

/// Flashes `hex` into the box: a running one is restarted into its loader
/// first; one already in its loader is written at once; with neither, the
/// user's press of the board's button is waited for.
///
/// # Errors
/// When the file is not a firmware for the box, no box is found, or the
/// loader stops answering.
pub fn flash(hex: &str, mut progress: impl FnMut(Step)) -> Result<(), String> {
    let image = Image::from_hex(hex).map_err(|e| e.to_string())?;
    let writes = image.writes();
    let mut api = HidApi::new().map_err(|e| e.to_string())?;
    let mut wait = LOADER_WAIT;
    if !loader_present(&api) {
        progress(Step::Restarting);
        if !request_restart(&api) {
            progress(Step::PressButton);
            wait = BUTTON_WAIT;
        }
    }
    let device = wait_for_loader(&mut api, wait)?;
    for (i, block) in writes.iter().enumerate() {
        let wait = if i < FIRST_WRITES {
            ERASE_WAIT
        } else {
            WRITE_WAIT
        };
        write(&device, block, wait)?;
        progress(Step::Writing(i + 1, writes.len()));
    }
    progress(Step::Starting);
    // The loader restarts the board as soon as it takes this write, so it
    // may not get to answer it.
    drop(write(&device, &firmware::boot(), WRITE_WAIT));
    Ok(())
}

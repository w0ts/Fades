//! Boards that can become a bridge box, as they show up on the computer's
//! USB: a board in its loader, or a Teensy 4.1 running other firmware.
//! A box running our firmware is found through its tunnel port instead.

/// A board Fades can install the bridge box firmware on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Board {
    /// A board waiting in its loader.
    Loader,
    /// A Teensy 4.1 running other firmware: its button takes it to the loader.
    Teensy41,
}

const VENDOR: u16 = 0x16C0;
const LOADER: u16 = 0x0478;
/// Our own box.
const BOX: u16 = 0x0485;
/// The product ids the board's usual firmware types use.
const FIRMWARE_PRODUCTS: std::ops::RangeInclusive<u16> = 0x0476..=0x04D9;
/// The device release a Teensy 4.1 reports with its usual firmware types.
const TEENSY41_RELEASE: u16 = 0x0280;

/// What a USB device is, from its descriptor.
#[must_use]
pub fn classify(vendor: u16, product: u16, release: u16) -> Option<Board> {
    if vendor != VENDOR || product == BOX {
        return None;
    }
    if product == LOADER {
        return Some(Board::Loader);
    }
    (FIRMWARE_PRODUCTS.contains(&product) && release == TEENSY41_RELEASE).then_some(Board::Teensy41)
}

/// The boards plugged in now, without repeats.
#[cfg(not(target_os = "ios"))]
#[must_use]
pub fn plugged_in() -> Vec<Board> {
    let Ok(devices) = rusb::devices() else {
        return Vec::new();
    };
    let mut boards: Vec<Board> = devices
        .iter()
        .filter_map(|d| d.device_descriptor().ok())
        .filter_map(|d| {
            let v = d.device_version();
            let release = (u16::from(v.major()) << 8)
                | (u16::from(v.minor()) << 4)
                | u16::from(v.sub_minor());
            classify(d.vendor_id(), d.product_id(), release)
        })
        .collect();
    boards.sort_by_key(|b| *b as u8);
    boards.dedup();
    boards
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_teensy_41_with_other_firmware_or_in_its_loader_is_a_board() {
        assert_eq!(classify(0x16C0, 0x0483, 0x0280), Some(Board::Teensy41));
        assert_eq!(classify(0x16C0, 0x0478, 0x0000), Some(Board::Loader));
    }

    #[test]
    fn our_box_other_models_and_other_makers_are_not() {
        assert_eq!(classify(0x16C0, 0x0485, 0x0280), None, "already a box");
        assert_eq!(classify(0x16C0, 0x0483, 0x0279), None, "a Teensy 4.0");
        assert_eq!(classify(0x17CC, 0x1310, 0x0280), None);
        assert_eq!(classify(0x16C0, 0x05DC, 0x0280), None, "another product");
    }
}

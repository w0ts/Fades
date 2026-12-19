use super::*;

fn record(kind: u8, at: u16, data: &[u8]) -> String {
    let len = u8::try_from(data.len()).unwrap();
    let mut bytes = vec![len, (at >> 8) as u8, at as u8, kind];
    bytes.extend_from_slice(data);
    let sum = bytes.iter().fold(0u8, |a, b| a.wrapping_add(*b));
    bytes.push(sum.wrapping_neg());
    bytes.iter().fold(String::from(":"), |mut out, b| {
        use std::fmt::Write;
        write!(out, "{b:02X}").unwrap();
        out
    })
}

fn file(lines: &[String]) -> String {
    let mut all = lines.join("\n");
    all.push_str("\n:00000001FF\n");
    all
}

#[test]
fn data_at_the_flash_address_lands_at_the_start_of_the_image() {
    let text = file(&[record(4, 0, &[0x60, 0x00]), record(0, 0x0010, &[1, 2, 3])]);
    let image = Image::from_hex(&text).unwrap();
    let writes = image.writes();
    assert_eq!(writes.len(), 1);
    assert_eq!(&writes[0][..3], &[0, 0, 0]);
    assert_eq!(
        &writes[0][BLOCK_HEADER + 0x10..BLOCK_HEADER + 0x13],
        &[1, 2, 3]
    );
    assert_eq!(writes[0][BLOCK_HEADER], 0xFF);
}

#[test]
fn only_blocks_with_data_are_written_after_the_first() {
    let text = file(&[
        record(4, 0, &[0x60, 0x00]),
        record(0, 0x0000, &[9]),
        record(4, 0, &[0x60, 0x01]),
        record(0, 0x0400, &[7]),
    ]);
    let writes = Image::from_hex(&text).unwrap().writes();
    assert_eq!(writes.len(), 2);
    assert_eq!(&writes[1][..3], &[0x00, 0x04, 0x01]);
    assert_eq!(writes[1][BLOCK_HEADER], 7);
}

#[test]
fn a_block_the_file_fills_with_blank_bytes_is_skipped() {
    let text = file(&[
        record(4, 0, &[0x60, 0x00]),
        record(0, 0x0000, &[1]),
        record(0, 0x0800, &[0xFF, 0xFF]),
    ]);
    assert_eq!(Image::from_hex(&text).unwrap().writes().len(), 1);
}

#[test]
fn the_first_block_is_always_written_to_erase_the_flash() {
    let text = file(&[record(4, 0, &[0x60, 0x00]), record(0, 0x1000, &[5])]);
    let writes = Image::from_hex(&text).unwrap().writes();
    assert_eq!(writes.len(), 2);
    assert_eq!(&writes[0][..3], &[0, 0, 0]);
}

#[test]
fn bad_files_are_refused_with_the_line() {
    let mut bad = record(0, 0, &[1, 2]);
    bad.replace_range(bad.len() - 2.., "00");
    assert_eq!(Image::from_hex(&file(&[bad])), Err(HexError::Checksum(1)));
    assert_eq!(Image::from_hex("hello"), Err(HexError::Malformed(1)));
    assert_eq!(Image::from_hex(":00000001FF"), Err(HexError::Empty));
    let far = file(&[record(4, 0, &[0x61, 0x00]), record(0, 0, &[1])]);
    assert_eq!(Image::from_hex(&far), Err(HexError::OutOfRange(2)));
}

#[test]
fn the_boot_write_carries_the_all_ones_address() {
    let b = boot();
    assert_eq!(b.len(), BLOCK_HEADER + BLOCK_SIZE);
    assert_eq!(&b[..4], &[0xFF, 0xFF, 0xFF, 0]);
}

#[test]
fn the_built_firmware_reads_when_present() {
    let path = std::env::var_os("FADES_BRIDGE_HEX");
    let Some(path) = path else { return };
    let text = std::fs::read_to_string(path).unwrap();
    let writes = Image::from_hex(&text).unwrap().writes();
    assert!(writes.len() > 10);
}

#[test]
fn the_bundled_firmware_reads_and_its_version_is_the_sources() {
    let image = Image::from_hex(BUNDLED_HEX).expect("the bundled HEX file");
    assert!(image.writes().len() > 10);
    let main = include_str!("../../../../firmware/bridge/teensy/tunnel_teensy/main.cpp");
    let define = |name: &str| -> u8 {
        let line = main
            .lines()
            .find(|l| l.starts_with(&format!("#define {name} ")))
            .unwrap_or_else(|| panic!("{name} in main.cpp"));
        line.rsplit(' ').next().unwrap().parse().unwrap()
    };
    assert_eq!(
        [define("FW_MAJOR"), define("FW_MINOR"), define("FW_PATCH")],
        BUNDLED_VERSION,
        "rebuild firmware/bridge/release with RELEASE=1 teensy/build.sh and bump BUNDLED_VERSION"
    );
}

#[test]
fn an_older_box_is_offered_the_bundled_firmware() {
    assert_eq!(offer([0, 0, 0]), Offer::Update);
    assert_eq!(offer(BUNDLED_VERSION), Offer::Current);
    assert_eq!(offer([9, 0, 0]), Offer::Newer);
}

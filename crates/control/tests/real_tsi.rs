#[test]
#[ignore = "needs FADES_TSI pointing to a copy of a real .tsi file"]
fn imports_real_settings() {
    let path = fades_formats::env::var("FADES_TSI").expect("FADES_TSI not set");
    let tsi = fades_formats::tsi::Tsi::from_path(path).unwrap();
    for device in &tsi.devices {
        let r = fades_control::tsi_import::import(device);
        eprintln!(
            "{}: {} imported, {} skipped",
            device.name,
            r.mappings.len(),
            r.skipped
        );
        for m in &r.mappings {
            eprintln!(
                "  {:<14} {:<26} {:?}{}",
                m.input.to_string(),
                m.action.label(),
                m.interaction,
                if m.invert { " (inverted)" } else { "" }
            );
        }
    }
}

/// Lists the entries that do not import, with what they hold, to see which
/// actions are still missing.
#[test]
#[ignore = "needs FADES_TSI pointing to a copy of a real .tsi file"]
fn lists_what_does_not_import() {
    let path = fades_formats::env::var("FADES_TSI").expect("FADES_TSI not set");
    let tsi = fades_formats::tsi::Tsi::from_path(path).unwrap();
    for device in &tsi.devices {
        for m in &device.mappings {
            let alone = fades_formats::tsi::Device {
                mappings: vec![m.clone()],
                ..device.clone()
            };
            if fades_control::tsi_import::import(&alone).skipped > 0 {
                eprintln!(
                    "{}: command {} control {:?} interaction {} assignment {} value {} out {} comment {:?}",
                    device.name,
                    m.command,
                    m.control,
                    m.interaction,
                    m.assignment,
                    m.value,
                    m.output,
                    m.comment
                );
            }
        }
    }
}

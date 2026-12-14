include!("src/build_date.rs");

fn main() {
    #[cfg(windows)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("icon/fades.ico");
        res.compile().expect("embed Windows icon");
    }
    build_date();
}

/// `FADES_BUILD_DATE` for the About box: the day of the build, or the one
/// `SOURCE_DATE_EPOCH` names (a reproducible build).
fn build_date() {
    println!("cargo:rerun-if-env-changed=SOURCE_DATE_EPOCH");
    // Without these the date would stay the first build's.
    for path in ["build.rs", "Cargo.toml", "src"] {
        println!("cargo:rerun-if-changed={path}");
    }
    let seconds = std::env::var("SOURCE_DATE_EPOCH")
        .ok()
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or_else(|| {
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
        });
    println!("cargo:rustc-env=FADES_BUILD_DATE={}", date_of(seconds));
}

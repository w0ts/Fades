//! Which of a release's files is this system's installer, and the SHA-256
//! published next to it.

use super::Asset;

/// The systems the releases carry installers for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Platform {
    Mac,
    Windows,
    Linux,
}

impl Platform {
    /// The system this copy runs on, when the releases carry an installer
    /// for it.
    pub fn current() -> Option<Self> {
        if cfg!(target_os = "macos") {
            Some(Self::Mac)
        } else if cfg!(all(windows, target_arch = "x86_64")) {
            Some(Self::Windows)
        } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
            Some(Self::Linux)
        } else {
            None
        }
    }

    /// The end of its installer's name (the release workflow's platform,
    /// architecture and format).
    fn suffix(self) -> &'static str {
        match self {
            Self::Mac => "apple_universal.dmg",
            Self::Windows => "windows_x86_64.exe",
            Self::Linux => "linux_x86_64.AppImage",
        }
    }

    /// Whether the app installs its updates itself there (elsewhere the
    /// notice links to the release only).
    pub fn installs(self) -> bool {
        matches!(self, Self::Mac | Self::Windows)
    }
}

/// The name of the installer of `version` for `platform`:
/// `Fades_1.2.3_apple_universal.dmg`.
pub fn installer_name(prefix: &str, version: &str, platform: Platform) -> String {
    format!("{prefix}_{version}_{}", platform.suffix())
}

/// The name of the add-on's file of `version` for this system and kind of Mac:
/// `Name_1.2.3_apple_arm64.dylib`, `Name_1.2.3_windows_x86_64.dll`. An add-on may have none
/// for Intel Macs.
pub fn addon_name(prefix: &str, version: &str) -> String {
    let system = if cfg!(windows) { "windows" } else { "apple" };
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x86_64"
    };
    format!(
        "{prefix}_{version}_{system}_{arch}.{}",
        crate::addon::files::EXTENSION
    )
}

/// The installer called `name` and its `.sha256` file, when the release has
/// both.
pub fn pick<'a>(assets: &'a [Asset], name: &str) -> Option<(&'a Asset, &'a Asset)> {
    let sums = format!("{name}.sha256");
    let installer = assets.iter().find(|a| a.name == name)?;
    let sums = assets.iter().find(|a| a.name == sums)?;
    Some((installer, sums))
}

/// The SHA-256 of `name` in a `.sha256` file (`<hex>  <name>`, as
/// `sha256sum` and `shasum -a 256` write it).
pub fn parse_sha256(text: &str, name: &str) -> Result<[u8; 32], String> {
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .ok_or("the checksum file is empty")?;
    let mut fields = line.split_whitespace();
    let hex = fields.next().unwrap_or_default();
    match fields.next().map(|n| n.trim_start_matches('*')) {
        Some(named) if named == name => {}
        Some(other) => return Err(format!("the checksum file is for {other}, not {name}")),
        None => return Err("the checksum file names no file".into()),
    }
    from_hex(hex).ok_or_else(|| "the checksum file holds no SHA-256".into())
}

fn from_hex(hex: &str) -> Option<[u8; 32]> {
    if hex.len() != 64 || !hex.is_ascii() {
        return None;
    }
    let mut out = [0; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asset(id: u64, name: &str) -> Asset {
        Asset {
            id,
            name: name.into(),
            size: 10,
        }
    }

    #[test]
    fn each_system_gets_its_own_installer_and_never_another_editions() {
        let assets = [
            asset(1, "Fades_0.0.2_apple_universal.dmg"),
            asset(2, "Fades_0.0.2_apple_universal.dmg.sha256"),
            asset(3, "Fades_0.0.2_windows_x86_64.exe"),
            asset(4, "Fades_0.0.2_windows_x86_64.exe.sha256"),
            asset(5, "Fades-Plus_0.0.2_apple_universal.dmg"),
            asset(6, "Fades-Plus_0.0.2_apple_universal.dmg.sha256"),
            asset(7, "Fades_0.0.2_linux_x86_64.AppImage"),
        ];
        let mac = installer_name("Fades", "0.0.2", Platform::Mac);
        assert_eq!(mac, "Fades_0.0.2_apple_universal.dmg");
        let (installer, sums) = pick(&assets, &mac).unwrap();
        assert_eq!((installer.id, sums.id), (1, 2));
        let plus = installer_name("Fades-Plus", "0.0.2", Platform::Mac);
        assert_eq!(
            pick(&assets, &plus).map(|(i, s)| (i.id, s.id)),
            Some((5, 6))
        );
        let win = installer_name("Fades", "0.0.2", Platform::Windows);
        assert_eq!(pick(&assets, &win).map(|(i, _)| i.id), Some(3));
        let linux = installer_name("Fades", "0.0.2", Platform::Linux);
        assert_eq!(pick(&assets, &linux), None, "no checksum, no installer");
        let other = installer_name("Fades", "0.0.3", Platform::Mac);
        assert_eq!(pick(&assets, &other), None);
        assert!(Platform::Mac.installs() && Platform::Windows.installs());
        assert!(!Platform::Linux.installs());
    }

    #[test]
    #[cfg(all(windows, target_arch = "x86_64"))]
    fn an_addons_file_on_windows_is_no_installer() {
        let name = addon_name("Extra", "0.0.2");
        assert_eq!(name, "Extra_0.0.2_windows_x86_64.dll");
        assert_ne!(name, installer_name("Extra", "0.0.2", Platform::Windows));
    }

    #[test]
    fn the_checksum_file_must_name_the_installer() {
        let hex = "ab".repeat(32);
        let name = "Fades_0.0.2_apple_universal.dmg";
        assert_eq!(
            parse_sha256(&format!("{hex}  {name}\n"), name),
            Ok([0xab; 32])
        );
        assert_eq!(
            parse_sha256(&format!("\n{hex} *{name}"), name),
            Ok([0xab; 32])
        );
        assert!(parse_sha256(&format!("{hex}  other.dmg"), name).is_err());
        assert!(parse_sha256(&hex, name).is_err());
        assert!(parse_sha256(&format!("{}  {name}", "ab".repeat(31)), name).is_err());
        assert!(parse_sha256(&format!("{}zz  {name}", "ab".repeat(31)), name).is_err());
        assert!(parse_sha256(&format!("{}é  {name}", "a".repeat(62)), name).is_err());
        assert!(parse_sha256("", name).is_err());
    }
}

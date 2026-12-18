//! The app's code as one library, shared by the Mac app and its add-ons (`Cargo.toml`).
//!
//! An add-on is a `cdylib` that links to this one, built from the same sources with the
//! same compiler ([`BUILD`]), and says what it is with [`addon!`].
#![cfg(target_os = "macos")]

pub use fades_app;

/// This build: the version, the sources and the compiler. An add-on of another build does
/// not open.
pub const BUILD: &str = env!("FADES_BUILD");

/// The name of the function an add-on's library gives the app.
pub const ENTRY: &[u8] = b"fades_addon";

/// Makes a library an add-on: its name and version, where its files for other builds are
/// (`fades_app::addon::mark::mark`) and the function that makes it.
#[macro_export]
macro_rules! addon {
    ($name:expr, $version:expr, $origin:expr, $make:path) => {
        #[used]
        #[unsafe(no_mangle)]
        pub static FADES_ADDON_MARK: [u8; $crate::fades_app::addon::mark::LEN] =
            $crate::fades_app::addon::mark::mark($name, $version, $crate::BUILD, $origin);

        #[unsafe(no_mangle)]
        pub fn fades_addon() -> Box<dyn $crate::fades_app::addon::Addon> {
            $make()
        }
    };
}

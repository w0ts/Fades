//! The Mac app's executable: the app, from the library it shares with its add-ons.

#[cfg(target_os = "macos")]
mod open {
    use std::path::Path;

    use fades_shared::fades_app::addon::Addon;
    use libloading::os::unix::{Library, RTLD_LOCAL, RTLD_NOW};

    /// Opens the add-on in the library at `path`. The caller has read its mark: it is made
    /// for this very build.
    #[allow(
        unsafe_code,
        reason = "the only way to open a library; the app checks its mark and asks first"
    )]
    pub fn addon(path: &Path) -> Result<Box<dyn Addon>, String> {
        // SAFETY: the person trusts this file, and what it runs as it opens, like the app.
        // Every function it needs is looked up now, so one that does not fit fails here.
        let library = unsafe { Library::open(Some(path), RTLD_NOW | RTLD_LOCAL) }
            .map_err(|e| format!("{e:?}"))?;
        // SAFETY: the mark names this build, whose `addon!` gives the entry this very type.
        let make = unsafe { library.get::<fn() -> Box<dyn Addon>>(fades_shared::ENTRY) }
            .map_err(|e| format!("{e:?}"))?;
        let addon = make();
        // Its code stays for as long as the app runs.
        std::mem::forget(library);
        Ok(addon)
    }
}

#[cfg(target_os = "macos")]
fn main() -> eframe::Result {
    fades_shared::fades_app::run_opening(fades_shared::fades_app::addon::files::Opener {
        build: fades_shared::BUILD,
        open: open::addon,
    })
}

#[cfg(not(target_os = "macos"))]
fn main() {}

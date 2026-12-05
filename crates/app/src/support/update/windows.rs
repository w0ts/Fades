//! Windows: the release's `.exe` is the packager's NSIS installer. It
//! installs over the copy in place without a question when run with `/S`
//! (silent), skips the desktop shortcut the user may have removed with
//! `/NS`, and starts the app again when done with `/R`. It installs for the
//! current user (no administrator rights). It runs once the app has quit:
//! a hidden PowerShell waits for this process, then starts it.

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use super::mac::{BUILD_FOLDER, in_build_folder};

pub const NOT_INSTALLED: &str = "this copy was not installed by the installer.";

/// The installer's switches: silent, no new shortcuts, start the app after.
pub const SWITCHES: [&str; 3] = ["/S", "/NS", "/R"];

/// Why the copy at `exe` cannot be updated by the installer, if it cannot;
/// `has_uninstaller`: the installer's `uninstall.exe` sits next to it.
pub fn refusal(exe: &Path, has_uninstaller: bool) -> Option<&'static str> {
    if in_build_folder(&exe.to_string_lossy()) {
        Some(BUILD_FOLDER)
    } else if !has_uninstaller {
        Some(NOT_INSTALLED)
    } else {
        None
    }
}

/// Whether the running copy is one the installer put there.
pub fn eligibility() -> Result<(), &'static str> {
    let exe = std::env::current_exe().map_err(|_| NOT_INSTALLED)?;
    let uninstaller = exe.with_file_name("uninstall.exe");
    refusal(&exe, uninstaller.is_file()).map_or(Ok(()), Err)
}

/// What runs once the app has quit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Run {
    pub installer: PathBuf,
    pub pid: u32,
}

/// A text in PowerShell's single quotes.
fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// PowerShell's arguments: wait for the app to quit, then start the
/// installer with [`SWITCHES`].
pub fn command(run: &Run) -> Vec<String> {
    let switches: Vec<String> = SWITCHES.iter().map(|s| quoted(s)).collect();
    let script = format!(
        "Wait-Process -Id {} -ErrorAction SilentlyContinue; Start-Process -FilePath {} -ArgumentList {}",
        run.pid,
        quoted(&run.installer.to_string_lossy()),
        switches.join(",")
    );
    [
        "-NoProfile",
        "-NonInteractive",
        "-WindowStyle",
        "Hidden",
        "-Command",
        &script,
    ]
    .map(str::to_owned)
    .to_vec()
}

/// The downloaded and checked installer, ready to run after the app quits.
pub fn prepare(installer: &Path) -> Result<Run, String> {
    eligibility().map_err(|r| crate::i18n::tr(r).to_owned())?;
    Ok(Run {
        installer: installer.to_owned(),
        pid: std::process::id(),
    })
}

/// Starts the waiting PowerShell, without a window; it outlives the app.
pub fn spawn(run: &Run) -> std::io::Result<()> {
    let mut waiter = Command::new("powershell.exe");
    waiter
        .args(command(run))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        waiter.creation_flags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW);
    }
    waiter.spawn().map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_copy_the_installer_put_there_is_updated() {
        let installed = Path::new(r"C:\Users\o'neil\AppData\Local\Fades\Fades.exe");
        assert_eq!(refusal(installed, true), None);
        assert_eq!(refusal(installed, false), Some(NOT_INSTALLED));
        let built = Path::new(r"C:\src\Fades\target\release\Fades.exe");
        assert_eq!(refusal(built, true), Some(BUILD_FOLDER));
    }

    #[test]
    fn the_installer_runs_silently_once_the_app_has_quit_and_starts_it_again() {
        let run = Run {
            installer:
                r"C:\Users\o'neil\AppData\Roaming\Fades\Updates\Fades_0.0.2_windows_x86_64.exe"
                    .into(),
            pid: 4242,
        };
        let args = command(&run);
        assert_eq!(
            args[..5],
            [
                "-NoProfile",
                "-NonInteractive",
                "-WindowStyle",
                "Hidden",
                "-Command"
            ]
        );
        assert_eq!(
            args[5],
            "Wait-Process -Id 4242 -ErrorAction SilentlyContinue; \
             Start-Process -FilePath 'C:\\Users\\o''neil\\AppData\\Roaming\\Fades\\Updates\\Fades_0.0.2_windows_x86_64.exe' \
             -ArgumentList '/S','/NS','/R'"
        );
    }
}

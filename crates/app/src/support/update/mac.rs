//! macOS: the update is the app bundle inside the release's disk image. It
//! is checked (a valid signature, the same team and identifier as the
//! running app), copied next to the running bundle, and once the app has
//! quit a detached helper ([`SCRIPT`]) swaps the two and starts it again.
//! Only a real installed bundle in a folder the user can write updates
//! itself; any other copy gets the release's page.

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The helper that swaps the bundles after the app has quit.
pub const SCRIPT: &str = include_str!("swap.sh");

pub const NOT_A_BUNDLE: &str = "this copy does not run from an app bundle.";
pub const BUILD_FOLDER: &str = "this copy runs from a build folder.";
pub const TRANSLOCATED: &str =
    "macOS runs this copy from a read-only place: move it to the Applications folder first.";
pub const READ_ONLY: &str = "this copy cannot write to the folder it is in.";
const NOT_SIGNED: &str =
    "this copy is not signed by its developer, so the update cannot be checked against it.";

/// The bundle `exe` runs from: `<bundle>.app/Contents/MacOS/<exe>`.
pub fn bundle_of(exe: &Path) -> Option<PathBuf> {
    let macos = exe.parent()?;
    let contents = macos.parent()?;
    let bundle = contents.parent()?;
    let is_app = bundle
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));
    (macos.file_name()? == "MacOS" && contents.file_name()? == "Contents" && is_app)
        .then(|| bundle.to_owned())
}

/// Whether `path` lies in a Cargo build folder (a `target` folder).
pub fn in_build_folder(path: &str) -> bool {
    path.split(['/', '\\'])
        .any(|part| part.eq_ignore_ascii_case("target"))
}

/// Why the bundle at `bundle` cannot replace itself, if it cannot;
/// `writable`: whether its folder takes new files.
pub fn refusal(bundle: &Path, writable: bool) -> Option<&'static str> {
    let path = bundle.to_string_lossy();
    if in_build_folder(&path) {
        Some(BUILD_FOLDER)
    } else if path.contains("/AppTranslocation/") {
        Some(TRANSLOCATED)
    } else if !writable {
        Some(READ_ONLY)
    } else {
        None
    }
}

/// Whether a file can be made in `dir` (tried, not guessed).
fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".fades-update-probe-{}", std::process::id()));
    let made = std::fs::File::create(&probe).is_ok();
    let _ = std::fs::remove_file(&probe);
    made
}

/// The running bundle, when it can replace itself; else why not.
pub fn eligibility() -> Result<PathBuf, &'static str> {
    let exe = std::env::current_exe().map_err(|_| NOT_A_BUNDLE)?;
    let bundle = bundle_of(&exe).ok_or(NOT_A_BUNDLE)?;
    let folder = bundle.parent().ok_or(NOT_A_BUNDLE)?;
    match refusal(&bundle, writable(folder)) {
        Some(reason) => Err(reason),
        None => Ok(bundle),
    }
}

/// Who signed a bundle, as `codesign -dv` tells it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Signature {
    pub identifier: Option<String>,
    /// `None` when not signed with a developer's certificate (ad hoc).
    pub team: Option<String>,
}

/// The signature in `codesign -dv --verbose=2`'s report.
pub fn signature(report: &str) -> Signature {
    let field = |name: &str| {
        report
            .lines()
            .find_map(|l| l.strip_prefix(name))
            .map(str::trim)
            .filter(|v| !v.is_empty() && *v != "not set")
            .map(str::to_owned)
    };
    Signature {
        identifier: field("Identifier="),
        team: field("TeamIdentifier="),
    }
}

/// Whether `update` comes from the same developer as `running`, and is the
/// same app.
pub fn same_publisher(running: &Signature, update: &Signature) -> Result<(), String> {
    let Some(team) = &running.team else {
        return Err(NOT_SIGNED.into());
    };
    if update.team.as_ref() != Some(team) {
        return Err(
            "the update is not signed by the same developer: nothing was installed.".into(),
        );
    }
    if update.identifier != running.identifier {
        return Err("the update is another app: nothing was installed.".into());
    }
    Ok(())
}

/// Where the update and the old copy go, around the bundle at `bundle`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    /// The update, copied next to the bundle (same volume: the swap is a
    /// rename).
    pub update: PathBuf,
    /// The old copy while the update moves in.
    pub aside: PathBuf,
    /// The old copy, once replaced: the Trash.
    pub trash: PathBuf,
    /// The old copy when the Trash cannot take it.
    pub keep: PathBuf,
}

pub fn places(bundle: &Path, version: &str, home: &Path, work: &Path) -> Places {
    let name = bundle
        .file_name()
        .map_or_else(|| "App.app".into(), |n| n.to_string_lossy().into_owned());
    let stem = name.strip_suffix(".app").unwrap_or(&name);
    let beside = |n: String| bundle.with_file_name(n);
    let old = format!("{stem} {version}.app");
    Places {
        update: beside(format!(".{name}.update")),
        aside: beside(format!(".{name}.previous")),
        trash: home.join(".Trash").join(&old),
        keep: work.join("Previous").join(old),
    }
}

/// What runs once the app has quit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Swap {
    pub script: PathBuf,
    pub pid: u32,
    pub app: PathBuf,
    pub places: Places,
    pub log: PathBuf,
}

/// The helper's arguments (`/bin/sh <these>`), `opener` starting the app.
pub fn command(swap: &Swap, opener: &str) -> Vec<OsString> {
    let p = &swap.places;
    vec![
        swap.script.clone().into(),
        swap.pid.to_string().into(),
        swap.app.clone().into(),
        p.update.clone().into(),
        p.aside.clone().into(),
        p.trash.clone().into(),
        p.keep.clone().into(),
        opener.into(),
        swap.log.clone().into(),
    ]
}

/// Starts the helper, detached: it outlives the app.
pub fn spawn(swap: &Swap) -> std::io::Result<()> {
    let mut helper = Command::new("/bin/sh");
    helper
        .args(command(swap, "/usr/bin/open"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        helper.process_group(0);
    }
    helper.spawn().map(drop)
}

/// Runs a system tool; its report (both outputs) or why it failed.
fn tool(program: &str, args: &[&std::ffi::OsStr]) -> Result<String, String> {
    let out = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("{program}: {e}"))?;
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    if out.status.success() {
        Ok(report)
    } else {
        Err(format!("{program} failed: {}", report.trim()))
    }
}

fn signature_of(bundle: &Path) -> Result<Signature, String> {
    tool(
        "/usr/bin/codesign",
        &["-dv".as_ref(), "--verbose=2".as_ref(), bundle.as_os_str()],
    )
    .map(|report| signature(&report))
}

/// Whether the bundle's signature holds (every file as signed).
fn verify(bundle: &Path) -> Result<(), String> {
    tool(
        "/usr/bin/codesign",
        &[
            "--verify".as_ref(),
            "--deep".as_ref(),
            "--strict".as_ref(),
            bundle.as_os_str(),
        ],
    )
    .map(drop)
    .map_err(|e| format!("the update's signature does not hold ({e}): nothing was installed."))
}

/// The one app bundle at the top of a mounted disk image.
fn app_in(mount: &Path) -> Result<PathBuf, String> {
    let entries = std::fs::read_dir(mount).map_err(|e| e.to_string())?;
    let apps: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "app"))
        .collect();
    match apps.as_slice() {
        [app] => Ok(app.clone()),
        _ => Err("the disk image does not hold one app: nothing was installed.".into()),
    }
}

/// Checks the update in the mounted image and copies it next to `bundle`.
fn stage(mount: &Path, running: &Signature, places: &Places) -> Result<(), String> {
    let app = app_in(mount)?;
    verify(&app)?;
    same_publisher(running, &signature_of(&app)?)?;
    for old in [&places.update, &places.aside] {
        if old.exists() {
            std::fs::remove_dir_all(old).map_err(|e| format!("{}: {e}", old.display()))?;
        }
    }
    tool(
        "/usr/bin/ditto",
        &[app.as_os_str(), places.update.as_os_str()],
    )?;
    verify(&places.update)
}

/// Readies the update in `dmg` (downloaded and checked) to replace the
/// running bundle; `work` holds the download and the helper.
pub fn prepare(dmg: &Path, work: &Path) -> Result<Swap, String> {
    let bundle = eligibility().map_err(|r| crate::i18n::tr(r).to_owned())?;
    let running = signature_of(&bundle)?;
    if running.team.is_none() {
        return Err(crate::i18n::tr(NOT_SIGNED).to_owned());
    }
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .ok_or("no home folder")?;
    let places = places(&bundle, super::super::version(), &home, work);
    let mount = work.join("mount");
    std::fs::create_dir_all(&mount).map_err(|e| e.to_string())?;
    tool(
        "/usr/bin/hdiutil",
        &[
            "attach".as_ref(),
            "-nobrowse".as_ref(),
            "-readonly".as_ref(),
            "-noautoopen".as_ref(),
            "-mountpoint".as_ref(),
            mount.as_os_str(),
            dmg.as_os_str(),
        ],
    )?;
    let staged = stage(&mount, &running, &places);
    if let Err(e) = tool("/usr/bin/hdiutil", &["detach".as_ref(), mount.as_os_str()]) {
        log::warn!("update: {e}; detaching by force");
        let force = ["detach".as_ref(), "-force".as_ref(), mount.as_os_str()];
        if let Err(e) = tool("/usr/bin/hdiutil", &force) {
            log::warn!("update: {e}");
        }
    }
    if staged.is_err() && places.update.exists() {
        let _ = std::fs::remove_dir_all(&places.update);
    }
    staged?;
    let _ = std::fs::remove_file(dmg);
    let script = work.join("swap.sh");
    std::fs::write(&script, SCRIPT).map_err(|e| e.to_string())?;
    Ok(Swap {
        script,
        pid: std::process::id(),
        app: bundle,
        places,
        log: work.join(super::install::SWAP_LOG),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_installed_bundle_replaces_itself() {
        let exe = Path::new("/Applications/Fades.app/Contents/MacOS/Fades");
        let bundle = bundle_of(exe).unwrap();
        assert_eq!(bundle, Path::new("/Applications/Fades.app"));
        assert_eq!(refusal(&bundle, true), None);
        assert_eq!(refusal(&bundle, false), Some(READ_ONLY));
        assert_eq!(bundle_of(Path::new("/x/target/release/Fades")), None);
        assert_eq!(
            bundle_of(Path::new("/x/Fades.app/Contents/Resources/Fades")),
            None
        );
        let built = Path::new("/Users/u/Fades/target/packages/Fades.app");
        assert_eq!(refusal(built, true), Some(BUILD_FOLDER));
        let moved = Path::new("/private/var/folders/x/AppTranslocation/1-2/d/Fades.app");
        assert_eq!(refusal(moved, true), Some(TRANSLOCATED));
        assert_eq!(refusal(Path::new("/Users/u/Apps/Fades.app"), true), None);
        assert!(in_build_folder(r"C:\src\Fades\target\release\Fades.exe"));
        assert!(!in_build_folder("/Applications/Targets/Fades.app"));
    }

    const REPORT: &str = "Executable=/Applications/Fades.app/Contents/MacOS/Fades\n\
        Identifier=com.w0ts.fades\nFormat=app bundle with Mach-O universal (x86_64 arm64)\n\
        Authority=Developer ID Application: Someone (TEAM123456)\n\
        Notarization Ticket=stapled\nTeamIdentifier=TEAM123456\n";

    #[test]
    fn the_update_must_come_from_the_same_developer_and_be_the_same_app() {
        let running = signature(REPORT);
        assert_eq!(running.identifier.as_deref(), Some("com.w0ts.fades"));
        assert_eq!(running.team.as_deref(), Some("TEAM123456"));
        assert_eq!(same_publisher(&running, &running), Ok(()));
        let other_team =
            signature(&REPORT.replace("TeamIdentifier=TEAM123456", "TeamIdentifier=OTHER"));
        assert!(same_publisher(&running, &other_team).is_err());
        let ad_hoc =
            signature(&REPORT.replace("TeamIdentifier=TEAM123456", "TeamIdentifier=not set"));
        assert_eq!(ad_hoc.team, None);
        assert!(same_publisher(&running, &ad_hoc).is_err());
        assert!(
            same_publisher(&ad_hoc, &running).is_err(),
            "an unsigned copy checks nothing"
        );
        let plus = signature(&REPORT.replace("com.w0ts.fades", "com.w0ts.fades.plus"));
        assert!(same_publisher(&running, &plus).is_err());
    }

    #[test]
    fn the_update_waits_next_to_the_app_and_the_old_copy_goes_to_the_trash() {
        let p = places(
            Path::new("/Applications/Fades Plus.app"),
            "0.0.1",
            Path::new("/Users/u"),
            Path::new("/data/Updates"),
        );
        assert_eq!(p.update, Path::new("/Applications/.Fades Plus.app.update"));
        assert_eq!(p.aside, Path::new("/Applications/.Fades Plus.app.previous"));
        assert_eq!(p.trash, Path::new("/Users/u/.Trash/Fades Plus 0.0.1.app"));
        assert_eq!(
            p.keep,
            Path::new("/data/Updates/Previous/Fades Plus 0.0.1.app")
        );
        let swap = Swap {
            script: "/data/Updates/swap.sh".into(),
            pid: 42,
            app: "/Applications/Fades Plus.app".into(),
            places: p,
            log: "/data/Updates/swap.log".into(),
        };
        let args = command(&swap, "/usr/bin/open");
        assert_eq!(args.len(), 9);
        assert_eq!(args[1], "42");
        assert_eq!(args[2], "/Applications/Fades Plus.app");
        assert_eq!(args[7], "/usr/bin/open");
    }

    /// A dummy bundle, ad hoc signed, in a folder that stands for the
    /// mounted disk image: the real `codesign` checks it and nothing is
    /// copied next to the app unless it passes.
    #[cfg(target_os = "macos")]
    #[test]
    fn an_update_that_fails_its_checks_is_never_copied_next_to_the_app() {
        let dir = std::env::temp_dir().join(format!("fades-update-stage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let image = dir.join("image");
        let app = image.join("Dummy.app");
        let bin = app.join("Contents/MacOS");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::copy("/usr/bin/true", bin.join("Dummy")).unwrap();
        let plist = app.join("Contents/Info.plist");
        std::fs::write(
            &plist,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<plist version=\"1.0\"><dict>\
             <key>CFBundleIdentifier</key><string>com.example.dummy</string>\
             <key>CFBundleExecutable</key><string>Dummy</string>\
             <key>CFBundlePackageType</key><string>APPL</string></dict></plist>\n",
        )
        .unwrap();
        tool(
            "/usr/bin/codesign",
            &["-f".as_ref(), "-s".as_ref(), "-".as_ref(), app.as_os_str()],
        )
        .unwrap();
        let signed = signature_of(&app).unwrap();
        assert_eq!(signed.identifier.as_deref(), Some("com.example.dummy"));
        assert_eq!(signed.team, None, "ad hoc: no team");

        let installed = dir.join("Apps/Dummy.app");
        let p = places(&installed, "0.0.1", &dir.join("home"), &dir.join("work"));
        std::fs::create_dir_all(dir.join("Apps")).unwrap();
        let running = Signature {
            identifier: Some("com.example.dummy".into()),
            team: Some("TEAM123456".into()),
        };
        let other = stage(&image, &running, &p).unwrap_err();
        assert!(other.contains("same developer"), "{other}");
        assert!(!p.update.exists());

        std::fs::write(&plist, std::fs::read_to_string(&plist).unwrap() + " ").unwrap();
        let broken = stage(&image, &running, &p).unwrap_err();
        assert!(broken.contains("signature does not hold"), "{broken}");
        assert!(!p.update.exists());

        std::fs::create_dir_all(image.join("Other.app")).unwrap();
        let two = stage(&image, &running, &p).unwrap_err();
        assert!(two.contains("one app"), "{two}");
        assert!(!p.update.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// A dummy bundle swapped by the real helper, with a recorder in place
    /// of `open`: nothing is started.
    #[cfg(unix)]
    #[test]
    fn the_helper_swaps_after_the_app_quits_and_puts_the_old_copy_back_on_failure() {
        let dir = std::env::temp_dir().join(format!("fades-update-swap-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let apps = dir.join("Apps");
        let bundle = |at: &Path, text: &str| {
            let bin = at.join("Contents/MacOS");
            std::fs::create_dir_all(&bin).unwrap();
            std::fs::write(bin.join("dummy"), format!("#!/bin/sh\necho {text}\n")).unwrap();
        };
        let app = apps.join("Dummy.app");
        bundle(&app, "old");
        let p = places(&app, "0.0.1", &dir.join("home"), &dir.join("work"));
        bundle(&p.update, "new");
        let script = dir.join("swap.sh");
        std::fs::write(&script, SCRIPT).unwrap();
        let opener = dir.join("opener.sh");
        let opened = dir.join("opened");
        std::fs::write(
            &opener,
            format!("#!/bin/sh\necho \"$1\" >> '{}'\n", opened.display()),
        )
        .unwrap();
        let chmod = Command::new("chmod")
            .arg("+x")
            .arg(&opener)
            .status()
            .unwrap();
        assert!(chmod.success());
        std::fs::create_dir_all(dir.join("home/.Trash")).unwrap();

        let mut app_running = Command::new("sleep").arg("0.5").spawn().unwrap();
        let swap = Swap {
            script: script.clone(),
            pid: app_running.id(),
            app: app.clone(),
            places: p.clone(),
            log: dir.join("swap.log"),
        };
        let reaper = std::thread::spawn(move || app_running.wait());
        let run = |swap: &Swap| {
            Command::new("/bin/sh")
                .args(command(swap, &opener.to_string_lossy()))
                .status()
                .unwrap()
        };
        assert!(run(&swap).success());
        reaper.join().unwrap().unwrap();
        let text = |at: &Path| std::fs::read_to_string(at.join("Contents/MacOS/dummy")).unwrap();
        assert!(text(&app).contains("new"));
        assert!(text(&p.trash).contains("old"));
        assert!(!p.update.exists() && !p.aside.exists());
        assert_eq!(
            std::fs::read_to_string(&opened).unwrap(),
            format!("{}\n", app.display())
        );

        // No update to put in place: the app stays as it is and starts.
        assert!(!run(&swap).success());
        assert!(text(&app).contains("new"));
        // The Trash already holds that name: the old copy is kept aside.
        bundle(&p.update, "newer");
        assert!(run(&swap).success());
        assert!(text(&app).contains("newer"));
        assert!(text(&p.keep).contains("new"));
        assert_eq!(std::fs::read_to_string(&opened).unwrap().lines().count(), 3);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

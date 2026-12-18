//! Names the build ([`BUILD`](src/lib.rs)) and lets an add-on use the library's SQLite.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

/// What the app is built from, under the workspace.
const SOURCES: [&str; 4] = ["Cargo.lock", "Cargo.toml", "crates", "vendor"];
/// The app's checkout, when this is a copy of it with an add-on's packages put in: the
/// build is named after the app's own sources.
const APP_SOURCES: &str = "FADES_APP_SOURCES";

fn output(command: &mut Command) -> Option<String> {
    let out = command.output().ok().filter(|o| o.status.success())?;
    String::from_utf8(out.stdout).ok()
}

/// A hash of the sources as they are now, but for what git ignores.
fn sources(root: &Path) -> Option<String> {
    let list = output(
        Command::new("git")
            .arg("-C")
            .arg(root)
            .args([
                "ls-files",
                "-z",
                "--cached",
                "--others",
                "--exclude-standard",
            ])
            .args(SOURCES),
    )?;
    // By name: git lists a file it does not track yet first.
    let mut names: Vec<&str> = list.split('\0').filter(|n| !n.is_empty()).collect();
    names.sort_unstable();
    let mut hash = DefaultHasher::new();
    for name in names {
        name.hash(&mut hash);
        std::fs::read(root.join(name)).ok().hash(&mut hash);
    }
    (!list.is_empty()).then(|| format!("{:016x}", hash.finish()))
}

/// Whether this build shares the app's code (`cfg(shares)`): on a Mac, and on Windows, but
/// for a debug build of everything there. A DLL gives out at most 65,535 functions and an
/// unoptimised one has more, so it does not link.
fn shares() -> bool {
    let is = |name: &str, value: &str| std::env::var(name).is_ok_and(|v| v == value);
    let asked = std::env::var_os("CARGO_FEATURE_PROGRAM").is_some();
    is("CARGO_CFG_TARGET_OS", "macos")
        || (is("CARGO_CFG_TARGET_OS", "windows") && (asked || !is("PROFILE", "debug")))
}

/// The program's icon and the name Windows shows for it.
#[cfg(windows)]
fn name_program() {
    let mut resource = winresource::WindowsResource::new();
    resource
        .set_icon("../app/icon/fades.ico")
        .set("ProductName", "Fades")
        .set("FileDescription", "Fades");
    resource
        .compile_for("Fades-shared")
        .expect("embed the Windows icon");
}

#[cfg(not(windows))]
fn name_program() {}

fn main() {
    println!("cargo:rustc-check-cfg=cfg(shares)");
    if !shares() {
        return;
    }
    println!("cargo:rustc-cfg=shares");
    // An add-on that reads the library itself uses this copy of SQLite.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        println!("cargo:rustc-link-arg=-Wl,-exported_symbol,_sqlite3_*");
        // Where the program finds the library, in the app and beside it.
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path/../Frameworks");
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path");
    }
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "windows") {
        // The same here, where a library gives out only what it names.
        for name in include_str!("sqlite3.txt").lines() {
            println!("cargo:rustc-link-arg=/EXPORT:{name}");
        }
        name_program();
    }
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    println!("cargo:rerun-if-env-changed={APP_SOURCES}");
    let root = std::env::var_os(APP_SOURCES).map_or_else(|| manifest.join("../.."), PathBuf::from);
    for source in SOURCES {
        println!("cargo:rerun-if-changed={}", root.join(source).display());
    }
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let compiler = output(Command::new(rustc).arg("--version")).unwrap_or_default();
    let version = std::env::var("CARGO_PKG_VERSION").unwrap_or_default();
    // Without git nothing tells two builds apart: such a build fits no add-on.
    let sources = sources(&root).unwrap_or_else(|| format!("alone-{}", std::process::id()));
    println!(
        "cargo:rustc-env=FADES_BUILD={version} {sources} {}",
        compiler.trim()
    );
}

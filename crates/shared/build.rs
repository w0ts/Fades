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
    let mut hash = DefaultHasher::new();
    for name in list.split('\0').filter(|n| !n.is_empty()) {
        name.hash(&mut hash);
        std::fs::read(root.join(name)).ok().hash(&mut hash);
    }
    (!list.is_empty()).then(|| format!("{:016x}", hash.finish()))
}

fn main() {
    // An add-on that reads the library itself uses this copy of SQLite.
    if std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|os| os == "macos") {
        println!("cargo:rustc-link-arg=-Wl,-exported_symbol,_sqlite3_*");
        // Where the program finds the library, in the app and beside it.
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path/../Frameworks");
        println!("cargo:rustc-link-arg-bins=-Wl,-rpath,@executable_path");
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

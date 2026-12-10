use std::env;
use std::path::PathBuf;

fn main() {
    // The target's, not the host's: `cfg!` in a build script describes the
    // machine the build runs on, so building for iOS on a Mac took the
    // macOS branch and passed a macOS version flag to the iOS compiler.
    let os = env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    let arch = env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default();
    let mut build = cc::Build::new();
    build
        .cpp(true)
        .flag_if_supported("-std=c++11")
        .flag_if_supported("-Wno-unused-parameter")
        .file("rubberband/single/RubberBandSingle.cpp");
    // The single file includes the whole source tree: a change to any header must rebuild.
    println!("cargo:rerun-if-changed=rubberband/single");
    println!("cargo:rerun-if-changed=rubberband/src");

    // default on Apple platforms uses vDSP in the Accelerate framework
    if os == "macos" || os == "ios" {
        println!("cargo:rustc-link-lib=framework=Accelerate");
    }

    if os == "macos" {
        let min = if arch == "aarch64" { "11.0" } else { "10.13" };
        build.flag(format!("-mmacos-version-min={min}"));
    }

    if os == "windows" {
        build
            .define("_WIN32", None)
            .define("NOMINMAX", None)
            .define("_USE_MATH_DEFINES", None)
            .define("GETOPT_API", "");
    } else {
        build
            .define("USE_PTHREADS", None)
            .define("HAVE_POSIX_MEMALIGN", None);
    }

    build.compile("rubberband");

    let bindings = bindgen::Builder::default()
        .header("rubberband/rubberband/rubberband-c.h")
        .parse_callbacks(Box::new(bindgen::CargoCallbacks::new()))
        .generate()
        .expect("Unable to generate rubberband bindings");

    let out_path = PathBuf::from(env::var("OUT_DIR").unwrap());
    bindings
        .write_to_file(out_path.join("bindings.rs"))
        .expect("Couldn't write rubberband bindings");
}

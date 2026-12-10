use std::env;
use std::path::Path;

fn main() {
    let src_path = Path::new("src");

    println!("cargo::rerun-if-changed=src/wrapper.h");
    println!("cargo::rerun-if-changed=src/wrapper.cpp");
    println!("cargo::rerun-if-changed=signalsmith-stretch/signalsmith-stretch.h");

    println!("cargo::rerun-if-env-changed=FADES_SS_CXXFLAGS");
    let mut build = cc::Build::new();
    // Fades: experiment hook, extra C++ flags separated by spaces.
    if let Ok(flags) = env::var("FADES_SS_CXXFLAGS") {
        for flag in flags.split_whitespace() {
            build.flag(flag);
        }
    }
    if env::var("CARGO_FEATURE_ACCELERATE").is_ok() {
        build.define("SIGNALSMITH_USE_ACCELERATE", None);
        println!("cargo::rustc-link-lib=framework=Accelerate");
    }
    build
        .file(src_path.join("wrapper.cpp"))
        .include(Path::new("signalsmith-stretch"))
        .include(Path::new("."))
        .cpp(true)
        .std("c++14")
        .compile("signalsmith-stretch");

    let bindings = bindgen::Builder::default()
        .header(src_path.join("wrapper.h").as_os_str().to_str().unwrap())
        .allowlist_item("signalsmith_stretch_.*")
        .generate()
        .expect("Unable to generate bindings");

    let out_path = Path::new(&env::var("OUT_DIR").unwrap()).join("bindings.rs");
    bindings
        .write_to_file(out_path)
        .expect("Couldn't write bindings!");
}

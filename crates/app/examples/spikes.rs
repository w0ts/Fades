//! Reads the Diagnose recorder's spike files (copied off a device) and
//! prints, for each, its log line and timeline, then what ran most often
//! when the spikes started:
//!
//! ```sh
//! cargo run -p fades-app --example spikes -- <folder or files>
//! ```

use std::path::{Path, PathBuf};

use fades_app::spikes::file::SpikeFile;
use fades_app::spikes::summary;
use fades_app::spikes::trigger::is_spike_file;

/// The spike files of `arg`: the file itself, or those of the folder.
fn files_of(arg: &Path) -> Vec<PathBuf> {
    if arg.is_file() {
        return vec![arg.to_path_buf()];
    }
    let Ok(entries) = std::fs::read_dir(arg) else {
        eprintln!("cannot read {}", arg.display());
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .is_some_and(|n| is_spike_file(&n.to_string_lossy()))
        })
        .collect();
    paths.sort();
    paths
}

fn main() {
    let args: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    if args.is_empty() {
        eprintln!("usage: spikes <folder or spike files>...");
        std::process::exit(2);
    }
    let mut files = Vec::new();
    for path in args.iter().flat_map(|a| files_of(a)) {
        let name = path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let read = std::fs::read_to_string(&path).map_err(|e| e.to_string());
        match read.and_then(|t| serde_json::from_str::<SpikeFile>(&t).map_err(|e| e.to_string())) {
            Ok(file) => files.push((name, file)),
            Err(e) => eprintln!("skipped {}: {e}", path.display()),
        }
    }
    for (name, file) in &files {
        println!("{}", summary::report(name, file));
    }
    println!("{}", summary::across(&files));
}

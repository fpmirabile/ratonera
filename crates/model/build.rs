//! `include_dir!` does not notice new files, so a new or changed device file must force a rebuild.
use std::hash::{DefaultHasher, Hash, Hasher};

fn main() {
    let devices = "../../devices";
    println!("cargo::rerun-if-changed={devices}");
    let files = std::fs::read_dir(devices).expect("the folder of the device files");
    let mut files: Vec<_> = files.flatten().map(|file| file.path()).collect();
    files.sort();
    let mut hash = DefaultHasher::new();
    for file in files {
        (&file, std::fs::read(&file).ok()).hash(&mut hash);
    }
    // Running again is not enough: after `cargo test -p ratonera-model` the crates that use this one
    // would get its old build.
    println!("cargo::rustc-env=DEVICE_FILES={}", hash.finish());
}

fn main() {
    // `include_dir!` does not notice new files; see `src/view/drawing.rs`.
    println!("cargo::rerun-if-changed=../../devices");
    println!("cargo::rerun-if-env-changed=ICU4X_DATA_DIR");
    if std::env::var_os("ICU4X_DATA_DIR").is_none() {
        println!(
            "cargo::warning=3 MB larger than needed: start cargo inside the project, for .cargo/config.toml"
        );
    }
    let config = slint_build::CompilerConfiguration::new()
        .with_edition((1, 19))
        // Only its palette is used, to follow dark and light; the default one depends on the machine.
        .with_style("fluent".into())
        // The tests find things by it; the program that people get goes without.
        .with_debug_info(std::env::var("PROFILE").is_ok_and(|p| p == "debug"));
    if let Err(error) = slint_build::compile_with_config("ui/window.slint", config) {
        eprintln!("{error}");
        std::process::exit(1);
    }
}

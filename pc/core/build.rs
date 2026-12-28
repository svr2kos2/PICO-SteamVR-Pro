fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    // Build the supplied modules against the very same ABI as imported files.
    // Include them in the core so a fresh install needs no separate download.
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let modules = "../../modules/gestures";
    println!("cargo:rerun-if-changed={modules}/sdk.rs");
    for name in ["swipes", "middle", "index", "example", "relay"] {
        println!("cargo:rerun-if-changed={modules}/{name}.rs");
        let result = std::process::Command::new(std::env::var_os("RUSTC").unwrap())
            .args([
                "--edition",
                "2024",
                "--target",
                "wasm32-unknown-unknown",
                "--crate-type",
                "cdylib",
                "-C",
                "panic=abort",
                "-C",
                "opt-level=3",
                "-C",
                "strip=symbols",
                "--remap-path-prefix",
                "../../modules/gestures=gestures",
            ])
            .arg(format!("{modules}/{name}.rs"))
            .arg("-o")
            .arg(out.join(format!("{name}.wasm")))
            .status()
            .expect("compile gesture module");
        assert!(
            result.success(),
            "Cannot build {name}.wasm. Install the target with rustup target add wasm32-unknown-unknown"
        );
    }
    let source = "../../native/audio/pico_mic.cpp";
    println!("cargo:rerun-if-changed={source}");
    cc::Build::new()
        .cpp(true)
        .std("c++17")
        .flag_if_supported("/EHsc")
        .file(source)
        .compile("psvrp_pico_mic");
    for library in ["setupapi", "cfgmgr32", "ksuser"] {
        println!("cargo:rustc-link-lib={library}");
    }
}

fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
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

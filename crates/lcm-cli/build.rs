//! `lcm` links the static engine (ADR-037) with the link arguments
//! lcm-cpp-bridge's build script derives from CMake's link line.

fn main() {
    println!("cargo:rerun-if-env-changed=DEP_LCM_ENGINE_LINK_ARGS");
    let args = std::env::var_os("DEP_LCM_ENGINE_LINK_ARGS")
        .expect("lcm-cpp-bridge gives the link arguments");
    for arg in std::env::split_paths(&args) {
        println!("cargo:rustc-link-arg={}", arg.display());
    }
}

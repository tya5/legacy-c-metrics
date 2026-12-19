//! `lcm` finds `lcm_engine` next to the executable (the packaged layout, ADR-012).
//! `lcm-cpp-bridge` copies the library there; this adds the matching rpath.

fn main() {
    if cfg!(target_os = "macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path");
    } else if cfg!(unix) {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }
}

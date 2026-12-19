//! Builds `lcm_engine` with CMake (ADR-012) and makes it loadable without
//! `PATH`/`DYLD_LIBRARY_PATH`/`LD_LIBRARY_PATH`: the library is copied next to the
//! built executables (`target/<profile>/` and `target/<profile>/deps/`), which is
//! the layout a package ships. macOS/Linux find it through an `@loader_path` /
//! `$ORIGIN` rpath, Windows through the DLL search of the executable directory.

use std::path::{Path, PathBuf};
use std::{env, fs};

const HEADER: &str = "../../cpp/include/lcm/lcm_engine.h";

fn main() {
    println!("cargo:rerun-if-changed=../../cpp");
    println!("cargo:rerun-if-env-changed=CMAKE_PREFIX_PATH");

    println!("cargo:rustc-env=LCM_ABI_VERSION={}", header_abi_version());

    // `CMAKE_PREFIX_PATH` is read by CMake from the environment (ADR-012).
    let install = cmake::Config::new("../../cpp")
        .generator("Ninja")
        .profile("Release")
        .build();

    println!(
        "cargo:rustc-link-search=native={}",
        install.join("lib").display()
    );
    println!("cargo:rustc-link-lib=dylib=lcm_engine");

    let runtime = if cfg!(windows) {
        install.join("bin").join("lcm_engine.dll")
    } else if cfg!(target_os = "macos") {
        install.join("lib").join("liblcm_engine.dylib")
    } else {
        install.join("lib").join("liblcm_engine.so")
    };
    let out_dir = PathBuf::from(env::var("OUT_DIR").unwrap());
    // OUT_DIR is target/<profile>/build/<package>-<hash>/out.
    let profile_dir = out_dir.ancestors().nth(3).unwrap();
    for dir in [profile_dir.to_path_buf(), profile_dir.join("deps")] {
        copy_into(&runtime, &dir);
    }

    if cfg!(target_os = "macos") {
        println!("cargo:rustc-link-arg=-Wl,-rpath,@loader_path");
    } else if cfg!(unix) {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }
}

fn copy_into(file: &Path, dir: &Path) {
    fs::create_dir_all(dir).unwrap();
    fs::copy(file, dir.join(file.file_name().unwrap())).unwrap();
}

/// `LCM_ABI_VERSION` as defined by the C header, so the bridge compares against the
/// version it was built with (ADR-010).
fn header_abi_version() -> u32 {
    let header = fs::read_to_string(HEADER).unwrap();
    let value = header
        .lines()
        .find_map(|line| line.strip_prefix("#define LCM_ABI_VERSION "))
        .expect("lcm_engine.h defines LCM_ABI_VERSION");
    value.trim().trim_end_matches('u').parse().unwrap()
}

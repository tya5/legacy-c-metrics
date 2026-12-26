//! Builds the static `lcm_engine` with CMake (ADR-012, ADR-037) and links it,
//! with the libraries CMake resolved for it, into every executable that uses
//! the bridge. CMake writes that link line (`lcm_engine_link.txt`: the engine,
//! then each library before the libraries it uses, then the C++ runtime).
//!
//! The libraries are given to the linker by their files, never through a
//! search directory: the LLVM directory also holds a libc++ that must not
//! replace the system's. A shared library file (the development and CI LLVM's
//! `libLLVM`) is found through an rpath to its directory; the release LLVM has
//! none (ADR-037). Link arguments reach only the package's own executables,
//! so `lcm` gets the same arguments as `DEP_LCM_ENGINE_LINK_ARGS`.

use std::path::Path;
use std::{env, fs};

const HEADER: &str = "../../cpp/include/lcm/lcm_engine.h";

fn main() {
    println!("cargo:rerun-if-changed=../../cpp");
    println!("cargo:rerun-if-env-changed=CMAKE_PREFIX_PATH");

    println!("cargo:rustc-env=LCM_ABI_VERSION={}", header_abi_version());

    // `CMAKE_PREFIX_PATH` is read by CMake from the environment (ADR-012).
    let mut config = cmake::Config::new("../../cpp");
    config.generator("Ninja").profile("Release");
    // The engine uses the C runtime `lcm` links: the static one (/MT) when
    // Rust links with crt-static, as the release does (ADR-037).
    if env::var("CARGO_CFG_TARGET_ENV").unwrap() == "msvc" {
        let crt_static = env::var("CARGO_CFG_TARGET_FEATURE")
            .unwrap_or_default()
            .split(',')
            .any(|feature| feature == "crt-static");
        config.define(
            "CMAKE_MSVC_RUNTIME_LIBRARY",
            if crt_static {
                "MultiThreaded"
            } else {
                "MultiThreadedDLL"
            },
        );
    }
    let install = config.build();

    let line = fs::read_to_string(install.join("lcm_engine_link.txt")).unwrap();
    let mut args = Vec::new();
    let mut rpath = Vec::new();
    for item in line.lines().filter(|item| !item.is_empty()) {
        args.push(link_arg(item, &mut rpath));
    }
    args.extend(rpath.iter().map(|dir| format!("-Wl,-rpath,{dir}")));
    for arg in &args {
        println!("cargo:rustc-link-arg={arg}");
    }
    println!(
        "cargo:link_args={}",
        env::join_paths(&args).unwrap().to_str().unwrap()
    );
}

/// The linker argument of one item of CMake's link line: a library file, a
/// linker option, or a library name (`-l<name>` or `<name>`). A shared library
/// file's directory joins `rpath`. Anything else is an error, so no item is
/// dropped.
fn link_arg(item: &str, rpath: &mut Vec<String>) -> String {
    let path = Path::new(item);
    if path.is_absolute() {
        let file = path.file_name().unwrap().to_str().unwrap();
        // `.tbd` is a macOS SDK stub of an OS library; `.lib` an MSVC archive
        // or import library.
        if [".a", ".lib", ".tbd"]
            .iter()
            .any(|suffix| file.ends_with(suffix))
        {
            return item.to_owned();
        }
        if is_shared_library(file) {
            let dir = path.parent().unwrap().to_str().unwrap().to_owned();
            if !rpath.contains(&dir) {
                rpath.push(dir);
            }
            return item.to_owned();
        }
        panic!("unexpected library file {item}");
    }
    // A linker option (MSVC's `-delayload:shell32.dll`), as CMake passes it.
    if item.starts_with('-') && !item.starts_with("-l") {
        return item.to_owned();
    }
    let name = item.strip_prefix("-l").unwrap_or(item);
    let name = name.strip_suffix(".lib").unwrap_or(name);
    assert!(
        !name.is_empty()
            && !name.starts_with('-')
            && name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_+-.".contains(c)),
        "unexpected link item {item}"
    );
    if cfg!(target_env = "msvc") {
        format!("{name}.lib")
    } else {
        format!("-l{name}")
    }
}

/// A macOS `.dylib`, or a Linux `.so` with or without its version
/// (conda-forge's `libLLVM.so.18.1`).
fn is_shared_library(file: &str) -> bool {
    file.ends_with(".dylib")
        || file.split_once(".so").is_some_and(|(_, version)| {
            version.is_empty()
                || version.strip_prefix('.').is_some_and(|version| {
                    version
                        .split('.')
                        .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
                })
        })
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

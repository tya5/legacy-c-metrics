//! ADR-056: the read record of a translation unit. Expected values:
//! tests/fixtures/c/read_record/README.md.

use std::path::{MAIN_SEPARATOR_STR, Path, PathBuf};

use sha2::{Digest, Sha256};

use lcm_cpp_bridge::{
    Engine, EnvironmentValue, Probe, ProbeAnswer, ProfileRequest, ReadRecord, Uncacheable,
};

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests")
        .join("fixtures")
        .join("c")
        .join("read_record")
}

fn record(file: &str) -> ReadRecord {
    let root = fixture().join("root");
    let outside = fixture().join("outside");
    let arguments = [
        "clang",
        "-Ifirst",
        "-Iinc",
        &format!("-I{}", outside.display()),
        "-c",
        file,
    ];
    Engine::load()
        .unwrap()
        .analyze_profile(&ProfileRequest {
            path: root.join(file),
            directory: root.clone(),
            arguments: arguments.iter().map(|arg| arg.to_string()).collect(),
            system_include: vec![],
            root,
            register_types: vec![],
            register_variables: vec![],
        })
        .unwrap()
        .profile
        .read_record
}

/// A path below the root, written with `/`.
fn below(path: &str) -> String {
    path.replace('/', MAIN_SEPARATOR_STR)
}

/// A path of the fixture outside the root: absolute.
fn outside(name: &str) -> String {
    let dir = fixture().join("outside");
    if name.is_empty() { dir } else { dir.join(name) }
        .display()
        .to_string()
}

fn file(path: String, sha256: &str) -> Probe {
    Probe {
        path,
        answer: ProbeAnswer::File {
            sha256: format!("sha256:{sha256}"),
        },
    }
}

fn missing(path: String) -> Probe {
    Probe {
        path,
        answer: ProbeAnswer::Missing,
    }
}

fn directory(path: String) -> Probe {
    Probe {
        path,
        answer: ProbeAnswer::Directory,
    }
}

fn real(path: String) -> Probe {
    Probe {
        answer: ProbeAnswer::RealPath { path: path.clone() },
        path,
    }
}

/// The questions about the fixture's files; the driver's questions about the
/// toolchain depend on the host (the compiler `clang` of the command is
/// looked for in the compile directory, so its `../lib/<target>` is asked
/// relative to the root).
fn fixture_probes(record: &ReadRecord) -> Vec<Probe> {
    let fixture = fixture().display().to_string();
    record
        .probes
        .iter()
        .filter(|probe| {
            let path = Path::new(&probe.path);
            if path.is_absolute() {
                probe.path.starts_with(&fixture)
            } else {
                !path.starts_with("..")
            }
        })
        .cloned()
        .collect()
}

/// The variables of the fixed list that are set, as the record must hold them.
fn environment() -> Vec<EnvironmentValue> {
    [
        "DRIVERKIT_DEPLOYMENT_TARGET",
        "IPHONEOS_DEPLOYMENT_TARGET",
        "MACOSX_DEPLOYMENT_TARGET",
        "SDKROOT",
        "SOURCE_DATE_EPOCH",
        "TVOS_DEPLOYMENT_TARGET",
        "WATCHOS_DEPLOYMENT_TARGET",
        "XROS_DEPLOYMENT_TARGET",
    ]
    .into_iter()
    .map(|name| EnvironmentValue {
        name: name.to_string(),
        value: std::env::var(name).ok(),
    })
    .collect()
}

#[test]
fn the_record_holds_every_question_about_the_unit_paths() {
    let record = record("main.c");
    let found = "f82e6c64ac54abfa1790cd8b3019eddb59ae7f7a738df54ac2884d44e4ab111d";
    let wrap_first = "86b9877decab6a36c9169bb6948660e8a633a078a970e0a1c0d1685e81c63ffd";
    let wrap_inc = "e632030f7f63054ee0551ce7a55934c12d42cf8ab76123872f8fa30a6a369a57";
    let present = "5abdb9a97dc05127e6f66924dba9c330f548ae6387987f4f98d6a9af503418cd";
    let ext = "c0450b8efcb8192cc8db03c0a8882cce455079531e13ba1c1f37f78bc6c0ed00";
    let main = "0bad9efc8c211755da59bfb7fa1979c1d37a5948b37d88cc1e1d3ecb5dbe6559";
    assert_eq!(
        fixture_probes(&record),
        vec![
            directory(".".to_string()),
            directory(outside("")),
            missing(outside("absent.h")),
            file(outside("ext.h"), ext),
            real(outside("ext.h")),
            directory(below("first")),
            missing(below("first/absent.h")),
            missing(below("first/ext.h")),
            missing(below("first/found.h")),
            missing(below("first/present.h")),
            file(below("first/wrap.h"), wrap_first),
            real(below("first/wrap.h")),
            missing(below("found.h")),
            directory(below("inc")),
            missing(below("inc/absent.h")),
            missing(below("inc/ext.h")),
            file(below("inc/found.h"), found),
            real(below("inc/found.h")),
            file(below("inc/present.h"), present),
            file(below("inc/wrap.h"), wrap_inc),
            real(below("inc/wrap.h")),
            file(below("main.c"), main),
            missing(below("present.h")),
        ]
    );
    assert_eq!(record.environment, environment());
    assert_eq!(record.uncacheable, vec![]);
}

/// Clang 18's Linux driver lists the GCC installation directories (on any
/// host the CI runs); the Darwin and Windows drivers list none. A listing is
/// answered by the SHA-256 of its entries' names, sorted bytewise, each
/// followed by a NUL byte.
#[test]
fn a_listing_is_answered_by_the_entry_names() {
    let listings: Vec<(String, String)> = record("main.c")
        .probes
        .into_iter()
        .filter_map(|probe| match probe.answer {
            ProbeAnswer::Listing { sha256 } => Some((probe.path, sha256)),
            _ => None,
        })
        .collect();
    assert_eq!(
        !listings.is_empty(),
        cfg!(target_os = "linux"),
        "{listings:?}"
    );
    let root = fixture().join("root");
    for (path, sha256) in listings {
        let mut names: Vec<Vec<u8>> = std::fs::read_dir(root.join(&path))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().as_encoded_bytes().to_vec())
            .collect();
        names.sort();
        let mut hasher = Sha256::new();
        for name in names {
            hasher.update(&name);
            hasher.update([0]);
        }
        assert_eq!(sha256, format!("sha256:{:x}", hasher.finalize()), "{path}");
    }
}

#[test]
fn date_makes_the_unit_uncacheable() {
    let record = record("date.c");
    assert_eq!(record.uncacheable, vec![Uncacheable::Date]);
}

/// The spelled path of `__FILE__` is covered by the cache key (the absolute
/// root and compile directory, ADR-056), so the expansion leaves no mark.
#[test]
fn file_leaves_the_unit_cacheable() {
    assert_eq!(record("where.c").uncacheable, vec![]);
}

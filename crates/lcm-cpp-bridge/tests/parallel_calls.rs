//! NFR-004 / basic-design §8.2: the engine can be called from several threads at
//! once. Every call returns what it returns when it is the only one running,
//! whatever else runs beside it: no state is shared between calls.

use std::path::{Path, PathBuf};

use lcm_cpp_bridge::{Engine, ProfileAnalysis, ProfileRequest, SourceOnlyResult};

const THREADS: usize = 8;
const ROUNDS: usize = 3;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c")
}

/// Every `.c` file below `dir`, sorted.
fn sources(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(sources(&path));
        } else if path.extension().is_some_and(|extension| extension == "c") {
            found.push(path);
        }
    }
    found.sort();
    found
}

#[derive(Debug, PartialEq)]
enum Reply {
    Source(Box<Result<SourceOnlyResult, String>>),
    Profile(Box<Result<ProfileAnalysis, String>>),
}

enum Call {
    Source(PathBuf),
    Profile(ProfileRequest),
}

impl Call {
    fn run(&self, engine: &Engine) -> Reply {
        match self {
            Call::Source(path) => Reply::Source(Box::new(
                engine.analyze_source_only(path).map_err(|e| e.to_string()),
            )),
            Call::Profile(request) => Reply::Profile(Box::new(
                engine.analyze_profile(request).map_err(|e| e.to_string()),
            )),
        }
    }
}

/// A source-only call and a profile call (the file compiled as it stands) for
/// every fixture source: the profile call runs the Clang front end.
fn calls() -> Vec<Call> {
    let root = fixtures();
    sources(&root)
        .into_iter()
        .flat_map(|path| {
            let profile = ProfileRequest {
                directory: path.parent().unwrap().to_path_buf(),
                arguments: vec!["clang".into(), "-c".into(), path.display().to_string()],
                system_include: Vec::new(),
                root: root.clone(),
                path: path.clone(),
                register_types: Vec::new(),
                register_variables: Vec::new(),
            };
            [Call::Source(path), Call::Profile(profile)]
        })
        .collect()
}

#[test]
fn concurrent_calls_return_what_each_returns_alone() {
    let engine = Engine::load().unwrap();
    let calls = calls();
    assert!(calls.len() > 100, "the fixtures hold many sources");
    let alone: Vec<Reply> = calls.iter().map(|call| call.run(&engine)).collect();
    assert!(
        alone
            .iter()
            .any(|reply| matches!(reply, Reply::Profile(result) if result.is_ok())),
        "some profile calls succeed"
    );
    std::thread::scope(|scope| {
        for thread in 0..THREADS {
            let (engine, calls, alone) = (&engine, &calls, &alone);
            scope.spawn(move || {
                // Each thread starts at another call, so that different calls overlap.
                for round in 0..ROUNDS {
                    for step in 0..calls.len() {
                        let at = (step + thread * 7 + round) % calls.len();
                        assert!(
                            calls[at].run(engine) == alone[at],
                            "call {at} differs when it runs beside others"
                        );
                    }
                }
            });
        }
    });
}

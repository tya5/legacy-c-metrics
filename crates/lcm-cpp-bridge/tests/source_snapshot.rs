use std::fs;
use std::path::PathBuf;

use lcm_cpp_bridge::{BridgeError, BuildProfile, Engine, Language, VirtualFile};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!("lcm-source-snapshot-{}", std::process::id()));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn fixed_and_real_paths_share_the_full_source_contract() {
    let scratch = Scratch::new();
    let path = scratch.0.join("main.c");
    let engine = Engine::load().unwrap();
    let partial = include_str!("../../../tests/fixtures/c/source_complexity/unknown.c");
    for source in [
        "int f(int x) { if (x) return 1; return 0; }\n",
        "",
        "int f(void) {\r\n    return 0;\r\n}\r\n",
        "\u{feff}int f(void) { return 0; }", // BOM and no terminating newline.
        "#if 1 \\\r\n && 1\r\nint f(void) { return 0; }\r\n#endif\r\n",
        partial,
    ] {
        fs::write(&path, source).unwrap();
        let real = engine.analyze_source_only(&path).unwrap();
        let fixed = engine.analyze_source_snapshot(source).unwrap();
        assert_eq!(fixed, real, "S/P, hash, ranges and diagnostics: {source:?}");
        assert_eq!(fixed.result_version, 6);
        assert!(fixed.profile.is_none());
        if source == partial {
            assert!(
                !fixed.diagnostics.is_empty(),
                "expected source partial result"
            );
        }
    }

    // Host replacement/deletion after capture must not change the S/P result.
    let original = "int f(void) { return 0; }\r\n";
    fs::write(&path, original).unwrap();
    let fixed_bytes = fs::read_to_string(&path).unwrap();
    let expected = engine.analyze_source_only(&path).unwrap();
    fs::write(&path, "int replacement;\n").unwrap();
    assert_eq!(
        engine.analyze_source_snapshot(&fixed_bytes).unwrap(),
        expected
    );
    assert_ne!(
        engine.analyze_source_only(&path).unwrap().input_hash,
        expected.input_hash
    );
    fs::remove_file(&path).unwrap();
    assert!(matches!(
        engine.analyze_source_only(&path),
        Err(BridgeError::Engine { code: 2, .. })
    ));
    assert_eq!(
        engine.analyze_source_snapshot(&fixed_bytes).unwrap(),
        expected
    );
}

#[test]
fn source_snapshot_does_not_execute_preprocessing() {
    let engine = Engine::load().unwrap();
    let bytes = "#include \"not-listed.h\"\n#error intentional\nint f(void) { return 0; }\n";
    let mut with_profile = engine
        .observe_profile(
            "main.c",
            BuildProfile {
                language: Language::Gnu17,
                target: "x86_64-unknown-linux-gnu".into(),
                directory: "/project".into(),
                include_roots: vec![],
                macros: vec![],
                files: vec![VirtualFile {
                    path: "main.c".into(),
                    content: bytes.into(),
                }],
            },
        )
        .unwrap();
    assert!(!with_profile.profile.take().unwrap().diagnostics.is_empty());
    let fixed = engine.analyze_source_snapshot(bytes).unwrap();
    assert!(fixed.profile.is_none());
    assert!(fixed.diagnostics.is_empty());
    assert_eq!(fixed.functions.len(), 1);
    assert_eq!(
        fixed, with_profile,
        "equal independent S/P despite active PP errors"
    );
}

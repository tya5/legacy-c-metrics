use std::{iter, path::Path};

use super::compile_entry::{MacroOp, NormalizeError};
use super::explicit_vfs::{AssemblyError, MAX_FILES};
use super::file_capture::{CaptureError, capture, capture_main};
use super::profile_metadata::{
    Document, MAX_DB_BYTES, MAX_MANIFEST_BYTES, MetadataError, ProfileMetadata,
};
use crate::capture_fixture::Fixture;
use lcm_cpp_bridge::{Engine, ProfileDiagnosticCode, ProfileStatus};
use serde_json::json;

const MAIN: &str = "src/main.c";
const TARGET: &str = "--target=x86_64-unknown-linux-gnu";
const DATABASE: &[u8] = br#"[{"directory":"/work/fixture","file":"src/main.c","arguments":["clang","-std=gnu17","--target=x86_64-unknown-linux-gnu","./src/main.c"]}]"#;

fn database(directory: &Path, extra: &[&str]) -> Vec<u8> {
    let mut arguments = vec!["clang", "-std=gnu17", TARGET, "./src/main.c"];
    arguments.extend(extra);
    serde_json::to_vec(&json!([{
        "directory": directory.to_str().unwrap(), "file": "src/./main.c",
        "arguments": arguments, "output": "ignored.o"
    }]))
    .unwrap()
}

#[test]
fn database_requires_exactly_one_object_with_strict_members() {
    for invalid in [
        r#"{}"#,
        r#"[]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":[]},{"directory":"/d","file":"main.c","arguments":[]}]"#,
        r#"[["/d","main.c",[]]]"#,
        r#"[{"directory":"/d","file":"main.c"}]"#,
        r#"[{"directory":"/d","arguments":[]}]"#,
        r#"[{"file":"main.c","arguments":[]}]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":"clang -c main.c"}]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":["clang",12]}]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":[],"output":null}]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":[],"output":true}]"#,
        r#"[{"directory":"/d","file":"main.c","command":"clang main.c"}]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":[],"command":"unused"}]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":[],"unknown":[]}]"#,
        r#"[{"directory":"/d","directory":"/d","file":"main.c","arguments":[]}]"#,
        r#"[{"directory":"/d","file":"main.c","f\u0069le":"main.c","arguments":[]}]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":[],"arguments":[]}]"#,
        r#"[{"directory":"/d","file":"main.c","arguments":[],"output":"x.o","output":"x.o"}]"#,
    ] {
        assert!(
            matches!(
                ProfileMetadata::parse(invalid.as_bytes(), b"[]"),
                Err(MetadataError::InvalidJson(Document::Database, _))
            ),
            "{invalid}"
        );
    }
    let metadata = ProfileMetadata::parse(DATABASE, b"[]").unwrap();
    assert_eq!(metadata.plan().unwrap().target, "x86_64-unknown-linux-gnu");
    assert_eq!(metadata.dependency_keys().count(), 0);
}

#[test]
fn both_documents_are_one_complete_utf8_json_value_with_no_nul_strings() {
    for suffix in [b"\n{}".as_slice(), b"\n# extra line", b" null", b"\0"] {
        assert!(matches!(
            ProfileMetadata::parse(&[DATABASE, suffix].concat(), b"[]"),
            Err(MetadataError::InvalidJson(Document::Database, _))
        ));
        assert!(matches!(
            ProfileMetadata::parse(DATABASE, &[b"[]", suffix].concat()),
            Err(MetadataError::InvalidJson(Document::Manifest, _))
        ));
    }
    assert!(ProfileMetadata::parse(&[DATABASE, b"\r\n\t "].concat(), b"[\n]\r\n").is_ok());
    assert!(matches!(
        ProfileMetadata::parse(b"[\"\xff\"]", b"[]"),
        Err(MetadataError::InvalidUtf8(Document::Database))
    ));
    assert!(matches!(
        ProfileMetadata::parse(DATABASE, b"[\"\xff\"]"),
        Err(MetadataError::InvalidUtf8(Document::Manifest))
    ));
    for nul in [
        br#"[{"directory":"/d\u0000","file":"main.c","arguments":[]}]"#.as_slice(),
        br#"[{"directory":"/d","file":"main.c\u0000","arguments":[]}]"#,
        br#"[{"directory":"/d","file":"main.c","arguments":["\u0000"]}]"#,
        br#"[{"directory":"/d","file":"main.c","arguments":[],"output":"\u0000"}]"#,
    ] {
        assert!(matches!(
            ProfileMetadata::parse(nul, b"[]"),
            Err(MetadataError::Nul(Document::Database))
        ));
    }
    assert!(matches!(
        ProfileMetadata::parse(DATABASE, br#"["a\u0000.h"]"#),
        Err(MetadataError::Nul(Document::Manifest))
    ));
}

#[test]
fn manifest_is_an_explicit_ordered_array_of_relative_names() {
    for wrong in [
        "{}",
        "null",
        r#""header.h""#,
        "[7]",
        r#"[{"file":"header.h"}]"#,
        "[null]",
        "[[]]",
    ] {
        assert!(
            matches!(
                ProfileMetadata::parse(DATABASE, wrong.as_bytes()),
                Err(MetadataError::InvalidJson(Document::Manifest, _))
            ),
            "{wrong}"
        );
    }
    for path in [
        "",
        ".",
        "../a.h",
        "inc/../a.h",
        "/outside.h",
        "C:relative.h",
        "C:/outside.h",
        r"\rooted.h",
        r"\\host\share\x.h",
        "a//b.h",
        "a/b.h/",
        "nul.h",
        "é.h",
    ] {
        let manifest = serde_json::to_vec(&["ok.h", path]).unwrap();
        assert!(
            matches!(
                ProfileMetadata::parse(DATABASE, &manifest),
                Err(MetadataError::InvalidDependency {
                    index: 1,
                    error: AssemblyError::InvalidPath(_)
                })
            ),
            "{path:?}"
        );
    }
    let slash = if cfg!(windows) { r"inc\b.h" } else { "inc/b.h" };
    let manifest = serde_json::to_vec(&[slash, "./a.h"]).unwrap();
    let parsed = ProfileMetadata::parse(DATABASE, &manifest).unwrap();
    assert_eq!(
        parsed.dependency_keys().collect::<Vec<_>>(),
        ["inc/b.h", "a.h"]
    );
}

#[test]
fn metadata_byte_limits_are_inclusive_and_count_reserves_one_main_slot() {
    let mut db = DATABASE.to_vec();
    let mut manifest = b"[]".to_vec();
    db.resize(MAX_DB_BYTES, b' ');
    manifest.resize(MAX_MANIFEST_BYTES, b' ');
    assert!(ProfileMetadata::parse(&db, &manifest).is_ok());
    db.push(b' ');
    assert!(matches!(
        ProfileMetadata::parse(&db, b"[]"),
        Err(MetadataError::ByteLimit(Document::Database))
    ));
    manifest.push(b' ');
    assert!(matches!(
        ProfileMetadata::parse(DATABASE, &manifest),
        Err(MetadataError::ByteLimit(Document::Manifest))
    ));

    let names: Vec<_> = (0..MAX_FILES).map(|i| format!("inc/{i}.h")).collect();
    let at_limit = serde_json::to_vec(&names[..MAX_FILES - 1]).unwrap();
    let parsed = ProfileMetadata::parse(DATABASE, &at_limit).unwrap();
    assert_eq!(parsed.dependency_keys().count(), MAX_FILES - 1);
    assert_eq!(
        parsed.plan().unwrap(),
        ProfileMetadata::parse(DATABASE, b"[]")
            .unwrap()
            .plan()
            .unwrap()
    );
    let too_many = serde_json::to_vec(&names).unwrap();
    assert!(matches!(
        ProfileMetadata::parse(DATABASE, &too_many),
        Err(MetadataError::InvalidJson(Document::Manifest, _))
    ));
}

#[test]
fn preserves_normalizer_classification_and_does_not_split_arguments() {
    let cases = [
        (vec!["-x", "c"], true), // too late for the input operand
        (vec!["-include", "forced.h"], false),
        (vec!["-DF(x,x)=1"], true),
        (vec!["-DF(args...)=1"], false),
        (vec!["-x c"], false), // one literal argv element, not two
    ];
    for (extra, invalid) in cases {
        let parsed =
            ProfileMetadata::parse(&database(Path::new("/fixture"), &extra), b"[]").unwrap();
        let error = parsed.plan().unwrap_err();
        assert!(
            if invalid {
                matches!(error, NormalizeError::Invalid { .. })
            } else {
                matches!(error, NormalizeError::Unsupported { .. })
            },
            "{extra:?}: {error:?}"
        );
    }
    let parsed = ProfileMetadata::parse(
        &database(
            Path::new("/fixture"),
            &["-D", "TEXT=two words", "-I", "inc with spaces"],
        ),
        b"[]",
    )
    .unwrap();
    let plan = parsed.plan().unwrap();
    assert_eq!(
        plan.macros,
        [MacroOp::Define {
            name: "TEXT",
            value: "two words"
        }]
    );
    assert_eq!(plan.include_roots, ["inc with spaces"]);
}

#[test]
fn connects_metadata_capture_logical_assembly_and_engine_without_dependency_discovery() {
    let fixture = Fixture::new();
    let main_bytes =
        b"\xef\xbb\xbf#include <chosen.h>\r\nint selected(void){return FEATURE + CHOSEN;}";
    fixture.write(MAIN, main_bytes);
    fixture.write("include dir/chosen.h", b"#define CHOSEN 2\n");
    fixture.write("src/unlisted.h", b"#error must not be discovered\n");
    let db = database(&fixture.0, &["-I", "include dir", "-DFEATURE=1"]);
    // The metadata parser sees bytes only. Filesystem capture starts here.
    let data = ProfileMetadata::parse(&db, br#"["./include dir/chosen.h"]"#).unwrap();
    let plan = data.plan().unwrap();
    let dependencies: Vec<_> = data.dependency_keys().collect();
    let owned = capture_main(&plan, "./src/main.c").unwrap();
    assert_eq!(
        owned
            .display_path(&fixture.0.canonicalize().unwrap())
            .as_deref(),
        Some(MAIN)
    );
    let input = owned.capture_profile(&dependencies).unwrap();
    assert_eq!(
        input
            .profile
            .files
            .iter()
            .map(|f| f.path.as_str())
            .collect::<Vec<_>>(),
        [MAIN, "include dir/chosen.h"]
    );
    assert_eq!(input.profile.files[0].content.as_bytes(), main_bytes);
    let engine = Engine::load().unwrap();
    let result = engine.observe_profile(&input.main, input.profile).unwrap();
    assert_eq!(result.functions[0].name, "selected");
    let trace = result.profile.unwrap();
    assert_eq!(
        trace.status,
        ProfileStatus::Complete,
        "{:?}",
        trace.diagnostics
    );
    assert_eq!(trace.ast.functions[0].name, "selected");

    fixture.write(
        MAIN,
        b"#include \"unlisted.h\"\nint retained(void){return 0;}",
    );
    let db = database(&fixture.0, &[]);
    let empty = ProfileMetadata::parse(&db, b"[]").unwrap();
    let plan = empty.plan().unwrap();
    let input = capture(&plan, MAIN, &[MAIN]).unwrap();
    let result = engine.observe_profile(&input.main, input.profile).unwrap();
    assert_eq!(result.functions[0].name, "retained");
    let trace = result.profile.unwrap();
    assert_eq!(trace.pp_status, ProfileStatus::Partial);
    assert!(
        trace
            .diagnostics
            .iter()
            .any(|d| d.code == ProfileDiagnosticCode::MissingHeader)
    );

    fixture.write(MAIN, b"int no_headers(void){return 0;}");
    let input = capture(&plan, MAIN, &[MAIN]).unwrap();
    let trace = engine
        .observe_profile(&input.main, input.profile)
        .unwrap()
        .profile
        .unwrap();
    assert_eq!(trace.status, ProfileStatus::Complete);
    assert_eq!(trace.ast.functions[0].name, "no_headers");

    // A manifest may parse and still fail the capture-layer checks. It cannot
    // choose main, give a second name to main, or imply that a file exists.
    let main_alias = ProfileMetadata::parse(&db, br#"["./src/main.c"]"#).unwrap();
    let listed: Vec<_> = iter::once(MAIN)
        .chain(main_alias.dependency_keys())
        .collect();
    assert!(matches!(
        capture(&main_alias.plan().unwrap(), MAIN, &listed),
        Err(CaptureError::Logical(AssemblyError::DuplicateFile(_)))
    ));
    let missing = ProfileMetadata::parse(&db, br#"["src/absent.h"]"#).unwrap();
    let listed: Vec<_> = iter::once(MAIN).chain(missing.dependency_keys()).collect();
    assert!(matches!(
        capture(&missing.plan().unwrap(), MAIN, &listed),
        Err(CaptureError::Io { .. })
    ));
}

#[test]
fn private_entry_keeps_profile_and_fixed_main_outcomes_distinct() {
    let tree = Fixture::new();
    tree.write(
        MAIN,
        b"#include \"chosen.h\"\nint kept(void){return CHOSEN;}",
    );
    let header = tree.write("src/chosen.h", b"#define CHOSEN 1\n");
    let db = database(&tree.0, &[]);
    let engine = Engine::load().unwrap();
    let observe = |manifest: &[u8]| super::observe_explicit(&engine, &db, manifest, MAIN, &tree.0);
    let listed = br#"["src/chosen.h"]"#;
    let (display, result, reason) = observe(listed).unwrap();
    assert_eq!(display, MAIN);
    assert!(reason.is_none());
    assert_eq!(result.profile.unwrap().status, ProfileStatus::Complete);

    // A live but unlisted host header does not cause v3 or host fallback.
    let (_, omitted, reason) = observe(b"[]").unwrap();
    assert!(reason.is_none());
    assert!(
        omitted
            .profile
            .unwrap()
            .diagnostics
            .iter()
            .any(|d| d.code == ProfileDiagnosticCode::MissingHeader)
    );

    std::fs::remove_file(header).unwrap();
    let (display, fixed, reason) = observe(listed).unwrap();
    assert_eq!(display, MAIN);
    assert!(fixed.profile.is_none());
    assert_eq!(fixed.input_hash, result.input_hash);
    assert_eq!(fixed.functions[0].name, "kept");
    let reason = reason.unwrap();
    assert_eq!(reason.key, "src/chosen.h");
    assert_eq!(reason.source.kind(), std::io::ErrorKind::NotFound);
}

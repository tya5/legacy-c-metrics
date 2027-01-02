//! 契約: ADR-089。エンジンの結果の契約の検査。公開の入力からは契約に合わない結果を作れない
//! ので、エンジンの結果を一か所だけ変えて渡す。

use std::fs;
use std::path::PathBuf;
use std::sync::LazyLock;

use lcm_cpp_bridge::{
    BridgeError, EffectiveMeasurement, EffectiveUnavailableReason, Engine, ProfileDiagnosticCode,
    ProfileRequest, ProfileStatus, Severity, parse_profile, profile_request, receive_profile,
};
use serde_json::{Value, json};

struct Tree(PathBuf);

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// `unit.c`が`a.h`と`b.h`を読む翻訳単位の結果。
static SOUND: LazyLock<Value> = LazyLock::new(result);

fn result() -> Value {
    let dir = std::env::temp_dir().join(format!("lcm-received-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let tree = Tree(dir.canonicalize().unwrap());
    let root = &tree.0;
    fs::write(
        root.join("a.h"),
        "static inline int a(void) { return 1; }\n",
    )
    .unwrap();
    fs::write(root.join("b.h"), "struct inner { int n; };\n").unwrap();
    fs::write(
        root.join("unit.c"),
        "#include \"a.h\"\n\
         #include \"b.h\"\n\
         #define TWO 2\n\
         #define MAKE(n) int n(void) { return a(); }\n\
         struct outer { struct inner *in; };\n\
         int shared = TWO;\n\
         MAKE(made)\n\
         int calls(void) { return made() + a() + shared; }\n\
         int bad(void) { int n; return n; }\n\
         int *at = &shared;\n\
         extern int shared;\n\
         enum mode { ONE };\n",
    )
    .unwrap();
    let text = Engine::load()
        .unwrap()
        .call(
            &profile_request(&ProfileRequest {
                path: root.join("unit.c"),
                directory: root.clone(),
                arguments: ["clang", "-c", "unit.c"].map(String::from).to_vec(),
                system_include: vec![],
                root: root.clone(),
                register_types: vec![],
                register_variables: vec![],
            })
            .unwrap(),
        )
        .unwrap();
    serde_json::from_str(&text).unwrap()
}

/// `pointer`の配列の最初の要素をもう一つ加える。
fn repeat(result: &mut Value, pointer: &str) {
    let list = result.pointer_mut(pointer).unwrap().as_array_mut().unwrap();
    list.push(list[0].clone());
}

fn set(result: &mut Value, pointer: &str, value: Value) {
    *result
        .pointer_mut(pointer)
        .unwrap_or_else(|| panic!("no {pointer}")) = value;
}

#[test]
fn a_broken_result_is_withheld_whole_and_says_what_broke() {
    let sound = &*SOUND;
    let whole = parse_profile(&sound.to_string()).unwrap();
    assert_eq!(receive_profile(&sound.to_string()).unwrap(), whole);
    assert_eq!(whole.profile.status, ProfileStatus::Complete);
    let calls = whole
        .source
        .functions
        .iter()
        .position(|function| function.name.as_deref() == Some("calls"))
        .unwrap();
    let call = format!("/profile/functions/{calls}/calls/direct/0/record");
    let used = format!("/profile/functions/{calls}/variable_references");

    type Break = Box<dyn Fn(&mut Value)>;
    let null = |item: &str| -> Break {
        let pointer = format!("/profile/{item}");
        Box::new(move |result| set(result, &pointer, Value::Null))
    };
    let to = |pointer: &str, value: Value| -> Break {
        let pointer = pointer.to_owned();
        Box::new(move |result| set(result, &pointer, value.clone()))
    };
    let twice = |pointer: &str| -> Break {
        let pointer = pointer.to_owned();
        Box::new(move |result| repeat(result, &pointer))
    };
    let cases: Vec<(&str, Break)> = vec![
        // A definition or a record twice.
        (
            "effective_only function made at line 7 is given twice",
            twice("/profile/effective_only"),
        ),
        ("records gives", twice("/profile/records")),
        (
            "symbol_references gives",
            twice("/profile/symbol_references"),
        ),
        (
            "variable_definitions gives",
            twice("/profile/variable_definitions"),
        ),
        (
            "variable_declarations gives",
            twice("/profile/variable_declarations"),
        ),
        ("variable_references gives", twice(&used)),
        (
            "initializer_references gives",
            twice("/profile/initializer_references"),
        ),
        ("findings gives", twice("/profile/findings")),
        ("enums gives", twice("/profile/enums")),
        ("b.h: records gives", twice("/profile/headers/1/records")),
        // A number that names nothing: there are three files.
        (
            "an include names no analyzed file",
            to("/profile/includes/0/target", json!({"file": 3})),
        ),
        (
            "a call names no analyzed file",
            to(&format!("{call}/file"), json!(3)),
        ),
        (
            "a call names no function of its file",
            to(&format!("{call}/index"), json!(9)),
        ),
        (
            "a finding names a function of another file",
            to("/profile/findings/0/function/file", json!(1)),
        ),
        (
            "a finding names no function of its file",
            to("/profile/findings/0/function/index", json!(9)),
        ),
        (
            "a record member's type names no analyzed file",
            to("/profile/records/0/targets/0/target/0", json!(3)),
        ),
        (
            "a laid out member's type names no analyzed file",
            to(
                "/profile/records/0/layout/members/0/type/target",
                json!([3, 1, 1]),
            ),
        ),
        (
            "a symbol reference names no analyzed file",
            to("/profile/symbol_references/0/definition", json!(3)),
        ),
        (
            "a variable reference names no analyzed file",
            to(&format!("{used}/0/definition"), json!(3)),
        ),
        (
            "a position of a variable reference names no analyzed file",
            to(&format!("{used}/0/positions/0/at"), json!([[3, 1], [0, 1]])),
        ),
        (
            "the positions of a variable reference gives",
            twice(&format!("{used}/0/positions")),
        ),
        (
            "variable_references gives a use without a position",
            to(&format!("{used}/0/positions"), json!([])),
        ),
        (
            "a use of a variable does not lead to its code's file",
            to(&format!("{used}/0/positions/0/at"), json!([[1, 1]])),
        ),
        (
            "a variable declaration names no analyzed file",
            to("/profile/variable_declarations/0/definition", json!(3)),
        ),
        (
            "a macro reference names no analyzed file",
            to("/profile/macros/references/0/1", json!(3)),
        ),
        (
            "its macro uses name no source macro",
            to("/profile/macros/references/0/0", json!(2)),
        ),
        (
            "unseen_identifiers name no written identifier",
            to("/profile/unseen_identifiers", json!([[0, 9999]])),
        ),
        (
            "unseen_identifiers are not runs in order",
            to("/profile/unseen_identifiers", json!([[1, 2], [0, 1]])),
        ),
        // An item a complete analysis always has.
        (
            "records is missing from a complete analysis",
            null("records"),
        ),
        ("enums is missing from a complete analysis", null("enums")),
        ("macros is missing from a complete analysis", null("macros")),
        (
            "a.h: findings is missing from a complete analysis",
            null("headers/0/findings"),
        ),
        (
            "has calls only if compiled",
            null(&format!("functions/{calls}/calls")),
        ),
        (
            "uses variables only if compiled",
            Box::new(move |result| {
                set(
                    result,
                    &format!("/profile/functions/{calls}/definitions"),
                    json!([]),
                );
                set(
                    result,
                    &format!("/profile/functions/{calls}/calls"),
                    Value::Null,
                );
            }),
        ),
        (
            "has fingerprints only if compiled",
            to(&format!("/profile/functions/{calls}/compiled"), json!([])),
        ),
        (
            "compiled gives",
            twice(&format!("/profile/functions/{calls}/compiled")),
        ),
        (
            "effective_only function made has no fingerprint",
            to("/profile/effective_only/0/compiled", json!([])),
        ),
        (
            "has no fingerprint",
            to("/profile/variable_definitions/0/compiled", json!([])),
        ),
        (
            "does not fit its definitions",
            Box::new(move |result| {
                set(
                    result,
                    &format!("/profile/functions/{calls}/variable_references"),
                    json!([]),
                );
                set(
                    result,
                    &format!("/profile/functions/{calls}/definitions"),
                    json!([]),
                );
                set(
                    result,
                    &format!("/profile/functions/{calls}/calls"),
                    Value::Null,
                );
                set(
                    result,
                    &format!("/profile/functions/{calls}/compiled"),
                    json!([]),
                );
            }),
        ),
        (
            "do not align with the source functions",
            twice("/profile/functions"),
        ),
        (
            "status does not follow",
            to("/profile/status", json!("partial")),
        ),
        (
            "a finding has the unknown rule -Wnone",
            to("/profile/findings/0/option", json!("-Wnone")),
        ),
    ];
    for (broken, change) in cases {
        let mut result = sound.clone();
        change(&mut result);
        let text = result.to_string();
        assert!(
            matches!(parse_profile(&text), Err(BridgeError::InvalidResult(said)) if said.contains(broken)),
            "{broken}: {:?}",
            parse_profile(&text).err()
        );

        let received = receive_profile(&text).unwrap();
        assert_eq!(received.source, whole.source, "{broken}: S/P stays");
        let profile = &received.profile;
        assert_eq!(profile.status, ProfileStatus::Partial);
        let [diagnostic] = &profile.diagnostics[..] else {
            panic!("{broken}: {:?}", profile.diagnostics)
        };
        assert_eq!(diagnostic.code, ProfileDiagnosticCode::InternalError);
        assert_eq!(diagnostic.severity, Severity::Error);
        assert!(
            diagnostic.message.contains(broken),
            "{}",
            diagnostic.message
        );
        assert_eq!(profile.functions.len(), received.source.functions.len());
        let functions = profile
            .functions
            .iter()
            .chain(profile.headers.iter().flat_map(|header| &header.functions));
        assert!(functions.into_iter().all(|function| function.effective
            == EffectiveMeasurement::Unavailable {
                reason: EffectiveUnavailableReason::InternalError
            }));
        let named = |profile: &lcm_cpp_bridge::ProfileResult| {
            let headers = &profile.headers;
            headers
                .iter()
                .map(|header| (header.path.clone(), header.functions.len()))
                .collect::<Vec<_>>()
        };
        assert_eq!(named(profile), named(&whole.profile), "{broken}");
        // What is left keeps the contract of a withheld unit.
        let mut withheld = serde_json::to_value(&received.source).unwrap();
        withheld["profile"] = serde_json::to_value(profile).unwrap();
        assert_eq!(parse_profile(&withheld.to_string()).unwrap(), received);
    }
}

/// 読んだヘッダーの範囲が分からない結果と、S/Pが契約に合わない結果は、単位を止めた形にできない。
#[test]
fn a_result_that_cannot_be_contained_is_an_error() {
    let sound = &*SOUND;
    type Break = fn(&mut Value);
    let cases: [(&str, Break); 8] = [
        ("the headers are not sorted by path, each once", |result| {
            repeat(result, "/profile/headers");
        }),
        ("unsupported result_version", |result| {
            set(result, "/result_version", json!(1));
        }),
        (
            "its file values are not the ones every file has",
            |result| {
                repeat(result, "/values");
            },
        ),
        ("has no valid range", |result| {
            set(result, "/functions/0/source_range/end", json!([1, 1]));
        }),
        ("is not the sum of its parts", |result| {
            set(result, "/functions/0/s_complexity/value", json!(9));
        }),
        ("a written identifier is in an unknown function", |result| {
            set(result, "/written_identifiers", json!([["name", 1, 99]]));
        }),
        (
            "macro_bodies are not runs of the written identifiers in order",
            |result| {
                set(result, "/macro_bodies", json!([["NAME", 0, 9999]]));
            },
        ),
        ("has parameter counts only if function-like", |result| {
            set(result, "/macros/0/function_like", json!(true));
        }),
    ];
    for (broken, change) in cases {
        let mut result = sound.clone();
        change(&mut result);
        assert!(
            matches!(receive_profile(&result.to_string()), Err(BridgeError::InvalidResult(said)) if said.contains(broken)),
            "{broken}: {:?}",
            receive_profile(&result.to_string()).err()
        );
    }
}

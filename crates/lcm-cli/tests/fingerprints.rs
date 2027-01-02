//! 契約: ADR-119の1と補足。関数の`written_sha256`・`compiled`、変数の`compiled_sha256`、
//! ファイルの`outside`。どの変更がどの指紋を変えるかは、決定の文と元のソースから手で求めた。

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::collections::{BTreeMap, BTreeSet};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

/// A unit: its file and the further arguments of its command.
type Unit<'a> = (&'a str, &'a [&'a str]);
/// What is replaced in a source, and by what.
type Edit<'a> = &'a [(&'a str, &'a str)];

/// Analyze `profiles` (name, units as file and further arguments); the files
/// of the result by path.
fn analyze(
    tree: &Fixture,
    profiles: &[(&str, &[Unit])],
    options: &[&str],
) -> BTreeMap<String, Value> {
    let root = tree.0.to_str().unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command.args(["analyze", "--root", root]).args(options);
    for (name, units) in profiles {
        let entries: Vec<Value> = units
            .iter()
            .map(|(file, more)| {
                let arguments: Vec<&str> = ["clang", "-c", file]
                    .into_iter()
                    .chain(more.iter().copied())
                    .collect();
                json!({"directory": root, "file": file, "arguments": arguments})
            })
            .collect();
        let path = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        command
            .arg("--compile-commands")
            .arg(format!("{name}={}", path.to_str().unwrap()));
    }
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    let json: Value = serde_json::from_slice(&out.stdout).unwrap();
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| (file["path"].as_str().unwrap().to_owned(), file.clone()))
        .collect()
}

/// The files `source` and its edits are analyzed as, one profile together.
fn variants(source: &str, edits: &[(&str, Edit)]) -> Vec<BTreeMap<String, Value>> {
    let tree = Fixture::new();
    let names: Vec<String> = (0..=edits.len()).map(|i| format!("v{i:02}.c")).collect();
    tree.write(&names[0], source.as_bytes());
    for ((what, changes), name) in edits.iter().zip(&names[1..]) {
        let mut text = source.to_owned();
        for (from, to) in *changes {
            assert_eq!(text.matches(from).count(), 1, "{what}: {from}");
            text = text.replace(from, to);
        }
        tree.write(name, text.as_bytes());
    }
    let units: Vec<Unit> = names.iter().map(|name| (name.as_str(), &[][..])).collect();
    let mut files = analyze(&tree, &[("p", &units)], &["--no-cache"]);
    names
        .iter()
        .map(|name| {
            let file = files.remove(name).unwrap();
            assert_eq!(file["profiles"][0]["analysis_status"], "complete", "{name}");
            prints(&file)
        })
        .collect()
}

/// Every fingerprint of a file but `outside`: `written NAME`, `compiled NAME`.
fn prints(file: &Value) -> BTreeMap<String, Value> {
    let mut found = BTreeMap::new();
    for function in file["functions"].as_array().unwrap() {
        let name = function["name"].as_str().unwrap();
        found.insert(
            format!("written {name}"),
            function["written_sha256"].clone(),
        );
        found.insert(format!("compiled {name}"), function["compiled"].clone());
    }
    for variable in file["variables"].as_array().unwrap() {
        let name = variable["name"].as_str().unwrap();
        found.insert(
            format!("compiled {name}"),
            variable["profiles"][0]["compiled_sha256"].clone(),
        );
    }
    found.insert("outside".to_owned(), file["outside"].clone());
    found
}

fn changed(before: &BTreeMap<String, Value>, after: &BTreeMap<String, Value>) -> Vec<String> {
    before
        .keys()
        .chain(after.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|&key| key != "outside" && before.get(key) != after.get(key))
        .cloned()
        .collect()
}

/// The lines of the elements of `outside` that only `file` has.
fn outside_only(file: &BTreeMap<String, Value>, other: &BTreeMap<String, Value>) -> Vec<[u64; 2]> {
    let elements = |of: &BTreeMap<String, Value>| of["outside"].as_array().unwrap().clone();
    let mut rest: Vec<Value> = elements(other)
        .into_iter()
        .map(|one| one["sha256"].clone())
        .collect();
    elements(file)
        .iter()
        .filter(
            |one| match rest.iter().position(|sha| *sha == one["sha256"]) {
                Some(at) => {
                    rest.swap_remove(at);
                    false
                }
                None => true,
            },
        )
        .map(lines)
        .collect()
}

fn lines(element: &Value) -> [u64; 2] {
    ["start_line", "end_line"].map(|key| element[key].as_u64().unwrap())
}

const FUNCTIONS: &str = r#"#define LIMIT 3
#define SAME(x) x
#define CHECK(x) ((x) ? 0 : fail(__FILE__, __LINE__))
int fail(const char *file, int line);
int limited(int a) { return a < LIMIT; }
int checked(int a) {
  CHECK(a + SAME(__LINE__));
#if OFF
  a = 1;
#endif
  return a;
}
int stamp(void) {
  return __COUNTER__ + sizeof(__DATE__ __TIME__ __TIMESTAMP__ __BASE_FILE__ __FILE_NAME__);
}
int local(int a) {
#define EMPTY
  a;
  return a;
}
int pack(void) {
#pragma pack(1)
  return 0;
}
int first = 1, second = LIMIT;
"#;

/// どの変更が、どの関数と変数の指紋を変え、`outside`の何個の要素を変えるか。
#[test]
fn what_an_edit_changes() {
    let top = "#define LIMIT 3\n";
    let cases: &[(&str, Edit, &[&str], usize)] = &[
        // 行番号もカウンターも名前で数える。
        (
            "lines above",
            &[(top, "/* a */\n\n#define LIMIT 3\n")],
            &[],
            0,
        ),
        (
            "a counter above",
            &[("int stamp", "int above = __COUNTER__;\nint stamp")],
            &["compiled above"],
            1,
        ),
        (
            "comments and whitespace",
            &[
                ("return a < LIMIT;", "return a/* b */<\n\n  LIMIT ; // c\n"),
                ("first = 1, second", "first=1 ,\n second"),
                ("#if OFF", "#  if /* d */ OFF"),
                ("SAME(x) x", "SAME( x )    x"),
            ],
            &[],
            0,
        ),
        // `first`と`second`は一つの宣言。
        (
            "a macro's definition",
            &[(top, "#define LIMIT 4\n")],
            &["compiled first", "compiled limited", "compiled second"],
            1,
        ),
        (
            "a skipped arm",
            &[("a = 1;", "a = 2;")],
            &["written checked"],
            0,
        ),
        (
            "a condition",
            &[("#if OFF", "#if OFF + 0")],
            &["written checked"],
            0,
        ),
        (
            "a body",
            &[("return a < LIMIT", "return a > LIMIT")],
            &["compiled limited", "written limited"],
            0,
        ),
        (
            "an initializer",
            &[("first = 1", "first = 2")],
            &["compiled first", "compiled second"],
            1,
        ),
        // 字句の並びは同じで、指示の終わりだけが違う。
        (
            "where a directive ends",
            &[("#define EMPTY\n  a;", "#define EMPTY a\n  ;")],
            &["compiled local", "written local"],
            0,
        ),
        // プリプロセスの後には、pragmaの種類だけが残る。
        (
            "a pragma's operand",
            &[("pack(1)", "pack(2)")],
            &["written pack"],
            0,
        ),
    ];
    let edits: Vec<_> = cases
        .iter()
        .map(|(what, edit, ..)| (*what, *edit))
        .collect();
    let files = variants(FUNCTIONS, &edits);
    let names = ["limited", "checked", "stamp", "local", "pack"];
    let mut all: BTreeSet<String> = names
        .iter()
        .flat_map(|name| [format!("written {name}"), format!("compiled {name}")])
        .collect();
    all.extend(["compiled first", "compiled second", "outside"].map(str::to_owned));
    assert_eq!(files[0].keys().cloned().collect::<BTreeSet<_>>(), all);
    for ((what, _, prints, outside), after) in cases.iter().zip(&files[1..]) {
        assert_eq!(changed(&files[0], after), *prints, "{what}");
        assert_eq!(outside_only(after, &files[0]).len(), *outside, "{what}");
    }
}

const OUTSIDE: &str = r#"#ifdef __cplusplus
extern "C" {
#endif
struct s {
  int a;
};
int f(
  int a);
#define NAME(n) \
  n
int t[] = {
#if X
  1,
#else
  2,
#endif
};
int g(void) { return 0; }
int h, i; int j;
int NAME(k)(void) {
}
typedef int u;
#if X
int split
#else
long split
#endif
  ;
#define E(n) n
#ifdef __cplusplus
}
#endif
"#;

/// 関数の外の字句はどれも一つの要素に入る。要素は外側の宣言と指示の行ごと。
#[test]
fn text_outside_functions() {
    let edits: &[(&str, Edit)] = &[
        ("extern", &[("\"C\"", "\"D\"")]),
        ("a member", &[("  int a;\n}", "  long a;\n}")]),
        ("a parameter", &[("  int a);", "  long a);")]),
        ("an arm of an initializer", &[("  1,", "  9,")]),
        ("a condition", &[("{\n#if X", "{\n#if Y")]),
        ("the second of a line", &[("int j;", "long j;")]),
        ("an unread body", &[("(void) {\n}", "(void) {;\n}")]),
        ("after an unread body", &[("typedef int", "typedef long")]),
        ("a function-like macro", &[("define E(n)", "define E (n)")]),
        ("the closing brace", &[("\n}\n#endif", "\n};\n#endif")]),
    ];
    let files = variants(OUTSIDE, edits);
    let found: Vec<_> = files[0]["outside"]
        .as_array()
        .unwrap()
        .iter()
        .map(lines)
        .collect();
    assert_eq!(
        found,
        [
            [1, 1],
            [2, 2],
            [3, 3],
            [4, 6],
            [7, 8],
            [9, 10],
            [11, 17],
            [12, 12],
            [14, 14],
            [16, 16],
            // 18行目の`g`は関数。
            [19, 19],
            [19, 19],
            [20, 21],
            [22, 22],
            [23, 23],
            // `#if`の群のアームは別々に始まる。
            [24, 24],
            [25, 25],
            // `#endif`の後は、最後のアームの宣言の続き。
            [26, 28],
            [27, 27],
            [29, 29],
            [30, 30],
            [31, 31],
            [32, 32],
        ]
    );
    // 頭を読めない関数は、書かれた指紋を持たない。
    assert_eq!(files[0]["written k"], Value::Null);
    assert!(files[0]["compiled k"][0]["compiled_sha256"].is_string());
    for ((what, _), (after, line)) in edits
        .iter()
        .zip(files[1..].iter().zip([2, 4, 7, 11, 12, 19, 20, 22, 29, 31]))
    {
        let only = outside_only(after, &files[0]);
        assert_eq!(only.len(), 1, "{what}: {only:?}");
        assert_eq!(only[0][0], line, "{what}");
    }
}

fn function<'a>(file: &'a Value, name: &str) -> &'a Value {
    file["functions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|function| function["name"] == name)
        .unwrap()
}

const HEADER: &str = "static int width = SIZE;\n\
                      static inline int size(void) { return SIZE; }\n";

/// ヘッダーの関数と変数が翻訳単位で違うとき、翻訳単位の順、並列数、キャッシュによらず
/// 同じ値で、どちらの翻訳単位だけの値とも違う。
#[test]
fn a_header_its_units_compile_differently() {
    let tree = Fixture::new();
    tree.write("size.h", HEADER.as_bytes());
    for name in ["a.c", "b.c"] {
        tree.write(name, b"#include \"size.h\"\nint n = sizeof(size());\n");
    }
    let one: Unit = ("a.c", &["-DSIZE=1"]);
    let two: Unit = ("b.c", &["-DSIZE=2"]);
    let same: Unit = ("b.c", &["-DSIZE=1"]);
    let read = |units: &[Unit], options: &[&str]| {
        let files = analyze(&tree, &[("p", units)], options);
        let header = prints(&files["size.h"]);
        assert!(header["compiled width"].is_string());
        (
            header["compiled size"].clone(),
            header["compiled width"].clone(),
        )
    };
    let cache = tree.0.join("cache");
    let cached = ["--cache-dir", cache.to_str().unwrap()];
    let both = read(&[one, two], &["--no-cache"]);
    assert_eq!(both, read(&[two, one], &["--no-cache", "--jobs", "1"]));
    assert_eq!(both, read(&[two, one], &cached));
    assert_eq!(both, read(&[one, two], &cached));
    let first = read(&[one], &["--no-cache"]);
    let second = read(&[two], &["--no-cache"]);
    assert!(first.0 != second.0 && first.1 != second.1);
    assert!(both.0 != first.0 && both.0 != second.0);
    assert!(both.1 != first.1 && both.1 != second.1);
    assert_eq!(first, read(&[one, same], &["--no-cache"]));
}

/// 翻訳単位がEを出せなかった構成では利用不可で、コンパイルしない構成には要素がない。
#[test]
fn unavailable_and_not_compiled() {
    let tree = Fixture::new();
    tree.write(
        "part.h",
        b"#define NAME(n) n\n\
          static int table = 1;\n\
          static inline int part(void) { return table; }\n\
          static inline int NAME(unread)(void) { return 2; }\n",
    );
    tree.write(
        "main.c",
        b"#include \"part.h\"\n\
          #ifdef BROKEN\n#error broken\n#endif\n\
          #ifndef NONE\n\
          int kept(void) { return part(); }\n\
          int NAME(hidden)(void) { return 3; }\n\
          #endif\n",
    );
    tree.write("other.c", b"#include \"part.h\"\nint other = 1;\n");
    let files = analyze(
        &tree,
        &[
            ("broken", &[("main.c", &["-DBROKEN"]), ("other.c", &[])]),
            ("none", &[("main.c", &["-DNONE"])]),
            ("other", &[("other.c", &[])]),
            ("whole", &[("main.c", &[])]),
        ],
        &["--no-cache"],
    );
    let entries = |file: &str, name: &str| -> Vec<(String, String)> {
        function(&files[file], name)["compiled"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                let print = match (&one["compiled_sha256"], &one["unavailable_reason"]) {
                    (Value::String(_), Value::Null) => "known",
                    (Value::Null, Value::String(reason)) => reason,
                    other => panic!("{other:?}"),
                };
                (
                    one["build_profile_id"].as_str().unwrap().to_owned(),
                    print.to_owned(),
                )
            })
            .collect()
    };
    let expect = |rows: &[(&str, &str)]| -> Vec<(String, String)> {
        rows.iter()
            .map(|(profile, print)| ((*profile).to_owned(), (*print).to_owned()))
            .collect()
    };
    let in_main = expect(&[("broken", "frontend_error"), ("whole", "known")]);
    assert_eq!(entries("main.c", "kept"), in_main);
    assert_eq!(entries("main.c", "hidden"), in_main);
    // `broken`では、`other.c`が出した指紋だけでは決まらない。
    let in_header = expect(&[
        ("broken", "frontend_error"),
        ("none", "known"),
        ("other", "known"),
        ("whole", "known"),
    ]);
    assert_eq!(entries("part.h", "part"), in_header);
    assert_eq!(entries("part.h", "unread"), in_header);
    let table = &files["part.h"]["variables"][0];
    let known: Vec<_> = table["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| {
            (
                one["build_profile_id"].as_str().unwrap(),
                one["compiled_sha256"].is_string(),
            )
        })
        .collect();
    assert_eq!(
        known,
        [
            ("broken", false),
            ("none", true),
            ("other", true),
            ("whole", true)
        ]
    );
}

//! ADR-097: the engine runs in child processes, so that a crash costs one
//! translation unit.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use capture_fixture::Fixture;
use serde_json::{Value, json};

const LCM: &str = env!("CARGO_BIN_EXE_lcm");

/// Three units in the order `bad.c`, `good.c`, `next.c`; `body` is in `bad.c`.
/// With `gone`, the compile directory of `bad.c` does not exist.
fn project(tree: &Fixture, body: &str, gone: bool) -> (String, String) {
    tree.write(
        "src/shared.h",
        b"static inline int shared(int a) { return a ? 1 : 2; }\n",
    );
    let unit = |name: &str, body: &str| {
        let text = format!(
            "#include \"shared.h\"\n#if 1\nint {name}(void) {{ return shared(0); }}\n#endif\n{body}\n"
        );
        tree.write(&format!("src/{name}.c"), text.as_bytes());
    };
    unit("bad", body);
    unit("good", "int state; void set(void) { state = 1; }");
    unit("next", "int bad(void); int last(void) { return bad(); }");
    let root = tree.0.join("src").canonicalize().unwrap();
    let entries: Vec<Value> = ["bad.c", "good.c", "next.c"]
        .iter()
        .map(|file| {
            let directory = if gone && *file == "bad.c" {
                root.join("gone")
            } else {
                root.clone()
            };
            json!({
                "directory": directory,
                "file": root.join(file),
                "arguments": ["clang", "-c", file],
            })
        })
        .collect();
    let database = tree.write(
        "db/compile_commands.json",
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    (
        root.to_str().unwrap().to_owned(),
        format!("p={}", database.to_str().unwrap()),
    )
}

fn analyze(root: &str, options: &[&str]) -> Output {
    Command::new(LCM)
        .args(["analyze", "--root", root])
        .args(options)
        .output()
        .unwrap()
}

fn json_of(out: &Output) -> Value {
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// What makes the engine's process crash: a trap, an abort and the end of the
/// stack.
fn crashes() -> [String; 3] {
    [
        "#pragma clang __debug crash".to_owned(),
        "#pragma clang __debug llvm_fatal_error".to_owned(),
        format!("int deep = {}1;", "- ".repeat(200_000)),
    ]
}

/// 契約: ADR-097。落ちた単位は、ディレクトリが無くて解析を始められない単位と、理由と診断の
/// ほかは同じになる（S/Pは出て、ほかのファイルの値も同じ）。出力はジョブの数によらず、落ちた
/// 単位の結果はキャッシュに置かない。
#[test]
fn a_crash_costs_one_unit() {
    for body in crashes() {
        let what = &body[..body.len().min(40)];
        let tree = Fixture::new();
        let (root, profile) = project(&tree, &body, false);
        let options = ["--no-cache", "--compile-commands", &profile];
        let run = |jobs| analyze(&root, &[&options[..], &["--jobs", jobs]].concat());
        let one = run("1");
        let crashed = json_of(&one);
        assert!(run("4").stdout == one.stdout, "{what}");
        assert_eq!(crashed["status"], "partial");
        let diagnostics = crashed["diagnostics"].as_array().unwrap();
        assert_eq!(diagnostics.len(), 1, "{what}: {diagnostics:?}");
        let diagnostic = &diagnostics[0];
        assert_eq!(diagnostic["severity"], "error");
        assert_eq!(diagnostic["code"], "internal_error");
        assert_eq!(diagnostic["path"], "bad.c");
        assert_eq!(diagnostic["build_profile_id"], "p");
        let message = diagnostic["message"].as_str().unwrap();
        assert!(message.contains("the engine process ended ("), "{message}");
        assert!(message.contains("/issues"), "{message}");

        let required = analyze(&root, &[&options[..], &["--require-complete"]].concat());
        assert_eq!(required.status.code(), Some(30), "{what}: {required:?}");

        // The same units with one that cannot start.
        let (_, profile) = project(&tree, &body, true);
        let options = ["--no-cache", "--compile-commands", &profile];
        let gone = String::from_utf8(analyze(&root, &options).stdout).unwrap();
        let gone: Value =
            serde_json::from_str(&gone.replace("\"frontend_error\"", "\"internal_error\""))
                .unwrap();
        let files = |document: &Value| {
            let mut files = document["result"]["files"].clone();
            for file in files.as_array_mut().unwrap() {
                // The directory is a part of the command.
                file["profiles"][0]["command_hash"] = Value::Null;
            }
            files
        };
        assert_eq!(files(&crashed).as_array().unwrap().len(), 4);
        assert!(files(&crashed) == files(&gone), "{what}");

        let (_, profile) = project(&tree, &body, false);
        let cache = tree.0.join("cache");
        let options = [
            "--cache-dir",
            cache.to_str().unwrap(),
            "--compile-commands",
            &profile,
        ];
        for reused in [0, 2] {
            let effective = &json_of(&analyze(&root, &options))["result"]["cache"]["effective"];
            assert_eq!(effective["reused"], reused, "{what}");
            assert_eq!(effective["misses"]["uncacheable"], 1, "{what}");
        }
    }
}

/// Whether a process runs the executable `lcm`, which only this test has.
fn runs(lcm: &Path) -> bool {
    if cfg!(windows) {
        // An executable that runs cannot be deleted.
        lcm.exists() && std::fs::remove_file(lcm).is_err()
    } else {
        let out = Command::new("ps")
            .args(["-A", "-ww", "-o", "args="])
            .output()
            .unwrap();
        String::from_utf8_lossy(&out.stdout).contains(lcm.to_str().unwrap())
    }
}

fn own_lcm(tree: &Fixture) -> PathBuf {
    let lcm = tree.0.join(Path::new(LCM).file_name().unwrap());
    std::fs::copy(LCM, &lcm).unwrap();
    lcm
}

/// 契約: ADR-097。正常な終わり、失敗の終わり、親が強制終了されたときのどれでも、子は残らない。
/// 親が落ちたとき子が解析の途中でも同じ。
#[test]
fn no_child_outlives_its_parent() {
    for (option, code) in [("--no-cache", 0), ("--require-complete", 30)] {
        let tree = Fixture::new();
        let (root, profile) = project(&tree, "int = ;", false);
        let lcm = own_lcm(&tree);
        let out = Command::new(&lcm)
            .args(["analyze", "--root", &root, "--compile-commands", &profile])
            .args(["--cache-dir", tree.0.join("cache").to_str().unwrap()])
            .args((option != "--no-cache").then_some(option))
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        assert!(!runs(&lcm), "{option}");
    }

    let tree = Fixture::new();
    // Far more macro expansions than a second is enough for.
    let mut long = "#define A0 1\n".to_owned();
    for n in 1..=30 {
        long += &format!("#define A{n} A{0} + A{0}\n", n - 1);
    }
    let (root, profile) = project(&tree, &(long + "#if A30\n#endif"), false);
    let lcm = own_lcm(&tree);
    let started = tree.0.join("cache");
    let mut parent = Command::new(&lcm)
        .args(["analyze", "--root", &root, "--compile-commands", &profile])
        .args(["--cache-dir", started.to_str().unwrap(), "--jobs", "1"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_secs(1));
    assert!(
        parent.try_wait().unwrap().is_none(),
        "the parent still runs"
    );
    assert!(cfg!(windows) || runs(&lcm));
    parent.kill().unwrap();
    parent.wait().unwrap();
    let killed = Instant::now();
    while runs(&lcm) {
        assert!(
            killed.elapsed() < Duration::from_secs(20),
            "a child is left"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

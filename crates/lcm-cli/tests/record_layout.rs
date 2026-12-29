//! ADR-080: `clang_record_layout`, the layout of struct/union definitions per
//! build profile. Expected values are hand-derived in
//! `tests/fixtures/c/record_layout/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

const X86_64: &str = "--target=x86_64-unknown-linux-gnu";
const I386: &str = "--target=i686-unknown-linux-gnu";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/record_layout")
}

/// `--compile-commands` of a profile that compiles `files` for `target`.
fn profile(tree: &Fixture, name: &str, target: &str, files: &[&str]) -> [String; 2] {
    let entries: Vec<Value> = files
        .iter()
        .map(|file| {
            json!({
                "directory": root().to_str().unwrap(),
                "file": file,
                "arguments": ["clang", target, "-c", file],
            })
        })
        .collect();
    let path = tree.write(
        &format!("{name}/compile_commands.json"),
        serde_json::to_string(&entries).unwrap().as_bytes(),
    );
    [
        "--compile-commands".into(),
        format!("{name}={}", path.display()),
    ]
}

fn analyze(args: &[&[String]]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_lcm"))
        .args(["analyze", "--no-cache", "--root", root().to_str().unwrap()])
        .args(args.concat())
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

/// A layout as the README writes it, or the reason, whose three values are null.
fn text(layout: &Value) -> String {
    if layout["availability"] != "available" {
        for key in ["size_bytes", "alignment_bytes", "members"] {
            assert_eq!(layout.get(key), Some(&Value::Null), "{layout}");
        }
        return layout["unavailable_reason"].as_str().unwrap().to_owned();
    }
    assert_eq!(layout["unavailable_reason"], Value::Null);
    let mut text = format!("{}/{}", layout["size_bytes"], layout["alignment_bytes"]);
    for member in layout["members"].as_array().unwrap() {
        text += &format!(
            " {}@{}:{}{}",
            member["name"].as_str().unwrap_or("-"),
            member["offset_bits"],
            member["size_bits"],
            if member["bit_field"] == true { "b" } else { "" }
        );
    }
    text
}

/// Each record of `path` by its tag (`-` without one): its layouts, in order.
fn layouts(json: &Value, path: &str) -> Vec<(String, Vec<String>)> {
    let file = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap();
    file["records"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| {
            let layouts = record["clang_record_layout"].as_array().unwrap();
            (
                record["name"].as_str().unwrap_or("-").to_owned(),
                layouts
                    .iter()
                    .map(|one| {
                        format!(
                            "{} {}",
                            one["build_profile_id"].as_str().unwrap(),
                            text(one)
                        )
                    })
                    .collect(),
            )
        })
        .collect()
}

fn expect(rows: &[(&str, &str, &str)]) -> Vec<(String, Vec<String>)> {
    rows.iter()
        .map(|(name, p64, p32)| {
            (
                (*name).to_owned(),
                vec![format!("p64 {p64}"), format!("p32 {p32}")],
            )
        })
        .collect()
}

/// 契約: ADR-080。構成のターゲットごとの大きさ・境界・memberの位置と、利用不可の理由
/// （そのとき3つの値はnull）。配置だけが翻訳単位で違うとき、形の指標は利用できるまま。
/// 出力は`--db`に保存したものを読み戻したもの（ADR-015）。
#[test]
fn the_layout_clang_computes_for_each_profile() {
    let tree = Fixture::new();
    let db = tree.0.join("l.sqlite");
    let json = analyze(&[
        &["--db".into(), db.to_str().unwrap().into()],
        &profile(
            &tree,
            "p64",
            X86_64,
            &["layout.c", "pack_a.c", "pack_b.c", "bad.c"],
        ),
        &profile(&tree, "p32", I386, &["layout.c"]),
    ]);

    let same = |name, layout| (name, layout, layout);
    assert_eq!(
        layouts(&json, "layout.c"),
        expect(&[
            same("padded", "12/4 c@0:8 i@32:32 d@64:8"),
            (
                "words",
                "32/8 c@0:8 l@64:64 p@128:64 d@192:64",
                "20/4 c@0:8 l@32:32 p@64:32 d@96:64",
            ),
            same("packed", "5/1 c@0:8 i@8:32"),
            same("aligned_to", "16/16 c@0:8"),
            same("pragma_pack", "6/2 c@0:8 i@16:32"),
            same(
                "bits",
                "12/4 a@0:3b -@3:5b b@8:4b -@32:0b c@32:9b plain@64:32",
            ),
            same("outer", "20/4 tag@0:8 -@32:64 u@96:64"),
            same("-", "8/4 x@0:16 y@32:32"),
            same("-", "8/4 i@0:32 b@0:48"),
            same("flexible", "4/4 n@0:32 tail@32:0"),
            same("empty", "0/1"),
            same("gone", "not_applicable"),
        ])
    );
    const ABSENT: &str = "missing_build_profile";
    for (path, name, layout) in [
        ("common.h", "common", "8/4 c@0:8 i@32:32"),
        ("shared.h", "shared", "translation_unit_dependent"),
        ("pack_b.c", "holds", "12/4 c@0:8 s@32:64"),
        ("bad.c", "lost", "missing_header"),
    ] {
        assert_eq!(
            layouts(&json, path),
            expect(&[(name, layout, ABSENT)]),
            "{path}"
        );
    }

    // The database holds what was printed.
    let stored: (i64, i64) = rusqlite::Connection::open(&db)
        .unwrap()
        .query_row(
            "SELECT l.size_bytes, m.offset_bits FROM record_layout AS l \
             JOIN record_definition AS r ON r.id = l.record_definition_id \
             JOIN record_layout_member AS m ON m.record_layout_id = l.id \
             WHERE r.name = 'words' AND l.build_profile_id = 'p32' AND m.name = 'd'",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .unwrap();
    assert_eq!(stored, (20, 96));
}

/// 契約: ADR-080。配置だけが違うヘッダーは、値の違いを述べる警告を一つ出し、
/// `TYPE_MEMBER_COUNT`は利用できるままで、`status`と`--require-complete`に数えない。
#[test]
fn a_layout_the_units_disagree_on_is_no_gap() {
    let tree = Fixture::new();
    let json = analyze(&[
        &["--require-complete".into()],
        &profile(&tree, "p64", X86_64, &["pack_a.c", "pack_b.c"]),
    ]);
    assert_eq!(json["status"], "complete");
    let shared = json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == "shared.h")
        .unwrap();
    let members = shared["records"][0]["values"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["metric_id"] == "TYPE_MEMBER_COUNT" && v["build_profile_id"] == "p64")
        .unwrap();
    assert_eq!(members["value"], 2);
    let warnings: Vec<&str> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|one| one["code"] == "translation_unit_dependent")
        .map(|one| {
            assert_eq!(one["path"], "shared.h");
            one["message"].as_str().unwrap()
        })
        .collect();
    assert_eq!(
        warnings,
        [
            "the translation units of build profile p64 give different values: \
          clang_record_layout size_bytes 5, alignment_bytes 1, offset_bits [0, 8] in pack_a.c; \
          clang_record_layout size_bytes 8, alignment_bytes 4, offset_bits [0, 32] in pack_b.c"
        ]
    );
}

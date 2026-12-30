//! ADR-107: the types of the members in `clang_record_layout`, `byte_order`
//! and `enums`. Expected values are hand-derived in
//! `tests/fixtures/c/layout_types/README.md`.

#[path = "support/capture_fixture.rs"]
mod capture_fixture;

use std::path::{Path, PathBuf};
use std::process::Command;

use capture_fixture::Fixture;
use serde_json::{Value, json};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap()
        .join("tests/fixtures/c/layout_types/src")
}

/// The fixture in its three profiles, read back from the database.
fn analyze() -> Value {
    let tree = Fixture::new();
    let config = tree.write("lcm.toml", b"[analysis]\nexclude = [\"excluded.h\"]\n");
    let mut command = Command::new(env!("CARGO_BIN_EXE_lcm"));
    command
        .args(["analyze", "--no-cache", "--config"])
        .arg(config)
        .arg("--root")
        .arg(root())
        .arg("--db")
        .arg(tree.0.join("l.sqlite"));
    for (name, options, files) in [
        (
            "p64",
            &["--target=x86_64-unknown-linux-gnu"][..],
            &["types.c", "other.c"][..],
        ),
        (
            "short",
            &["--target=arm-none-eabi", "-fshort-enums"],
            &["types.c"],
        ),
        ("big", &["--target=armeb-none-eabi"], &["types.c"]),
    ] {
        let entries: Vec<Value> = files
            .iter()
            .map(|file| {
                let mut arguments = vec!["clang"];
                arguments.extend(options);
                arguments.extend(["-I../sdk", "-c", file]);
                json!({"directory": root(), "file": file, "arguments": arguments})
            })
            .collect();
        let path = tree.write(
            &format!("{name}/compile_commands.json"),
            serde_json::to_string(&entries).unwrap().as_bytes(),
        );
        command.args([
            "--compile-commands".to_owned(),
            format!("{name}={}", path.display()),
        ]);
    }
    let out = command.output().unwrap();
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    serde_json::from_slice(&out.stdout).unwrap()
}

fn file<'a>(json: &'a Value, path: &str) -> &'a Value {
    json["result"]["files"]
        .as_array()
        .unwrap()
        .iter()
        .find(|file| file["path"] == path)
        .unwrap()
}

/// The layout of the record `name` of `path` in the profile `profile`.
fn layout<'a>(json: &'a Value, path: &str, name: &str, profile: &str) -> &'a Value {
    file(json, path)["records"]
        .as_array()
        .unwrap()
        .iter()
        .find(|record| record["name"] == name)
        .unwrap()["clang_record_layout"]
        .as_array()
        .unwrap()
        .iter()
        .find(|layout| layout["build_profile_id"] == profile)
        .unwrap()
}

/// An entity ID (path, position) as `path:line:column`.
fn place(id: &Value) -> String {
    let (path, [line, column]): (String, [u32; 2]) =
        serde_json::from_str(id.as_str().unwrap()).unwrap();
    format!("{path}:{line}:{column}")
}

/// Each member of a layout as the README writes its type.
fn types(layout: &Value) -> Vec<String> {
    layout["members"]
        .as_array()
        .unwrap()
        .iter()
        .map(|member| {
            let found = &member["type"];
            let lengths: Vec<String> = found["dimensions"]
                .as_array()
                .unwrap()
                .iter()
                .map(|length| length.as_i64().map_or("?".into(), |n| n.to_string()))
                .collect();
            let mut text = format!(
                "{} {}/{}",
                member["name"].as_str().unwrap_or("-"),
                found["kind"].as_str().unwrap(),
                found["element_bits"],
            );
            if !lengths.is_empty() {
                text += &format!("[{}]", lengths.join(","));
            }
            text += &format!(" {}", found["spelling"].as_str().unwrap());
            if !found["target"].is_null() {
                text += &format!(" -> {}", place(&found["target"]));
            }
            text
        })
        .collect()
}

/// 契約: ADR-107。memberの型は、typedefと修飾子を除き配列を要素まで外したもので、`target`は
/// 解析したファイルのエンティティだけを指す。`char`の符号・大きさ・バイトの順はターゲットの
/// もの。
#[test]
fn the_types_of_the_members() {
    let json = analyze();
    // By profile: the kind of `char`, the bits of a `long` or a pointer and of
    // an enum of small values, and the byte order.
    for (profile, char_kind, word, small, order) in [
        ("p64", "signed_integer", 64, 32, "little"),
        ("short", "unsigned_integer", 32, 8, "little"),
        ("big", "unsigned_integer", 32, 32, "big"),
    ] {
        for (record, expected) in [
            (
                "scalars",
                vec![
                    format!("plain {char_kind}/8 char"),
                    "narrow signed_integer/8 signed char".into(),
                    "byte unsigned_integer/8 unsigned char".into(),
                    "flag boolean/8 _Bool".into(),
                    "real floating/32 float".into(),
                    "half unsigned_integer/16 unsigned short".into(),
                    format!("wide signed_integer/{word} long"),
                    format!("text pointer/{word} const char *"),
                    format!("callback pointer/{word} int (*)(void)"),
                    "pair other/64 _Complex float".into(),
                    "bits unsigned_integer/32 unsigned int".into(),
                    format!("access enum/{small} enum mode -> types.c:8:1"),
                ],
            ),
            (
                "nested",
                vec![
                    "at struct/32 struct point -> types.h:1:1".into(),
                    "word union/32 union word -> types.h:3:1".into(),
                    format!("state enum/{small} state_t -> types.h:4:9"),
                    "color struct/32 _Atomic(struct rgb) -> types.h:2:1".into(),
                    "out struct/32 struct outside".into(),
                    format!("out_mode enum/{small} enum outside_mode"),
                    "left_out struct/32 struct excluded".into(),
                    "made struct/32 struct made".into(),
                    format!("hidden enum/{small} enum hidden"),
                    "unnamed struct/32 struct (unnamed) -> types.c:38:5".into(),
                    "- union/32 union (anonymous) -> types.c:39:5".into(),
                ],
            ),
            (
                "arrays",
                vec![
                    "grid unsigned_integer/16[2,3] unsigned short".into(),
                    "corners struct/32[4] struct point -> types.h:1:1".into(),
                    format!("names pointer/{word}[2] char *"),
                    "none signed_integer/32[0] int".into(),
                    format!("tail {char_kind}/8[?,4] char"),
                ],
            ),
        ] {
            let layout = layout(&json, "types.c", record, profile);
            assert_eq!(types(layout), expected, "{record} in {profile}");
            assert_eq!(layout["byte_order"], order);
        }
    }
}

/// An enum in a profile as the README writes it, or the reason, whose three
/// values are null.
fn enum_text(profile: &Value) -> String {
    if profile["availability"] != "available" {
        for key in ["size_bits", "signed", "constants"] {
            assert_eq!(profile.get(key), Some(&Value::Null), "{profile}");
        }
        return profile["unavailable_reason"].as_str().unwrap().to_owned();
    }
    assert_eq!(profile["unavailable_reason"], Value::Null);
    let mut text = format!(
        "{} {}",
        profile["size_bits"],
        if profile["signed"] == true {
            "signed"
        } else {
            "unsigned"
        }
    );
    for constant in profile["constants"].as_array().unwrap() {
        text += &format!(
            " {}={}",
            constant["name"].as_str().unwrap(),
            constant["value"].as_str().unwrap()
        );
    }
    text
}

/// 契約: ADR-107。`enums`は、ファイルに書かれ、どれかの構成が読んだ`enum`の定義で、書かれた順。
/// 構成ごとの大きさ・符号・定数と、recordのEと同じ利用不可の理由を持つ。
#[test]
fn the_enums_of_a_file() {
    let json = analyze();
    for (path, expected) in [
        (
            "types.c",
            vec![
                (
                    "types.c:8:1 mode",
                    [
                        "32 unsigned READ=0 WRITE=1",
                        "8 unsigned READ=0 WRITE=1",
                        "32 unsigned READ=0 WRITE=1",
                    ],
                ),
                (
                    "types.c:50:1 big",
                    ["64 signed NEGATIVE=-1 BEYOND=4294967296"; 3],
                ),
                (
                    "types.c:51:1 top",
                    ["64 unsigned TOP=18446744073709551615"; 3],
                ),
                (
                    "types.c:54:1 color",
                    [
                        "32 unsigned RED=0 GREEN=1",
                        "8 unsigned RED=0 GREEN=1",
                        "32 unsigned RED=0 GREEN=1",
                    ],
                ),
                (
                    "types.c:61:1 arm_only",
                    ["not_applicable", "8 unsigned ARM=3", "32 unsigned ARM=3"],
                ),
            ],
        ),
        (
            "types.h",
            vec![(
                "types.h:4:9 state_t",
                [
                    "32 unsigned OFF=0 ON=5 LAST=6",
                    "8 unsigned OFF=0 ON=5 LAST=6",
                    "32 unsigned OFF=0 ON=5 LAST=6",
                ],
            )],
        ),
        (
            "shared.h",
            vec![(
                "shared.h:1:1 differs",
                [
                    "translation_unit_dependent",
                    "8 unsigned FIRST=0 SECOND=1",
                    "32 unsigned FIRST=0 SECOND=1",
                ],
            )],
        ),
        (
            "other.c",
            vec![(
                "other.c:4:1 -",
                [
                    "32 unsigned UNNAMED=7",
                    "missing_build_profile",
                    "missing_build_profile",
                ],
            )],
        ),
    ] {
        let found: Vec<(String, Vec<String>)> = file(&json, path)["enums"]
            .as_array()
            .unwrap()
            .iter()
            .map(|one| {
                let name = one["name"].as_str().unwrap_or("-");
                let profiles = one["profiles"].as_array().unwrap();
                let ids: Vec<&str> = profiles
                    .iter()
                    .map(|profile| profile["build_profile_id"].as_str().unwrap())
                    .collect();
                assert_eq!(ids, ["p64", "short", "big"]);
                (
                    format!("{} {name}", place(&one["id"])),
                    profiles.iter().map(enum_text).collect(),
                )
            })
            .collect();
        let expected: Vec<(String, Vec<String>)> = expected
            .into_iter()
            .map(|(name, texts)| (name.to_owned(), texts.map(str::to_owned).to_vec()))
            .collect();
        assert_eq!(found, expected, "{path}");
    }
}

/// 契約: ADR-107。翻訳単位で型だけが違う配置と、定数の違う`enum`は、違う所を述べる警告を
/// 一つずつ出し、`status`に数えない。
#[test]
fn units_that_differ_in_a_type_or_an_enum() {
    let json = analyze();
    let retyped = layout(&json, "shared.h", "retyped", "p64");
    assert_eq!(retyped["unavailable_reason"], "translation_unit_dependent");
    assert_eq!(retyped["byte_order"], Value::Null);
    let retyped = layout(&json, "shared.h", "retyped", "big");
    assert_eq!(
        types(retyped),
        ["same signed_integer/32 int", "value signed_integer/32 int"]
    );
    let mut warnings: Vec<&str> = json["diagnostics"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|one| one["code"] == "translation_unit_dependent")
        .map(|one| {
            assert_eq!(one["path"], "shared.h");
            one["message"].as_str().unwrap()
        })
        .collect();
    warnings.sort_unstable();
    assert_eq!(
        warnings,
        [
            "the translation units of build profile p64 give different values: \
             clang_record_layout size_bytes 8, alignment_bytes 4, offset_bits [0, 32], \
             type of value int (32 bits) in types.c; \
             clang_record_layout size_bytes 8, alignment_bytes 4, offset_bits [0, 32], \
             type of value unsigned int (32 bits) in other.c",
            "the translation units of build profile p64 give different values: \
             enum size_bits 32, signed false, differing constants [SECOND = 1] in types.c; \
             enum size_bits 32, signed false, differing constants [ADDED = 1, SECOND = 2] in other.c",
        ]
    );
}

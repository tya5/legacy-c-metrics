use std::io::Cursor;

use super::*;
use crate::capture_fixture::Fixture;

fn parse(bytes: &[u8], limits: Limits) -> Result<Vec<String>, InputError> {
    let mut records = Vec::new();
    let mut input = BufReader::with_capacity(2, Cursor::new(bytes));
    read_records(&mut input, Path::new("list"), limits, |line, name| {
        assert_eq!(line, records.len() + 1);
        records
            .push(logical_path(name).ok_or_else(|| InputError::invalid(Some(line), "bad name"))?);
        Ok(())
    })?;
    Ok(records)
}

#[test]
fn portable_name_rules_are_lexical_and_keep_unicode_and_internal_whitespace() {
    for (input, expected) in [
        ("./日本/./内 部.c", "日本/内 部.c"),
        ("./a\u{a0}b/COM0.h", "a\u{a0}b/COM0.h"),
        ("COM10", "COM10"),
        ("#not a comment", "#not a comment"),
        ("-", "-"),
        ("a\u{feff}b", "a\u{feff}b"),
        ("e\u{301}.c", "e\u{301}.c"),
    ] {
        assert_eq!(logical_path(input).as_deref(), Some(expected));
    }
    for input in [
        "",
        ".",
        "./.",
        "/a",
        "//a",
        "a/",
        "a//b",
        "../a",
        "a/../b",
        "C:a",
        "C:/a",
        r"a\b",
        "<a",
        ">a",
        "a\"",
        "a|b",
        "a?b",
        "a*b",
        "a.",
        "a ",
        "a\u{a0}/b",
        "a\t",
        "a\u{85}",
        "a\0",
        "a\u{007f}",
        "a\u{0080}b",
        "Nul.h",
        "pRn/ok",
        "CONIN$.c",
        "CONOUT$",
        "cOm9",
        "lPt1.c",
        "COM¹.c",
        "lpt²",
        "COM³ .h",
        "cON\u{a0}.h",
        "AUX",
    ] {
        assert_eq!(logical_path(input), None, "{input:?}");
    }
}

#[test]
fn streaming_record_limits_include_terminators_and_require_real_eof() {
    let limits = Limits {
        document: 7,
        record: 4,
        entries: 2,
        paths: 100,
    };
    assert_eq!(parse(b"aa\r\nbbb", limits).unwrap(), ["aa", "bbb"]);
    assert_eq!(parse(b"abcd", limits).unwrap(), ["abcd"]);
    assert_eq!(parse(b"abc\n", limits).unwrap(), ["abc"]);
    assert_eq!(
        parse(b"aa\r\nbbb\n", limits).unwrap_err().message,
        "source list document bytes limit exceeded (7)"
    );
    assert_eq!(
        parse(b"abcd\n", limits).unwrap_err().message,
        "source list record bytes limit exceeded (4)"
    );
    assert_eq!(
        parse(b"abc\r\n", limits).unwrap_err().message,
        "source list record bytes limit exceeded (4)"
    );
    assert_eq!(
        parse(b"abcde", limits).unwrap_err().message,
        "source list record bytes limit exceeded (4)"
    );
    assert_eq!(
        parse(b"a\nb\nc", limits).unwrap_err().message,
        "source list entries limit exceeded (2)"
    );
    let mut huge = BufReader::with_capacity(3, io::repeat(b'x'));
    let err =
        read_records(&mut huge, Path::new("list"), limits, |_, _| unreachable!()).unwrap_err();
    assert_eq!(err.code, "source_list_limit");
    assert_eq!(err.line, Some(1));
    for invalid in [
        b"".as_slice(),
        b"\n",
        b"a\n\n",
        b"a\r",
        b"\xff",
        b"\xef\xbb\xbfa",
    ] {
        assert_eq!(
            parse(invalid, limits).unwrap_err().code,
            "invalid_source_list",
            "{invalid:?}"
        );
    }
}

#[test]
fn retained_path_budget_charges_logical_canonical_and_shared_display_bytes() {
    let tree = Fixture::new();
    let file = tree.write("a.c", b"").canonicalize().unwrap();
    let root = file.parent().unwrap();
    let exact = file.as_os_str().as_encoded_bytes().len() + 2 * "a.c".len();
    let path = Path::new("list");
    assert_eq!(
        prepare_reader(
            root,
            path,
            Cursor::new(b"a.c"),
            Limits {
                paths: exact,
                ..LIMITS
            },
            &mut Excluder::new(&[]),
        )
        .unwrap()
        .len(),
        1
    );
    let err = prepare_reader(
        root,
        path,
        Cursor::new(b"a.c"),
        Limits {
            paths: exact - 1,
            ..LIMITS
        },
        &mut Excluder::new(&[]),
    )
    .unwrap_err();
    assert_eq!(err.code, "source_list_limit");
    assert_eq!(err.line, Some(1));
}

use super::Glob;

/// ADR-023 `exclude`: root-relative POSIX globs. `*`/`?` stay in one segment, a
/// `**` segment spans any number of segments (also none), and the rest is literal.
#[test]
fn globs_match_root_relative_paths() {
    // (pattern, matching paths, non-matching paths)
    let cases: [(&str, &[&str], &[&str]); 6] = [
        (
            "third_party/**",
            &["third_party/a.c", "third_party/x/y/z.c"],
            &["src/third_party/a.c", "third_party_extra/a.c"],
        ),
        ("*.c", &["a.c", "main.c"], &["src/a.c", "a.h"]),
        ("**/gen/*.c", &["gen/a.c", "x/y/gen/a.c"], &["gen/sub/a.c"]),
        ("src/?.c", &["src/a.c"], &["src/ab.c", "src/.c"]),
        ("build/**", &["build/a/b.c"], &["builder/a.c"]),
        ("a/b.c", &["a/b.c"], &["a/b.cc", "x/a/b.c"]),
    ];
    for (pattern, yes, no) in cases {
        let glob = Glob::parse(pattern).unwrap();
        for path in yes {
            assert!(glob.matches(path), "{pattern} should match {path}");
        }
        for path in no {
            assert!(!glob.matches(path), "{pattern} should not match {path}");
        }
    }
    for bad in ["", "/abs", "a//b", "a/../b", "./a", "a\\b"] {
        assert!(Glob::parse(bad).is_err(), "{bad:?} is not a valid glob");
    }
}

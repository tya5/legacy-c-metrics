use super::{Glob, NamePattern};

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

/// ADR-068, ADR-071 name patterns: `*` is the only special character and matches any run
/// of characters (also none); the rest must match the whole name.
#[test]
fn name_patterns_match_whole_names() {
    // (pattern, matching names, non-matching names)
    let cases: [(&str, &[&str], &[&str]); 4] = [
        (
            "*_IRQHandler",
            &["TIM2_IRQHandler", "_IRQHandler"],
            &["TIM2_IRQHandler2", "IRQHandler"],
        ),
        (
            "SysTick_Handler",
            &["SysTick_Handler"],
            &["SysTick_Handler_", "xSysTick_Handler"],
        ),
        ("ISR_*_*", &["ISR_a_b", "ISR__"], &["ISR_a", "xISR_a_b"]),
        ("*a*a*", &["aa", "banana"], &["a", "bab"]),
    ];
    for (pattern, yes, no) in cases {
        let name = NamePattern::parse(pattern).unwrap();
        for function in yes {
            assert!(name.matches(function), "{pattern} {function}");
        }
        for function in no {
            assert!(!name.matches(function), "{pattern} {function}");
        }
    }
}

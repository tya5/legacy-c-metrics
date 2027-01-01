use clap::CommandFactory;

use super::Cli;

fn check(command: &mut clap::Command, path: &str, seen: &mut usize) {
    let path = format!("{path} {}", command.get_name());
    let help = command.render_long_help().to_string();
    // CJK punctuation, kana, ideographs and full-width forms.
    let japanese = help.chars().find(|c| {
        matches!(c, '\u{3000}'..='\u{30ff}' | '\u{4e00}'..='\u{9fff}' | '\u{ff00}'..='\u{ffef}')
    });
    assert_eq!(japanese, None, "help of{path}:\n{help}");
    *seen += 1;
    for sub in command.get_subcommands_mut() {
        check(sub, &path, seen);
    }
}

// ADR-116.
#[test]
fn every_help_text_is_english() {
    let mut command = Cli::command();
    command.build();
    let mut seen = 0;
    check(&mut command, "", &mut seen);
    assert!(seen > command.get_subcommands().count());
}

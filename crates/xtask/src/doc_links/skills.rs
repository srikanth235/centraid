use clap::{CommandFactory, Parser, error::ErrorKind};

use super::{Finding, Report};
use crate::{Cli, Command, gate};

pub(super) fn check(file: &str, text: &str, report: &mut Report) {
    if !file.starts_with(".claude/skills/") || file.contains("/general/") {
        return;
    }

    let words = text.split_whitespace().count();
    let limit = if file.ends_with("/SKILL.md") {
        500
    } else {
        2000
    };
    if words > limit {
        report
            .warnings
            .push(format!("{file} has {words} words (guidance: {limit})"));
    }

    for (index, line) in text.lines().enumerate() {
        let inline = line.split('`').skip(1).step_by(2);
        for snippet in inline.chain([line.trim_start()]) {
            let Some(args) = snippet.strip_prefix("cargo xtask ") else {
                continue;
            };
            let args = args.split('#').next().unwrap_or_default().trim();
            if let Err(why) = validate(args) {
                report.findings.push(Finding {
                    file: file.to_owned(),
                    line: index + 1,
                    dest: format!("cargo xtask {args}"),
                    why,
                });
            }
        }
    }
}

fn validate(args: &str) -> Result<(), String> {
    let mut words = args.split_whitespace();
    let Some(name) = words.next() else {
        return Ok(());
    };
    if name.starts_with('<') {
        return Ok(());
    }
    // A bare command or usage template names a command without supplying runnable arguments.
    if words.next().is_none() || args.contains(['[', '<', '\\']) {
        if Cli::command().find_subcommand(name).is_none() {
            return Err("unknown xtask command".into());
        }
        if name != "gate" || args == name || args.contains("--profile <") {
            return Ok(());
        }
    }
    let cli = match Cli::try_parse_from(["xtask"].into_iter().chain(args.split_whitespace())) {
        Ok(cli) => cli,
        Err(error)
            if matches!(
                error.kind(),
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
            ) =>
        {
            return Ok(());
        }
        Err(error) => return Err(error.to_string()),
    };
    if let Command::Gate {
        profile,
        lane: Some(lane),
    } = cli.command
        && !lane.starts_with('<')
        && !gate::steps(profile).iter().any(|step| step.name == lane)
    {
        return Err(format!("unknown lane for the {} profile", profile.name()));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_the_actual_profile_and_lane_in_prose_and_shell_examples() {
        let mut report = Report::default();
        check(
            ".claude/skills/land/gate.md",
            "Try `cargo xtask gate --profile pr --lane release-build`.\n\n```sh\n  cargo xtask gate --profile nightly --lane release-build # ok\ncargo xtask gate --profile pr --lane model-record\n```",
            &mut report,
        );
        let lines: Vec<_> = report.findings.iter().map(|f| f.line).collect();
        assert_eq!(lines, [1, 5]);
    }

    #[test]
    fn rejects_unknown_names_and_flags_without_executing_commands() {
        for args in [
            "unknown",
            "unknown <name>",
            "gate --profile release",
            "gate --profile local --lane",
            "gate --profile mobile-jvm --lane doc-links",
            "rules copy",
            "design --no-such-option",
        ] {
            assert!(validate(args).is_err(), "{args}");
        }
        for args in [
            "rules",
            "gate",
            "gate --help",
            "backup-fake",
            "model-pin --url <url>",
            "gate --profile pr --lane <step>",
            "design --check --render",
        ] {
            assert!(validate(args).is_ok(), "{args}");
        }
    }

    #[test]
    fn size_is_advisory_and_external_references_are_excluded() {
        let text = "word ".repeat(501);
        let mut report = Report::default();
        check(".claude/skills/product/SKILL.md", &text, &mut report);
        check(
            ".claude/skills/stack/security/general/example/SKILL.md",
            "cargo xtask unknown",
            &mut report,
        );
        assert_eq!(report.warnings.len(), 1);
        assert!(report.findings.is_empty());
    }
}

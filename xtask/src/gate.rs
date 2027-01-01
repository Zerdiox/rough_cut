use crate::check_deps;
use crate::workspace;
use anyhow::{Context, Result};
use std::env;
use std::process::{Command, ExitCode};

const PROGRESS_WORDS: [&str; 11] = [
    "Compiling",
    "Checking",
    "Finished",
    "Running",
    "Doc-tests",
    "Blocking",
    "Downloaded",
    "Downloading",
    "Updating",
    "Locking",
    "Fresh",
];
const LINES_SHOWN_WHEN_FILTERING_LEFT_NOTHING: usize = 30;
const LINT_EVERYTHING: [&str; 8] = [
    "clippy",
    "--workspace",
    "--all-targets",
    "--features",
    "rc-platform/test-support,rc-player/test-support,rc-tools/test-support",
    "--",
    "-D",
    "warnings",
];

struct Ran {
    succeeded: bool,
    said: String,
}

fn cargo(arguments: &[&str]) -> Result<Ran> {
    let cargo = env::var("CARGO").unwrap_or_else(|_| "cargo".into());
    program(&cargo, arguments)
}

fn program(program: &str, arguments: &[&str]) -> Result<Ran> {
    let ran = Command::new(program)
        .args(arguments)
        .current_dir(workspace::root()?)
        .output()
        .with_context(|| format!("running {program} {}", arguments.join(" ")))?;
    let mut said = String::from_utf8_lossy(&ran.stdout).into_owned();
    said.push_str(&String::from_utf8_lossy(&ran.stderr));
    Ok(Ran {
        succeeded: ran.status.success(),
        said,
    })
}

fn is_progress(line: &str) -> bool {
    let line = line.trim_start();
    PROGRESS_WORDS.iter().any(|word| {
        line.strip_prefix(word)
            .is_some_and(|rest| rest.starts_with(' '))
    })
}

pub fn diagnostics(said: &str) -> String {
    let mut kept: Vec<&str> = Vec::new();
    for line in said.lines() {
        let follows_an_empty_line = kept.last().is_none_or(|before| before.trim().is_empty());
        if is_progress(line) || (line.trim().is_empty() && follows_an_empty_line) {
            continue;
        }
        kept.push(line);
    }
    while kept.last().is_some_and(|last| last.trim().is_empty()) {
        kept.pop();
    }
    kept.join("\n")
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterAnError {
    Nothing,
    ItsCauseMayFollow,
    InsideItsCause,
}

pub fn test_failures(said: &str) -> String {
    if !said.lines().any(|line| line.starts_with("test result:")) {
        return diagnostics(said);
    }
    let mut kept = Vec::new();
    let mut in_failures = false;
    let mut after_an_error = AfterAnError::Nothing;
    for line in said.lines() {
        if after_an_error != AfterAnError::Nothing {
            if line.trim().is_empty() {
                continue;
            }
            let begins_the_cause =
                after_an_error == AfterAnError::ItsCauseMayFollow && line.starts_with("Caused by:");
            let continues_the_cause = after_an_error == AfterAnError::InsideItsCause
                && line.starts_with("  ")
                && !is_progress(line);
            if begins_the_cause || continues_the_cause {
                kept.push(line);
                after_an_error = AfterAnError::InsideItsCause;
                continue;
            }
            after_an_error = AfterAnError::Nothing;
        }
        if line == "failures:" {
            in_failures = true;
        }
        if in_failures {
            kept.push(line);
        }
        if line.starts_with("test result:") {
            if !in_failures && !line.starts_with("test result: ok") {
                kept.push(line);
            }
            in_failures = false;
        } else if line.starts_with("error: ") && !in_failures {
            kept.push(line);
            after_an_error = AfterAnError::ItsCauseMayFollow;
        }
    }
    kept.join("\n")
}

pub fn or_the_last_lines(filtered: String, said: &str) -> String {
    if !filtered.trim().is_empty() {
        return filtered;
    }
    let lines: Vec<&str> = said.lines().collect();
    let shown_from = lines
        .len()
        .saturating_sub(LINES_SHOWN_WHEN_FILTERING_LEFT_NOTHING);
    lines
        .into_iter()
        .skip(shown_from)
        .collect::<Vec<_>>()
        .join("\n")
}

pub fn passed_tests(said: &str) -> u64 {
    said.lines()
        .filter_map(|line| line.strip_prefix("test result: "))
        .filter_map(|result| {
            let words: Vec<&str> = result.split_whitespace().collect();
            let passed = words
                .iter()
                .position(|word| word.trim_end_matches(';') == "passed")?;
            words.get(passed.checked_sub(1)?)?.parse::<u64>().ok()
        })
        .sum()
}

pub fn deny_errors(said: &str) -> String {
    let mut kept = Vec::new();
    let mut in_an_error = false;
    for line in said.lines() {
        if line.starts_with("error") {
            in_an_error = true;
        } else if line.starts_with("warning") {
            in_an_error = false;
        }
        if in_an_error || line.contains("FAILED") {
            kept.push(line);
        }
    }
    diagnostics(&kept.join("\n"))
}

fn failed_at(step: &str, why: &str) -> ExitCode {
    if !why.trim().is_empty() {
        eprintln!("{why}");
    }
    eprintln!("gate: FAILED at {step}");
    ExitCode::FAILURE
}

pub fn run() -> Result<ExitCode> {
    let format = cargo(&["fmt", "--check"])?;
    if !format.succeeded {
        return Ok(failed_at(
            "fmt",
            &or_the_last_lines(diagnostics(&format.said), &format.said),
        ));
    }
    let test = cargo(&["test", "--workspace"])?;
    if !test.succeeded {
        return Ok(failed_at(
            "test",
            &or_the_last_lines(test_failures(&test.said), &test.said),
        ));
    }
    let passed = passed_tests(&test.said);
    let clippy = cargo(&LINT_EVERYTHING)?;
    if !clippy.succeeded {
        return Ok(failed_at(
            "clippy",
            &or_the_last_lines(diagnostics(&clippy.said), &clippy.said),
        ));
    }
    let violations = check_deps::violations()?;
    if !violations.is_empty() {
        return Ok(failed_at("check-deps", &violations.join("\n")));
    }
    let deny = cargo(&["deny", "check"])?;
    if !deny.succeeded {
        return Ok(failed_at(
            "deny",
            &or_the_last_lines(deny_errors(&deny.said), &deny.said),
        ));
    }
    let machete = program("cargo-machete", &[])?;
    if !machete.succeeded {
        return Ok(failed_at(
            "machete",
            &or_the_last_lines(diagnostics(&machete.said), &machete.said),
        ));
    }
    println!("gate: ok (fmt, test {passed} passed, clippy, check-deps, deny, machete)");
    Ok(ExitCode::SUCCESS)
}

#[cfg(test)]
mod tests {
    use super::{deny_errors, diagnostics, or_the_last_lines, passed_tests, test_failures};

    const GREEN_TESTS: &str = "\
   Compiling rc-player v0.1.0
    Finished `test` profile [unoptimized + debuginfo] target(s) in 3.1s
     Running unittests src/lib.rs (target/debug/deps/rc_player-1)

running 2 tests
test a ... ok
test b ... ok

test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

     Running unittests src/lib.rs (target/debug/deps/rc_tools-2)

running 30 tests
test result: ok. 30 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 1.3s
";

    const RED_TESTS: &str = "\
     Running unittests src/lib.rs (target/debug/deps/rc_player-1)

running 2 tests
test a ... ok
test b ... FAILED

failures:

---- b stdout ----

thread 'b' panicked at src/lib.rs:10:5:
assertion `left == right` failed
  left: 1
 right: 2

failures:
    b

test result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s

error: test failed, to rerun pass `-p rc-player --lib`
";

    #[test]
    fn passed_tests_are_counted_over_all_test_programs() {
        assert_eq!(passed_tests(GREEN_TESTS), 32);
        assert_eq!(passed_tests(RED_TESTS), 1);
        assert_eq!(passed_tests("nothing"), 0);
    }

    #[test]
    fn failing_tests_show_only_their_output_and_result() {
        let shown = test_failures(RED_TESTS);

        assert!(shown.starts_with("failures:"), "{shown}");
        assert!(shown.contains("assertion `left == right` failed"));
        assert!(shown.contains("test result: FAILED. 1 passed; 1 failed"));
        assert!(shown.contains("error: test failed, to rerun pass `-p rc-player --lib`"));
        assert!(!shown.contains("test a ... ok"), "{shown}");
        assert!(!shown.contains("Running"), "{shown}");
    }

    #[test]
    fn test_programs_that_passed_add_nothing_to_a_failure() {
        let shown = test_failures(&format!("{GREEN_TESTS}{RED_TESTS}"));

        assert!(!shown.contains("30 passed"), "{shown}");
        assert!(!shown.contains("test result: ok"), "{shown}");
    }

    #[test]
    fn tests_that_do_not_compile_show_the_compiler_errors() {
        let said = "   Compiling x v0.1.0\nerror[E0308]: mismatched types\n  --> src/lib.rs:1:1\n\nerror: could not compile `x`\n";

        assert_eq!(
            test_failures(said),
            "error[E0308]: mismatched types\n  --> src/lib.rs:1:1\n\nerror: could not compile `x`"
        );
    }

    #[test]
    fn lint_errors_are_shown_without_cargos_progress_lines() {
        let said = "    Checking rc-tools v0.1.0\n\n\nerror: redundant closure\n  --> src/a.rs:3:4\n   |\n\n    Finished `dev` profile\n";

        assert_eq!(
            diagnostics(said),
            "error: redundant closure\n  --> src/a.rs:3:4\n   |"
        );
    }

    #[test]
    fn a_test_program_that_crashed_shows_why() {
        let crashed = format!(
            "{GREEN_TESTS}     Running unittests src/lib.rs (target/debug/deps/rc_platform-3)\n\nrunning 5 tests\ntest a ... ok\nerror: test failed, to rerun pass `-p rc-platform --lib`\n\nCaused by:\n  process didn't exit successfully: `rc_platform-3.exe` (exit code: 0xc0000409, STATUS_STACK_BUFFER_OVERRUN)\n"
        );

        let shown = test_failures(&crashed);

        assert!(
            shown.contains("to rerun pass `-p rc-platform --lib`"),
            "{shown}"
        );
        assert!(shown.contains("Caused by:"), "{shown}");
        assert!(shown.contains("STATUS_STACK_BUFFER_OVERRUN"), "{shown}");
        assert!(!shown.contains("30 passed"), "{shown}");
    }

    #[test]
    fn when_filtering_leaves_nothing_the_last_lines_are_shown() {
        let said = (1..=50)
            .map(|number| format!("line {number}"))
            .collect::<Vec<_>>()
            .join("\n");

        let shown = or_the_last_lines(String::new(), &said);

        assert!(shown.starts_with("line 21\n"), "{shown}");
        assert!(shown.ends_with("line 50"), "{shown}");
        assert_eq!(or_the_last_lines("kept".into(), &said), "kept");
    }

    #[test]
    fn an_error_of_the_licence_check_keeps_the_empty_lines_inside_it() {
        let said = "error[unmaintained]: crate is unmaintained\n  ┌─ Cargo.lock:12:1\n\n  = ID: RUSTSEC-0000-0000\n  = see the advisory\n\nwarning[duplicate]: dup\n\nadvisories FAILED, bans ok, licenses ok, sources ok\n";

        let shown = deny_errors(said);

        assert!(shown.contains("RUSTSEC-0000-0000"), "{shown}");
        assert!(!shown.contains("dup"), "{shown}");
        assert!(shown.ends_with("advisories FAILED, bans ok, licenses ok, sources ok"));
    }

    #[test]
    fn the_licence_check_shows_its_errors_and_its_summary_and_no_warnings() {
        let said = "warning[duplicate]: found 2 duplicate entries for crate 'syn'\n  ┌─ x\n\nerror[rejected]: failed to satisfy license requirements\n  ┌─ y\n  │ license = \"GPL-3.0\"\n\nadvisories ok, bans ok, licenses FAILED, sources ok\n";

        let shown = deny_errors(said);

        assert!(shown.starts_with("error[rejected]"), "{shown}");
        assert!(shown.contains("GPL-3.0"));
        assert!(shown.ends_with("advisories ok, bans ok, licenses FAILED, sources ok"));
        assert!(!shown.contains("duplicate"), "{shown}");
    }
}

//! Exact allowlist and direct command construction for project validation.
//!
//! These commands can execute arbitrary code from the project through build
//! scripts, macros, plugins, and tests. Only enable direct project checks for
//! projects trusted by the user.

use tokio::process::Command;

type CheckSpec = (&'static str, &'static [&'static str]);

/// Returns whether `command` is an exact, allowlisted project validation
/// command.
///
/// Matching is exact: extra whitespace, arguments, paths, environment
/// assignments, shell operators, and newlines are rejected. Because these
/// commands may execute project-controlled code, callers must only enable
/// automatic approval for trusted projects.
pub fn is_project_check(command: &str) -> bool {
    project_check(command).is_some()
}

pub(crate) fn direct_command(command: &str) -> Option<Command> {
    let (program, args) = project_check(command)?;
    let mut process = Command::new(program);
    process.args(args);
    Some(process)
}

fn project_check(command: &str) -> Option<CheckSpec> {
    match command {
        "cargo check" => Some(("cargo", &["check"])),
        "cargo test" => Some(("cargo", &["test"])),
        "cargo test --workspace" => Some(("cargo", &["test", "--workspace"])),
        "cargo check --workspace" => Some(("cargo", &["check", "--workspace"])),
        "cargo clippy" => Some(("cargo", &["clippy"])),
        "cargo fmt --all -- --check" => Some(("cargo", &["fmt", "--all", "--", "--check"])),
        "cargo test --locked" => Some(("cargo", &["test", "--locked"])),
        "cargo test --workspace --locked" => Some(("cargo", &["test", "--workspace", "--locked"])),
        "go test ./..." => Some(("go", &["test", "./..."])),
        "dart analyze" => Some(("dart", &["analyze"])),
        #[cfg(unix)]
        "flutter test" => Some(("flutter", &["test"])),
        "python -m pytest" => Some(("python", &["-m", "pytest"])),
        "python -m unittest" => Some(("python", &["-m", "unittest"])),
        "python3 -m pytest" => Some(("python3", &["-m", "pytest"])),
        "pytest" => Some(("pytest", &[])),
        "git status --short" => Some(("git", &["status", "--short"])),
        "git diff --check" => Some(("git", &["diff", "--check"])),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_exact_project_checks() {
        for candidate in [
            "cargo check",
            "cargo test",
            "cargo test --workspace",
            "cargo check --workspace",
            "cargo clippy",
            "cargo fmt --all -- --check",
            "cargo test --locked",
            "cargo test --workspace --locked",
            "go test ./...",
            "dart analyze",
            "python -m pytest",
            "python -m unittest",
            "python3 -m pytest",
            "pytest",
            "git status --short",
            "git diff --check",
        ] {
            assert!(is_project_check(candidate), "{candidate}");
            assert!(direct_command(candidate).is_some(), "{candidate}");
        }
        #[cfg(unix)]
        {
            assert!(is_project_check("flutter test"));
            assert!(direct_command("flutter test").is_some());
        }
        #[cfg(not(unix))]
        assert!(!is_project_check("flutter test"));
    }

    #[test]
    fn rejects_unsafe_or_inexact_commands() {
        for candidate in [
            "",
            " cargo test",
            "cargo  test",
            "cargo test ",
            "cargo test --workspace --all-features",
            "cargo test -- --nocapture",
            "cargo test; echo done",
            "cargo test && echo done",
            "cargo test | tee out",
            "cargo test\nrm -rf .",
            "cargo test\r\necho x",
            "cargo test --manifest-path ../Cargo.toml",
            "CARGO_TARGET_DIR=../target cargo test",
            "npm test",
            "npm.cmd test",
            "flutter.bat test",
            "flutter.cmd test",
            "git status",
            "git diff --check -- .",
            "python -m pytest -k secret",
            "sh -c 'cargo test'",
            "cargo",
        ] {
            assert!(!is_project_check(candidate), "{candidate:?}");
            assert!(direct_command(candidate).is_none(), "{candidate:?}");
        }
    }
}

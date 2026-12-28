//! Exact allowlist and direct command construction for project validation.
//!
//! These commands can execute arbitrary code from the project through build
//! scripts, macros, plugins, and tests. Only enable direct project checks for
//! projects trusted by the user.

use tokio::process::Command;

/// Exact, tokenized validation commands. No shell expansion, user-supplied
/// arguments or arbitrary scripts. Checks still run project code.
pub const PROJECT_CHECKS: &[&str] = &[
    "cargo check",
    "cargo test",
    "cargo test --workspace",
    "cargo check --workspace",
    "cargo clippy",
    "cargo fmt --all -- --check",
    "cargo test --locked",
    "cargo test --workspace --locked",
    "go test ./...",
    "go vet ./...",
    "dart analyze",
    "dart test",
    "flutter analyze",
    "flutter test",
    "python -m pytest",
    "python -m unittest",
    "python3 -m pytest",
    "python3 -m unittest",
    "pytest",
    "git status --short",
    "git diff --check",
    "npm test",
    "npm run build",
    "npm run lint",
    "pnpm test",
    "pnpm run build",
    "pnpm run lint",
    "yarn test",
    "yarn build",
    "yarn lint",
    "dotnet test",
    "dotnet build",
    "swift test",
    "bundle exec rspec",
    "mvn test",
    "gradle test",
    "bun test",
    "deno test",
    "zig build test",
];

pub fn is_project_check(command: &str) -> bool {
    PROJECT_CHECKS.contains(&command)
}

pub(crate) fn direct_command(command: &str) -> Option<Command> {
    let literal = PROJECT_CHECKS
        .iter()
        .find(|candidate| **candidate == command)?;
    let mut args = literal.split(' ');
    let program = args.next()?;
    #[cfg(windows)]
    let program = match program {
        "npm" => "npm.cmd",
        "pnpm" => "pnpm.cmd",
        "yarn" => "yarn.cmd",
        "flutter" => "flutter.bat",
        "mvn" => "mvn.cmd",
        "gradle" => "gradle.bat",
        "bundle" => "bundle.bat",
        p => p,
    };
    let mut process = Command::new(program);
    process.args(args);
    Some(process)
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
        for &command in PROJECT_CHECKS {
            assert!(direct_command(command).is_some());
            assert!(!is_project_check(&format!("{command} && echo extra")));
        }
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
            "npm test -- --watch",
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

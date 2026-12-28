//! Console binary. Kept separate from GPUI so servers need no windowing libraries.
mod runner;

use std::{env, io::Read, path::PathBuf, process::ExitCode};

use aircode_ai::{AiClient, ApiKey, CredentialStore, ProviderConfig, ProviderKind, SettingsStore};
use tokio_util::sync::CancellationToken;

const HELP: &str = "\
aircode-cli run [OPTIONS] \"task\"    Read the task from stdin with -
  --project DIR                  Project root (default: current directory)
  --profile ALIAS                Saved AIRcode provider profile
  --base-url URL --model ID      Custom OpenAI-compatible API, requires AIRCODE_API_KEY
  --allow-http ORIGIN            Approve one HTTP origin, e.g. http://localhost:1234
  --trust-sha256 FINGERPRINT     Pin one verified self-signed HTTPS certificate
  --max-steps N                  Tool calls per run (1-512)
  --auto                         Enable edits and project checks in a trusted directory
  --check \"cargo test\"           Require this allowed check to pass before success
  --help | --version

Read-only by default. Project checks can execute code with your account permissions.
Final answer on stdout, progress on stderr. Exit 0 complete, 1 error, 2 usage,
3 blocked or unverified, 130 interrupted. Use the GUI for interactive approvals.";

#[derive(Default)]
struct Options {
    root: Option<PathBuf>,
    profile: Option<String>,
    base: Option<String>,
    model: Option<String>,
    http: Option<String>,
    pin: Option<String>,
    steps: Option<usize>,
    check: Option<String>,
    auto: bool,
    goal: String,
}

fn parse(mut args: impl Iterator<Item = String>) -> Result<Options, String> {
    let mut opt = Options::default();
    if args.next().as_deref() != Some("run") {
        return Err("Expected the run command".into());
    }
    while let Some(arg) = args.next() {
        let mut value = || {
            args.next()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| format!("Missing value for {arg}"))
        };
        match arg.as_str() {
            "--project" => opt.root = Some(value()?.into()),
            "--profile" => opt.profile = Some(value()?),
            "--base-url" => opt.base = Some(value()?),
            "--model" => opt.model = Some(value()?),
            "--allow-http" => opt.http = Some(value()?.trim_end_matches('/').into()),
            "--trust-sha256" => {
                let pin = value()?.replace(':', "").to_ascii_uppercase();
                if pin.len() != 64 || !pin.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err("Expected a complete SHA-256 fingerprint".into());
                }
                opt.pin = Some(pin);
            }
            "--max-steps" => {
                opt.steps = Some(
                    value()?
                        .parse()
                        .ok()
                        .filter(|n| (1..=512).contains(n))
                        .ok_or("--max-steps must be between 1 and 512")?,
                )
            }
            "--check" => opt.check = Some(value()?),
            "--auto" => opt.auto = true,
            s if (!s.starts_with('-') || s == "-") && opt.goal.is_empty() => opt.goal = arg,
            _ => {
                return Err(
                    "Unexpected option or extra argument. Quote the task as one argument.".into(),
                );
            }
        }
    }
    if opt.base.is_some() != opt.model.is_some() || (opt.profile.is_some() && opt.base.is_some()) {
        return Err("Choose a saved profile or pass --base-url and --model together".into());
    }
    if let Some(check) = &opt.check
        && (!opt.auto || !aircode_agent::is_project_check(check))
    {
        return Err("--check requires --auto and an allowed project check".into());
    }
    if opt.goal == "-" {
        opt.goal.clear();
        std::io::stdin()
            .take(64 * 1024 + 1)
            .read_to_string(&mut opt.goal)
            .map_err(|e| e.to_string())?;
    }
    if opt.goal.trim().is_empty() || opt.goal.len() > 64 * 1024 {
        return Err("Expected a non-empty task up to 64 KiB".into());
    }
    let root = opt.root.get_or_insert_with(|| PathBuf::from("."));
    if !root.is_dir() {
        return Err("Expected an existing project directory".into());
    }
    Ok(opt)
}

fn provider(opt: &Options) -> Result<(ProviderConfig, ApiKey), String> {
    if let (Some(base), Some(model)) = (&opt.base, &opt.model) {
        let mut config = ProviderConfig::new(ProviderKind::OpenAiCompatible);
        config.base_url = base.clone();
        config.model = model.clone();
        let key = env::var("AIRCODE_API_KEY").map_err(|_| "Set AIRCODE_API_KEY for the custom endpoint. Use a placeholder only if your server needs no key.")?;
        return Ok((config, ApiKey::new(key).map_err(|e| e.to_string())?));
    }
    let settings = SettingsStore::new()
        .and_then(|store| store.load())
        .map_err(|_| "Cannot load AIRcode settings")?;
    let config = if let Some(alias) = &opt.profile {
        settings
            .agent_profiles
            .into_iter()
            .find(|p| p.alias.eq_ignore_ascii_case(alias.trim_start_matches('@')))
            .ok_or("Unknown AIRcode profile")?
            .provider
    } else {
        settings.provider
    };
    let key = CredentialStore::load(&config.credential_id())
        .map_err(|_| "Cannot access the OS credential store")?
        .ok_or("Save a key in AIRcode or use --base-url and --model with AIRCODE_API_KEY")?;
    Ok((config, key))
}

async fn execute(opt: Options) -> Result<(), runner::Failure> {
    let (config, key) = provider(&opt)?;
    let (client, mut prompts) = AiClient::with_trust_prompts().map_err(|e| e.to_string())?;
    let http = opt.http.clone();
    let pin = opt.pin.clone();
    tokio::spawn(async move {
        while let Some(prompt) = prompts.recv().await {
            let allow = match &prompt.sha256 {
                Some(hash) => pin.as_ref().is_some_and(|p| *p == hash.replace(':', "")),
                None => http.as_ref() == Some(&prompt.origin),
            };
            if !allow {
                if let Some(hash) = &prompt.sha256 {
                    eprintln!(
                        "Untrusted certificate for {}. Verify SHA-256 independently before using --trust-sha256 {hash}",
                        prompt.origin
                    );
                } else {
                    eprintln!(
                        "HTTP exposes credentials and project data. Only if trusted, use --allow-http {}",
                        prompt.origin
                    );
                }
            }
            prompt.respond(allow);
        }
    });
    let cancel = CancellationToken::new();
    let signal = cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            signal.cancel();
        }
    });
    let answer = runner::run(&opt, config, &client, &key, cancel.clone()).await;
    if cancel.is_cancelled() {
        return Err(runner::Failure(130, "Interrupted".into()));
    }
    let answer = answer?;
    println!("{}", runner::printable(&answer, &key));
    Ok(())
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Result<Vec<_>, _> = env::args_os().skip(1).map(|a| a.into_string()).collect();
    let Ok(args) = args else {
        eprintln!("Expected UTF-8 arguments");
        return ExitCode::from(2);
    };
    match args.first().map(String::as_str) {
        Some("--version" | "-V") => {
            println!("aircode-cli {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Some("--help" | "-h") | None => {
            println!("{HELP}");
            return ExitCode::SUCCESS;
        }
        _ => {}
    }
    let opt = match parse(args.into_iter()) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("{e}\n{HELP}");
            return ExitCode::from(2);
        }
    };
    match execute(opt).await {
        Ok(()) => ExitCode::SUCCESS,
        Err(runner::Failure(code, message)) => {
            eprintln!("{message}");
            ExitCode::from(code)
        }
    }
}

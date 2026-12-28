use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

fn tool(id: &str, name: &str, args: Value) -> Value {
    json!({"choices":[{"delta":{"tool_calls":[{"index":0,"id":id,"function":{"name":name,"arguments":args.to_string()}}]},"finish_reason":"tool_calls"}]})
}
fn answer(text: &str) -> Value {
    json!({"choices":[{"delta":{"content":text},"finish_reason":"stop"}]})
}

fn run(folder: &std::path::Path, options: &[&str], replies: Vec<Value>) -> Output {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    listener.set_nonblocking(true).unwrap();
    let server = std::thread::spawn(move || {
        let start = Instant::now();
        for reply in std::iter::once(None).chain(replies.into_iter().map(Some)) {
            let mut socket = loop {
                if let Ok((s, _)) = listener.accept() {
                    break s;
                }
                assert!(start.elapsed() < Duration::from_secs(30), "Missing request");
                std::thread::sleep(Duration::from_millis(5));
            };
            socket.set_nonblocking(false).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(10)))
                .unwrap();
            let mut data = Vec::new();
            let mut block = [0; 4096];
            loop {
                let read = socket.read(&mut block).unwrap();
                assert_ne!(read, 0);
                data.extend_from_slice(&block[..read]);
                if let Some(i) = data.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&data[..i]).to_ascii_lowercase();
                    let len: usize = head
                        .lines()
                        .find_map(|s| s.strip_prefix("content-length: "))
                        .unwrap_or("0")
                        .parse()
                        .unwrap();
                    if data.len() < i + 4 + len {
                        continue;
                    }
                    if reply.is_some() {
                        assert!(head.starts_with("post /v1/chat/completions "));
                        let body: Value = serde_json::from_slice(&data[i + 4..]).unwrap();
                        let tools = body["tools"].as_array().unwrap();
                        assert!(tools.iter().all(|t| t["function"]["name"] != "delete_file"));
                    } else {
                        assert!(head.starts_with("get /v1/models "));
                    }
                    break;
                }
            }
            let (ty, content) = match reply {
                Some(event) => (
                    "text/event-stream",
                    format!("data: {event}\n\ndata: [DONE]\n\n"),
                ),
                None => (
                    "application/json",
                    json!({"data":[{"id":"local","loaded_context_length":4096}]}).to_string(),
                ),
            };
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: {ty}\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{content}",content.len()).unwrap();
        }
    });
    let out = Command::new(env!("CARGO_BIN_EXE_aircode-cli"))
        .env("AIRCODE_API_KEY", "test-only-dummy-key")
        .env("NO_PROXY", "127.0.0.1")
        .env("no_proxy", "127.0.0.1")
        .env_remove("DISPLAY")
        .env_remove("WAYLAND_DISPLAY")
        .arg("run")
        .arg("--project")
        .arg(folder)
        .arg("--base-url")
        .arg(format!("{origin}/v1"))
        .arg("--allow-http")
        .arg(origin)
        .args(["--model", "local"])
        .args(options)
        .arg("Проверь проект")
        .output()
        .unwrap();
    server.join().unwrap();
    out
}

#[test]
fn headless_4k_changes_files_checks_results_and_separates_progress() {
    let root = tempfile::tempdir().unwrap();
    let replies = vec![
        tool(
            "a",
            "write_file",
            json!({"path":"hello.rs","content":"fn main() {}\n"}),
        ),
        answer("Проверю результат"),
        tool("b", "read_file", json!({"path":"hello.rs"})),
        tool("c", "report_progress", json!({"next_step":"DONE"})),
        answer("Готово"),
    ];
    let out = run(root.path(), &["--auto"], replies);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "Готово");
    assert!(String::from_utf8_lossy(&out.stderr).contains("write_file"));
    assert_eq!(
        std::fs::read_to_string(root.path().join("hello.rs")).unwrap(),
        "fn main() {}\n"
    );
}

#[test]
fn readonly_rejects_unsolicited_write_and_surfaces_blocker() {
    let root = tempfile::tempdir().unwrap();
    let out = run(
        root.path(),
        &[],
        vec![
            tool("a", "write_file", json!({"path":"attempt","content":"no"})),
            tool("b", "report_progress", json!({"next_step":"BLOCKED"})),
            answer("test-only-dummy-key"),
        ],
    );
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(!root.path().join("attempt").exists());
    assert!(!String::from_utf8_lossy(&out.stderr).contains("test-only-dummy-key"));
    assert!(out.stdout.is_empty());
}

#[test]
fn invalid_check_and_insecure_endpoint_require_explicit_permission() {
    let root = tempfile::tempdir().unwrap();
    for (extra, code) in [
        (&["--auto", "--check", "cargo test && echo unsafe"][..], 2),
        (&[][..], 1),
    ] {
        let out = Command::new(env!("CARGO_BIN_EXE_aircode-cli"))
            .env("AIRCODE_API_KEY", "test-only-dummy-key")
            .arg("run")
            .arg("--project")
            .arg(root.path())
            .args(["--base-url", "http://127.0.0.1:1/v1", "--model", "local"])
            .args(extra)
            .arg("Test")
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(code), "{out:?}");
        if code == 1 {
            assert!(String::from_utf8_lossy(&out.stderr).contains("--allow-http"));
        }
    }
}

#[test]
fn failing_required_check_prevents_success_even_after_done() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("Cargo.toml"), "malformed = [").unwrap();
    let out = run(
        root.path(),
        &["--auto", "--check", "cargo check"],
        vec![
            tool("a", "report_progress", json!({"next_step":"DONE"})),
            answer("OK"),
            tool("b", "report_progress", json!({"next_step":"BLOCKED"})),
            answer("Cannot fix the project"),
        ],
    );
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Required check failed"));
    assert!(out.stdout.is_empty());
}

#[test]
fn failed_check_can_be_repaired_and_verified_without_new_user_input() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("Cargo.toml"), "malformed = [").unwrap();
    let out = run(
        root.path(),
        &["--auto", "--check", "cargo check"],
        vec![
            tool("a", "report_progress", json!({"next_step":"DONE"})),
            answer("OK"),
            tool(
                "b",
                "write_file",
                json!({"path":"Cargo.toml","content":"[package]\nname = \"example\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[workspace]\n"}),
            ),
            tool(
                "bb",
                "write_file",
                json!({"path":"src/lib.rs","content":"pub fn ok() {}\n"}),
            ),
            tool("c", "report_progress", json!({"next_step":"DONE"})),
            answer("Repaired"),
        ],
    );
    assert!(out.status.success(), "{out:?}");
    assert_eq!(String::from_utf8_lossy(&out.stdout).trim(), "Repaired");
    assert!(String::from_utf8_lossy(&out.stderr).contains("Check passed"));
}

#[test]
fn step_limit_stops_before_second_side_effect() {
    let root = tempfile::tempdir().unwrap();
    let out = run(
        root.path(),
        &["--auto", "--max-steps", "1"],
        vec![
            tool("a", "list_files", json!({})),
            tool(
                "b",
                "write_file",
                json!({"path":"outside-budget","content":"bad"}),
            ),
        ],
    );
    assert_eq!(out.status.code(), Some(3), "{out:?}");
    assert!(!root.path().join("outside-budget").exists());
}

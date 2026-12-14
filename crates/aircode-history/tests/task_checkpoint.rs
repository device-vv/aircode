use project_chat_history::{
    redact_task_text, ChatMessage, HistoryError, HistoryRecord, HistoryStore, MessageRole,
    ProjectId, TaskCheckpoint,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

static TEST_DIRECTORY_COUNTER: AtomicU64 = AtomicU64::new(0);

struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new(name: &str) -> Self {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0);
        let sequence = TEST_DIRECTORY_COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("checkpoint-tests")
            .join(format!("{name}-{}-{nonce}-{sequence}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn project(root: &Path, relative: &str) -> ProjectId {
    let path = root.join(relative);
    fs::create_dir_all(&path).unwrap();
    ProjectId::from_canonical_path(fs::canonicalize(path).unwrap()).unwrap()
}

fn sample_checkpoint() -> TaskCheckpoint {
    TaskCheckpoint {
        task_id: "a".repeat(64),
        goal: "Implement durable task checkpoints".into(),
        plan: "Add a sidecar and scrub secrets before save".into(),
        memory: "Store only bounded progress summaries".into(),
        next_step: "Run the crate tests".into(),
        stages: vec!["design".into(), "implement".into()],
        files: vec!["crates/aircode-history/src/checkpoint.rs".into()],
        checks: vec!["cargo test -p aircode-history".into()],
        completed_ids: vec!["b".repeat(64)],
        pending: Some("supervisor UI integration".into()),
        steps: 4,
        paused: false,
        provider_hash: String::new(),
    }
}

#[test]
fn saves_and_reloads_checkpoint_after_store_reconstruction() {
    let temp = TestDirectory::new("reload");
    let root = temp.path().join("app-data");
    let project = project(temp.path(), "project");
    let checkpoint = sample_checkpoint();
    let store = HistoryStore::new(&root);

    store.save_checkpoint(&project, &checkpoint).unwrap();

    let path = store.checkpoint_path(&project);
    assert!(path.exists());
    assert_eq!(path.parent(), store.record_path(&project).parent());
    let filename = path.file_name().unwrap().to_string_lossy().into_owned();
    assert_eq!(
        filename,
        format!("{}.checkpoint.json", project.storage_key())
    );
    assert!(!store.record_path(&project).exists());

    drop(store);
    let reopened_store = HistoryStore::new(&root);
    let reopened_project = ProjectId::from_canonical_path(project.normalized_path()).unwrap();
    assert_eq!(
        reopened_store.load_checkpoint(&reopened_project).unwrap(),
        Some(checkpoint)
    );
}

#[test]
fn overwrites_valid_checkpoint_and_leaves_no_temporary_files() {
    let temp = TestDirectory::new("overwrite");
    let store = HistoryStore::new(temp.path().join("app-data"));
    let project = project(temp.path(), "project");

    let mut first = sample_checkpoint();
    first.goal = "first checkpoint".into();
    store.save_checkpoint(&project, &first).unwrap();

    let mut second = sample_checkpoint();
    second.goal = "second checkpoint".into();
    second.steps = 9;
    second.paused = true;
    store.save_checkpoint(&project, &second).unwrap();

    assert_eq!(store.load_checkpoint(&project).unwrap(), Some(second));
    let temporary_files = fs::read_dir(store.checkpoint_path(&project).parent().unwrap())
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("tmp"))
        .count();
    assert_eq!(temporary_files, 0);
}

#[test]
fn projects_are_isolated_and_clear_is_idempotent() {
    let temp = TestDirectory::new("isolation");
    let store = HistoryStore::new(temp.path().join("app-data"));
    let first = project(temp.path(), "first/project");
    let second = project(temp.path(), "second/project");
    let first_checkpoint = sample_checkpoint();
    let mut second_checkpoint = sample_checkpoint();
    second_checkpoint.task_id = "c".repeat(64);
    second_checkpoint.goal = "second project".into();

    let mut record = HistoryRecord::new(first.clone());
    record.replace_contents(
        vec![ChatMessage::new(
            "m1",
            MessageRole::User,
            "keep chat history",
        )],
        "draft",
    );
    store.save(&record).unwrap();
    store.save_checkpoint(&first, &first_checkpoint).unwrap();
    store.save_checkpoint(&second, &second_checkpoint).unwrap();

    assert_ne!(
        store.checkpoint_path(&first),
        store.checkpoint_path(&second)
    );
    assert_eq!(
        store.load_checkpoint(&first).unwrap(),
        Some(first_checkpoint)
    );
    assert_eq!(
        store.load_checkpoint(&second).unwrap(),
        Some(second_checkpoint.clone())
    );

    store.clear_checkpoint(&first).unwrap();
    assert!(store.load_checkpoint(&first).unwrap().is_none());
    assert_eq!(
        store.load_checkpoint(&second).unwrap(),
        Some(second_checkpoint)
    );
    assert!(store.load(&first).unwrap().is_some());

    store.clear_checkpoint(&first).unwrap();
    assert!(store.load_checkpoint(&first).unwrap().is_none());
}

#[test]
fn rejects_wrong_project_corrupt_checksum_and_schema_without_overwriting() {
    let temp = TestDirectory::new("corruption");
    let store = HistoryStore::new(temp.path().join("app-data"));
    let first = project(temp.path(), "first/project");
    let second = project(temp.path(), "second/project");
    let checkpoint = sample_checkpoint();

    store.save_checkpoint(&first, &checkpoint).unwrap();
    let first_path = store.checkpoint_path(&first);
    let second_path = store.checkpoint_path(&second);

    fs::create_dir_all(second_path.parent().unwrap()).unwrap();
    fs::copy(&first_path, &second_path).unwrap();
    let wrong_project_bytes = fs::read(&second_path).unwrap();
    assert!(matches!(
        store.load_checkpoint(&second),
        Err(HistoryError::CorruptRecord { .. })
    ));
    let mut replacement = sample_checkpoint();
    replacement.goal = "must not replace corrupt content".into();
    assert!(matches!(
        store.save_checkpoint(&second, &replacement),
        Err(HistoryError::CorruptRecord { .. })
    ));
    assert_eq!(fs::read(&second_path).unwrap(), wrong_project_bytes);
    store.clear_checkpoint(&second).unwrap();
    assert!(store.load_checkpoint(&second).unwrap().is_none());

    let valid_bytes = fs::read(&first_path).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&valid_bytes).unwrap();
    value["payload"]["goal"] = serde_json::Value::String("tampered goal".into());
    let tampered_checksum_bytes = serde_json::to_vec(&value).unwrap();
    fs::write(&first_path, &tampered_checksum_bytes).unwrap();
    assert!(matches!(
        store.load_checkpoint(&first),
        Err(HistoryError::CorruptRecord { .. })
    ));
    assert!(matches!(
        store.save_checkpoint(&first, &replacement),
        Err(HistoryError::CorruptRecord { .. })
    ));
    assert_eq!(fs::read(&first_path).unwrap(), tampered_checksum_bytes);
    store.clear_checkpoint(&first).unwrap();

    store.save_checkpoint(&first, &checkpoint).unwrap();
    let valid_bytes = fs::read(&first_path).unwrap();
    let mut value: serde_json::Value = serde_json::from_slice(&valid_bytes).unwrap();
    value["schema_version"] = serde_json::json!(999);
    let schema_bytes = serde_json::to_vec(&value).unwrap();
    fs::write(&first_path, &schema_bytes).unwrap();
    assert!(matches!(
        store.load_checkpoint(&first),
        Err(HistoryError::UnsupportedSchemaVersion { found: 999 })
    ));
    assert!(matches!(
        store.save_checkpoint(&first, &replacement),
        Err(HistoryError::UnsupportedSchemaVersion { found: 999 })
    ));
    assert_eq!(fs::read(&first_path).unwrap(), schema_bytes);
    store.clear_checkpoint(&first).unwrap();
    assert!(store.load_checkpoint(&first).unwrap().is_none());
}

#[test]
fn rejects_oversized_checkpoints_and_files_without_overwriting() {
    let temp = TestDirectory::new("oversize");
    let store = HistoryStore::new(temp.path().join("app-data"));
    let project = project(temp.path(), "project");
    let valid = sample_checkpoint();

    store.save_checkpoint(&project, &valid).unwrap();
    let path = store.checkpoint_path(&project);
    let valid_bytes = fs::read(&path).unwrap();

    let mut oversized = valid.clone();
    oversized.goal = "x".repeat(1024 * 1024);
    assert!(matches!(
        store.save_checkpoint(&project, &oversized),
        Err(HistoryError::LimitExceeded {
            resource: "serialized task checkpoint",
            ..
        })
    ));
    assert_eq!(fs::read(&path).unwrap(), valid_bytes);
    assert_eq!(store.load_checkpoint(&project).unwrap(), Some(valid));

    store.clear_checkpoint(&project).unwrap();
    let oversized_file = vec![b'x'; 1024 * 1024 + 1];
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, &oversized_file).unwrap();
    assert!(matches!(
        store.load_checkpoint(&project),
        Err(HistoryError::LimitExceeded {
            resource: "serialized task checkpoint",
            ..
        })
    ));
    let mut attempted = sample_checkpoint();
    attempted.goal = "new checkpoint".into();
    assert!(matches!(
        store.save_checkpoint(&project, &attempted),
        Err(HistoryError::LimitExceeded {
            resource: "serialized task checkpoint",
            ..
        })
    ));
    assert_eq!(fs::read(&path).unwrap(), oversized_file);
    store.clear_checkpoint(&project).unwrap();
    assert!(store.load_checkpoint(&project).unwrap().is_none());
}

#[test]
fn redacts_sensitive_lines_without_redacting_test_paths() {
    let input = r#"goal line
sk-abc123
GHP_ABCDEF1234567890
github_pat_11ABCDEFG_abcdefghijklmnop
Authorization: Bearer super-secret-token-123
password = hunter2
client_secret: topsecret
COOKIE: session=abc123; theme=dark
token=abc123def456
DB_URL=postgres://alice:s3cr3t@db.example.com/app
jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.c2lnbmF0dXJl
-----BEGIN RSA PRIVATE KEY-----
MIIEowIBAAKCAQEAsecretbody
-----END RSA PRIVATE KEY-----
after line
crates/aircode-history/tests/fixtures/sk-test-format/plan.txt
docs/private_key_block.md
next_step: run cargo test password_and_token_redaction_tests
memory: document bearer authentication and password reset flow
"#;

    let redacted = redact_task_text(input);
    for secret in [
        "sk-abc123",
        "GHP_ABCDEF1234567890",
        "github_pat_11ABCDEFG_abcdefghijklmnop",
        "super-secret-token-123",
        "hunter2",
        "topsecret",
        "session=abc123",
        "abc123def456",
        "s3cr3t",
        "eyJhbGci",
        "BEGIN RSA PRIVATE KEY",
        "MIIEowIBAAKCAQEAsecretbody",
        "END RSA PRIVATE KEY",
    ] {
        assert!(!redacted.contains(secret), "leaked secret: {secret}");
    }
    for preserved in [
        "goal line",
        "after line",
        "crates/aircode-history/tests/fixtures/sk-test-format/plan.txt",
        "docs/private_key_block.md",
        "next_step: run cargo test password_and_token_redaction_tests",
        "memory: document bearer authentication and password reset flow",
    ] {
        assert!(
            redacted.contains(preserved),
            "removed safe text: {preserved}"
        );
    }
    assert!(redacted.contains("[REDACTED]"));
    assert_eq!(
        redact_task_text("safe\r\npassword=hidden\r\nnext"),
        "safe\r\n[REDACTED]\r\nnext"
    );
}

#[test]
fn save_redacts_every_checkpoint_field_before_persistence() {
    let temp = TestDirectory::new("field-redaction");
    let store = HistoryStore::new(temp.path().join("app-data"));
    let project = project(temp.path(), "project");
    let opaque_task_id = "a".repeat(64);
    let opaque_completed_id = "b".repeat(64);

    let checkpoint = TaskCheckpoint {
        task_id: format!("{opaque_task_id}\npassword=task-id-secret"),
        goal: "Ship checkpoints\nsk-goal-secret123".into(),
        plan: "Step one\nAuthorization: Bearer plan-bearer-secret".into(),
        memory: "Keep context\npostgres://user:url-secret@db.example.com/app".into(),
        next_step: "Continue\nghp_nextstepsecret123456".into(),
        stages: vec![
            "design stage".into(),
            "github_pat_11ABCDEFG_stagesecret".into(),
        ],
        files: vec![
            "crates/aircode-history/src/checkpoint.rs".into(),
            "sk-filesecret123".into(),
        ],
        checks: vec![
            "cargo test -p aircode-history".into(),
            "jwt eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjMifQ.checksecret".into(),
        ],
        completed_ids: vec![opaque_completed_id.clone(), "token=completed-secret".into()],
        pending: Some("waiting\nCookie: sid=pending-cookie-secret".into()),
        steps: 12,
        paused: true,
        provider_hash: String::new(),
    };

    store.save_checkpoint(&project, &checkpoint).unwrap();
    let raw = fs::read_to_string(store.checkpoint_path(&project)).unwrap();
    let loaded = store.load_checkpoint(&project).unwrap().unwrap();
    let loaded_json = serde_json::to_string(&loaded).unwrap();
    let secrets = [
        "task-id-secret",
        "sk-goal-secret123",
        "plan-bearer-secret",
        "url-secret",
        "ghp_nextstepsecret123456",
        "github_pat_11ABCDEFG_stagesecret",
        "sk-filesecret123",
        "checksecret",
        "eyJhbGci",
        "completed-secret",
        "pending-cookie-secret",
    ];
    for secret in secrets {
        assert!(!raw.contains(secret), "persisted secret: {secret}");
        assert!(!loaded_json.contains(secret), "reloaded secret: {secret}");
    }

    assert_eq!(loaded.task_id, format!("{opaque_task_id}\n[REDACTED]"));
    assert_eq!(loaded.goal, "Ship checkpoints\n[REDACTED]");
    assert_eq!(loaded.plan, "Step one\n[REDACTED]");
    assert_eq!(loaded.memory, "Keep context\n[REDACTED]");
    assert_eq!(loaded.next_step, "Continue\n[REDACTED]");
    assert_eq!(loaded.stages[0], "design stage");
    assert_eq!(loaded.files[0], "crates/aircode-history/src/checkpoint.rs");
    assert_eq!(loaded.checks[0], "cargo test -p aircode-history");
    assert_eq!(loaded.completed_ids[0], opaque_completed_id);
    assert_eq!(loaded.pending, Some("waiting\n[REDACTED]".to_owned()));
    assert_eq!(loaded.steps, 12);
    assert!(loaded.paused);
}

#[cfg(unix)]
#[test]
fn checkpoint_sidecar_uses_owner_only_permissions() {
    use std::os::unix::fs::PermissionsExt;

    let temp = TestDirectory::new("permissions");
    let store = HistoryStore::new(temp.path().join("app-data"));
    let project = project(temp.path(), "project");
    store
        .save_checkpoint(&project, &sample_checkpoint())
        .unwrap();
    let mode = fs::metadata(store.checkpoint_path(&project))
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o600);
}

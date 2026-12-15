use std::time::{Duration, Instant};

use aircode_ai::ToolCall;
use aircode_i18n::Language;

const REPORT_EVERY_ACTIONS: usize = 4;
const REPORT_AFTER: Duration = Duration::from_secs(20);
const MAX_MESSAGE_BYTES: usize = 280;
const MAX_PATH_BYTES: usize = 96;

#[derive(Default)]
pub(super) struct Progress {
    reads: usize,
    searches: usize,
    writes: usize,
    checks: usize,
    failures: usize,
    other: usize,
    pending_actions: usize,
    last_path: Option<String>,
    last_report_at: Option<Instant>,
}

impl Progress {
    pub(super) fn record(
        &mut self,
        call: &ToolCall,
        result: &str,
        step: usize,
        language: Language,
    ) -> Option<String> {
        self.record_at(call, result, step, language, Instant::now())
    }

    pub(super) fn flush(&mut self, step: usize, language: Language) -> Option<String> {
        self.emit(step, language, Instant::now())
    }

    fn record_at(
        &mut self,
        call: &ToolCall,
        result: &str,
        step: usize,
        language: Language,
        now: Instant,
    ) -> Option<String> {
        if call.name == "report_progress" {
            return None;
        }
        let kind = classify(&call.name);
        let failed = is_failure(result);
        let milestone = !failed
            && matches!(kind, ActionKind::Write | ActionKind::Check)
            && (call.name != "run_command" || result.starts_with("Command succeeded ("));
        match kind {
            ActionKind::Read => self.reads = self.reads.saturating_add(1),
            ActionKind::Search => self.searches = self.searches.saturating_add(1),
            ActionKind::Write => self.writes = self.writes.saturating_add(1),
            ActionKind::Check => self.checks = self.checks.saturating_add(1),
            ActionKind::Other => self.other = self.other.saturating_add(1),
        }
        self.last_path = safe_relative_path(call);
        self.pending_actions = self.pending_actions.saturating_add(1);
        if failed {
            self.failures = self.failures.saturating_add(1);
        }
        let first = self.last_report_at.is_none();
        let due = self.pending_actions >= REPORT_EVERY_ACTIONS
            || self
                .last_report_at
                .is_some_and(|last| now.saturating_duration_since(last) >= REPORT_AFTER);
        if first || failed || milestone || due {
            self.emit(step, language, now)
        } else {
            None
        }
    }

    fn emit(&mut self, step: usize, language: Language, now: Instant) -> Option<String> {
        if self.pending_actions == 0 {
            return None;
        }
        let message = self.render(step, language);
        self.pending_actions = 0;
        self.last_report_at = Some(now);
        Some(message)
    }

    fn render(&self, step: usize, language: Language) -> String {
        let russian = language == Language::Russian;
        let mut counts = Vec::with_capacity(6);
        for (count, en, ru) in [
            (self.reads, "reads", "чтение"),
            (self.searches, "searches", "поиск"),
            (self.writes, "writes", "запись"),
            (self.checks, "checks", "проверки"),
            (self.failures, "failures", "ошибки"),
            (self.other, "other", "прочее"),
        ] {
            if count > 0 {
                let label = if russian { ru } else { en };
                counts.push(format!("{label} {count}"));
            }
        }
        let counts = counts.join(", ");
        let suffix = self.last_path.as_deref().map_or_else(String::new, |path| {
            let label = if russian {
                "последний"
            } else {
                "last"
            };
            format!(" · {label} {path}")
        });
        let heading = if russian { "Шаг" } else { "Step" };
        truncate_utf8(
            &format!("{heading} {step} · {counts}{suffix}"),
            MAX_MESSAGE_BYTES,
        )
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ActionKind {
    Read,
    Search,
    Write,
    Check,
    Other,
}

fn classify(name: &str) -> ActionKind {
    match name {
        "read_file" | "read_command_output" | "list_files" => ActionKind::Read,
        "search_text" => ActionKind::Search,
        "write_file" | "edit_file" | "delete_file" | "move_file" | "create_directory" => {
            ActionKind::Write
        }
        "run_command" => ActionKind::Check,
        _ => ActionKind::Other,
    }
}

fn is_failure(result: &str) -> bool {
    result.starts_with("Tool error:") || result.starts_with("Command failed (")
}

fn safe_relative_path(call: &ToolCall) -> Option<String> {
    let key = match call.name.as_str() {
        "write_file" | "edit_file" | "read_file" | "delete_file" | "create_directory"
        | "list_files" | "search_text" => "path",
        "move_file" => "to",
        _ => return None,
    };
    let args: serde_json::Value = serde_json::from_str(&call.arguments).ok()?;
    let raw = args.get(key)?.as_str()?.trim().replace('\\', "/");
    if raw.starts_with('/') || raw.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for part in raw.split('/') {
        if part.is_empty() || part == "." {
            continue;
        }
        if part == ".." || part.chars().any(unsafe_char) {
            return None;
        }
        parts.push(part);
    }
    if parts.is_empty() {
        return None;
    }
    let clean = project_chat_history::redact_task_text(&parts.join("/"));
    Some(truncate_utf8(&clean, MAX_PATH_BYTES))
}

fn unsafe_char(ch: char) -> bool {
    ch.is_control()
        || matches!(
            ch,
            '\u{2028}' | '\u{2029}' | '\u{200B}'..='\u{200F}' | '\u{202A}'..='\u{202E}'
                | '\u{2066}'..='\u{2069}' | '\u{FEFF}'
        )
}

fn truncate_utf8(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_owned();
    }
    let mut end = max_bytes.saturating_sub('…'.len_utf8());
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    let mut out = String::with_capacity(end + '…'.len_utf8());
    out.push_str(&text[..end]);
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, arguments: &str) -> ToolCall {
        ToolCall {
            id: "test".to_owned(),
            name: name.to_owned(),
            arguments: arguments.to_owned(),
        }
    }

    fn once(call: &ToolCall, result: &str, language: Language) -> String {
        let mut progress = Progress::default();
        progress.record(call, result, 1, language).unwrap()
    }

    #[test]
    fn cadence_reports_first_every_four_actions_and_after_twenty_seconds() {
        let read = call("read_file", r#"{"path":"src/lib.rs"}"#);
        let start = Instant::now();
        let mut p = Progress::default();
        let first = p
            .record_at(&read, "ok", 1, Language::English, start)
            .unwrap();
        assert!(first.contains("Step 1") && first.contains("reads 1"));
        assert!(p.flush(1, Language::English).is_none());
        for step in 2..=4 {
            assert!(
                p.record_at(&read, "ok", step, Language::English, start)
                    .is_none()
            );
        }
        let flushed = p.flush(4, Language::English).unwrap();
        assert!(flushed.contains("reads 4"));
        assert!(p.flush(4, Language::English).is_none());
        for step in 5..=7 {
            assert!(
                p.record_at(&read, "ok", step, Language::English, start)
                    .is_none()
            );
        }
        let next = p
            .record_at(&read, "ok", 8, Language::English, start)
            .unwrap();
        assert!(next.contains("Step 8") && next.contains("reads 8"));
        let t19 = start + Duration::from_secs(19);
        assert!(
            p.record_at(&read, "ok", 9, Language::English, t19)
                .is_none()
        );
        let t20 = start + Duration::from_secs(20);
        let timed = p
            .record_at(&read, "ok", 10, Language::English, t20)
            .unwrap();
        assert!(timed.contains("Step 10") && timed.contains("reads 10"));
    }

    #[test]
    fn localizes_bounds_and_keeps_only_safe_relative_paths() {
        let read = call("read_file", r#"{"path":"./src/lib.rs"}"#);
        let en = once(&read, "ok", Language::English);
        assert!(en.starts_with("Step 1 · reads 1") && en.contains("last src/lib.rs"));
        let ru = once(&read, "ok", Language::Russian);
        assert!(ru.starts_with("Шаг 1 · чтение 1") && ru.contains("последний src/lib.rs"));

        let absolute = call("read_file", r#"{"path":"C:\\Users\\private\\secret.txt"}"#);
        assert_eq!(once(&absolute, "ok", Language::English), "Step 1 · reads 1");

        let traversal = call("edit_file", r#"{"path":"../private/secret.rs"}"#);
        let hidden = once(&traversal, "Tool error: PRIVATE", Language::English);
        assert_eq!(hidden, "Step 1 · writes 1, failures 1");

        let long = "файл/".repeat(40);
        let long_read = call("read_file", &format!(r#"{{"path":"{long}"}}"#));
        let bounded = once(&long_read, "ok", Language::Russian);
        assert!(bounded.len() <= MAX_MESSAGE_BYTES && bounded.contains('…'));

        let report = call("report_progress", r#"{"completed":"MODEL_TEXT"}"#);
        let mut fresh = Progress::default();
        assert!(fresh.record(&report, "ok", 1, Language::English).is_none());
        assert!(fresh.flush(1, Language::English).is_none());
    }

    #[test]
    fn reports_failures_immediately_without_leaking_raw_data() {
        let mut p = Progress::default();
        let read = call("read_file", r#"{"path":"src/lib.rs"}"#);
        assert!(p.record(&read, "ok", 1, Language::English).is_some());
        let run = call("run_command", r#"{"command":"cargo test SECRET_TOKEN"}"#);
        let msg = p
            .record(
                &run,
                "Command failed (exit status: 1)\nSECRET_OUTPUT",
                2,
                Language::English,
            )
            .unwrap();
        assert!(msg.contains("checks 1") && msg.contains("failures 1"));
        for leaked in ["cargo", "SECRET", "Command failed", "exit status"] {
            assert!(!msg.contains(leaked), "leaked {leaked}");
        }

        let edit = call(
            "edit_file",
            r#"{"path":"src/lib.rs","old_text":"OLD_SECRET","new_text":"NEW_SECRET"}"#,
        );
        let msg = p
            .record(&edit, "Tool error: PRIVATE_RESULT", 3, Language::English)
            .unwrap();
        assert!(msg.contains("failures 2"));
        for leaked in ["PRIVATE_RESULT", "OLD_SECRET", "NEW_SECRET", "edit_file"] {
            assert!(!msg.contains(leaked), "leaked {leaked}");
        }
    }

    #[test]
    fn verified_milestones_do_not_claim_test_success() {
        let mut p = Progress::default();
        let read = call("read_file", r#"{"path":"src/lib.rs"}"#);
        assert!(p.record(&read, "ok", 1, Language::English).is_some());

        let edit = call(
            "edit_file",
            r#"{"path":"src/lib.rs","old_text":"a","new_text":"b"}"#,
        );
        let msg = p
            .record(
                &edit,
                "Edited src/lib.rs\nSECRET_OUTPUT",
                2,
                Language::English,
            )
            .unwrap();
        assert!(
            msg.contains("writes 1")
                && msg.contains("src/lib.rs")
                && !msg.contains("SECRET_OUTPUT")
        );

        let run = call("run_command", r#"{"command":"cargo test"}"#);
        let msg = p
            .record(
                &run,
                "Command succeeded (exit status: 0)\nSECRET_OUTPUT",
                3,
                Language::English,
            )
            .unwrap();
        assert!(msg.contains("checks 1") && !msg.contains("SECRET_OUTPUT"));
        let lower = msg.to_lowercase();
        assert!(!lower.contains("pass") && !lower.contains("success") && !lower.contains("ok"));
    }
}

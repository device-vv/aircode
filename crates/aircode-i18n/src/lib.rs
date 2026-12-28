#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Language {
    English,
    Russian,
}

impl Language {
    pub fn from_code(code: &str) -> Self {
        if code.eq_ignore_ascii_case("ru") {
            Self::Russian
        } else {
            Self::English
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            Self::English => "en",
            Self::Russian => "ru",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::English => "English",
            Self::Russian => "Русский",
        }
    }
}

pub fn system_is_russian() -> bool {
    sys_locale::get_locale().is_some_and(|locale| locale.to_lowercase().starts_with("ru"))
}

pub fn tr(language: Language, key: &'static str) -> &'static str {
    match (language, key) {
        (Language::English, "assistant_name") => "Assistant",
        (Language::Russian, "assistant_name") => "Ассистент",
        (Language::English, "project_js") => "JavaScript project",
        (Language::Russian, "project_js") => "Проект JavaScript",
        (Language::English, "project_ts") => "TypeScript project",
        (Language::Russian, "project_ts") => "Проект TypeScript",
        (Language::English, "project_go") => "Go project",
        (Language::Russian, "project_go") => "Проект Go",
        (Language::English, "project_java") => "Java / JVM project",
        (Language::Russian, "project_java") => "Проект Java / JVM",
        (Language::English, "project_kotlin") => "Gradle Kotlin DSL project",
        (Language::Russian, "project_kotlin") => "Проект Gradle Kotlin DSL",
        (Language::English, "project_swift") => "Swift project",
        (Language::Russian, "project_swift") => "Проект Swift",
        (Language::English, "project_cmake") => "CMake project",
        (Language::Russian, "project_cmake") => "Проект CMake",
        (Language::English, "project_php") => "PHP project",
        (Language::Russian, "project_php") => "Проект PHP",
        (Language::English, "project_ruby") => "Ruby project",
        (Language::Russian, "project_ruby") => "Проект Ruby",
        (Language::English, "project_dotnet") => ".NET project",
        (Language::Russian, "project_dotnet") => "Проект .NET",
        (Language::English, "find") => "Find",
        (Language::Russian, "find") => "Найти",
        (Language::English, "replace") => "Replace",
        (Language::Russian, "replace") => "Заменить",
        (Language::English, "replace_all") => "All",
        (Language::Russian, "replace_all") => "Все",
        (Language::English, "goto_line") => "Go to line",
        (Language::Russian, "goto_line") => "К строке",
        (Language::English, "find_definition") => "Definition in this file",
        (Language::Russian, "find_definition") => "Определение в файле",
        (Language::English, "next_error") => "Next syntax error",
        (Language::Russian, "next_error") => "Следующая ошибка синтаксиса",
        (Language::English, "no_syntax_error") => "No syntax errors found by the parser",
        (Language::Russian, "no_syntax_error") => "Парсер не нашёл ошибок синтаксиса",
        (Language::English, "no_definition") => "No matching definition in this file",
        (Language::Russian, "no_definition") => "Определение в файле не найдено",
        (Language::English, "no_matches") => "No matches",
        (Language::Russian, "no_matches") => "Нет совпадений",
        (Language::English, "line_hint") => "Line or line:column",
        (Language::Russian, "line_hint") => "Строка или строка:столбец",
        (Language::English, "too_large") => "Result exceeds 16 MiB",
        (Language::Russian, "too_large") => "Результат больше 16 МиБ",
        (Language::English, "unattended") => "Unattended",
        (Language::Russian, "unattended") => "Без запросов",
        (Language::English, "unattended_active") => "Unattended ✓",
        (Language::Russian, "unattended_active") => "Без запросов ✓",
        (Language::English, "external_agents") => "CLI agents",
        (Language::Russian, "external_agents") => "Агенты CLI",
        (Language::English, "launch_agent") => "+ Agent",
        (Language::Russian, "launch_agent") => "+ Агент",
        (Language::English, "end_session") => "End session",
        (Language::Russian, "end_session") => "Завершить",
        (Language::English, "choose_agent") => "Choose executable…",
        (Language::Russian, "choose_agent") => "Выбрать программу…",
        (Language::English, "agent_info") => {
            "Starts in the project folder. External clients use their own accounts and permissions. Only run trusted programs."
        }
        (Language::Russian, "agent_info") => {
            "Запуск в папке проекта. У внешних клиентов свои аккаунты и разрешения. Выбирайте только доверенные программы."
        }
        (Language::English, "agent_missing") => "Not found",
        (Language::Russian, "agent_missing") => "Не найден",
        (Language::English, "agent_invalid") => "Choose an executable outside the project",
        (Language::Russian, "agent_invalid") => "Выберите исполняемый файл вне проекта",
        (Language::English, "agent_scan") => "Looking for installed clients…",
        (Language::Russian, "agent_scan") => "Поиск установленных клиентов…",
        (Language::English, "disk_changed") => "File changed on disk",
        (Language::Russian, "disk_changed") => "Файл изменился на диске",
        (Language::English, "disk_missing") => "File removed from disk",
        (Language::Russian, "disk_missing") => "Файл удалён с диска",
        (Language::English, "disk_help") => {
            "Your edits are still in this tab. Save a copy to keep both versions or replace the disk version with your edits."
        }
        (Language::Russian, "disk_help") => {
            "Ваши правки остались во вкладке. Сохраните копию, чтобы оставить обе версии, или замените файл на диске своими правками."
        }
        (Language::English, "disk_replace") => "Overwrite",
        (Language::Russian, "disk_replace") => "Перезаписать",
        (Language::English, "disk_restore") => "Recreate",
        (Language::Russian, "disk_restore") => "Создать заново",
        (Language::English, "disk_copy") => "Save a copy…",
        (Language::Russian, "disk_copy") => "Сохранить копию…",
        (Language::English, "disk_load") => "Use disk version",
        (Language::Russian, "disk_load") => "Взять с диска",
        (Language::English, "file_updated") => "Reloaded",
        (Language::Russian, "file_updated") => "Обновлён файл",
        (Language::English, "file_saved") => "Saved",
        (Language::Russian, "file_saved") => "Сохранён файл",
        (Language::English, "context_excluded") => "File excluded from AI context",
        (Language::Russian, "context_excluded") => "Файл исключён из контекста ИИ",
        (Language::English, "open") => "Open",
        (Language::English, "menu") => "Menu",
        (Language::English, "save") => "Save",
        (Language::English, "folder") => "Folder",
        (Language::English, "theme") => "Theme",
        (Language::English, "settings") => "Settings",
        (Language::English, "focus") => "Focus",
        (Language::English, "project") => "Project",
        (Language::English, "project_rust") => "Rust project",
        (Language::English, "project_python") => "Python project",
        (Language::English, "project_dart") => "Dart project",
        (Language::English, "project_flutter") => "Flutter project",
        (Language::English, "project_unknown") => "No project marker",
        (Language::English, "plain_text") => "Plain text",
        (Language::English, "syntax_ready") => "Highlighting ready",
        (Language::English, "syntax_unavailable") => "Highlighting unavailable",
        (Language::English, "syntax_none") => "No syntax grammar",
        (Language::English, "no_language_server") => "No language server",
        (Language::English, "files") => "Files and folders",
        (Language::English, "open_folder") => "Open folder",
        (Language::English, "commands") => "Commands and file actions",
        (Language::English, "modified") => "modified",
        (Language::English, "unsaved") => "unsaved",
        (Language::English, "saved") => "Saved",
        (Language::English, "current_document") => "Current document",
        (Language::English, "native_chat") => "Native AI chat",
        (Language::English, "chat_hint") => {
            "Describe your task below. Open a project folder for file edits and checks, or launch a CLI agent in its own terminal."
        }
        (Language::English, "chat_security") => {
            "Configure the model and inline completion in settings."
        }
        (Language::English, "chat_placeholder") => "Ask about your code...",
        (Language::English, "context_on") => "Document context: on",
        (Language::English, "context_off") => "Document context: off",
        (Language::English, "send") => "Send",
        (Language::English, "stop") => "Stop",
        (Language::English, "new_chat") => "New chat",
        (Language::English, "new_session") => "New session",
        (Language::English, "clear_history_title") => "Delete project chat history?",
        (Language::English, "clear_history_confirmation") => {
            "This permanently deletes the project's chat, draft, task progress and command logs."
        }
        (Language::English, "keep_chat") => "Keep chat",
        (Language::English, "delete_history") => "Delete history",
        (Language::English, "history_load_failed") => "Could not restore project chat",
        (Language::English, "history_save_failed") => "Could not save project chat",
        (Language::English, "history_delete_failed") => "Could not delete project chat",
        (Language::English, "summarizing_context") => "Summarizing earlier conversation...",
        (Language::English, "context_summarized") => "Earlier conversation summarized",
        (Language::English, "context_summary_failed") => "Could not summarize conversation",
        (Language::English, "context_summary_too_large") => {
            "Conversation is too large to summarize without omitting messages"
        }
        (Language::English, "compacting_context") => "Compacting context to {window} tokens...",
        (Language::English, "ready") => "Ready",
        (Language::English, "thinking") => "Thinking...",
        (Language::English, "no_response") => "No response was returned.",
        (Language::English, "response_failed") => "Response failed",
        (Language::English, "reasoning") => "Reasoning",
        (Language::English, "show_reasoning") => "Show reasoning",
        (Language::English, "hide_reasoning") => "Hide reasoning",
        (Language::English, "copy") => "Copy",
        (Language::English, "cut") => "Cut",
        (Language::English, "paste") => "Paste",
        (Language::English, "select_all") => "Select All",
        (Language::English, "you") => "You",
        (Language::English, "settings_title") => "AI provider settings",
        (Language::English, "close") => "Close",
        (Language::English, "provider") => "Provider",
        (Language::English, "region") => "Region",
        (Language::English, "model") => "Model",
        (Language::English, "model_id") => "Model ID",
        (Language::English, "base_url") => "Base URL",
        (Language::English, "trust_http") => "Allow an unencrypted HTTP connection?",
        (Language::English, "trust_https") => "Trust this self-signed certificate?",
        (Language::English, "trust_http_warning") => {
            "The server will receive your API key, code and messages without encryption. Anyone on the network path could read or change them."
        }
        (Language::English, "trust_https_warning") => {
            "The system cannot verify this server’s identity. Compare the SHA-256 fingerprint below with the one from the server owner before trusting it."
        }
        (Language::English, "trust_scope") => {
            "AIRcode remembers your choice for this server until you close the window. You can reset it in AI settings."
        }
        (Language::English, "trust_allow_http") => "Allow HTTP",
        (Language::English, "trust_allow_https") => "Trust certificate",
        (Language::English, "trust_deny") => "Deny",
        (Language::English, "trust_reset") => "Reset all API connection permissions",
        (Language::English, "trust_cleared") => "API connection permissions reset",
        (Language::English, "trust_denied") => {
            "API connection denied. Reset connection permissions in AI settings to try again."
        }
        (Language::English, "context_limit") => "Context limit (tokens)",
        (Language::English, "context_limit_auto") => "Auto",
        (Language::English, "context_limit_help") => {
            "Auto asks the server for the model’s context limit on the first chat request. If unavailable, it starts near 8,000 tokens and adjusts after context errors."
        }
        (Language::English, "agent_input_budget") => "Input budget (tokens)",
        (Language::English, "agent_output_budget") => "Stage output (tokens)",
        (Language::English, "agent_max_steps") => "Max tool steps",
        (Language::English, "agent_continuations") => "Continuation limit",
        (Language::English, "effort") => "Reasoning effort (new session)",
        (Language::English, "kimi_thinking") => {
            "K3.1 Pro always uses thinking. Changing the model or effort starts a new session."
        }
        (Language::English, "api_key_label") => "API key (stored only in the OS credential store)",
        (Language::English, "api_key_placeholder") => "Paste API key",
        (Language::English, "save_key") => "Save key",
        (Language::English, "delete_key") => "Delete key",
        (Language::English, "key_saved") => "Key saved",
        (Language::English, "no_key_saved") => "No key saved",
        (Language::English, "include_document") => "Include document or selection in chat",
        (Language::English, "new_file") => "New file…",
        (Language::English, "completion_failed") => {
            "AI completion failed: check provider, model and API key"
        }
        (Language::English, "inline_completion") => {
            "AI code completion (sends code; may incur costs)"
        }
        (Language::English, "on") => "On",
        (Language::English, "off") => "Off",
        (Language::English, "language") => "Language",
        (Language::English, "focus_mode") => "Focus mode",
        (Language::English, "language_offer") => {
            "Интерфейс системы русский. Переключить AIRcode на русский язык?"
        }
        (Language::English, "keep_english") => "Keep English",
        (Language::English, "use_russian") => "Русский",
        (Language::English, "unsaved_title") => "Unsaved changes",
        (Language::English, "file_open_in_another_tab") => {
            "That file is already open in another tab."
        }
        (Language::English, "unsaved_open") => "Close this tab and discard its unsaved changes?",
        (Language::English, "unsaved_close") => {
            "Close AIRcode and discard unsaved changes in all open tabs?"
        }
        (Language::English, "discard") => "Discard changes",
        (Language::English, "keep_editing") => "Keep editing",
        (Language::English, "permission") => "Agent permissions",
        (Language::English, "ask_all") => "Ask every action",
        (Language::English, "ask_important") => "Ask important only",
        (Language::English, "full_access") => "Full access",
        (Language::English, "allow") => "Allow once",
        (Language::English, "deny") => "Deny",
        (Language::English, "agent_project_required") => {
            "Open a project folder before using agent tools"
        }
        (Language::English, "audit") => "Agent activity",
        (Language::English, "approval_required") => "Approval required",
        (Language::English, "ai_badge") => "AI",
        (Language::English, "agent_proposed") => "AI proposed change — not written",
        (Language::English, "agent_generating") => "AI is generating code — not written",
        (Language::English, "agent_running") => "AI is working",
        (Language::English, "agent_finished") => "AI finished",
        (Language::English, "agent_conflict") => "AI wrote on disk; unsaved editor kept",
        (Language::English, "agent_failed") => "AI action failed",
        (Language::English, "agent_command") => "AI command",
        (Language::English, "agent_output") => "AI output",
        (Language::English, "agent_path") => "Path",
        (Language::English, "agent_denied") => "The user denied this action.",
        (Language::English, "agent_retrying") => "Transient connection issue; retrying",
        (Language::English, "task_steps") => "Task steps",
        (Language::Russian, "task_steps") => "Этапы задачи",
        (Language::English, "task_continue") => "Continue",
        (Language::Russian, "task_continue") => "Продолжить",
        (Language::English, "task_resume") => "Resume task",
        (Language::Russian, "task_resume") => "Возобновить задачу",
        (Language::English, "task_answer") => "Send and resume",
        (Language::Russian, "task_answer") => "Ответить и продолжить",
        (Language::English, "task_files") => "Files changed",
        (Language::Russian, "task_files") => "Изменённые файлы",
        (Language::English, "task_checks") => "Checks",
        (Language::Russian, "task_checks") => "Проверки",
        (Language::English, "task_pending") => "Verify interrupted action",
        (Language::Russian, "task_pending") => "Проверьте прерванное действие",
        (Language::English, "task_next") => "Next step",
        (Language::Russian, "task_next") => "Следующий шаг",
        (Language::English, "task_plan") => "Plan",
        (Language::Russian, "task_plan") => "План",
        (Language::English, "auto_run") => "Auto run",
        (Language::Russian, "auto_run") => "Автономно",
        (Language::English, "auto_allow") => "Trust and enable",
        (Language::Russian, "auto_allow") => "Включить",
        (Language::English, "auto_active") => "Auto run ✓",
        (Language::Russian, "auto_active") => "Автономно ✓",
        (Language::English, "auto_warning") => {
            "Trusted projects only. Edits and checks run with your rights. Requests may cost money. Unattended mode skips actions needing approval until you switch projects or providers."
        }
        (Language::Russian, "auto_warning") => {
            "Только для доверенных проектов. Правки и проверки с вашими правами. Запросы могут быть платными. «Без запросов» пропускает спорные действия до смены проекта или провайдера."
        }
        (Language::English, "auto_tool") => "Running tool · {} s",
        (Language::Russian, "auto_tool") => "Выполняю действие · {} с",
        (Language::English, "auto_model") => "Model response · {} s",
        (Language::Russian, "auto_model") => "Ответ модели · {} с",
        (Language::English, "window_manual") => "Manual",
        (Language::Russian, "window_manual") => "Вручную",
        (Language::English, "window_server") => "Server",
        (Language::Russian, "window_server") => "Сервер",
        (Language::English, "window_estimate") => "Estimate",
        (Language::Russian, "window_estimate") => "Оценка",
        (Language::English, "window_adjusted") => "Adjusted",
        (Language::Russian, "window_adjusted") => "Уточнено",
        (Language::English, "task_context") => "Estimated input",
        (Language::Russian, "task_context") => "Вход, примерно",
        (Language::English, "task_memory") => "Progress",
        (Language::Russian, "task_memory") => "Ход работы",
        (Language::English, "task_goal") => "Original goal",
        (Language::Russian, "task_goal") => "Исходная задача",
        (Language::English, "task_provider") => {
            "Choose the original model and server, then enable a context limit or Auto run."
        }
        (Language::Russian, "task_provider") => {
            "Выберите исходную модель и сервер, затем включите лимит контекста или режим «Автономно»."
        }
        (Language::English, "task_limit") => {
            "Step limit reached. Progress saved. Choose Continue to start the next batch."
        }
        (Language::Russian, "task_limit") => {
            "Достигнут лимит шагов. Прогресс сохранён. Нажмите «Продолжить» для следующей серии."
        }
        (Language::English, "task_invalid_log") => "The requested log is outside this task.",
        (Language::Russian, "task_invalid_log") => "Журнал не относится к этой задаче.",
        (Language::English, "task_waiting") => "Task paused. Check the latest reply.",
        (Language::Russian, "task_waiting") => "Задача приостановлена. Проверьте последний ответ.",
        (Language::English, "task_unverified") => {
            "Paused. Some changes remain unchecked or a command failed."
        }
        (Language::Russian, "task_unverified") => {
            "Пауза. Остались непроверенные изменения или команда завершилась ошибкой."
        }
        (Language::English, "task_no_progress") => {
            "Repeated actions detected. Check the last result before continuing."
        }
        (Language::Russian, "task_no_progress") => {
            "Обнаружен повтор действий. Проверьте последний результат перед продолжением."
        }
        (Language::English, "agent_resuming") => "Continuing interrupted response",
        (Language::English, "agent_replayed") => {
            "The model kept repeating completed actions. Duplicates were skipped."
        }
        (Language::English, "agent_disconnected") => {
            "Agent stopped unexpectedly. Check the latest changes before retrying."
        }
        (Language::English, "proposed_content") => "Proposed content (not written)",
        (Language::English, "proposed_diff") => "Proposed diff (not written)",
        (Language::English, "streaming_preview") => "Streamed proposal in progress (not written)",
        (Language::English, "agent_preview_truncated") => {
            "Preview is bounded and truncated; the complete call is still subject to approval."
        }
        (Language::English, "agent_write_refreshed") => {
            "AI updated on disk; clean editors refreshed:"
        }
        (Language::English, "agent_write_conflict") => {
            "AI updated this file on disk, but your unsaved buffer was preserved:"
        }
        (Language::English, "agent_write_refresh_failed") => {
            "AI wrote the file, but an open editor could not be refreshed"
        }
        (Language::English, "agent_wrote") => "AI wrote:",
        (Language::English, "cancelling") => "Cancelling...",
        (Language::English, "cancelled") => "Cancelled",
        (Language::English, "export_chat") => "Export chat...",
        (Language::English, "export_saved") => "Chat exported",
        (Language::English, "export_failed") => "Could not export chat",
        (Language::English, "partial_response") => "Partial snapshot",
        (Language::English, "shared_task") => "Shared task",
        (Language::English, "team_queue") => "Sequential team queue",
        (Language::English, "team_planning") => "Leader is preparing a bounded plan...",
        (Language::English, "skip_task") => "Skip",
        (Language::English, "queue_pending") => "pending",
        (Language::English, "queue_running") => "running",
        (Language::English, "queue_succeeded") => "succeeded",
        (Language::English, "queue_failed") => "failed",
        (Language::English, "queue_cancelled") => "cancelled",
        (Language::English, "agent_profiles") => "Agent profiles (@alias)",
        (Language::English, "save_profile") => "Save current as profile",
        (Language::English, "profile_saved") => "Agent profile saved",
        (Language::English, "select_profile") => "Edit",
        (Language::English, "attach_profile") => "Attach",
        (Language::English, "detach_profile") => "Detach",
        (Language::English, "remove_profile") => "Remove",
        (Language::English, "sandbox_error") => "Cannot initialize project sandbox",
        (Language::English, "command_palette") => "Select a command",
        (Language::English, "palette_filter") => "Find a command or project file…",
        (Language::English, "no_commands") => "No matching commands or files",
        (Language::English, "index_partial") => "Some project paths were skipped",
        (Language::English, "palette_open") => "File: open",
        (Language::English, "palette_save") => "File: save",
        (Language::English, "palette_new_chat") => "AI: new chat",
        (Language::English, "palette_settings") => "AI: provider settings",
        (Language::English, "palette_focus") => "Focus: toggle",
        (Language::English, "palette_ai") => "AI: toggle panel",
        (Language::English, "palette_theme") => "Theme: switch",
        (Language::English, "palette_terminal") => "Terminal: show or hide",
        (Language::English, "terminal") => "Terminal",
        (Language::English, "hide") => "Hide",
        (Language::English, "terminal_restart") => "Restart",
        (Language::English, "terminal_project_required") => {
            "Open a project before starting the terminal"
        }
        (Language::English, "terminal_idle") => "Terminal is not running",
        (Language::English, "terminal_starting") => "Starting system shell...",
        (Language::English, "terminal_exited") => "Shell exited",
        (Language::English, "terminal_start_failed") => "Could not start terminal",
        (Language::Russian, "open") => "Открыть",
        (Language::Russian, "menu") => "Меню",
        (Language::Russian, "save") => "Сохранить",
        (Language::Russian, "folder") => "Папка",
        (Language::Russian, "theme") => "Тема",
        (Language::Russian, "settings") => "Настройки",
        (Language::Russian, "focus") => "Фокус",
        (Language::Russian, "project") => "Проект",
        (Language::Russian, "project_rust") => "Rust-проект",
        (Language::Russian, "project_python") => "Python-проект",
        (Language::Russian, "project_dart") => "Dart-проект",
        (Language::Russian, "project_flutter") => "Flutter-проект",
        (Language::Russian, "project_unknown") => "Маркер проекта не найден",
        (Language::Russian, "plain_text") => "Обычный текст",
        (Language::Russian, "syntax_ready") => "Подсветка готова",
        (Language::Russian, "syntax_unavailable") => "Подсветка недоступна",
        (Language::Russian, "syntax_none") => "Грамматика не определена",
        (Language::Russian, "no_language_server") => "Языковой сервер не подключён",
        (Language::Russian, "files") => "Файлы и папки",
        (Language::Russian, "open_folder") => "Открыть папку",
        (Language::Russian, "commands") => "Команды и действия с файлами",
        (Language::Russian, "modified") => "изменён",
        (Language::Russian, "unsaved") => "не сохранён",
        (Language::Russian, "saved") => "Сохранено",
        (Language::Russian, "current_document") => "Текущий документ",
        (Language::Russian, "native_chat") => "Встроенный ИИ-чат",
        (Language::Russian, "chat_hint") => {
            "Опишите задачу внизу. Откройте проект для правок и проверок или запустите CLI-агента в отдельном терминале."
        }
        (Language::Russian, "chat_security") => {
            "Модель и автодополнение можно выбрать в настройках."
        }
        (Language::Russian, "chat_placeholder") => "Спросите о коде...",
        (Language::Russian, "context_on") => "Контекст документа: вкл.",
        (Language::Russian, "context_off") => "Контекст документа: выкл.",
        (Language::Russian, "send") => "Отправить",
        (Language::Russian, "stop") => "Остановить",
        (Language::Russian, "new_chat") => "Новый чат",
        (Language::Russian, "new_session") => "Новая сессия",
        (Language::Russian, "clear_history_title") => "Удалить историю чата проекта?",
        (Language::Russian, "clear_history_confirmation") => {
            "Чат, черновик, прогресс задачи и журналы команд этого проекта будут удалены безвозвратно."
        }
        (Language::Russian, "keep_chat") => "Оставить чат",
        (Language::Russian, "delete_history") => "Удалить историю",
        (Language::Russian, "history_load_failed") => "Не удалось восстановить чат проекта",
        (Language::Russian, "history_save_failed") => "Не удалось сохранить чат проекта",
        (Language::Russian, "history_delete_failed") => "Не удалось удалить чат проекта",
        (Language::Russian, "summarizing_context") => "Суммирую предыдущую переписку...",
        (Language::Russian, "context_summarized") => "Предыдущая переписка суммирована",
        (Language::Russian, "context_summary_failed") => "Не удалось суммировать переписку",
        (Language::Russian, "context_summary_too_large") => {
            "Переписка слишком велика для суммирования без пропуска сообщений"
        }
        (Language::Russian, "compacting_context") => "Сжимаю контекст до {window} токенов...",
        (Language::Russian, "ready") => "Готово",
        (Language::Russian, "thinking") => "Думаю...",
        (Language::Russian, "no_response") => "Ответ не получен.",
        (Language::Russian, "response_failed") => "Не удалось получить ответ",
        (Language::Russian, "reasoning") => "Рассуждение",
        (Language::Russian, "show_reasoning") => "Показать рассуждение",
        (Language::Russian, "hide_reasoning") => "Скрыть рассуждение",
        (Language::Russian, "copy") => "Копировать",
        (Language::Russian, "cut") => "Вырезать",
        (Language::Russian, "paste") => "Вставить",
        (Language::Russian, "select_all") => "Выделить всё",
        (Language::Russian, "you") => "Вы",
        (Language::Russian, "settings_title") => "Настройки ИИ-провайдера",
        (Language::Russian, "close") => "Закрыть",
        (Language::Russian, "provider") => "Провайдер",
        (Language::Russian, "region") => "Регион",
        (Language::Russian, "model") => "Модель",
        (Language::Russian, "model_id") => "Идентификатор модели",
        (Language::Russian, "base_url") => "Базовый URL",
        (Language::Russian, "trust_http") => "Разрешить подключение по HTTP?",
        (Language::Russian, "trust_https") => "Доверять самоподписанному сертификату?",
        (Language::Russian, "trust_http_warning") => {
            "Ключ API, код и сообщения будут передаваться без шифрования. По пути к серверу их могут прочитать или изменить."
        }
        (Language::Russian, "trust_https_warning") => {
            "Система не может подтвердить подлинность сервера. Прежде чем доверять сертификату, сверьте отпечаток SHA-256 с тем, который дал владелец сервера."
        }
        (Language::Russian, "trust_scope") => {
            "AIRcode запомнит выбор для этого сервера до закрытия окна. Сбросить его можно в настройках ИИ."
        }
        (Language::Russian, "trust_allow_http") => "Разрешить HTTP",
        (Language::Russian, "trust_allow_https") => "Доверять сертификату",
        (Language::Russian, "trust_deny") => "Отклонить",
        (Language::Russian, "trust_reset") => "Сбросить все разрешения на подключение к API",
        (Language::Russian, "trust_cleared") => "Разрешения на подключение к API сброшены",
        (Language::Russian, "trust_denied") => {
            "Подключение к API отклонено. Чтобы повторить запрос, сбросьте разрешения в настройках ИИ."
        }
        (Language::Russian, "context_limit") => "Лимит контекста (токены)",
        (Language::Russian, "context_limit_auto") => "Авто",
        (Language::Russian, "context_limit_help") => {
            "При первом запросе в чате «Авто» узнаёт лимит модели у сервера. Если данных нет, начинает примерно с 8 000 токенов и уточняет лимит при переполнении."
        }
        (Language::Russian, "agent_input_budget") => "Бюджет входа (токены)",
        (Language::Russian, "agent_output_budget") => "Ответ за этап (токены)",
        (Language::Russian, "agent_max_steps") => "Макс. шагов инструментов",
        (Language::Russian, "agent_continuations") => "Лимит продолжений",
        (Language::Russian, "effort") => "Глубина reasoning (новая сессия)",
        (Language::Russian, "kimi_thinking") => {
            "K3.1 Pro всегда использует thinking. Смена модели или глубины reasoning начинает новую сессию."
        }
        (Language::Russian, "api_key_label") => "API-ключ (только в системном хранилище ОС)",
        (Language::Russian, "api_key_placeholder") => "Вставьте API-ключ",
        (Language::Russian, "save_key") => "Сохранить ключ",
        (Language::Russian, "delete_key") => "Удалить ключ",
        (Language::Russian, "key_saved") => "Ключ сохранён",
        (Language::Russian, "no_key_saved") => "Ключ не сохранён",
        (Language::Russian, "include_document") => "Передавать документ или выделение в чат",
        (Language::Russian, "new_file") => "Создать файл…",
        (Language::Russian, "completion_failed") => {
            "Ошибка подсказок ИИ: проверьте провайдера, модель и ключ"
        }
        (Language::Russian, "inline_completion") => {
            "Подсказки кода ИИ (код отправляется провайдеру; возможна оплата)"
        }
        (Language::Russian, "on") => "Вкл.",
        (Language::Russian, "off") => "Выкл.",
        (Language::Russian, "language") => "Язык",
        (Language::Russian, "focus_mode") => "Режим фокусировки",
        (Language::Russian, "language_offer") => {
            "Интерфейс системы русский. Переключить AIRcode на русский язык?"
        }
        (Language::Russian, "keep_english") => "Оставить английский",
        (Language::Russian, "use_russian") => "Русский",
        (Language::Russian, "unsaved_title") => "Несохранённые изменения",
        (Language::Russian, "file_open_in_another_tab") => "Этот файл уже открыт в другой вкладке.",
        (Language::Russian, "unsaved_open") => {
            "Закрыть вкладку и отменить её несохранённые изменения?"
        }
        (Language::Russian, "unsaved_close") => {
            "Закрыть AIRcode и отменить несохранённые изменения во всех открытых вкладках?"
        }
        (Language::Russian, "discard") => "Отменить изменения",
        (Language::Russian, "keep_editing") => "Продолжить редактирование",
        (Language::Russian, "permission") => "Разрешения агента",
        (Language::Russian, "ask_all") => "Спрашивать каждое действие",
        (Language::Russian, "ask_important") => "Спрашивать только важное",
        (Language::Russian, "full_access") => "Полный доступ",
        (Language::Russian, "allow") => "Разрешить один раз",
        (Language::Russian, "deny") => "Запретить",
        (Language::Russian, "agent_project_required") => {
            "Откройте папку проекта перед использованием инструментов агента"
        }
        (Language::Russian, "audit") => "Действия агента",
        (Language::Russian, "approval_required") => "Требуется разрешение",
        (Language::Russian, "ai_badge") => "ИИ",
        (Language::Russian, "agent_proposed") => "ИИ предлагает изменение — ещё не записано",
        (Language::Russian, "agent_generating") => "ИИ создаёт код — ещё не записано",
        (Language::Russian, "agent_running") => "ИИ работает",
        (Language::Russian, "agent_finished") => "ИИ завершил действие",
        (Language::Russian, "agent_conflict") => {
            "ИИ записал файл на диск; несохранённый буфер сохранён"
        }
        (Language::Russian, "agent_failed") => "Действие ИИ завершилось ошибкой",
        (Language::Russian, "agent_command") => "Команда ИИ",
        (Language::Russian, "agent_output") => "Вывод ИИ",
        (Language::Russian, "agent_path") => "Путь",
        (Language::Russian, "agent_denied") => "Пользователь запретил это действие.",
        (Language::Russian, "agent_retrying") => "Временная ошибка соединения; повторная попытка",
        (Language::Russian, "agent_resuming") => "Продолжаю прерванный ответ",
        (Language::Russian, "agent_replayed") => {
            "Модель повторно запросила выполненные действия. Повторы пропущены."
        }
        (Language::Russian, "agent_disconnected") => {
            "Агент неожиданно остановился. Проверьте последние изменения перед повтором."
        }
        (Language::Russian, "proposed_content") => "Предлагаемое содержимое (не записано)",
        (Language::Russian, "proposed_diff") => "Предлагаемый diff (не записано)",
        (Language::Russian, "streaming_preview") => {
            "Потоковый предпросмотр создаётся (не записано)"
        }
        (Language::Russian, "agent_preview_truncated") => {
            "Предпросмотр ограничен и обрезан; полный вызов всё равно требует разрешения."
        }
        (Language::Russian, "agent_write_refreshed") => {
            "ИИ обновил файл на диске; чистые редакторы перезагружены:"
        }
        (Language::Russian, "agent_write_conflict") => {
            "ИИ обновил файл на диске, но ваш несохранённый буфер сохранён:"
        }
        (Language::Russian, "agent_write_refresh_failed") => {
            "ИИ записал файл, но не удалось обновить открытый редактор"
        }
        (Language::Russian, "agent_wrote") => "ИИ записал:",
        (Language::Russian, "cancelling") => "Останавливаю...",
        (Language::Russian, "cancelled") => "Остановлено",
        (Language::Russian, "export_chat") => "Экспорт чата…",
        (Language::Russian, "export_saved") => "Чат экспортирован",
        (Language::Russian, "export_failed") => "Не удалось экспортировать чат",
        (Language::Russian, "partial_response") => "Неполный снимок",
        (Language::Russian, "shared_task") => "Общая задача",
        (Language::Russian, "team_queue") => "Последовательная очередь агентов",
        (Language::Russian, "team_planning") => "Лидер готовит ограниченный план...",
        (Language::Russian, "skip_task") => "Пропустить",
        (Language::Russian, "queue_pending") => "в очереди",
        (Language::Russian, "queue_running") => "выполняется",
        (Language::Russian, "queue_succeeded") => "успешно",
        (Language::Russian, "queue_failed") => "ошибка",
        (Language::Russian, "queue_cancelled") => "отменено",
        (Language::Russian, "agent_profiles") => "Профили агентов (@псевдоним)",
        (Language::Russian, "save_profile") => "Сохранить текущий профиль",
        (Language::Russian, "profile_saved") => "Профиль агента сохранён",
        (Language::Russian, "select_profile") => "Изменить",
        (Language::Russian, "attach_profile") => "Подключить",
        (Language::Russian, "detach_profile") => "Отключить",
        (Language::Russian, "remove_profile") => "Удалить",
        (Language::Russian, "sandbox_error") => "Не удалось настроить защищённую область проекта",
        (Language::Russian, "command_palette") => "Выберите команду",
        (Language::Russian, "palette_filter") => "Найти команду или файл проекта…",
        (Language::Russian, "no_commands") => "Команды и файлы не найдены",
        (Language::Russian, "index_partial") => "Часть путей проекта пропущена",
        (Language::Russian, "palette_open") => "Файл: открыть",
        (Language::Russian, "palette_save") => "Файл: сохранить",
        (Language::Russian, "palette_new_chat") => "ИИ: новый чат",
        (Language::Russian, "palette_settings") => "ИИ: настройки провайдера",
        (Language::Russian, "palette_focus") => "Фокус: переключить",
        (Language::Russian, "palette_ai") => "ИИ: показать или скрыть панель",
        (Language::Russian, "palette_theme") => "Тема: переключить",
        (Language::Russian, "palette_terminal") => "Терминал: показать или скрыть",
        (Language::Russian, "terminal") => "Терминал",
        (Language::Russian, "hide") => "Скрыть",
        (Language::Russian, "terminal_restart") => "Перезапустить",
        (Language::Russian, "terminal_project_required") => {
            "Откройте проект перед запуском терминала"
        }
        (Language::Russian, "terminal_idle") => "Терминал не запущен",
        (Language::Russian, "terminal_starting") => "Запуск системной оболочки...",
        (Language::Russian, "terminal_exited") => "Работа оболочки завершена",
        (Language::Russian, "terminal_start_failed") => "Не удалось запустить терминал",
        (_, unknown) => unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn russian_ui_is_not_english() {
        assert_eq!(tr(Language::Russian, "settings"), "Настройки");
        assert_eq!(
            tr(Language::Russian, "ask_all"),
            "Спрашивать каждое действие"
        );
        assert_eq!(tr(Language::English, "settings"), "Settings");
    }

    #[test]
    fn language_offer_is_translated_in_both_languages() {
        for language in [Language::English, Language::Russian] {
            for key in ["language_offer", "keep_english", "use_russian"] {
                assert_ne!(tr(language, key), key);
            }
        }
        assert_eq!(tr(Language::Russian, "keep_english"), "Оставить английский");
    }

    #[test]
    fn syntax_and_project_status_is_translated() {
        let keys = [
            "project_rust",
            "project_python",
            "project_dart",
            "project_flutter",
            "project_unknown",
            "plain_text",
            "syntax_ready",
            "syntax_unavailable",
            "syntax_none",
            "no_language_server",
        ];
        for key in keys {
            assert_ne!(tr(Language::English, key), key);
            assert_ne!(tr(Language::Russian, key), key);
            assert_ne!(tr(Language::English, key), tr(Language::Russian, key));
        }
    }

    #[test]
    fn terminal_controls_and_start_errors_are_translated() {
        let keys = [
            "palette_terminal",
            "terminal",
            "hide",
            "terminal_restart",
            "terminal_project_required",
            "terminal_starting",
            "terminal_exited",
            "terminal_start_failed",
        ];
        for key in keys {
            assert_ne!(tr(Language::English, key), key);
            assert_ne!(tr(Language::Russian, key), key);
            assert_ne!(tr(Language::English, key), tr(Language::Russian, key));
        }
    }

    #[test]
    fn agent_progress_labels_are_localized() {
        for key in [
            "ai_badge",
            "agent_proposed",
            "agent_generating",
            "agent_resuming",
            "task_steps",
            "task_continue",
            "task_resume",
            "task_answer",
            "task_files",
            "task_checks",
            "task_pending",
            "task_next",
            "task_plan",
            "task_context",
            "auto_run",
            "auto_allow",
            "auto_active",
            "auto_warning",
            "auto_tool",
            "auto_model",
            "window_manual",
            "window_server",
            "window_estimate",
            "window_adjusted",
            "task_memory",
            "task_goal",
            "task_provider",
            "task_limit",
            "task_invalid_log",
            "task_waiting",
            "task_unverified",
            "task_no_progress",
            "agent_replayed",
            "agent_disconnected",
            "agent_running",
            "agent_finished",
            "agent_conflict",
            "agent_command",
            "agent_output",
            "agent_path",
            "proposed_content",
            "proposed_diff",
            "streaming_preview",
            "agent_write_refreshed",
            "agent_write_conflict",
            "compacting_context",
            "context_limit",
            "context_limit_auto",
            "context_limit_help",
        ] {
            assert_ne!(tr(Language::English, key), key);
            assert_ne!(tr(Language::Russian, key), key);
            assert_ne!(tr(Language::English, key), tr(Language::Russian, key));
        }
    }
}

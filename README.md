# AIRcode

**A lightweight native code editor and AI workspace written in Rust.**
**Лёгкий нативный редактор кода и ИИ-рабочее пространство на Rust.**

[English](#english) · [Русский](#русский)

![AIRcode project workspace](docs/assets/aircode-prototype.png)

## English

AIRcode combines a native GPUI editor, a project explorer, Tree-sitter syntax highlighting, and direct streaming AI integrations. Version **0.3.8** provides unsigned portable builds for Windows x86_64, Linux x86_64, and macOS arm64.

The built-in agent connects directly to providers. AIRcode stores its saved API keys in the operating system's credential store.

### Editor and terminal agents

Each archive includes a graphical editor and a console runner.

The Linux release is built on Ubuntu 22.04. The graphical editor requires a working Vulkan driver. If `libxkbcommon-x11.so.0` is missing, install `libxkbcommon-x11-0` and `libxcb-xkb1`. When the Wayland compositor is incompatible, AIRcode uses X11 if the session provides it.

1. Open a trusted folder or start with `aircode --project my-project`. A directory and individual files can also be passed as positional arguments.
2. Press **Ctrl+Shift+A** (**⌘⇧A** on macOS) or click **CLI agents**. Installed clients appear first. Choose a client to start it in a separate interactive terminal at the project root. Use **Choose executable…** for another trusted program installed outside the project. AIRcode searches absolute PATH entries and common install directories.
3. Switch between tabs without stopping the clients. Hiding the panel or switching projects leaves sessions running. Return to the project and use **End session** to close the selected client. External edits refresh clean tabs. When saving a conflicting edit you can keep editing, save a copy or explicitly replace the disk version.

The launcher recognizes Claude Code (`claude`), Codex (`codex`), Antigravity CLI (`agy`), Gemini CLI, OpenCode, GitHub Copilot, Cursor Agent, Grok Build, Aider, Kimi Code, Qwen Code, Goose, Mistral Vibe, Cline, Amp and Pi. Install and authenticate each client separately. Check the detected program before launch. External clients run with your OS permissions, use their own settings and may send project data to their providers. They do not inherit AIRcode's tool restrictions or join its built-in agent queue.

For the built-in agent, **Auto run → Unattended** enables project edits and selected checks without repeated prompts. Restricted actions are skipped and reported to the model. Enable this only for trusted projects and providers. Builds and tests run project code. Network trust, task limits and manual stop remain in effect.

The editor includes 43 syntax modes. Use **Ctrl+P** to find files by path or commands, **Ctrl+F/H** to find or replace, **Ctrl+G** to go to a line, and **Ctrl+Space** to request AI completion when enabled. Use ⌘ instead of Ctrl on macOS except for Ctrl+Space. **F8** visits syntax errors and **F12** looks for a definition in the current file using the syntax tree. These shortcuts do not provide full language-server diagnostics.

### Run the built-in agent without a window

Use the saved provider or specify a saved profile with `--profile ALIAS`. The console uses the same OS credential store. In PowerShell, run `.\aircode-cli.exe` from the extracted directory. In Linux and macOS use `./aircode-cli`. The following examples assume the executable is on PATH.

```sh
aircode-cli run --project . "Review the project and explain the main entry points"
aircode-cli run --project . --auto --check "cargo test" "Fix the failing tests"
```

By default the agent can read project files and send their contents to your provider. Use `--auto` only with trusted projects. It enables edits and [selected project checks](crates/aircode-agent/src/project_checks.rs) with your user permissions. A failed required check is returned to the model for up to two repair attempts. Use `--max-steps N` to cap model tool calls at 1–512. Pass `-` as the task to read UTF-8 from stdin. Each CLI invocation starts a separate task, without sharing the desktop chat.

For a custom API, set `AIRCODE_API_KEY` in the process environment and pass both `--base-url URL` and `--model ID`. A local server that ignores authentication can use a dummy value. For HTTP, explicitly pass the exact origin, e.g. `--allow-http http://localhost:1234`. HTTP exposes request data and the key. For self-signed HTTPS, verify the certificate independently before using `--trust-sha256 FINGERPRINT`.

Progress goes to stderr, the final answer to stdout. Exit codes are 0 for completion, 1 for an error, 2 for invalid arguments, 3 for blocked or unverified work, and 130 for Ctrl+C. Changes already written remain on disk. A successful exit confirms the agent's completion signal and any required check. It cannot certify that every requirement was met.

### Download v0.3.8

Choose your archive on the [v0.3.8 release page](https://github.com/device-vv/aircode/releases/tag/v0.3.8).

- `aircode-windows-x86_64.zip` — extract and run `aircode.exe`.
- `aircode-linux-x86_64.tar.gz` — extract and run `./aircode` on a Linux x86_64 desktop with the same fontconfig, FreeType, Wayland, and X11 libraries used by CI.
- `aircode-macos-arm64.tar.gz` — extract and run `./aircode` on Apple-silicon macOS.

Each archive has a `.sha256` file. The builds are **unsigned** and portable. Rust is not required. Windows SmartScreen may ask for confirmation. The release workflow runs automated tests on all three platforms. Linux startup was checked with WSLg. The macOS desktop interface has not been tested manually.

### Features in v0.3.8

- [API connection permissions](#api-connection-permissions) let you approve HTTP or a specific self-signed HTTPS certificate for the current window.
- [Auto run](#auto-run) lets the agent edit files and run selected checks in a trusted project, with progress updates in chat.
- [Automatic context sizing](#small-local-models) reads the model's limit from an OpenAI-compatible server and adjusts the budget after context errors.
- Open a complete project folder with a lazy file tree and filesystem change watching.
- Open, edit, and save UTF-8 files, with Unicode selection, Windows IME input, clipboard, undo/redo, and unsaved-change confirmation.
- Tree-sitter highlighting for Rust, Python, Dart/Flutter, JavaScript, TypeScript, TSX, Go, C, C++, Java, C#, HTML, Vue, Dockerfile, CSS, JSON, TOML, YAML, Markdown, Bash, Ruby, PHP, Kotlin, Swift, Lua, Scala, Haskell, Elixir, PowerShell, SQL, XML, Svelte, Zig, HCL, R, Make, CMake, Objective-C, Julia, Nix, GraphQL, INI, Groovy.
- File tabs and an integrated project terminal. The terminal uses the system shell; use Ctrl+Shift+V (Command+V on macOS) to paste.
- Optional AI inline completion: enable it in AI settings, press Tab to accept a suggestion or Escape to dismiss it. When enabled, code around the cursor is sent to the selected provider and may incur charges.
- Chat and draft are saved per project. Clearing a conversation requires confirmation. Large conversations may be sent to the configured provider for automatic summarization; the visible history remains available.
- Named provider profiles can be attached to a project for explicit multi-agent assignments or leader-planned shared tasks. Agents run sequentially with the existing permission controls, and visible chats can be exported as Markdown snapshots.
- Project, editor, and agent panels with draggable splitters and saved widths.
- Windows and macOS use native title bars. On Linux, AIRcode delegates dragging and resizing to the window manager and provides edge and corner grips for client-side decorations.
- The initial window size follows the display size. The terminal leaves room for the agent controls when the window shrinks.
- English and Russian interfaces. English is the default; Russian-system users are offered a one-time language switch.
- Streaming AI chat with collapsible reasoning, cancellation, message copying, and context menus for cut/copy/paste/select all.
- Optional document or selection context, limited to 200 KB per request.
- The project agent can list, read, search, write and edit files, create directories, move or delete files, and run commands. Long turns retain the original user goal and system instructions while bounding complete tool exchanges, so omitted context is explicitly marked without orphaning tool results.
- Agent commands now default to a 120-second timeout (bounded to 1–600 seconds), drain and cap output, stop the process tree on cancellation/timeout, use normalized Windows paths, and run without console windows. Commands are still never executed until the active permission mode permits them.
- The project tree and editor show the current AI file, highlighted parent folders, a compact **AI** badge, and completed-write markers without stealing focus. Proposed write content is shown only after the complete tool call and is clearly labelled as not written.
- Successful agent writes refresh clean open tabs, including inactive tabs. Dirty user buffers are preserved and reported as conflicts instead of being replaced.
- By default, chat can make up to two extra requests after an interruption. Profiles with a context limit support [longer automatic continuations and resumable tasks](#small-local-models). Extra requests may incur charges. Partial text stays visible, incomplete tool batches are discarded, and **Stop** cancels pending retries.
- The agent can read UTF-8 files in pages of up to 30,000 bytes. Project search reports files skipped due to read errors, invalid UTF-8 or the 2 MiB per-file limit.
- Three permission modes: **Ask every action**, **Ask important only**, and **Full access**. Approval includes bounded arguments, proposed write content, and a diff. An activity log records commands, tool calls, and bounded output.
- Light and dark themes, native Kimi Code support, and custom OpenAI-compatible providers.

The current release has no LSP, DAP debugger, dedicated Git panel, signed installer or OS-level command sandbox. Files over 16 MiB are rejected.

### Agent permissions and safety

- **Ask every action** requires approval for every tool, including read-only operations.
- **Ask important only** allows list/read/search but asks before writes, deletes, moves, directory creation, and commands.
- **Full access** lets the agent act without confirmation. With a context limit enabled, commands, moves and deletes still require approval, as do writes after resuming. Use full access only for projects and providers you trust.

File tools are restricted to the opened project. They reject parent-directory escapes and protected paths such as `.git`, `.env*`, `*.pem`, `*.key`, and credential files. Existing symlinks are not followed by listing and search.

**Shell commands are not sandboxed.** They run with your user permissions in the project root and can access anything available to that user, including protected paths. Commands have a 120-second default timeout (at most 600 seconds), bounded output, and process-tree cleanup on stop or timeout; this is not a substitute for an OS process-isolation sandbox. Agent commands run in isolated pipes and appear in the labelled agent activity view, not in your interactive terminal.

A project can also be opened at startup:

```powershell
aircode.exe --project "C:\path\to\project"
```

### Native Kimi integration

AIRcode uses the official Kimi Code Chat Completions API directly:

- China: `https://api.kimi.com/coding/v1`
- Overseas: `https://api.kimi.ai/coding/v1`

Available model IDs:

- `k3.1-pro`
- `k3.1-pro-highspeed`
- `k3`
- `k3-256k`
- `kimi-for-coding`
- `kimi-for-coding-highspeed`

K3.1 Pro always uses thinking. `low`, `high`, and `max` reasoning effort levels are available; `high` is the default. Changing the provider, model, or effort stops an active turn but preserves the visible chat. Model availability and context limits depend on the membership tier.

Setup:

1. Create a membership API key in the Kimi Code Console.
2. Open **Settings** in AIRcode.
3. Select **Kimi Code**, your region, and `k3.1-pro`.
4. Paste the key and choose **Save key**.
5. Close Settings, write a message, and choose **Send** or press `Ctrl/Cmd + Enter`.

A separate **Kimi Platform** profile supports the official Moonshot China and overseas endpoints with a manually entered model ID. Coding Plan model IDs are not silently applied to Platform accounts.

Official references: [Kimi Code overview](https://www.kimi.com/code/docs/en/) and [model configuration](https://www.kimi.com/code/docs/en/kimi-code/models.html).

### Other providers

- **DeepSeek** with the official preset.
- **RouterAI** with `https://routerai.ru/api/v1` and `provider/model` IDs.
- **OpenAI-compatible** services with a custom `base_url` and model ID.

The integration uses native HTTP/SSE with an `AIRcode/<version>` User-Agent. Provider and tool-call contract tests use local mock servers. Live access depends on your account and key; a real paid provider account was not used for release validation.

### API connection permissions

AIRcode asks before sending the first HTTP request, including model discovery and inline completion. HTTP exposes the API key and content in transit. For self-signed HTTPS, verify the SHA-256 fingerprint with the server owner before accepting. A certificate must be current and match the host. A different port or self-signed certificate requires a new decision. Closing the window or choosing **Reset all API connection permissions** in AI settings clears approvals and denials. Use the final API URL because redirects are disabled.

### Small local models

Open a project folder. In AI settings choose **OpenAI Compatible**, enter the server URL, model ID and key, then leave the context limit on **Auto**. At the first chat request AIRcode asks the same server for `/models` with a two-second timeout. The lookup sends no project files or chat. AIRcode uses the matching model’s context metadata, falling back to 8,192 tokens for `gigachat4` and unknown remote models or 8,000 for other local models. It can reduce the budget on a context overflow and remember the correction in memory for 15 minutes. The task panel shows the source of the limit. A manual limit or **Off** skips discovery.

The default 8K profile budgets approximately 4,800 input tokens including tool definitions and 1,800 output tokens. It allows up to 12 continuations per reply and 64 tool steps per run. Click a limit to cycle presets. The arrow shows the effective value when a selection exceeds the available budget. Input counts are estimates. Compaction runs locally, preserving visible chat. Additional requests may incur charges.

If the model uses its entire reply for reasoning, **Auto** can shift part of the input budget to the next reply, up to 3,600 tokens in the 8K profile. A manual output cap remains in force.

Expand **Task steps** to inspect progress. Stop pauses the task. Reopen the folder with the same model and endpoint and click **Resume task**. If the agent marked a question as blocked, type the answer and click **Send and resume**. A new task replaces the last checkpoint. The checkpoint covers one active assignment. The rest of the queue is not restored. Repeated actions, stalled generation and exhausted limits pause the run.

Outside **Auto run**, commands, moves and deletes require confirmation even with full access in this mode. Resumed writes also require approval. Command output is stored under the application history directory, up to 16 MiB per stream per command. The model can request pages from the current task's logs. Clear project history to remove the chat, draft, checkpoint and logs.

### Auto run

Open a trusted project and choose **Auto run → Trust and enable** below the chat input. This temporarily overrides the regular permission setting for project tasks, including agents in the queue. It resets when you switch projects or restart AIRcode. Press **Stop** to pause a task or click **Auto run ✓** to turn it off.

The agent can read and edit project files, create directories and run [specific checks](crates/aircode-agent/src/project_checks.rs) such as `cargo test` or `python -m pytest`. **Build scripts, plugins and tests can execute code with your account’s permissions.** Use this only with projects and providers you trust. Other commands, moves, deletions and edits to unsaved tabs require confirmation.

AIRcode posts local progress updates and shows elapsed time on long calls. It asks the model to continue after a premature summary and to verify edits before reporting completion. Progress updates cost no extra model requests. Agent turns can incur charges. The default safety limit is 512 tool actions per run, with any manually selected limit taking precedence. Repetition, missing progress, a question for the user or a persistent error can pause the task. Completion depends on the model and the available checks.

### Agent queues and chat export

In AI settings, save the current provider configuration under a unique alias such as `@deepseek` or `@kimi`, then attach the profiles to the current project. Up to eight profiles are stored without API keys; keys remain in the OS credential store. The composer shows chips for attached aliases.

Assign work explicitly with one mention per line:

```text
@deepseek implement X
@kimi review/test X
```

Alternatively, enable **Shared task**, mention two or more agents, and enter the common task. The first mentioned agent is the leader. With tools disabled, it must return a bounded JSON plan containing exactly one nonempty task for each selected alias. Invalid plans, unknown aliases, missing models, and missing keys stop before execution with an actionable error.

Queue tasks use saved provider snapshots and run one at a time in the same project root. Only successful earlier results are shared, with their source aliases labelled. Every task uses the normal approval, permission, and cancellation flow. Stop cancels the active task and the whole pending queue; individual pending tasks can be skipped. Queue state is not resumed after restart.

**Export chat...** opens a native save dialog in the project root with `aircode-chat.md` suggested. The Markdown file contains the visible conversation, agent labels, Unicode and original code blocks, plus partial, failed, or cancelled states. Hidden reasoning and raw tool arguments are excluded. Export does not replace or import the separate resumable internal history.

### Security

- API keys are saved in Windows Credential Manager or the equivalent OS backend.
- Settings contain only provider, interface, panel, permission, and context preferences.
- Treat local chat and command logs as sensitive. They may include secrets printed by tools or pasted into messages. Checkpoint redaction covers common credential patterns and cannot detect every secret.
- Data is sent when you send a message, when a large project history is summarized, or when you enable AI inline completion and type in the editor.
- Document context can be disabled in Settings.

### Build from source

For an isolated local test, set `AIRCODE_DATA_DIR` to an absolute directory before launching AIRcode. Settings and internal project histories use that directory; API keys still use the OS credential store. Markdown exports are ordinary user-selected files and can contain project code or private conversation text.

Requires Rust 1.90 or newer and the platform dependencies of GPUI.

```bash
git clone https://github.com/device-vv/aircode.git
cd aircode
cargo run -p aircode-app
```

Validation:

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --target x86_64-pc-windows-msvc
```

### Keyboard shortcuts

Use `Ctrl` on Windows/Linux and `Cmd` on macOS.

| Action | Shortcut |
| --- | --- |
| Open file | `Ctrl/Cmd + O` |
| Save file | `Ctrl/Cmd + S` |
| Save file as | `Ctrl/Cmd + Shift + S` |
| Command palette | `Ctrl/Cmd + P` |
| Send chat message | `Ctrl/Cmd + Enter` |
| New chat | `Ctrl/Cmd + Shift + N` |
| Toggle AI panel | `Ctrl/Cmd + Shift + I` |
| Focus mode | `Ctrl/Cmd + Shift + F` |
| Light/dark theme | `Ctrl/Cmd + Shift + T` |
| Provider settings | `Ctrl/Cmd + ,` |
| Close overlay | `Esc` |

### Project structure

```text
crates/aircode-agent     Permission modes, sandboxed file tools, commands
crates/aircode-ai        Providers, credentials, settings, HTTP and SSE
crates/aircode-app       aircode.exe entry point and Windows resources
crates/aircode-cli       Headless agent and command-line integration tests
crates/aircode-core      Workspace state
crates/aircode-editor    Unicode document, file I/O, undo/redo
crates/aircode-i18n      English/Russian translations and locale detection
crates/aircode-project   Lazy project tree and filesystem watcher
crates/aircode-syntax    Incremental Tree-sitter parsing and highlights
crates/aircode-ui        GPUI editor, panels, chat and settings
.github/workflows        CI and native portable releases
```

### License

Apache-2.0. See [LICENSE](LICENSE).

---

## Русский

AIRcode объединяет нативный GPUI-редактор, дерево проекта, подсветку Tree-sitter и прямые потоковые ИИ-интеграции. Версия **0.3.8** — неподписанные portable-сборки для Windows x86_64, Linux x86_64 и macOS arm64.

Встроенный агент подключается напрямую к провайдерам. Сохранённые в AIRcode API-ключи хранятся в системном хранилище учётных данных.

### Редактор и агенты в терминале

В каждый архив входят графический редактор и консольный агент.

Сборка Linux x86_64 создаётся на Ubuntu 22.04. Для редактора нужен рабочий драйвер Vulkan. При ошибке загрузки `libxkbcommon-x11.so.0` установите пакеты `libxkbcommon-x11-0` и `libxcb-xkb1`. При несовместимой версии Wayland AIRcode переключается на X11, если он доступен.

1. Откройте доверенную папку или запустите `aircode --project my-project`. Папку и отдельные файлы можно передавать и без флага.
2. Нажмите **Ctrl+Shift+A** (**⌘⇧A** на macOS) или **Агенты CLI**. Найденные клиенты идут первыми. Выбранный агент откроется в отдельной интерактивной вкладке терминала в корне проекта. Если нужного клиента нет в списке, нажмите **Выбрать программу…** и укажите доверенный исполняемый файл вне проекта. AIRcode проверяет абсолютные пути в PATH и типовые каталоги установки.
3. Переключайтесь между вкладками. Когда вы скрываете панель или меняете проект, запущенные агенты продолжают работать. Для остановки вернитесь к проекту, выберите вкладку и нажмите **Завершить**. Внешние правки подгружаются во вкладки без своих изменений. При конфликте сохранения можно продолжить редактирование, сохранить копию или явно заменить версию на диске.

AIRcode ищет Claude Code (`claude`), Codex (`codex`), Antigravity CLI (`agy`), Gemini CLI, OpenCode, GitHub Copilot, Cursor Agent, Grok Build, Aider, Kimi Code, Qwen Code, Goose, Mistral Vibe, Cline, Amp и Pi. Установка и вход в аккаунт выполняются отдельно для каждого клиента. Проверяйте путь перед запуском. Внешние клиенты работают с правами вашей учётной записи, используют собственные настройки и могут передавать данные проекта своим провайдерам. Ограничения инструментов AIRcode и очередь встроенных агентов на них не распространяются.

Для встроенного агента нажмите **Автономно → Без запросов**. Он сможет править файлы и выполнять типовые проверки без повторных вопросов. Если действие запрещено, агент получит сообщение об этом и сможет выбрать другой путь. Используйте этот режим только с доверенными проектами и провайдерами. Сборка и тесты могут выполнять код проекта. Сохраняются проверка доверия серверу, лимиты задачи и ручная остановка.

Доступны 43 режима подсветки. **Ctrl+P** ищет файлы по пути и команды, **Ctrl+F** открывает поиск, **Ctrl+H** — замену, **Ctrl+G** — переход к строке. **Ctrl+Space** запрашивает ИИ-подсказку при включённом автодополнении. На macOS используйте ⌘ вместо Ctrl, кроме Ctrl+Space. **F8** переходит к синтаксической ошибке, **F12** ищет определение в текущем файле по дереву разбора. Эти функции не заменяют полную диагностику языкового сервера.

### Запуск встроенного агента без окна

Используйте текущего провайдера редактора или сохранённый профиль через `--profile ИМЯ`. Ключ берётся из системного хранилища. В PowerShell запустите `.\aircode-cli.exe` из распакованной папки, на Linux и macOS — `./aircode-cli`. В примерах ниже утилита добавлена в PATH.

```sh
aircode-cli run --project . "Посмотри проект и объясни, с чего начинается выполнение"
aircode-cli run --project . --auto --check "cargo test" "Исправь падающие тесты"
```

По умолчанию агент читает файлы и может передавать их содержимое провайдеру. В доверенном проекте `--auto` разрешает правки и [типовые проверки](crates/aircode-agent/src/project_checks.rs) с вашими правами. Если обязательная проверка не прошла, модель получит результат и до двух попыток исправить ошибку. Ограничьте число вызовов инструментов модели через `--max-steps N` от 1 до 512. Знак `-` вместо задачи включает чтение UTF-8 из stdin. Каждый запуск CLI начинает отдельное задание без истории из окна редактора.

Для собственного API задайте `AIRCODE_API_KEY` в окружении процесса и передайте вместе `--base-url URL` и `--model ID`. Если локальный сервер игнорирует ключ, подойдёт фиктивное значение. Для HTTP явно укажите адрес без пути, например `--allow-http http://localhost:1234`. По HTTP запросы и ключ передаются открыто. Для самоподписанного HTTPS сверьте отпечаток с владельцем сервера перед использованием `--trust-sha256 ОТПЕЧАТОК`.

Ход работы выводится в stderr, итоговый ответ в stdout. Код 0 означает завершение, 1 — ошибку, 2 — неверные аргументы, 3 — блокировку или неподтверждённый результат, 130 — остановку по Ctrl+C. Записанные изменения остаются на диске. Успешный код означает, что агент сообщил о завершении и заданная обязательная проверка прошла. Полноту реализации стоит проверить по изменениям.

### Скачать v0.3.8

Выберите архив для своей системы на [странице релиза v0.3.8](https://github.com/device-vv/aircode/releases/tag/v0.3.8).

- `aircode-windows-x86_64.zip` — распакуйте и запустите `aircode.exe`.
- `aircode-linux-x86_64.tar.gz` — распакуйте и запустите `./aircode` в Linux x86_64 с библиотеками fontconfig, FreeType, Wayland и X11, которые использует CI.
- `aircode-macos-arm64.tar.gz` — распакуйте и запустите `./aircode` на macOS с Apple Silicon.

Рядом с каждым архивом публикуется `.sha256`. Сборки **не подписаны**, portable, Rust не требуется. Windows SmartScreen может запросить подтверждение. Перед публикацией на всех трёх платформах запускаются автоматические тесты. Запуск в Linux проверен через WSLg. На macOS графический интерфейс вручную не проверяли.

### Возможности v0.3.8

- В [окне подключения к API](#подключение-к-api) можно разрешить HTTP или подтвердить доверие к конкретному самоподписанному сертификату HTTPS.
- В [автономном режиме](#автономная-работа) агент сам редактирует файлы, запускает типовые проверки в доверенном проекте и сообщает о ходе работы в чате.
- [Автоопределение контекста](#небольшие-локальные-модели) запрашивает лимит модели у OpenAI-совместимого сервера и корректирует бюджет при переполнении.
- Открытие всей папки проекта, ленивое дерево файлов и отслеживание изменений на диске.
- Открытие, редактирование и сохранение UTF-8 файлов, Unicode-выделение, Windows IME, буфер обмена, undo/redo и подтверждение при потере изменений.
- Подсветка Tree-sitter для Rust, Python, Dart/Flutter, JavaScript, TypeScript, TSX, Go, C, C++, Java, C#, HTML, Vue, Dockerfile, CSS, JSON, TOML, YAML, Markdown, Bash, Ruby, PHP, Kotlin, Swift, Lua, Scala, Haskell, Elixir, PowerShell, SQL, XML, Svelte, Zig, HCL, R, Make, CMake, Objective-C, Julia, Nix, GraphQL, INI, Groovy.
- Вкладки файлов и встроенный терминал проекта на системной оболочке. Вставка: Ctrl+Shift+V, на macOS — Command+V.
- Подсказки кода ИИ можно включить в настройках: Tab принимает подсказку, Escape отменяет её. Код вокруг курсора отправляется выбранному провайдеру; запросы могут быть платными.
- Чат и черновик сохраняются отдельно для каждого проекта. Полная очистка требует подтверждения. Большая переписка может автоматически отправляться провайдеру для сжатия; видимая история остаётся доступной.
- Именованные профили провайдеров можно подключать к проекту для явных заданий нескольким агентам или общей задачи с планом лидера. Агенты работают последовательно с прежними разрешениями, а видимый чат экспортируется в Markdown.
- Панели проекта, редактора и агента с изменяемой шириной и сохранением размеров.
- В Windows и macOS используется системный заголовок. В Linux перемещением окна и изменением его размера управляет оконный менеджер. Когда рамку рисует AIRcode, окно можно растянуть за края и углы.
- При запуске учитывается размер экрана. При уменьшении окна терминал оставляет место для кнопок агента.
- Английский и русский интерфейсы. По умолчанию английский; при русской системе предлагается однократное переключение.
- Потоковый чат, сворачиваемые рассуждения, остановка, копирование сообщений и контекстное меню вырезания/копирования/вставки/выделения.
- Контекст документа или выделения по выбору пользователя, до 200 КБ на запрос.
- Агент может просматривать проект, искать, читать, записывать и точечно редактировать файлы, создавать папки, перемещать и удалять файлы, выполнять команды. В длинных сессиях сохраняются исходная цель пользователя и системные инструкции, а полные обмены инструментов ограничиваются без «осиротевших» результатов; пропуск контекста явно помечается.
- Команды агента по умолчанию имеют тайм-аут 120 секунд (1–600 секунд), ограниченный буфер вывода, остановку дерева процессов при отмене/тайм-ауте, нормализованные пути Windows и запуск без консольных окон. Команда не выполняется, пока этого не разрешит режим доступа.
- Дерево проекта и редактор показывают текущий файл ИИ, подсвеченные родительские папки, компактный бейдж **ИИ** и отметки завершённой записи, не забирая фокус. Предлагаемое содержимое показывается только после полного вызова и явно помечается как незаписанное.
- После успешной записи агента чистые открытые вкладки, включая неактивные, перезагружаются. Несохранённые буферы не перезаписываются и отображаются как конфликт.
- По умолчанию после обрыва чат может отправить до двух дополнительных запросов. В профилях с лимитом контекста доступны [длинные серии продолжений и возобновление задач](#небольшие-локальные-модели). Провайдер может брать за них плату. Полученный текст остаётся в чате, незавершённые группы действий отбрасываются. Кнопка остановки отменяет ожидающие повторы.
- Агент читает файлы UTF-8 частями до 30 000 байт. Поиск сообщает о файлах, которые пропущены из-за ошибки чтения, некорректной кодировки или размера свыше 2 МиБ.
- Три режима: **Спрашивать каждое действие**, **Спрашивать только важное**, **Полный доступ**. Перед записью показываются ограниченные аргументы, предлагаемое содержимое и diff. Журнал содержит команды, вызовы и ограниченный вывод.
- Светлая и тёмная темы, нативный Kimi Code и пользовательские OpenAI-совместимые провайдеры.

В этой версии нет LSP, отладчика DAP, отдельной панели Git, подписанного установщика и системной песочницы. Редактор открывает файлы до 16 МиБ.

### Разрешения и безопасность агента

- **Спрашивать каждое действие** требует подтверждения всех инструментов, включая чтение.
- **Спрашивать только важное** разрешает список/чтение/поиск, но спрашивает перед записью, удалением, перемещением, созданием папок и командами.
- **Полный доступ** позволяет агенту действовать без подтверждения. При включённом лимите контекста команды, перемещение и удаление требуют подтверждения, а после возобновления задачи подтверждать нужно и запись. Используйте полный доступ только для доверенных проектов и провайдеров.

Файловые инструменты ограничены открытым проектом и запрещают выход через `..`, а также `.git`, `.env*`, `*.pem`, `*.key` и credential-файлы. Список и поиск не переходят по существующим символическим ссылкам.

**Shell-команды не изолированы.** Они работают с правами пользователя в корне проекта и могут обращаться ко всем доступным ему данным, включая защищённые пути. По умолчанию тайм-аут 120 секунд (не более 600), вывод ограничен, а при остановке или тайм-ауте завершается дерево процессов. Это не заменяет изоляцию процессов ОС. Команды агента работают через отдельные каналы и отображаются в помеченном журнале агента, а не во встроенном интерактивном терминале.

Папку можно открыть при запуске:

```powershell
aircode.exe --project "C:\path\to\project"
```

### Нативная интеграция Kimi

AIRcode напрямую использует официальный Kimi Code Chat Completions API:

- Китай: `https://api.kimi.com/coding/v1`
- Другие регионы: `https://api.kimi.ai/coding/v1`

Доступные идентификаторы моделей:

- `k3.1-pro`
- `k3.1-pro-highspeed`
- `k3`
- `k3-256k`
- `kimi-for-coding`
- `kimi-for-coding-highspeed`

K3.1 Pro всегда использует thinking. Доступны `low`, `high` и `max`, по умолчанию — `high`. При смене провайдера, модели или effort активный ответ останавливается, а видимая переписка сохраняется. Доступность моделей и лимит контекста зависят от подписки.

Настройка:

1. Создайте membership API key в Kimi Code Console.
2. Откройте **Настройки** в AIRcode.
3. Выберите **Kimi Code**, регион и `k3.1-pro`.
4. Вставьте ключ и нажмите **Сохранить ключ**.
5. Закройте настройки, напишите сообщение и нажмите **Отправить** или `Ctrl/Cmd + Enter`.

Отдельный профиль **Kimi Platform** поддерживает официальные Moonshot endpoint'ы с ручным вводом model ID. Идентификаторы Coding Plan автоматически не применяются к Platform.

Официальные источники: [обзор Kimi Code](https://www.kimi.com/code/docs/en/) и [настройка моделей](https://www.kimi.com/code/docs/en/kimi-code/models.html).

### Другие провайдеры

- **DeepSeek** с официальным preset.
- **RouterAI** с `https://routerai.ru/api/v1` и идентификаторами `provider/model`.
- **OpenAI-совместимые** сервисы с пользовательскими `base_url` и model ID.

Используется нативный HTTP/SSE и `AIRcode/<version>` User-Agent. Контрактные тесты работают с локальными mock-серверами. Доступ зависит от аккаунта и ключа; реальный платный аккаунт для проверки релиза не использовался.

### Подключение к API

AIRcode спрашивает разрешение до первого HTTP-запроса, в том числе для списка моделей и автодополнения. При использовании HTTP ключ API и содержимое запросов передаются открыто. Для HTTPS с самоподписанным сертификатом сверьте отпечаток SHA-256 с владельцем сервера. Сертификат должен быть действующим и соответствовать адресу сервера. При смене порта или самоподписанного сертификата появится новый запрос. Разрешения и отказы действуют до закрытия окна. Их можно отменить в настройках ИИ кнопкой **Сбросить все разрешения на подключение к API**. Указывайте конечный адрес API, поскольку автоматические перенаправления отключены.

### Небольшие локальные модели

Откройте папку проекта. В настройках ИИ выберите **OpenAI Compatible**, укажите адрес сервера, модель и ключ. Оставьте **Лимит контекста → Авто**. При первом обращении в чате AIRcode запрашивает список моделей через `/models` у того же сервера и ждёт до двух секунд. Запрос списка не содержит переписку и файлы проекта. Если сервер не сообщил размер окна выбранной модели, AIRcode берёт 8 192 токена для `gigachat4` и неизвестных удалённых моделей или 8 000 для других локальных моделей. При переполнении редактор может уменьшить бюджет и запоминает поправку на 15 минут в памяти приложения. Источник лимита виден в карточке задачи. Вручную заданное окно и «Выкл.» отключают запрос списка моделей.

При окне 8K на запрос отводится примерно 4 800 токенов вместе с описаниями инструментов, на ответ — 1 800. По умолчанию доступно до 12 автоматических продолжений одного ответа и 64 действий за запуск. Нажатие на строку лимита переключает варианты. Если выбранные значения не помещаются в окно, после стрелки виден фактический лимит. Оценка входа приблизительная. AIRcode сжимает контекст локально и сохраняет видимый чат. Дополнительные обращения к платному API могут расходовать баланс.

Если весь ответ ушёл на рассуждения, режим **Авто** может выделить следующему ответу до 3 600 токенов в профиле 8K за счёт сокращения входа. Указанный вручную лимит ответа остаётся в силе.

Разверните **Этапы задачи**, чтобы посмотреть план и результаты. Остановка ставит работу на паузу. После перезапуска откройте ту же папку, выберите исходную модель и сервер, нажмите **Возобновить задачу**. Если агент отметил, что ждёт решения, введите ответ и нажмите **Ответить и продолжить**. Новая задача заменяет предыдущую контрольную точку. Сохраняется одно текущее поручение в проекте. Оставшаяся очередь агентов после перезапуска не восстанавливается. При повторах, отсутствии прогресса или исчерпании лимита агент остановится.

При выключенном автономном режиме команды, перемещение и удаление требуют подтверждения даже с полным доступом при включённом лимите контекста. После возобновления подтверждайте также запись файлов. Вывод команд хранится в каталоге истории приложения, до 16 МиБ отдельно для stdout и stderr каждой команды. Агент может запрашивать фрагменты журналов текущей задачи. Очистка истории проекта удаляет чат, черновик, контрольную точку и журналы.

### Автономная работа

Откройте доверенный проект и под полем ввода чата нажмите **Автономно → Включить**. На время работы с этим проектом режим заменяет обычные разрешения для всех заданий, включая очередь агентов. При смене проекта или перезапуске редактора он выключается. Кнопка **Остановить** ставит задачу на паузу. Нажатие **Автономно ✓** отключает режим.

Агент сам читает и меняет файлы проекта, создаёт папки и запускает [типовые проверки](crates/aircode-agent/src/project_checks.rs), например `cargo test` или `python -m pytest`. **Сборка, плагины и тесты могут выполнять код с правами вашей учётной записи.** Включайте режим только для проектов и провайдеров, которым доверяете. Остальные команды, перемещение, удаление и правки открытых файлов с несохранёнными изменениями требуют подтверждения.

AIRcode пишет в чат короткие отчёты и показывает длительность долгих операций. Если модель остановилась на промежуточном сообщении, редактор просит продолжить работу и проверить изменения. Локальные отчёты не расходуют токены. Сами запросы к модели могут быть платными. По умолчанию за один запуск доступно до 512 действий. Вручную заданный лимит имеет приоритет. При повторах, отсутствии прогресса, вопросе к пользователю или устойчивой ошибке задача может перейти на паузу. Полнота результата зависит от модели и доступных проверок.

### Очереди агентов и экспорт чата

В настройках ИИ сохраните конфигурацию провайдера под уникальным псевдонимом, например `@deepseek` или `@kimi`, и подключите профили к текущему проекту. Хранится не более восьми профилей без API-ключей; ключи остаются в хранилище учётных данных ОС. Над полем ввода показываются псевдонимы подключённых агентов.

Явные задания записываются по одному на строку:

```text
@deepseek implement X
@kimi review/test X
```

Либо включите **Общая задача**, упомяните двух или более агентов и введите общую цель. Первый агент становится лидером. Без инструментов он должен вернуть ограниченный JSON-план ровно с одной непустой задачей для каждого выбранного псевдонима. Неверный план, неизвестный псевдоним, отсутствующая модель или ключ останавливают запуск с понятной ошибкой.

Задачи используют сохранённые снимки конфигурации и выполняются по одной в корне проекта. Последующим агентам передаются только успешные предыдущие результаты с указанием источника. Действуют обычные разрешения, подтверждения и отмена. **Стоп** отменяет активную задачу и всю очередь; ожидающие задачи можно пропустить. После перезапуска очередь не возобновляется.

**Экспорт чата…** открывает системный диалог сохранения в корне проекта с именем `aircode-chat.md`. Markdown содержит видимую переписку, имена агентов, Unicode и исходные блоки кода, а также неполные, ошибочные и отменённые состояния. Скрытые рассуждения и сырые аргументы инструментов исключены. Экспорт не заменяет отдельную возобновляемую внутреннюю историю.

### Безопасность

- API-ключи сохраняются в Windows Credential Manager или эквивалентном backend ОС.
- В настройках находятся только провайдер, интерфейс, панели, разрешения и контекст.
- В локальном чате и журналах команд могут остаться секреты, вставленные в сообщение или выведенные программой. Фильтр контрольных точек распознаёт распространённые форматы ключей и паролей, но не гарантирует удаление всех секретов.
- Данные отправляются провайдеру при отправке сообщения, при сжатии большой истории проекта или при вводе кода с включёнными подсказками ИИ.
- Контекст документа можно отключить в настройках.

### Сборка из исходников

Для отдельной тестовой конфигурации задайте `AIRCODE_DATA_DIR` с абсолютным путём перед запуском AIRcode. Настройки и внутренняя история проектов будут храниться там; API-ключи остаются в системном хранилище ОС. Markdown-экспорт — обычный выбранный вами файл: он может содержать код проекта и личную переписку.

Требуется Rust 1.90 или новее и системные зависимости GPUI.

```bash
git clone https://github.com/device-vv/aircode.git
cd aircode
cargo run -p aircode-app
```

Проверка:

```bash
cargo fmt --all -- --check
cargo test --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo build --release --target x86_64-pc-windows-msvc
```

### Горячие клавиши

Используйте `Ctrl` в Windows/Linux и `Cmd` в macOS.

| Действие | Сочетание |
| --- | --- |
| Открыть файл | `Ctrl/Cmd + O` |
| Сохранить файл | `Ctrl/Cmd + S` |
| Сохранить как | `Ctrl/Cmd + Shift + S` |
| Палитра команд | `Ctrl/Cmd + P` |
| Отправить сообщение | `Ctrl/Cmd + Enter` |
| Новый чат | `Ctrl/Cmd + Shift + N` |
| Панель ИИ | `Ctrl/Cmd + Shift + I` |
| Режим фокуса | `Ctrl/Cmd + Shift + F` |
| Тема | `Ctrl/Cmd + Shift + T` |
| Настройки провайдера | `Ctrl/Cmd + ,` |
| Закрыть панель | `Esc` |

### Структура проекта

```text
crates/aircode-agent     Разрешения, файловые инструменты, команды
crates/aircode-ai        Провайдеры, ключи, настройки, HTTP и SSE
crates/aircode-app       Точка входа и ресурсы Windows
crates/aircode-cli       Консольный агент и интеграционные тесты
crates/aircode-core      Состояние рабочего пространства
crates/aircode-editor    Unicode-документ, файлы, undo/redo
crates/aircode-i18n      Английский/русский и определение локали
crates/aircode-project   Дерево проекта и отслеживание изменений
crates/aircode-syntax    Инкрементальный Tree-sitter и подсветка
crates/aircode-ui        GPUI-редактор, панели, чат и настройки
.github/workflows        CI и нативные portable-релизы
```

### Лицензия

Apache-2.0. См. [LICENSE](LICENSE).

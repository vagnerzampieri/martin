# Global Dictation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Hold a global shortcut anywhere, speak, release, and the transcribed text is pasted into the focused app — on any desktop, with graceful fallbacks.

**Architecture:** A new flat module `global_dictation/` holds a pure push-to-talk state machine, a service loop that consumes hotkey events, and pluggable backends behind small traits: hotkey (XDG portal on Linux Wayland, `tauri-plugin-global-shortcut` elsewhere) and paste key (RemoteDesktop portal on Linux Wayland, `enigo` elsewhere). Text goes through the clipboard (`arboard`, CLIPBOARD + PRIMARY on Linux), which is restored afterwards. `lib.rs` only wires commands, settings and the shared `Transcriber`.

**Tech Stack:** Rust, Tauri 2, cpal, whisper-rs 0.14, rusqlite, ashpd 0.14 (Linux), arboard 3, enigo 0.6, tauri-plugin-global-shortcut 2, tauri-plugin-notification 2, Svelte 5 runes.

**Spec:** `docs/superpowers/specs/2026-12-08-global-dictation-design.md` · **Issue:** #12 · **Branch:** `feat/12-global-dictation`

## Global Constraints

- App id for the portal and the `.desktop` file: `com.nuuvem.martin` (same as `identifier` in `tauri.conf.json`).
- Default shortcut: portal trigger `<Control><Alt>space`; plugin shortcut `Ctrl+Alt+Space`. Portal shortcut id: `push-to-talk`.
- Paste key: Shift+Insert on Linux (X11 and Wayland), Ctrl+V on Windows, Cmd+V on macOS.
- Minimum press duration to transcribe: 300 ms. Silence gate: `vad::is_silent(vad::rms(samples))` on the whole capture.
- Clipboard restore delay: `RESTORE_DELAY_MS = 500`.
- Settings keys: `global_dictation.enabled`, `global_dictation.language`, `global_dictation.remote_desktop_token`.
- Event name to the UI: `global-dictation://state`, payload `{ state: "idle"|"recording"|"transcribing"|"error", message: Option<String> }`.
- Never use evdev or `/dev/uinput`. Never keep the mic open while idle.
- Linux-only code behind `#[cfg(target_os = "linux")]`; `ashpd` is a Linux-only dependency (`[target.'cfg(target_os = "linux")'.dependencies]`).
- Run all `cargo` commands from `src-tauri/`. `cargo fmt`, `cargo clippy` (no warnings) and `cargo test` before each commit. Commit messages in English, Conventional Commits, **no Co-Authored-By trailer**.

## Review Focus

1. **Key auto-repeat** fires `Pressed` every ~30 ms while held → exactly one capture starts and exactly one paste happens (Task 2, Task 7 tests).
2. **Press or release while transcribing** → ignored, no second capture and no double paste (Task 2, Task 7 tests).
3. **Short tap or silence** → nothing is pasted (Whisper hallucinates text like "Obrigado." on silence) (Task 2 tests).
4. **User copies something during the restore delay** → their new clipboard content is not overwritten by the restore (Task 3 test).
5. **Paste key fails** (portal denied, no X server) → text stays in the clipboard and the outcome says so, so the UI can notify (Task 3 test).

---

## File Structure

| File | Action | Responsibility |
|---|---|---|
| `src-tauri/src/db/store.rs` | Modify | `settings` table + `get_setting` / `set_setting` |
| `src-tauri/src/global_dictation/mod.rs` | Create | Module declarations, `GlobalDictationState`, event payload |
| `src-tauri/src/global_dictation/push_to_talk.rs` | Create | Pure state machine + transcribe gate |
| `src-tauri/src/global_dictation/clipboard.rs` | Create | `Clipboard` trait, `deliver()`, `ArboardClipboard` |
| `src-tauri/src/global_dictation/paste_key.rs` | Create | `PasteKey` trait, `EnigoPasteKey`, `PortalPasteKey` (Linux), backend choice |
| `src-tauri/src/global_dictation/hotkey.rs` | Create | `HotkeyEvent`, portal and plugin backends, backend choice |
| `src-tauri/src/global_dictation/desktop_entry.rs` | Create | Linux `.desktop` file for the portal app id |
| `src-tauri/src/global_dictation/mic.rs` | Create | Start/stop cpal capture, returns samples |
| `src-tauri/src/global_dictation/service.rs` | Create | Event loop wiring state machine, mic, transcribe, deliver |
| `src-tauri/src/lib.rs` | Modify | Plugins, commands, startup restore, shared transcriber access |
| `src-tauri/Cargo.toml` | Modify | New dependencies |
| `src/lib/GlobalDictationToggle.svelte` | Create | Toggle + status |
| `src/lib/Dictation.svelte` | Modify | Mount the toggle |
| `src/lib/i18n.js` | Modify | pt/en strings |
| `README.md` | Modify | Document the feature and its permissions |

---

### Task 1: Settings table

**Files:**
- Modify: `src-tauri/src/db/store.rs` (table creation next to `glossary_terms`; methods after the glossary methods; tests in the existing `mod tests`)

**Interfaces:**
- Produces: `Store::get_setting(&self, key: &str) -> Result<Option<String>, String>`, `Store::set_setting(&self, key: &str, value: &str) -> Result<(), String>` (upsert).

- [ ] **Step 1: Write the failing tests** in `store.rs` tests, using the existing `Store::new(temp_file.path())` pattern:
  - `get_setting_returns_none_when_missing` — `assert_eq!(store.get_setting("x").unwrap(), None)`
  - `set_setting_then_get_returns_value` — set `"global_dictation.enabled"` to `"true"`, get returns `Some("true".into())`
  - `set_setting_overwrites_existing_value` — set `"k"` to `"a"` then `"b"`, get returns `Some("b".into())`
  - `settings_survive_reopen` — set on one `Store::new(&path)`, drop, reopen same path, value still there
- [ ] **Step 2:** `cargo test settings` → FAIL (methods missing).
- [ ] **Step 3:** Add `CREATE TABLE IF NOT EXISTS settings (key TEXT PRIMARY KEY, value TEXT NOT NULL)` and the two methods (`INSERT ... ON CONFLICT(key) DO UPDATE SET value = excluded.value`).
- [ ] **Step 4:** `cargo test settings` → PASS; full `cargo test` green.
- [ ] **Step 5:** Commit `feat(db): add key-value settings table`.

---

### Task 2: Push-to-talk state machine

**Files:**
- Create: `src-tauri/src/global_dictation/mod.rs`, `src-tauri/src/global_dictation/push_to_talk.rs`
- Modify: `src-tauri/src/lib.rs` (add `mod global_dictation;`)

**Interfaces:**
- Produces (in `push_to_talk.rs`):
  - `pub enum Phase { Idle, Recording, Transcribing }`
  - `pub enum Action { StartCapture, StopAndTranscribe, Ignore }`
  - `pub struct PushToTalk` with `new() -> Self`, `phase(&self) -> Phase`, `on_press(&mut self) -> Action`, `on_release(&mut self) -> Action`, `on_transcription_done(&mut self)` (→ `Idle`)
  - `pub const MIN_PRESS_MS: u64 = 300;`
  - `pub fn should_transcribe(held_ms: u64, samples: &[f32]) -> bool` — false if `held_ms < MIN_PRESS_MS` or the whole buffer is silent per `crate::vad`.
- Produces (in `mod.rs`): `pub mod push_to_talk;` and
  `#[derive(Clone, Serialize)] pub struct StatePayload { pub state: &'static str, pub message: Option<String> }`, `pub const STATE_EVENT: &str = "global-dictation://state";`

- [ ] **Step 1: Write the failing tests** in `push_to_talk.rs`:
  - `press_from_idle_starts_capture` — `on_press() == StartCapture`, phase `Recording`
  - `repeated_press_while_recording_is_ignored` — press, then 50 more presses all return `Ignore`, phase still `Recording`
  - `release_while_recording_stops_and_transcribes` — press, release → `StopAndTranscribe`, phase `Transcribing`
  - `release_without_press_is_ignored`
  - `press_and_release_while_transcribing_are_ignored` — in `Transcribing`, both return `Ignore`
  - `transcription_done_returns_to_idle_and_allows_new_press`
  - `short_press_is_not_transcribed` — `should_transcribe(299, &loud) == false`
  - `silent_capture_is_not_transcribed` — `should_transcribe(2000, &vec![0.0; 32000]) == false`
  - `long_loud_capture_is_transcribed` — `should_transcribe(1000, &vec![0.5; 16000]) == true`
- [ ] **Step 2:** `cargo test push_to_talk` → FAIL.
- [ ] **Step 3:** Implement. `Action` and `Phase` derive `Debug, PartialEq, Eq, Clone, Copy`.
- [ ] **Step 4:** `cargo test push_to_talk` → PASS.
- [ ] **Step 5:** Commit `feat(global-dictation): add push-to-talk state machine`.

---

### Task 3: Clipboard delivery

**Files:**
- Create: `src-tauri/src/global_dictation/clipboard.rs`
- Modify: `src-tauri/Cargo.toml` (`arboard = "3"`), `global_dictation/mod.rs`

**Interfaces:**
- Produces:
  - `pub trait Clipboard { fn read_text(&mut self) -> Option<String>; fn write_text(&mut self, text: &str) -> Result<(), String>; }` — on Linux the arboard impl writes both CLIPBOARD and PRIMARY in `write_text`, and `read_text` reads CLIPBOARD.
  - `pub trait PasteKey { fn send(&self) -> Result<(), String>; }` (defined here so `deliver` and tests depend only on this file; Task 4 implements it)
  - `pub enum Delivery { Pasted, CopiedOnly { reason: String } }` (`Debug, PartialEq`)
  - `pub const RESTORE_DELAY_MS: u64 = 500;`
  - `pub fn deliver(text: &str, clipboard: &mut dyn Clipboard, key: Option<&dyn PasteKey>, wait: &dyn Fn(u64)) -> Result<Delivery, String>` — snapshot previous text; write text (error → `Err`); if `key` is `None` → `CopiedOnly { reason: "no paste key backend" }` and do **not** restore; send key, on error → `CopiedOnly { reason }` and do not restore; on success `wait(RESTORE_DELAY_MS)` then restore the snapshot **only if** `read_text()` still equals `text` (a `None` snapshot means leave as is).
  - `pub struct ArboardClipboard` with `new() -> Result<Self, String>`, implementing `Clipboard`. Keep the `arboard::Clipboard` alive inside it (X11 selections are served by the owner).

- [ ] **Step 1: Write the failing tests** with `FakeClipboard { content: Option<String>, writes: Vec<String>, fail_write: bool }` and `FakeKey { fail: Option<String> }` defined in `#[cfg(test)] pub mod fakes` inside `clipboard.rs` (Task 7 reuses them), `wait` as a closure:
  - `pasted_text_restores_previous_clipboard` — previous `"old"`, deliver `"novo ação"` → `Pasted`, final content `"old"`, writes `["novo ação", "old"]`
  - `restore_skipped_when_user_copied_during_delay` — `wait` closure sets clipboard content to `"user copy"` → final content `"user copy"`
  - `failed_key_leaves_text_in_clipboard` — key fails with `"portal denied"` → `CopiedOnly { reason: "portal denied" }`, final content is the dictated text
  - `missing_key_backend_leaves_text_in_clipboard` — `key: None` → `CopiedOnly`, content is the dictated text
  - `empty_previous_clipboard_is_not_restored` — previous `None` → final content is the dictated text, one write only
  - `clipboard_write_error_is_returned` — fake write fails → `Err`
- [ ] **Step 2:** `cargo test clipboard` → FAIL.
- [ ] **Step 3:** Implement `deliver` and `ArboardClipboard` (Linux: `arboard::SetExtLinux::clipboard(LinuxClipboardKind::Primary)` for the second write).
- [ ] **Step 4:** `cargo test clipboard` → PASS.
- [ ] **Step 5:** Commit `feat(global-dictation): deliver text through the clipboard and restore it`.

---

### Task 4: Paste key backends

**Files:**
- Create: `src-tauri/src/global_dictation/paste_key.rs`
- Modify: `src-tauri/Cargo.toml` (`enigo = "0.6"`; Linux-only `ashpd = { version = "0.14", default-features = false, features = ["tokio", "global_shortcuts", "remote_desktop", "screencast"] }`), `global_dictation/mod.rs`

**Interfaces:**
- Consumes: `clipboard::PasteKey`.
- Produces:
  - `pub enum PasteBackend { Portal, Enigo }` (`Debug, PartialEq`)
  - `pub fn choose_paste_backend(os: &str, wayland_display: Option<&str>) -> PasteBackend` — `Portal` only when `os == "linux"` and `wayland_display` is `Some` and non-empty; else `Enigo`.
  - `pub enum PasteChord { ShiftInsert, CtrlV, CmdV }` and `pub fn paste_chord_for(os: &str) -> PasteChord` — linux → `ShiftInsert`, macos → `CmdV`, else `CtrlV`.
  - `pub struct EnigoPasteKey` with `new() -> Result<Self, String>`; `send` presses the chord from `paste_chord_for(std::env::consts::OS)`.
  - Linux only: `pub struct PortalPasteKey` with `pub async fn connect(restore_token: Option<String>) -> Result<(Self, Option<String>), String>` (returns the new restore token to persist) and `send` that issues Shift (keysym `0xffe1`) + Insert (`0xff63`) press/release via `notify_keyboard_keysym`. `send` is sync: hold a `tauri::async_runtime` handle and `block_on` the four calls. Session: `DeviceType::KEYBOARD`, `PersistMode::ExplicitlyRevoked`.

- [ ] **Step 1: Write the failing tests:**
  - `wayland_linux_uses_portal` — `choose_paste_backend("linux", Some("wayland-0")) == Portal`
  - `x11_linux_uses_enigo` — `("linux", None)` and `("linux", Some(""))` → `Enigo`
  - `non_linux_uses_enigo` — `("windows", Some("x"))`, `("macos", None)` → `Enigo`
  - `paste_chords_per_os` — linux `ShiftInsert`, windows `CtrlV`, macos `CmdV`
- [ ] **Step 2:** `cargo test paste_key` → FAIL.
- [ ] **Step 3:** Implement. `PortalPasteKey` is verified manually in Task 9 (portals cannot run in unit tests).
- [ ] **Step 4:** `cargo test paste_key` → PASS; `cargo clippy` clean.
- [ ] **Step 5:** Commit `feat(global-dictation): add paste key backends (portal, enigo)`.

---

### Task 5: Hotkey backends and Linux desktop entry

**Files:**
- Create: `src-tauri/src/global_dictation/hotkey.rs`, `src-tauri/src/global_dictation/desktop_entry.rs`
- Modify: `src-tauri/Cargo.toml` (`tauri-plugin-global-shortcut = "2"`), `global_dictation/mod.rs`

**Interfaces:**
- Produces (`hotkey.rs`):
  - `pub enum HotkeyEvent { Pressed, Released }` (`Debug, PartialEq, Clone, Copy`)
  - `pub enum HotkeyBackend { Portal, Plugin }` and `pub fn choose_hotkey_backend(os: &str, wayland_display: Option<&str>) -> HotkeyBackend` (same rule as paste backend)
  - `pub const PORTAL_SHORTCUT_ID: &str = "push-to-talk"; pub const PORTAL_TRIGGER: &str = "<Control><Alt>space"; pub const PLUGIN_SHORTCUT: &str = "Ctrl+Alt+Space";`
  - Linux: `pub async fn start_portal(tx: std::sync::mpsc::Sender<HotkeyEvent>) -> Result<PortalHotkey, String>` — calls `desktop_entry::ensure` first, then `ashpd::register_host_app("com.nuuvem.martin")`, creates the session, binds, spawns a task forwarding `Activated`→`Pressed`, `Deactivated`→`Released` (filtered by `PORTAL_SHORTCUT_ID`). `PortalHotkey` owns the session; dropping it closes the session.
  - `pub fn start_plugin(app: &tauri::AppHandle, tx: Sender<HotkeyEvent>) -> Result<(), String>` and `pub fn stop_plugin(app: &tauri::AppHandle) -> Result<(), String>` — `ShortcutState::Pressed`→`Pressed`, `Released`→`Released`.
- Produces (`desktop_entry.rs`, Linux):
  - `pub fn contents(exe: &Path) -> String` — `[Desktop Entry]`, `Type=Application`, `Name=Martin`, `Exec=<exe>`, `NoDisplay=true`
  - `pub fn ensure(applications_dir: &Path, exe: &Path) -> Result<bool, String>` — writes `com.nuuvem.martin.desktop` when missing or different; returns whether it wrote. Callers pass `$XDG_DATA_HOME/applications` or `~/.local/share/applications`.

- [ ] **Step 1: Write the failing tests:**
  - `hotkey_backend_selection` — same four cases as Task 4
  - `desktop_entry_contents_has_exec_and_is_hidden` — contains `Exec=/opt/martin/martin` and `NoDisplay=true`
  - `ensure_writes_missing_file` — tempdir → returns `true`, file exists with `contents(exe)`
  - `ensure_is_noop_when_up_to_date` — second call returns `false`
  - `ensure_rewrites_when_exe_changed` — call with exe A then exe B → `true`, file has B
- [ ] **Step 2:** `cargo test global_dictation` → FAIL.
- [ ] **Step 3:** Implement. Register `tauri_plugin_global_shortcut::Builder::new().build()` in `lib.rs` `run()`.
- [ ] **Step 4:** Tests PASS; clippy clean.
- [ ] **Step 5:** Commit `feat(global-dictation): add hotkey backends and Linux desktop entry`.

---

### Task 6: Microphone capture

**Files:**
- Create: `src-tauri/src/global_dictation/mic.rs`
- Modify: `global_dictation/mod.rs`

**Interfaces:**
- Consumes: `crate::dictation::convert_to_mono_16k`.
- Produces:
  - `pub struct MicCapture` with `pub fn start() -> Result<Self, String>` (opens the default input device with cpal, i16 and f32 formats like `DictationSession::start`, appends to an `Arc<Mutex<Vec<f32>>>`, no WAV writer) and `pub fn stop(self) -> Vec<f32>` (drops the stream, returns **mono 16 kHz** samples via `convert_to_mono_16k`).
  - `unsafe impl Send for MicCapture {}` with a `// SAFETY:` comment matching the one on `DictationSession` (the stream is only touched from the service thread).

- [ ] **Step 1:** No unit test (hardware). Implement; keep `start` under 20 lines by extracting the per-format stream builder.
- [ ] **Step 2:** `cargo build` and `cargo clippy` clean.
- [ ] **Step 3:** Commit `feat(global-dictation): add microphone capture`.

---

### Task 7: Service loop

**Files:**
- Create: `src-tauri/src/global_dictation/service.rs`
- Modify: `global_dictation/mod.rs`

**Interfaces:**
- Consumes: `PushToTalk`, `should_transcribe`, `HotkeyEvent`, `deliver`, `Clipboard`, `PasteKey`, `Delivery`, `StatePayload`.
- Produces:
  - `pub trait Recorder { fn start(&mut self) -> Result<(), String>; fn stop(&mut self) -> Vec<f32>; }` (mono 16 kHz) — `MicRecorder` adapts `MicCapture`.
  - `pub struct Deps { pub recorder: Box<dyn Recorder>, pub transcribe: Box<dyn Fn(&[f32]) -> Result<String, String> + Send>, pub clipboard: Box<dyn Clipboard + Send>, pub paste_key: Option<Box<dyn PasteKey + Send>>, pub emit: Box<dyn Fn(StatePayload) + Send>, pub notify: Box<dyn Fn(&str) + Send>, pub now_ms: Box<dyn Fn() -> u64 + Send>, pub wait: Box<dyn Fn(u64) + Send> }`
  - `pub fn run(rx: std::sync::mpsc::Receiver<HotkeyEvent>, deps: Deps)` — loops until the channel closes. On `StartCapture`: `recorder.start()` (error → emit `error`, back to idle), emit `recording`. On `StopAndTranscribe`: stop, compute held time, if `!should_transcribe` → emit `idle`; else emit `transcribing`, transcribe, skip empty text, `deliver`; `CopiedOnly` → `notify` with the localized-agnostic reason string; always `on_transcription_done` and emit `idle`. Events received while transcribing are drained and ignored (transcription runs on this thread, so drain the channel with `try_recv` before returning to idle).

- [ ] **Step 1: Write the failing tests** with fakes (`FakeRecorder` returning a fixed loud buffer, counting `start` calls; `transcribe` returning `"olá mundo"` and counting calls; `FakeClipboard`, `FakeKey` from `clipboard::fakes`; `now_ms` driven by an `AtomicU64` the test advances):
  - `press_hold_release_pastes_once` — send `Pressed`, 40× `Pressed`, advance 1000 ms, `Released`, drop tx → recorder started once, transcribe called once, clipboard writes start with `"olá mundo"`, emitted states `["recording", "transcribing", "idle"]`
  - `short_tap_does_not_transcribe` — advance 100 ms → transcribe never called, states end in `"idle"`
  - `events_during_transcription_are_ignored` — `transcribe` closure itself sends `Pressed`/`Released` into a cloned tx → recorder started exactly once overall
  - `empty_transcription_is_not_delivered` — transcribe returns `"  "` → no clipboard write
  - `copied_only_triggers_notification` — key fails → `notify` called once
  - `recorder_start_error_emits_error_and_recovers` — first `start` fails, second succeeds → second press/release pastes
- [ ] **Step 2:** `cargo test service` → FAIL.
- [ ] **Step 3:** Implement `run` (each branch in its own small function).
- [ ] **Step 4:** `cargo test service` → PASS.
- [ ] **Step 5:** Commit `feat(global-dictation): add push-to-talk service loop`.

---

### Task 8: Commands, startup restore, notifications

**Files:**
- Modify: `src-tauri/src/lib.rs`, `src-tauri/Cargo.toml` (`tauri-plugin-notification = "2"`), `src-tauri/capabilities/default.json` only if the frontend needs a permission (it should not).

**Interfaces:**
- Consumes: everything above, `Store::get_setting/set_setting`, `AppState.transcriber`, `glossary_prompt`, `postprocess::normalize`, `model::model_path`.
- Produces:
  - `fn transcribe_for_global(app: &AppHandle, samples: &[f32], language: &str) -> Result<String, String>` — waits (poll every 200 ms, give up after 10 min with an error) until `AppState.transcriber` can be taken, loads it if `None`, transcribes with the glossary prompt, puts it back, returns `normalize(text)`.
  - `AppState` gains `global_dictation: Mutex<Option<GlobalDictationHandle>>` where the handle owns the hotkey backend (portal session or plugin registration) and the sender; dropping it stops the service.
  - Commands: `get_global_dictation_status() -> GlobalDictationStatus { enabled: bool, backend: Option<String>, shortcut: String, error: Option<String> }` and `set_global_dictation(enabled: bool, language: String) -> Result<GlobalDictationStatus, String>` — persists both settings; enabling preloads the transcriber in `spawn_blocking`, picks backends, connects the portal paste key with the stored token (saving the new one), starts the hotkey backend and spawns `service::run` on a std thread. A failing backend returns a status with `error` set and `enabled: false`.
  - On startup (`setup`), if `global_dictation.enabled == "true"`, call the same enable path with the stored language.
  - `notify` closure uses `tauri_plugin_notification` with title `Martin` and the reason.

- [ ] **Step 1: Write the failing test** for the pure part only: extract `fn global_status_from(enabled: bool, backend: Option<&str>, error: Option<String>) -> GlobalDictationStatus` and test `status_reports_shortcut_per_backend` — portal → `"Ctrl+Alt+Space"`, plugin → `"Ctrl+Alt+Space"`, disabled → backend `None`.
- [ ] **Step 2:** FAIL, then implement commands and wiring; keep each command a thin delegate (CLAUDE.md: Tauri commands do one thing).
- [ ] **Step 3:** `cargo test`, `cargo clippy`, `cargo fmt --check` all clean; `cargo tauri dev` starts.
- [ ] **Step 4:** Commit `feat(global-dictation): expose commands and restore on startup`.

---

### Task 9: UI toggle, docs and manual verification

**Files:**
- Create: `src/lib/GlobalDictationToggle.svelte`
- Modify: `src/lib/Dictation.svelte`, `src/lib/i18n.js`, `README.md`

**Interfaces:**
- Consumes: `get_global_dictation_status`, `set_global_dictation(enabled, language)`, event `global-dictation://state`.

- [ ] **Step 1:** Component: checkbox "Ditado global (Ctrl+Alt+Espaço)" / "Global dictation (Ctrl+Alt+Space)", a status line (idle / gravando / transcrevendo / erro + message), and the error reason when `error` is set. Svelte 5 runes, scoped CSS, `try/catch` around `invoke`. Pass the same `locale` value `Dictation.svelte` passes to `start_dictation`.
- [ ] **Step 2:** i18n keys under `globalDictation.*` in both `pt` and `en`.
- [ ] **Step 3:** README: how to use, first-run permission dialogs on GNOME/KDE ("Allow remote interaction" once), shortcut conflicts, fallback "copied to clipboard".
- [ ] **Step 4:** `npm run check` clean.
- [ ] **Step 5: Manual verification on GNOME Wayland** (record results in the PR):
  - Enable → GNOME asks to bind the shortcut once; RemoteDesktop asks once.
  - Hold Ctrl+Alt+Space in Text Editor, a browser field and GNOME Terminal, say "Teste de ditado global com acentuação" → text pasted with accents.
  - Previous clipboard content restored after paste.
  - Tap quickly → nothing pasted. Hold in silence → nothing pasted.
  - Restart app → enabled state restored, no permission dialog.
  - Disable → shortcut no longer reacts.
  - Start a recording, stop it, and during the finalize hold the shortcut → text pasted after finalize finishes.
- [ ] **Step 6:** Commit `feat(ui): global dictation toggle` and `docs(readme): document global dictation`.

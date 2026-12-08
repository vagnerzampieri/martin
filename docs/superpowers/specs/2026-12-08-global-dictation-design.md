# Global Dictation — Push-to-Talk That Types Into the Focused App

**Issue:** [#12](https://github.com/vagnerzampieri/martin/issues/12)
**Date:** 2026-12-08
**Status:** Approved

## Problem

Dictation writes text only inside Martin's window. To use it in an email, a
document or a chat, the user switches windows and copies. For someone who
dictates because typing hurts, that extra step is the main friction left.
Tools like Granola voice typing, Wispr Flow, Handy and Hex solve it with a
global shortcut: hold a key, speak, release, and the text lands in whatever
app has focus.

## Goals

- Hold a global shortcut anywhere, speak, release: the transcribed text is
  pasted into the focused app.
- Correct on any computer: detect at runtime what the desktop offers and fall
  back gracefully, never silently lose the text.
- Fast on weak machines: one Whisper pass on release, model kept warm.
- Same quality as in-app dictation: glossary prompt + `postprocess::normalize`.
- Fully offline.

## Non-goals (this issue)

- Incremental typing while speaking (text appears only on release).
- A visual overlay while recording.
- `martin --toggle-dictation` CLI for desktops without a shortcut portal
  (follow-up issue).
- Windows/macOS validation: code paths compile behind `cfg`, but are verified
  in the multiplatform epic (#18). Linux is the only tested target here.
- Saving global dictations to history.

## Anti-goals

- Reading raw keyboard devices (evdev) or writing to `/dev/uinput`. It needs
  per-machine setup (`input` group, udev rules) and gives the app keylogger
  access, which contradicts Martin's privacy promise.
- Keeping the microphone open while idle.
- Losing dictated text: if pasting fails, the text stays in the clipboard and
  the user is told.

## Approaches considered

Two independent axes: how the shortcut is captured, and how text reaches the
focused app.

**Shortcut**

- **A — XDG GlobalShortcuts portal on Wayland, `tauri-plugin-global-shortcut`
  elsewhere (chosen).** Both report press and release. No special
  permissions.
- B — evdev (Handy's `handy-keys`): works on every Linux session but needs
  `input` group + udev rules and reads every keystroke. Rejected (anti-goal).
- C — desktop custom shortcut calling `martin --toggle`: universal but
  toggle-only and manual setup. Deferred as a fallback follow-up.

**Text delivery**

- **1 — Clipboard + simulated paste key, then restore the clipboard
  (chosen).** Instant for long text and independent of keyboard layout
  (accents are safe).
- 2 — Synthesize each character: slow for paragraphs, breaks accents on some
  layouts. Rejected.

## Spike results (GNOME 49, Wayland, xdg-desktop-portal 1.20.3)

Verified on the developer machine on 2026-12-08:

- `ashpd::register_host_app("com.nuuvem.martin")` + a `.desktop` file with that
  id makes `GlobalShortcuts.BindShortcuts` succeed for a non-Flatpak app.
  Without a matching `.desktop` file GNOME discards the bind.
- `Activated` fires on press and `Deactivated` on release. While the key is
  held, keyboard auto-repeat fires `Activated` every ~30 ms; only the first
  one may start a session.
- `<Control><Alt>d` collides with Ubuntu's `show-desktop` and never reaches
  the app. `<Control><Alt>space` is free on stock Ubuntu GNOME.
- `RemoteDesktop` portal (keyboard only, `PersistMode::ExplicitlyRevoked`)
  shows one permission dialog; with the returned restore token the next
  session starts in ~2 ms with no dialog.
- Shift+Insert pastes the **primary selection** in some GTK apps, so the text
  must be written to both CLIPBOARD and PRIMARY.
- `arboard` writes CLIPBOARD and PRIMARY from a background process on GNOME
  through Xwayland (GNOME has no `data-control` protocol); GNOME syncs it to
  Wayland clients. With `DISPLAY` unset it fails.

Not verified (no access): KDE, wlroots compositors (Sway, Hyprland), X11
sessions, Windows, macOS. Runtime detection covers them; testers needed.

## Design

### Flow

```
press ──► PushToTalk::on_press ──► open mic stream (cpal), buffer samples
             (repeats ignored)
release ─► PushToTalk::on_release ─► close stream
          ├─ too short (< 300 ms) or silent ──► discard
          └─ mono 16 kHz ─► Whisper (glossary prompt) ─► normalize
                              └─► TextOutput::deliver(text)
                                   ├─ write CLIPBOARD (+ PRIMARY on Linux)
                                   ├─ send paste key
                                   ├─ wait, then restore previous text
                                   └─ on key failure: keep text in clipboard,
                                      notify "copied, paste with Ctrl+V"
```

### Modules (Rust, flat, one responsibility each)

- `global_dictation/push_to_talk.rs` — pure state machine: `Idle`,
  `Recording`, `Transcribing`. `on_press` starts only from `Idle`;
  `on_release` only from `Recording`; repeats are no-ops. Fully unit-tested.
- `global_dictation/capture.rs` — opens a cpal input stream on start, returns
  the samples on stop. Reuses `dictation::convert_to_mono_16k` and
  `vad::rms`/`vad::is_silent`. No WAV on disk.
- `global_dictation/hotkey/` — `HotkeyEvent { Pressed, Released }` delivered on
  a channel.
  - `portal.rs` (Linux): `register_host_app`, create session, bind
    `push-to-talk` with preferred trigger `<Control><Alt>space`, forward
    `Activated`/`Deactivated`.
  - `plugin.rs`: `tauri-plugin-global-shortcut`, `ShortcutState::Pressed` /
    `Released`, `Ctrl+Alt+Space`.
  - Selection: Linux with `WAYLAND_DISPLAY` set uses the portal; otherwise the
    plugin. If the chosen backend fails, the status reports "shortcut
    unavailable on this desktop" (no silent failure).
- `global_dictation/output/` — `trait PasteKey { fn send(&self) -> Result }`
  plus a clipboard helper.
  - `clipboard.rs`: `arboard`; snapshot previous text (CLIPBOARD and, on
    Linux, PRIMARY), write the new text to both, restore after
    `RESTORE_DELAY_MS` (500). Non-text previous content is not restored
    (documented limitation).
  - `portal_key.rs` (Linux Wayland): `RemoteDesktop` keyboard session with a
    persisted restore token; sends Shift+Insert keysyms.
  - `enigo_key.rs` (X11, Windows, macOS): Shift+Insert on Linux X11, Ctrl+V on
    Windows, Cmd+V on macOS.
- `global_dictation/desktop_entry.rs` (Linux) — ensures
  `~/.local/share/applications/com.nuuvem.martin.desktop` exists with
  `Exec=<current exe>` and `NoDisplay=true`, so the portal recognizes the
  app id in dev, AppImage and `.deb` alike.
- `global_dictation/mod.rs` — `GlobalDictation` service wiring the above, run
  on its own thread/task; emits `global-dictation://state` events
  (`idle|recording|transcribing|error`) to the UI.

### Transcriber sharing

The single cached `Transcriber` in `AppState` is reused. Enabling global
dictation preloads it so the first press is fast. If it is taken by a running
finalize job when a press is released, the dictation is not discarded: the
service waits for it (it is returned to the cache when the job ends) with a
UI state of `transcribing`. Loading a second model is rejected: it doubles
memory on weak machines.

### Settings

New key-value `settings` table (`key TEXT PRIMARY KEY, value TEXT NOT NULL`):

- `global_dictation.enabled` — `"true"`/`"false"`, default off.
- `global_dictation.language` — `pt`/`en`, set by the UI from the locale.
- `global_dictation.remote_desktop_token` — portal restore token.

Enabled state is restored on app start.

### Commands

- `get_global_dictation_status() -> { enabled, backend, shortcut, state, error }`
- `set_global_dictation(enabled: bool, language: String)`

### UI

A toggle "Global dictation (Ctrl+Alt+Space)" in the Dictation view with the
current status and, when unavailable, the reason. Strings in `i18n.js`
(pt/en). Fallback notifications use `tauri-plugin-notification`.

### New dependencies

- `ashpd` (Linux only; features `global_shortcuts`, `remote_desktop`,
  `screencast` — the last is required by `remote_desktop` to compile)
- `arboard`
- `enigo` (not used on Wayland)
- `tauri-plugin-global-shortcut`
- `tauri-plugin-notification`

## Testing

- Unit: `PushToTalk` transitions (press, repeated press, release, release
  without press, press while transcribing), minimum-duration/silence gate,
  settings table round-trip, desktop entry content, paste key choice per
  platform.
- Manual (Linux GNOME Wayland): hold/release in a text editor, a browser and
  a terminal; accents; previous clipboard restored; first-run permission
  dialog appears once; restart app and confirm no dialog; disable/enable;
  press during a recording finalize.
- Manual by testers: KDE Wayland, X11 session.

## Left to the builder

- Exact event payload shape and UI copy.
- Whether `capture.rs` shares code with `DictationSession::start` through a
  small extraction, or duplicates the cpal setup (prefer extraction only if it
  stays simple).

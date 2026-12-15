# Configurable push-to-talk shortcut

Issue: #28

## Problem

Global dictation always uses Ctrl+Alt+Space. On Wayland the desktop owns the binding, and GNOME Settings does not list Martin because its desktop entry is hidden, so there is nowhere to change it. The label in the app is fixed text.

## Approaches

- **A, chosen by the user: a "Change shortcut" button.** On Wayland it opens the desktop's own dialog; elsewhere the app captures the new combination.
- B: Wayland only. Smaller, but leaves X11, Windows and macOS with the fixed shortcut.
- C: list Martin in GNOME Settings. Little code, but hidden in another program and a second menu icon next to the one from the `.deb`.

## What GNOME 49 does (checked in an isolated session)

- A shortcut ID it already knows is bound again without asking, with the combination the user chose. The app's preferred trigger is ignored.
- A new ID opens a dialog where the user can edit the combination. Accepting replaces the app's earlier entry. Cancelling answers with an error and leaves the earlier entry as it was.
- The user can clear the combination and accept. The bind succeeds and the shortcut is missing from the answer.
- `trigger_description` is a translated sentence around the raw accelerator: `Press <Shift><Control>F9`.

## Behavior

- Portal: changing binds the next ID (`push-to-talk`, `push-to-talk-2`, ...), suggesting the current combination. The ID is saved only after the desktop accepts it.
- Plugin: the combination needs Ctrl, Alt or Super, or must be a function key. A plain letter would be taken from every app. Ctrl+V is refused because the service presses it to paste. Keys are named by what they type, so other layouts bind the key that was pressed; a key with no name in the backend, such as Ç, is ignored.
- A change that fails or is cancelled binds the earlier shortcut again and says it did not change. If that also fails, the feature turns off with the reason.
- Only the hotkey is replaced. The service thread and the paste permission stay, so nothing else asks again.
- While the desktop's window is open, the toggle and the button are disabled, even after leaving the tab and coming back.
- With no combination set, the feature stays on and says so; the button fixes it.
- If the desktop changes the binding while the app runs (`ShortcutsChanged`), the label follows.

## Settings

Existing `settings` table, no schema change:

- `global_dictation.shortcut`: last combination in use, as `Ctrl+Shift+F9`. The plugin binds it; the portal only suggests it.
- `global_dictation.portal_shortcut_id`: the ID the desktop knows.

## Not covered

- Portal version 2 has `ConfigureShortcuts`. GNOME 49 ships version 1, so it cannot be tested here.
- KDE is not tested.

//! The push-to-talk combination: how each backend writes it, and what is
//! kept in the settings about it. It is written as `Ctrl+Shift+F9`.

use tauri_plugin_global_shortcut::{Code, Modifiers, Shortcut};

use super::error::DictationError;

pub const DEFAULT_SHORTCUT: &str = "Ctrl+Alt+Space";
pub const FIRST_PORTAL_ID: &str = "push-to-talk";

const MODIFIERS: [(&str, &str); 6] = [
    ("<Control>", "Ctrl"),
    ("<Primary>", "Ctrl"),
    ("<Alt>", "Alt"),
    ("<Shift>", "Shift"),
    ("<Super>", "Super"),
    ("<Meta>", "Super"),
];

/// What to bind. A desktop that knows `portal_id` uses the combination the
/// user gave it and ignores `shortcut`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub portal_id: String,
    pub shortcut: String,
}

impl Binding {
    pub fn from_settings(portal_id: Option<String>, shortcut: Option<String>) -> Self {
        Self {
            portal_id: portal_id.unwrap_or_else(|| FIRST_PORTAL_ID.to_string()),
            shortcut: shortcut.unwrap_or_else(|| DEFAULT_SHORTCUT.to_string()),
        }
    }

    /// GNOME asks the user for a combination only for an ID it has not seen.
    pub fn with_new_portal_id(&self) -> Self {
        let number = self
            .portal_id
            .strip_prefix(FIRST_PORTAL_ID)
            .and_then(|rest| rest.strip_prefix('-'))
            .and_then(|number| number.parse::<u32>().ok())
            .unwrap_or(1);
        Self {
            portal_id: format!("{FIRST_PORTAL_ID}-{}", number.saturating_add(1)),
            shortcut: self.shortcut.clone(),
        }
    }

    pub fn with_shortcut(&self, shortcut: &str) -> Result<Self, DictationError> {
        if !is_usable(shortcut) {
            return Err(DictationError::UnusableShortcut);
        }
        Ok(Self {
            portal_id: self.portal_id.clone(),
            shortcut: shortcut.to_string(),
        })
    }

    /// The desktop may have left a combination here that the plugin cannot
    /// bind, when the user moves from a Wayland to an X11 session.
    pub fn plugin_shortcut(&self) -> &str {
        if is_usable(&self.shortcut) {
            &self.shortcut
        } else {
            DEFAULT_SHORTCUT
        }
    }

    pub fn portal_trigger(&self) -> String {
        to_accelerator(&self.shortcut)
            .or_else(|| to_accelerator(DEFAULT_SHORTCUT))
            .unwrap_or_default()
    }
}

/// A key that types something would stop working in every other app.
fn is_usable(shortcut: &str) -> bool {
    let Ok(parsed) = shortcut.parse::<Shortcut>() else {
        return false;
    };
    if is_paste(&parsed) {
        return false;
    }
    let held = Modifiers::CONTROL | Modifiers::ALT | Modifiers::SUPER;
    parsed.mods.intersects(held) || is_function_key(parsed.key)
}

/// The service presses these to paste, which would start another dictation.
fn is_paste(shortcut: &Shortcut) -> bool {
    shortcut.key == Code::KeyV
        && (shortcut.mods == Modifiers::CONTROL || shortcut.mods == Modifiers::SUPER)
}

fn is_function_key(key: Code) -> bool {
    key.to_string()
        .strip_prefix('F')
        .is_some_and(|number| number.parse::<u8>().is_ok())
}

fn to_accelerator(shortcut: &str) -> Option<String> {
    let mut parts: Vec<&str> = shortcut.split('+').collect();
    let key = gtk_key(parts.pop()?)?;
    let mut accelerator = String::new();
    for part in parts {
        let (gtk, _) = MODIFIERS.iter().find(|(_, name)| *name == part)?;
        accelerator.push_str(gtk);
    }
    accelerator.push_str(&key);
    Some(accelerator)
}

/// Only the keys both sides name alike. GTK calls others differently
/// (`Page_Up`, `minus`), and a suggestion it cannot read is worth nothing.
fn gtk_key(key: &str) -> Option<String> {
    let is_letter_or_digit = key.len() == 1 && key.chars().all(|c| c.is_ascii_alphanumeric());
    if is_letter_or_digit || key == "Space" {
        return Some(key.to_lowercase());
    }
    let is_function_key = key
        .strip_prefix('F')
        .is_some_and(|number| number.parse::<u8>().is_ok());
    is_function_key.then(|| key.to_string())
}

/// Reads the portal's `trigger_description`. GNOME puts the raw accelerator
/// in a translated sentence (`Press <Control><Alt>space`); anything else is
/// already meant for people and stays as it is.
pub fn from_trigger_description(description: &str) -> String {
    let accelerators: Vec<String> = description
        .split_whitespace()
        .filter(|word| word.starts_with('<'))
        .map(from_accelerator)
        .collect();
    if accelerators.is_empty() {
        description.trim().to_string()
    } else {
        accelerators.join(" / ")
    }
}

fn from_accelerator(accelerator: &str) -> String {
    let key = accelerator.rsplit('>').next().unwrap_or_default();
    let mut names: Vec<&str> = Vec::new();
    for (gtk, name) in MODIFIERS {
        if accelerator.contains(gtk) && !names.contains(&name) {
            names.push(name);
        }
    }
    let key = match key {
        "space" => "Space".to_string(),
        key if key.chars().count() == 1 => key.to_uppercase(),
        key => key.to_string(),
    };
    names.push(&key);
    names.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binding(shortcut: &str) -> Binding {
        Binding::from_settings(None, Some(shortcut.to_string()))
    }

    #[test]
    fn without_settings_it_is_the_shortcut_every_install_already_has() {
        let binding = Binding::from_settings(None, None);
        assert_eq!(binding.portal_id, "push-to-talk");
        assert_eq!(binding.plugin_shortcut(), "Ctrl+Alt+Space");
        assert_eq!(binding.portal_trigger(), "<Control><Alt>space");
    }

    #[test]
    fn each_change_gets_an_id_the_desktop_has_not_seen() {
        let second = Binding::from_settings(None, None).with_new_portal_id();
        assert_eq!(second.portal_id, "push-to-talk-2");
        assert_eq!(second.with_new_portal_id().portal_id, "push-to-talk-3");
        assert_eq!(second.shortcut, DEFAULT_SHORTCUT);
    }

    #[test]
    fn reads_the_combination_out_of_the_gnome_sentence() {
        for (description, shortcut) in [
            ("Press <Control><Alt>space", "Ctrl+Alt+Space"),
            ("Pressione <Shift><Control>F9", "Ctrl+Shift+F9"),
            ("<Primary><Super>j を押す", "Ctrl+Super+J"),
            ("Press <Alt>a or <Alt>b", "Alt+A / Alt+B"),
            ("Ctrl+Alt+Space", "Ctrl+Alt+Space"),
            ("Press F9", "Press F9"),
            ("", ""),
        ] {
            assert_eq!(from_trigger_description(description), shortcut);
        }
    }

    #[test]
    fn suggests_the_current_combination_to_the_desktop() {
        assert_eq!(
            binding("Ctrl+Shift+F9").portal_trigger(),
            "<Control><Shift>F9"
        );
        assert_eq!(binding("Super+J").portal_trigger(), "<Super>j");
        for unknown in [
            "Press F9",
            "Alt+A / Alt+B",
            "Fn+A",
            "Ctrl+PageUp",
            "Ctrl+",
            "",
        ] {
            assert_eq!(binding(unknown).portal_trigger(), "<Control><Alt>space");
        }
    }

    #[test]
    fn accepts_only_combinations_that_do_not_take_a_typing_key() {
        let current = Binding::from_settings(None, None);
        for usable in [
            "Ctrl+Shift+F9",
            "Alt+J",
            "Super+Space",
            "F9",
            "Shift+F12",
            "Ctrl+ArrowUp",
        ] {
            let changed = current.with_shortcut(usable);
            assert_eq!(changed.map(|b| b.shortcut), Ok(usable.to_string()));
        }
        for unusable in [
            "J",
            "Shift+J",
            "Space",
            "Ctrl",
            "",
            "Ctrl+Nope",
            "Enter",
            "Ctrl+V",
        ] {
            let changed = current.with_shortcut(unusable);
            assert_eq!(changed, Err(DictationError::UnusableShortcut), "{unusable}");
        }
    }

    #[test]
    fn the_plugin_falls_back_when_the_desktop_left_something_it_cannot_bind() {
        assert_eq!(binding("Ctrl+Shift+F9").plugin_shortcut(), "Ctrl+Shift+F9");
        assert_eq!(binding("Press F9").plugin_shortcut(), DEFAULT_SHORTCUT);
    }
}

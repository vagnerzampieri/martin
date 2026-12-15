pub const RESTORE_DELAY_MS: u64 = 500;
/// How much dictated text a clipboard failure message carries, so the user
/// can still copy it from the notification.
pub const LOST_TEXT_MAX_CHARS: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Selection {
    Clipboard,
    /// Linux only: Shift+Insert pastes it in some GTK apps. Elsewhere it
    /// reads as empty and writes are no-ops.
    Primary,
}

pub trait Clipboard {
    fn read_text(&mut self, selection: Selection) -> Option<String>;
    fn write_text(&mut self, selection: Selection, text: &str) -> Result<(), String>;
}

pub trait PasteKey {
    fn send(&self) -> Result<(), String>;
}

#[derive(Debug, PartialEq)]
pub enum Delivery {
    /// The paste key was sent. The focused app may still be reading the
    /// clipboard, so restore only `RESTORE_DELAY_MS` later.
    Pasted(PendingRestore),
    CopiedOnly {
        reason: String,
    },
}

/// Puts `text` on the clipboard and primary selection and presses paste.
/// The caller restores the previous texts once the paste had time to land.
pub fn deliver(
    text: &str,
    clipboard: &mut dyn Clipboard,
    key: Option<&dyn PasteKey>,
) -> Result<Delivery, String> {
    let previous = Previous {
        clipboard: clipboard.read_text(Selection::Clipboard),
        primary: clipboard.read_text(Selection::Primary),
    };
    write_both(clipboard, text)?;

    let Some(key) = key else {
        return Ok(copied_only("no paste key backend"));
    };
    if let Err(reason) = key.send() {
        return Ok(copied_only(&reason));
    }
    Ok(Delivery::Pasted(PendingRestore {
        previous,
        dictated: text.to_string(),
    }))
}

/// What the selections held before a paste.
#[derive(PartialEq)]
pub struct PendingRestore {
    previous: Previous,
    dictated: String,
}

/// Clipboard and dictated text must not reach a log through `{:?}`.
impl std::fmt::Debug for PendingRestore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PendingRestore")
    }
}

impl PendingRestore {
    /// Gives each selection its previous text back, unless the user changed
    /// it since the paste.
    pub fn restore(self, clipboard: &mut dyn Clipboard) {
        restore(clipboard, self.previous, &self.dictated);
    }
}

#[derive(PartialEq)]
struct Previous {
    clipboard: Option<String>,
    primary: Option<String>,
}

fn write_both(clipboard: &mut dyn Clipboard, text: &str) -> Result<(), String> {
    clipboard
        .write_text(Selection::Clipboard, text)
        .map_err(|e| lost_text_message(&e, text))?;
    // Best-effort: CLIPBOARD already holds the text, so paste can proceed.
    if let Err(e) = clipboard.write_text(Selection::Primary, text) {
        log::warn!("primary selection write failed: {e}");
    }
    Ok(())
}

/// The text is already pasted; a failed restore must not turn that into an error.
fn restore(clipboard: &mut dyn Clipboard, previous: Previous, dictated: &str) {
    let selections = [
        (Selection::Clipboard, previous.clipboard),
        (Selection::Primary, previous.primary),
    ];
    for (selection, previous) in selections {
        if let Err(e) = restore_if_untouched(clipboard, selection, previous, dictated) {
            log::warn!("{selection:?} restore failed: {e}");
        }
    }
}

/// Text that never reached the clipboard would otherwise be gone.
fn lost_text_message(error: &str, text: &str) -> String {
    let mut kept: String = text.chars().take(LOST_TEXT_MAX_CHARS).collect();
    if kept.len() < text.len() {
        kept.push('…');
    }
    format!("Clipboard write failed ({error}). Dictated text: {kept}")
}

fn copied_only(reason: &str) -> Delivery {
    Delivery::CopiedOnly {
        reason: reason.to_string(),
    }
}

fn restore_if_untouched(
    clipboard: &mut dyn Clipboard,
    selection: Selection,
    previous: Option<String>,
    dictated: &str,
) -> Result<(), String> {
    let Some(previous) = previous else {
        return Ok(());
    };
    if clipboard.read_text(selection).as_deref() == Some(dictated) {
        clipboard.write_text(selection, &previous)?;
    }
    Ok(())
}

/// Holds the arboard handle for the whole lifetime: X11 selections are
/// served by their owner, so dropping it would empty the clipboard.
pub struct ArboardClipboard {
    inner: arboard::Clipboard,
}

impl ArboardClipboard {
    pub fn new() -> Result<Self, String> {
        let inner = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        Ok(Self { inner })
    }
}

impl Clipboard for ArboardClipboard {
    fn read_text(&mut self, selection: Selection) -> Option<String> {
        match selection {
            Selection::Clipboard => self.inner.get_text().ok(),
            Selection::Primary => self.read_primary(),
        }
    }

    fn write_text(&mut self, selection: Selection, text: &str) -> Result<(), String> {
        match selection {
            Selection::Clipboard => self.inner.set_text(text).map_err(|e| e.to_string()),
            Selection::Primary => self.write_primary(text),
        }
    }
}

#[cfg(target_os = "linux")]
impl ArboardClipboard {
    fn read_primary(&mut self) -> Option<String> {
        use arboard::{GetExtLinux, LinuxClipboardKind};
        self.inner
            .get()
            .clipboard(LinuxClipboardKind::Primary)
            .text()
            .ok()
    }

    fn write_primary(&mut self, text: &str) -> Result<(), String> {
        use arboard::{LinuxClipboardKind, SetExtLinux};
        self.inner
            .set()
            .clipboard(LinuxClipboardKind::Primary)
            .text(text)
            .map_err(|e| e.to_string())
    }
}

#[cfg(not(target_os = "linux"))]
impl ArboardClipboard {
    fn read_primary(&mut self) -> Option<String> {
        None
    }

    fn write_primary(&mut self, _text: &str) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(test)]
pub mod fakes {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{Clipboard, PasteKey, Selection};

    /// Clones share state, so a `wait` closure can mutate the clipboard
    /// while `deliver` holds it.
    #[derive(Clone, Default)]
    pub struct FakeClipboard {
        pub content: Arc<Mutex<Option<String>>>,
        /// CLIPBOARD writes only.
        pub writes: Arc<Mutex<Vec<String>>>,
        pub fail_write: bool,
        /// CLIPBOARD writes after this many successful ones fail.
        pub fail_write_after: Option<usize>,
        pub primary: Arc<Mutex<Option<String>>>,
        pub fail_primary_write: bool,
    }

    impl FakeClipboard {
        pub fn with_content(text: &str) -> Self {
            let fake = Self::default();
            *fake.content.lock().unwrap() = Some(text.to_string());
            fake
        }

        pub fn content(&self) -> Option<String> {
            self.content.lock().unwrap().clone()
        }

        pub fn writes(&self) -> Vec<String> {
            self.writes.lock().unwrap().clone()
        }

        pub fn primary(&self) -> Option<String> {
            self.primary.lock().unwrap().clone()
        }

        fn write_clipboard(&mut self, text: &str) -> Result<(), String> {
            let done = self.writes.lock().unwrap().len();
            if self.fail_write || self.fail_write_after.is_some_and(|n| done >= n) {
                return Err("write failed".to_string());
            }
            self.writes.lock().unwrap().push(text.to_string());
            *self.content.lock().unwrap() = Some(text.to_string());
            Ok(())
        }

        fn write_primary(&mut self, text: &str) -> Result<(), String> {
            if self.fail_primary_write {
                return Err("primary write failed".to_string());
            }
            *self.primary.lock().unwrap() = Some(text.to_string());
            Ok(())
        }
    }

    impl Clipboard for FakeClipboard {
        fn read_text(&mut self, selection: Selection) -> Option<String> {
            match selection {
                Selection::Clipboard => self.content(),
                Selection::Primary => self.primary(),
            }
        }

        fn write_text(&mut self, selection: Selection, text: &str) -> Result<(), String> {
            match selection {
                Selection::Clipboard => self.write_clipboard(text),
                Selection::Primary => self.write_primary(text),
            }
        }
    }

    #[derive(Default)]
    pub struct FakeKey {
        pub fail: Option<String>,
        /// Counts `send` calls, successful or not.
        pub sent: Arc<AtomicUsize>,
    }

    impl PasteKey for FakeKey {
        fn send(&self) -> Result<(), String> {
            self.sent.fetch_add(1, Ordering::SeqCst);
            match &self.fail {
                Some(reason) => Err(reason.clone()),
                None => Ok(()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::fakes::{FakeClipboard, FakeKey};
    use super::*;

    /// Pastes `text`, lets `meanwhile` happen, then restores.
    fn paste_and_restore(text: &str, clipboard: &mut FakeClipboard, meanwhile: impl Fn()) {
        let pending = match deliver(text, clipboard, Some(&FakeKey::default())) {
            Ok(Delivery::Pasted(pending)) => pending,
            other => panic!("not pasted: {other:?}"),
        };
        meanwhile();
        pending.restore(clipboard);
    }

    #[test]
    fn pasted_text_restores_previous_clipboard() {
        let mut clipboard = FakeClipboard::with_content("old");
        paste_and_restore("novo ação", &mut clipboard, || {});
        assert_eq!(clipboard.content(), Some("old".to_string()));
        assert_eq!(clipboard.writes(), vec!["novo ação", "old"]);
    }

    #[test]
    fn restore_skipped_when_user_copied_during_delay() {
        let mut clipboard = FakeClipboard::with_content("old");
        let shared = clipboard.clone();
        let user_copies = move || *shared.content.lock().unwrap() = Some("user copy".into());
        paste_and_restore("dictated", &mut clipboard, user_copies);
        assert_eq!(clipboard.content(), Some("user copy".to_string()));
    }

    #[test]
    fn the_pasted_text_stays_until_the_restore() {
        let mut clipboard = FakeClipboard::with_content("old");
        let shared = clipboard.clone();
        paste_and_restore("dictated", &mut clipboard, move || {
            assert_eq!(shared.content(), Some("dictated".to_string()));
        });
        assert_eq!(clipboard.content(), Some("old".to_string()));
    }

    /// The previous clipboard can hold anything, a password included.
    #[test]
    fn debug_output_hides_the_clipboard_text() {
        let mut clipboard = FakeClipboard::with_content("secret");
        let delivery = deliver("dictated", &mut clipboard, Some(&FakeKey::default()));
        let shown = format!("{delivery:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(!shown.contains("dictated"), "{shown}");
    }

    #[test]
    fn failed_key_leaves_text_in_clipboard() {
        let mut clipboard = FakeClipboard::with_content("old");
        let key = FakeKey {
            fail: Some("portal denied".into()),
            ..Default::default()
        };
        let result = deliver("dictated", &mut clipboard, Some(&key));
        assert_eq!(
            result,
            Ok(Delivery::CopiedOnly {
                reason: "portal denied".into()
            })
        );
        assert_eq!(clipboard.content(), Some("dictated".to_string()));
    }

    #[test]
    fn missing_key_backend_leaves_text_in_clipboard() {
        let mut clipboard = FakeClipboard::with_content("old");
        let result = deliver("dictated", &mut clipboard, None);
        assert_eq!(
            result,
            Ok(Delivery::CopiedOnly {
                reason: "no paste key backend".into()
            })
        );
        assert_eq!(clipboard.content(), Some("dictated".to_string()));
    }

    #[test]
    fn empty_previous_clipboard_is_not_restored() {
        let mut clipboard = FakeClipboard::default();
        paste_and_restore("dictated", &mut clipboard, || {});
        assert_eq!(clipboard.content(), Some("dictated".to_string()));
        assert_eq!(clipboard.writes(), vec!["dictated"]);
    }

    #[test]
    fn clipboard_write_error_is_returned() {
        let mut clipboard = FakeClipboard {
            fail_write: true,
            ..Default::default()
        };
        let result = deliver("dictated", &mut clipboard, Some(&FakeKey::default()));
        assert!(result.is_err());
    }

    #[test]
    fn clipboard_write_error_carries_the_dictated_text() {
        let mut clipboard = FakeClipboard {
            fail_write: true,
            ..Default::default()
        };
        let result = deliver("olá mundo", &mut clipboard, None);
        let message = result.unwrap_err();
        assert!(message.contains("write failed"), "{message}");
        assert!(message.contains("olá mundo"), "{message}");
    }

    #[test]
    fn clipboard_write_error_truncates_long_text() {
        let mut clipboard = FakeClipboard {
            fail_write: true,
            ..Default::default()
        };
        let long = "é".repeat(LOST_TEXT_MAX_CHARS + 100);
        let message = deliver(&long, &mut clipboard, None).unwrap_err();
        let kept = message.chars().filter(|c| *c == 'é').count();
        assert_eq!(kept, LOST_TEXT_MAX_CHARS);
        assert!(message.ends_with('…'), "{message}");
    }

    fn with_selections(clipboard: &str, primary: &str) -> FakeClipboard {
        let fake = FakeClipboard::with_content(clipboard);
        *fake.primary.lock().unwrap() = Some(primary.to_string());
        fake
    }

    #[test]
    fn each_selection_is_restored_to_its_own_previous_text() {
        let mut clipboard = with_selections("copied", "selected");
        paste_and_restore("dictated", &mut clipboard, || {});
        assert_eq!(clipboard.content(), Some("copied".to_string()));
        assert_eq!(clipboard.primary(), Some("selected".to_string()));
    }

    #[test]
    fn dictated_text_is_written_to_the_primary_selection_too() {
        let mut clipboard = with_selections("copied", "selected");
        deliver("dictated", &mut clipboard, None).unwrap();
        assert_eq!(clipboard.content(), Some("dictated".to_string()));
        assert_eq!(clipboard.primary(), Some("dictated".to_string()));
    }

    #[test]
    fn primary_is_not_restored_when_the_user_selected_text_meanwhile() {
        let mut clipboard = with_selections("copied", "selected");
        let shared = clipboard.clone();
        let user_selects = move || *shared.primary.lock().unwrap() = Some("new selection".into());
        paste_and_restore("dictated", &mut clipboard, user_selects);
        assert_eq!(clipboard.primary(), Some("new selection".to_string()));
        assert_eq!(clipboard.content(), Some("copied".to_string()));
    }

    #[test]
    fn a_primary_write_failure_does_not_stop_the_paste() {
        let mut clipboard = FakeClipboard {
            fail_primary_write: true,
            ..with_selections("copied", "selected")
        };
        let key = FakeKey::default();
        let result = deliver("dictated", &mut clipboard, Some(&key));
        assert!(matches!(result, Ok(Delivery::Pasted(_))));
        assert_eq!(key.sent.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(clipboard.primary(), Some("selected".to_string()));
    }

    #[test]
    fn restore_failure_still_reports_pasted() {
        let mut clipboard = FakeClipboard {
            fail_write_after: Some(1),
            ..FakeClipboard::with_content("old")
        };
        paste_and_restore("dictated", &mut clipboard, || {});
        assert_eq!(clipboard.content(), Some("dictated".to_string()));
    }
}

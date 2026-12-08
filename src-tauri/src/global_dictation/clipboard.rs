pub const RESTORE_DELAY_MS: u64 = 500;
/// How much dictated text a clipboard failure message carries, so the user
/// can still copy it from the notification.
pub const LOST_TEXT_MAX_CHARS: usize = 500;

pub trait Clipboard {
    fn read_text(&mut self) -> Option<String>;
    fn write_text(&mut self, text: &str) -> Result<(), String>;
}

pub trait PasteKey {
    fn send(&self) -> Result<(), String>;
}

#[derive(Debug, PartialEq)]
pub enum Delivery {
    Pasted,
    CopiedOnly { reason: String },
}

/// Puts `text` on the clipboard, presses paste, then restores the previous
/// text unless the user copied something else in the meantime.
pub fn deliver(
    text: &str,
    clipboard: &mut dyn Clipboard,
    key: Option<&dyn PasteKey>,
    wait: &dyn Fn(u64),
) -> Result<Delivery, String> {
    let previous = clipboard.read_text();
    clipboard
        .write_text(text)
        .map_err(|e| lost_text_message(&e, text))?;

    let Some(key) = key else {
        return Ok(copied_only("no paste key backend"));
    };
    if let Err(reason) = key.send() {
        return Ok(copied_only(&reason));
    }

    wait(RESTORE_DELAY_MS);
    if let Err(e) = restore_if_untouched(clipboard, previous, text) {
        // The text is already pasted; a failed restore must not turn that into an error.
        eprintln!("[martin] clipboard restore failed: {e}");
    }
    Ok(Delivery::Pasted)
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
    previous: Option<String>,
    dictated: &str,
) -> Result<(), String> {
    let Some(previous) = previous else {
        return Ok(());
    };
    if clipboard.read_text().as_deref() == Some(dictated) {
        clipboard.write_text(&previous)?;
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
    fn read_text(&mut self) -> Option<String> {
        self.inner.get_text().ok()
    }

    fn write_text(&mut self, text: &str) -> Result<(), String> {
        self.inner.set_text(text).map_err(|e| e.to_string())?;
        #[cfg(target_os = "linux")]
        {
            use arboard::{LinuxClipboardKind, SetExtLinux};
            // Best-effort: CLIPBOARD already holds the text, so paste can proceed.
            if let Err(e) = self
                .inner
                .set()
                .clipboard(LinuxClipboardKind::Primary)
                .text(text)
            {
                eprintln!("[martin] primary selection write failed: {e}");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
pub mod fakes {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use super::{Clipboard, PasteKey};

    /// Clones share state, so a `wait` closure can mutate the clipboard
    /// while `deliver` holds it.
    #[derive(Clone, Default)]
    pub struct FakeClipboard {
        pub content: Arc<Mutex<Option<String>>>,
        pub writes: Arc<Mutex<Vec<String>>>,
        pub fail_write: bool,
        /// Writes after this many successful ones fail.
        pub fail_write_after: Option<usize>,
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
    }

    impl Clipboard for FakeClipboard {
        fn read_text(&mut self) -> Option<String> {
            self.content()
        }

        fn write_text(&mut self, text: &str) -> Result<(), String> {
            let done = self.writes.lock().unwrap().len();
            if self.fail_write || self.fail_write_after.is_some_and(|n| done >= n) {
                return Err("write failed".to_string());
            }
            self.writes.lock().unwrap().push(text.to_string());
            *self.content.lock().unwrap() = Some(text.to_string());
            Ok(())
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

    fn no_wait(_: u64) {}

    #[test]
    fn pasted_text_restores_previous_clipboard() {
        let mut clipboard = FakeClipboard::with_content("old");
        let result = deliver(
            "novo ação",
            &mut clipboard,
            Some(&FakeKey::default()),
            &no_wait,
        );
        assert_eq!(result, Ok(Delivery::Pasted));
        assert_eq!(clipboard.content(), Some("old".to_string()));
        assert_eq!(clipboard.writes(), vec!["novo ação", "old"]);
    }

    #[test]
    fn restore_skipped_when_user_copied_during_delay() {
        let mut clipboard = FakeClipboard::with_content("old");
        let shared = clipboard.clone();
        let user_copies = move |_: u64| *shared.content.lock().unwrap() = Some("user copy".into());
        let result = deliver(
            "dictated",
            &mut clipboard,
            Some(&FakeKey::default()),
            &user_copies,
        );
        assert_eq!(result, Ok(Delivery::Pasted));
        assert_eq!(clipboard.content(), Some("user copy".to_string()));
    }

    #[test]
    fn waits_restore_delay_after_paste() {
        let mut clipboard = FakeClipboard::with_content("old");
        let waited = std::cell::Cell::new(0);
        let record = |ms: u64| waited.set(ms);
        deliver("x", &mut clipboard, Some(&FakeKey::default()), &record).unwrap();
        assert_eq!(waited.get(), RESTORE_DELAY_MS);
    }

    #[test]
    fn failed_key_leaves_text_in_clipboard() {
        let mut clipboard = FakeClipboard::with_content("old");
        let key = FakeKey {
            fail: Some("portal denied".into()),
            ..Default::default()
        };
        let result = deliver("dictated", &mut clipboard, Some(&key), &no_wait);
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
        let result = deliver("dictated", &mut clipboard, None, &no_wait);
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
        let result = deliver(
            "dictated",
            &mut clipboard,
            Some(&FakeKey::default()),
            &no_wait,
        );
        assert_eq!(result, Ok(Delivery::Pasted));
        assert_eq!(clipboard.content(), Some("dictated".to_string()));
        assert_eq!(clipboard.writes(), vec!["dictated"]);
    }

    #[test]
    fn clipboard_write_error_is_returned() {
        let mut clipboard = FakeClipboard {
            fail_write: true,
            ..Default::default()
        };
        let result = deliver(
            "dictated",
            &mut clipboard,
            Some(&FakeKey::default()),
            &no_wait,
        );
        assert!(result.is_err());
    }

    #[test]
    fn clipboard_write_error_carries_the_dictated_text() {
        let mut clipboard = FakeClipboard {
            fail_write: true,
            ..Default::default()
        };
        let result = deliver("olá mundo", &mut clipboard, None, &no_wait);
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
        let message = deliver(&long, &mut clipboard, None, &no_wait).unwrap_err();
        let kept = message.chars().filter(|c| *c == 'é').count();
        assert_eq!(kept, LOST_TEXT_MAX_CHARS);
        assert!(message.ends_with('…'), "{message}");
    }

    #[test]
    fn restore_failure_still_reports_pasted() {
        let mut clipboard = FakeClipboard {
            fail_write_after: Some(1),
            ..FakeClipboard::with_content("old")
        };
        let result = deliver(
            "dictated",
            &mut clipboard,
            Some(&FakeKey::default()),
            &no_wait,
        );
        assert_eq!(result, Ok(Delivery::Pasted));
        assert_eq!(clipboard.content(), Some("dictated".to_string()));
    }
}

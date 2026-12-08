//! Rules for sharing the single cached Whisper transcriber between the app
//! (jobs, live dictation) and global dictation. Global dictation never loads
//! a second model: it doubles memory on weak machines.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Arc;

#[derive(Debug, PartialEq, Eq)]
pub enum Acquire {
    Take,
    Wait,
    Load,
}

/// Who has the transcriber out of the slot (or is loading it).
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub struct Holders {
    pub global: bool,
    pub apps: usize,
}

/// Only one global claim exists at a time, so a preload racing a hotkey
/// press waits instead of loading a second model.
pub fn global_acquire(cached: bool, holders: Holders) -> Acquire {
    if holders.global {
        return Acquire::Wait;
    }
    if cached {
        return Acquire::Take;
    }
    if holders.apps > 0 {
        return Acquire::Wait;
    }
    Acquire::Load
}

/// App paths wait only for global dictation; between themselves they keep
/// the old behaviour (an empty slot means load their own).
pub fn app_acquire(cached: bool, holders: Holders) -> Acquire {
    match (cached, holders.global) {
        (true, _) => Acquire::Take,
        (false, true) => Acquire::Wait,
        (false, false) => Acquire::Load,
    }
}

/// Holder marks for the transcriber slot. Claims must be made while holding
/// the slot lock, in the same critical section that decided Take or Load.
#[derive(Default)]
pub struct HolderMarks {
    global: AtomicBool,
    apps: AtomicUsize,
}

impl HolderMarks {
    pub fn holders(&self) -> Holders {
        Holders {
            global: self.global.load(Ordering::SeqCst),
            apps: self.apps.load(Ordering::SeqCst),
        }
    }

    pub fn claim_global(marks: &Arc<Self>) -> GlobalClaim {
        marks.global.store(true, Ordering::SeqCst);
        GlobalClaim(marks.clone())
    }

    pub fn claim_app(marks: &Arc<Self>) -> AppClaim {
        marks.apps.fetch_add(1, Ordering::SeqCst);
        AppClaim(marks.clone())
    }
}

/// Clears the global mark on drop, including on panic. Drop it only after
/// the transcriber is back in the slot.
pub struct GlobalClaim(Arc<HolderMarks>);

impl Drop for GlobalClaim {
    fn drop(&mut self) {
        self.0.global.store(false, Ordering::SeqCst);
    }
}

/// Counts one app holder until dropped, including on panic. Drop it only
/// after the transcriber is back in the slot.
pub struct AppClaim(Arc<HolderMarks>);

impl Drop for AppClaim {
    fn drop(&mut self) {
        self.0.apps.fetch_sub(1, Ordering::SeqCst);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn holders(global: bool, apps: usize) -> Holders {
        Holders { global, apps }
    }

    #[test]
    fn global_takes_a_cached_transcriber() {
        assert_eq!(global_acquire(true, holders(false, 0)), Acquire::Take);
    }

    #[test]
    fn global_loads_when_nobody_holds_it() {
        assert_eq!(global_acquire(false, holders(false, 0)), Acquire::Load);
    }

    #[test]
    fn global_waits_while_an_app_path_loads_or_holds_it() {
        assert_eq!(global_acquire(false, holders(false, 1)), Acquire::Wait);
    }

    #[test]
    fn second_global_claim_waits_so_preload_never_loads_twice() {
        assert_eq!(global_acquire(false, holders(true, 0)), Acquire::Wait);
        assert_eq!(global_acquire(true, holders(true, 0)), Acquire::Wait);
    }

    #[test]
    fn app_waits_while_global_dictation_holds_it() {
        assert_eq!(app_acquire(false, holders(true, 0)), Acquire::Wait);
    }

    #[test]
    fn app_takes_cached_or_loads_as_before() {
        assert_eq!(app_acquire(true, holders(false, 0)), Acquire::Take);
        assert_eq!(app_acquire(false, holders(false, 0)), Acquire::Load);
        assert_eq!(app_acquire(false, holders(false, 1)), Acquire::Load);
    }

    #[test]
    fn dropping_claims_resets_the_marks() {
        let marks = Arc::new(HolderMarks::default());
        let global = HolderMarks::claim_global(&marks);
        let app = HolderMarks::claim_app(&marks);
        let second_app = HolderMarks::claim_app(&marks);
        assert_eq!(marks.holders(), holders(true, 2));
        drop(global);
        drop(app);
        assert_eq!(marks.holders(), holders(false, 1));
        drop(second_app);
        assert_eq!(marks.holders(), holders(false, 0));
    }

    #[test]
    fn a_panic_while_holding_a_claim_resets_the_mark() {
        let marks = Arc::new(HolderMarks::default());
        let inner = marks.clone();
        let result = std::panic::catch_unwind(move || {
            let _claim = HolderMarks::claim_global(&inner);
            panic!("model load panicked");
        });
        assert!(result.is_err());
        assert_eq!(marks.holders(), holders(false, 0));
    }
}

//! Rules for sharing the single cached Whisper transcriber between the app
//! (jobs, live dictation) and global dictation. Global dictation never loads
//! a second model: it doubles memory on weak machines.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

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

/// The live preview never waits and never loads a second model: it takes a
/// cached transcriber, loads one only when nobody holds any, and otherwise
/// skips its pass (`Wait`).
pub fn preview_acquire(cached: bool, holders: Holders) -> Acquire {
    match (cached, holders) {
        (true, _) => Acquire::Take,
        (
            false,
            Holders {
                global: false,
                apps: 0,
            },
        ) => Acquire::Load,
        (false, _) => Acquire::Wait,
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

pub enum GlobalAttempt<T> {
    /// `None` content means load the model now; the claim keeps others waiting.
    Claimed(GlobalClaim, Option<T>),
    Busy(Holders),
}

/// Decides and claims under the slot lock, so the holder mark is set in the
/// same critical section that saw the slot.
pub fn try_claim_for_global<T>(
    slot: &Mutex<Option<T>>,
    marks: &Arc<HolderMarks>,
) -> Result<GlobalAttempt<T>, String> {
    let mut slot = slot.lock().map_err(|e| e.to_string())?;
    let holders = marks.holders();
    if global_acquire(slot.is_some(), holders) == Acquire::Wait {
        return Ok(GlobalAttempt::Busy(holders));
    }
    Ok(GlobalAttempt::Claimed(
        HolderMarks::claim_global(marks),
        slot.take(),
    ))
}

pub struct GlobalTake<T> {
    pub claim: GlobalClaim,
    pub cached: Option<T>,
    /// An app job had the transcriber, so the focused window may have
    /// changed since the release. Waiting on the preload does not count.
    pub waited: bool,
}

/// Waits with no limit: the samples are already recorded, and dropping them
/// would lose the dictation.
pub fn claim_for_global<T>(
    slot: &Mutex<Option<T>>,
    marks: &Arc<HolderMarks>,
    mut sleep: impl FnMut(),
) -> Result<GlobalTake<T>, String> {
    let mut waited = false;
    loop {
        match try_claim_for_global(slot, marks)? {
            GlobalAttempt::Claimed(claim, cached) => {
                return Ok(GlobalTake {
                    claim,
                    cached,
                    waited,
                })
            }
            GlobalAttempt::Busy(holders) => waited |= holders.apps > 0,
        }
        sleep();
    }
}

/// For app paths: `Some((claim, slot content))` to proceed (`None` content
/// means load their own), or `None` while global dictation has it out.
pub fn try_take_for_app<T>(
    slot: &Mutex<Option<T>>,
    marks: &Arc<HolderMarks>,
) -> Result<Option<(AppClaim, Option<T>)>, String> {
    let mut slot = slot.lock().map_err(|e| e.to_string())?;
    if app_acquire(slot.is_some(), marks.holders()) == Acquire::Wait {
        return Ok(None);
    }
    Ok(Some((HolderMarks::claim_app(marks), slot.take())))
}

/// For the live preview: like `try_take_for_app`, with `preview_acquire`.
pub fn try_take_for_preview<T>(
    slot: &Mutex<Option<T>>,
    marks: &Arc<HolderMarks>,
) -> Result<Option<(AppClaim, Option<T>)>, String> {
    let mut slot = slot.lock().map_err(|e| e.to_string())?;
    if preview_acquire(slot.is_some(), marks.holders()) == Acquire::Wait {
        return Ok(None);
    }
    Ok(Some((HolderMarks::claim_app(marks), slot.take())))
}

pub fn put_back<T>(slot: &Mutex<Option<T>>, transcriber: T) {
    let mut slot = slot
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *slot = Some(transcriber);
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

    type Slot = Mutex<Option<&'static str>>;

    fn slot_with(model: Option<&'static str>) -> (Slot, Arc<HolderMarks>) {
        (Mutex::new(model), Arc::new(HolderMarks::default()))
    }

    #[test]
    fn global_takes_the_cached_model_without_waiting() {
        let (slot, marks) = slot_with(Some("model"));
        let taken = claim_for_global(&slot, &marks, || panic!("must not wait")).unwrap();
        assert_eq!(taken.cached, Some("model"));
        assert!(!taken.waited);
        assert_eq!(*slot.lock().unwrap(), None);
        assert_eq!(marks.holders(), holders(true, 0));
    }

    #[test]
    fn global_loads_its_own_when_the_slot_is_empty_and_nobody_holds_it() {
        let (slot, marks) = slot_with(None);
        let taken = claim_for_global(&slot, &marks, || panic!("must not wait")).unwrap();
        assert_eq!(taken.cached, None);
        assert!(!taken.waited);
    }

    #[test]
    fn waiting_for_an_app_job_marks_the_dictation_as_waited() {
        let (slot, marks) = slot_with(None);
        let mut app = Some(HolderMarks::claim_app(&marks));
        let taken = claim_for_global(&slot, &marks, || {
            put_back(&slot, "model");
            app.take();
        })
        .unwrap();
        assert_eq!(taken.cached, Some("model"));
        assert!(taken.waited);
    }

    #[test]
    fn waiting_for_the_preload_does_not_mark_the_dictation_as_waited() {
        let (slot, marks) = slot_with(None);
        let mut preload = Some(HolderMarks::claim_global(&marks));
        let taken = claim_for_global(&slot, &marks, || {
            put_back(&slot, "model");
            preload.take();
        })
        .unwrap();
        assert_eq!(taken.cached, Some("model"));
        assert!(!taken.waited);
    }

    #[test]
    fn global_waits_for_as_long_as_an_app_job_holds_the_model() {
        let (slot, marks) = slot_with(None);
        let mut app = Some(HolderMarks::claim_app(&marks));
        let mut sleeps = 0;
        // Well past the old ten-minute cap (3000 polls).
        let taken = claim_for_global(&slot, &marks, || {
            sleeps += 1;
            if sleeps == 10_000 {
                put_back(&slot, "model");
                app.take();
            }
        })
        .unwrap();
        assert_eq!(taken.cached, Some("model"));
        assert_eq!(sleeps, 10_000);
    }

    #[test]
    fn an_app_waits_while_global_dictation_has_the_model_out() {
        let (slot, marks) = slot_with(Some("model"));
        let global = claim_for_global(&slot, &marks, || {}).unwrap();
        assert!(try_take_for_app(&slot, &marks).unwrap().is_none());
        put_back(&slot, global.cached.unwrap());
        drop(global.claim);
        let (_claim, cached) = try_take_for_app(&slot, &marks).unwrap().unwrap();
        assert_eq!(cached, Some("model"));
        assert_eq!(marks.holders(), holders(false, 1));
    }

    #[test]
    fn a_held_global_claim_makes_a_second_attempt_busy() {
        let (slot, marks) = slot_with(None);
        let _preload = HolderMarks::claim_global(&marks);
        assert!(matches!(
            try_claim_for_global(&slot, &marks),
            Ok(GlobalAttempt::Busy(_))
        ));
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

    #[test]
    fn preview_takes_a_cached_transcriber() {
        assert_eq!(preview_acquire(true, holders(false, 1)), Acquire::Take);
    }

    #[test]
    fn preview_loads_only_when_nobody_holds_one() {
        assert_eq!(preview_acquire(false, holders(false, 0)), Acquire::Load);
    }

    #[test]
    fn preview_skips_when_the_slot_is_empty_and_held() {
        assert_eq!(preview_acquire(false, holders(true, 0)), Acquire::Wait);
        assert_eq!(preview_acquire(false, holders(false, 1)), Acquire::Wait);
    }

    #[test]
    fn try_take_for_preview_returns_none_while_an_app_holds_it() {
        let (slot, marks) = slot_with(None);
        let _job = HolderMarks::claim_app(&marks);
        assert!(try_take_for_preview(&slot, &marks).unwrap().is_none());
    }
}

//! Rules for sharing the single cached Whisper transcriber between the app
//! (jobs, live dictation) and global dictation. Loading a second model is
//! never allowed: it doubles memory on weak machines.

/// Result of `try_lock` on a "something is running" lock: `Some(running)`,
/// or `None` when another thread holds the lock right now.
pub type Probe = Option<bool>;

#[derive(Debug, PartialEq, Eq)]
pub enum Acquire {
    Take,
    Wait,
    Load,
}

/// The slot is empty both when the model was never loaded and when a job or
/// a live dictation has it out, so their state decides between load and wait.
/// A contended lock counts as busy: blocking on it while holding the slot
/// lock could deadlock with `stop_dictation`.
pub fn global_acquire(cached: bool, global_holds: bool, job: Probe, dictation: Probe) -> Acquire {
    if cached {
        return Acquire::Take;
    }
    let busy = |probe: Probe| probe.unwrap_or(true);
    if global_holds || busy(job) || busy(dictation) {
        return Acquire::Wait;
    }
    Acquire::Load
}

/// App paths wait while global dictation (or its preload) has the
/// transcriber out, instead of loading a second model.
pub fn app_acquire(cached: bool, global_holds: bool) -> Acquire {
    match (cached, global_holds) {
        (true, _) => Acquire::Take,
        (false, true) => Acquire::Wait,
        (false, false) => Acquire::Load,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn global_takes_a_cached_transcriber() {
        assert_eq!(global_acquire(true, false, Some(true), None), Acquire::Take);
    }

    #[test]
    fn global_loads_when_nobody_holds_it() {
        assert_eq!(
            global_acquire(false, false, Some(false), Some(false)),
            Acquire::Load
        );
    }

    #[test]
    fn global_waits_while_a_job_or_dictation_holds_it() {
        assert_eq!(
            global_acquire(false, false, Some(true), Some(false)),
            Acquire::Wait
        );
        assert_eq!(
            global_acquire(false, false, Some(false), Some(true)),
            Acquire::Wait
        );
    }

    #[test]
    fn global_treats_a_contended_lock_as_in_use() {
        assert_eq!(
            global_acquire(false, false, None, Some(false)),
            Acquire::Wait
        );
        assert_eq!(
            global_acquire(false, false, Some(false), None),
            Acquire::Wait
        );
    }

    #[test]
    fn global_waits_while_a_preload_is_loading() {
        assert_eq!(
            global_acquire(false, true, Some(false), Some(false)),
            Acquire::Wait
        );
    }

    #[test]
    fn app_waits_while_global_dictation_holds_it() {
        assert_eq!(app_acquire(false, true), Acquire::Wait);
    }

    #[test]
    fn app_takes_cached_or_loads_as_before() {
        assert_eq!(app_acquire(true, false), Acquire::Take);
        assert_eq!(app_acquire(false, false), Acquire::Load);
    }
}

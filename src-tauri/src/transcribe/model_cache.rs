//! The one Whisper model in memory: who may take it, when it loads and when
//! it leaves. The rules live in `shared_transcriber`.

use std::fmt;
use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::model;
use crate::transcribe::shared_transcriber::{self, AppClaim, GlobalClaim, HolderMarks};
use crate::transcribe::whisper::Transcriber;

/// The model takes hundreds of MB, so it leaves memory after this long
/// without use.
const IDLE_LIMIT: Duration = Duration::from_secs(5 * 60);
const IDLE_CHECK: Duration = Duration::from_secs(30);

const APP_POLL: Duration = Duration::from_millis(200);
/// App paths give up after 10 minutes at 200 ms; global dictation waits.
const APP_MAX_POLLS: u32 = 10 * 60 * 5;
/// Short, because a release often waits only for the end of a model load.
const GLOBAL_POLL: Duration = Duration::from_millis(20);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ModelError {
    Missing,
    Failed(String),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Missing => write!(
                f,
                "Whisper model not downloaded. Open Martin and download it first."
            ),
            Self::Failed(detail) => write!(f, "{detail}"),
        }
    }
}

impl From<ModelError> for String {
    fn from(error: ModelError) -> Self {
        error.to_string()
    }
}

/// Never downloads: a hotkey must not start a silent download.
pub fn load_downloaded(data_dir: &Path) -> Result<Transcriber, ModelError> {
    if !model::model_exists(data_dir) {
        return Err(ModelError::Missing);
    }
    Transcriber::new(&model::model_path(data_dir)).map_err(ModelError::Failed)
}

type Load<T> = Box<dyn Fn() -> Result<T, ModelError> + Send + Sync>;

pub struct ModelCache<T = Transcriber> {
    slot: Mutex<Option<T>>,
    holders: Arc<HolderMarks>,
    load: Load<T>,
}

/// The model while someone uses it. Dropping it, even on panic, puts the
/// model back and only then releases the claim.
pub struct Loan<T, C> {
    model: Option<T>,
    cache: Arc<ModelCache<T>>,
    _claim: C,
}

impl<T, C> Deref for Loan<T, C> {
    type Target = T;

    fn deref(&self) -> &T {
        self.model.as_ref().expect("the model is out only in drop")
    }
}

impl<T, C> Drop for Loan<T, C> {
    fn drop(&mut self) {
        if let Some(model) = self.model.take() {
            shared_transcriber::put_back(&self.cache.slot, model);
        }
    }
}

pub struct GlobalLoan<T = Transcriber> {
    pub loan: Loan<T, GlobalClaim>,
    /// See `shared_transcriber::GlobalTake::waited`.
    pub waited: bool,
}

impl ModelCache {
    pub fn for_data_dir(data_dir: PathBuf) -> Self {
        Self::new(move || load_downloaded(&data_dir))
    }
}

impl<T> ModelCache<T> {
    fn new(load: impl Fn() -> Result<T, ModelError> + Send + Sync + 'static) -> Self {
        Self {
            slot: Mutex::new(None),
            holders: Arc::default(),
            load: Box::new(load),
        }
    }

    /// Loads outside the slot lock; the claim keeps the others waiting.
    fn lend<C>(self: &Arc<Self>, claim: C, cached: Option<T>) -> Result<Loan<T, C>, ModelError> {
        let model = match cached {
            Some(model) => model,
            None => (self.load)()?,
        };
        Ok(Loan {
            model: Some(model),
            cache: self.clone(),
            _claim: claim,
        })
    }

    /// Blocks while global dictation has the model, so call it off the
    /// async runtime.
    pub fn take_for_app(self: &Arc<Self>) -> Result<Loan<T, AppClaim>, ModelError> {
        let (claim, cached) = poll_until(
            APP_MAX_POLLS,
            || shared_transcriber::try_take_for_app(&self.slot, &self.holders),
            || std::thread::sleep(APP_POLL),
        )
        .map_err(ModelError::Failed)?;
        self.lend(claim, cached)
    }

    /// `None` when taking it would mean waiting or loading a second model.
    pub fn take_for_preview(self: &Arc<Self>) -> Result<Option<Loan<T, AppClaim>>, ModelError> {
        let taken = shared_transcriber::try_take_for_preview(&self.slot, &self.holders)
            .map_err(ModelError::Failed)?;
        taken
            .map(|(claim, cached)| self.lend(claim, cached))
            .transpose()
    }

    /// Blocks for as long as an app job holds the model; `on_wait` runs when
    /// such a wait starts.
    pub fn take_for_global(
        self: &Arc<Self>,
        on_wait: impl FnMut(),
    ) -> Result<GlobalLoan<T>, ModelError> {
        let taken =
            shared_transcriber::claim_for_global(&self.slot, &self.holders, on_wait, || {
                std::thread::sleep(GLOBAL_POLL)
            })
            .map_err(ModelError::Failed)?;
        Ok(GlobalLoan {
            loan: self.lend(taken.claim, taken.cached)?,
            waited: taken.waited,
        })
    }

    /// Loads the model while the user is still speaking. A failure is only
    /// logged: the release loads again and reports it.
    pub fn warm(self: &Arc<Self>) {
        let warmed = shared_transcriber::claim_for_warmup(&self.slot, &self.holders)
            .map_err(ModelError::Failed)
            .and_then(|claim| match claim {
                Some(claim) => self.lend(claim, None).map(drop),
                None => Ok(()),
            });
        if let Err(e) = warmed {
            log::warn!("global dictation: warm-up failed: {e}");
        }
    }

    /// Whether the model left memory.
    fn drop_if_idle(&self, now: Instant) -> bool {
        match shared_transcriber::take_if_idle(&self.slot, &self.holders, IDLE_LIMIT, now) {
            Ok(idle) => idle.is_some(),
            Err(e) => {
                log::warn!("whisper model idle check failed: {e}");
                false
            }
        }
    }
}

impl<T: Send + 'static> ModelCache<T> {
    pub fn spawn_idle_watcher(self: &Arc<Self>) -> std::io::Result<()> {
        let cache = self.clone();
        std::thread::Builder::new()
            .name("model-idle".to_string())
            .spawn(move || loop {
                std::thread::sleep(IDLE_CHECK);
                if cache.drop_if_idle(Instant::now()) {
                    log::info!("whisper model dropped after {IDLE_LIMIT:?} without use");
                }
            })
            .map(|_| ())
    }
}

/// Retries `attempt` until it yields a value, sleeping between tries, and
/// gives up after `max_attempts`.
fn poll_until<T>(
    max_attempts: u32,
    mut attempt: impl FnMut() -> Result<Option<T>, String>,
    sleep: impl Fn(),
) -> Result<T, String> {
    for tries in 1..=max_attempts {
        if let Some(value) = attempt()? {
            return Ok(value);
        }
        if tries < max_attempts {
            sleep();
        }
    }
    Err("Timed out waiting for global dictation to release the transcriber".to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    fn cache() -> (Arc<ModelCache<&'static str>>, Arc<AtomicUsize>) {
        let loads = Arc::new(AtomicUsize::new(0));
        let counter = loads.clone();
        let cache = ModelCache::new(move || {
            counter.fetch_add(1, Ordering::SeqCst);
            Ok("model")
        });
        (Arc::new(cache), loads)
    }

    #[test]
    fn a_finished_loan_leaves_the_model_for_the_next_one() {
        let (cache, loads) = cache();
        let loan = cache.take_for_app().unwrap();
        assert_eq!(*loan, "model");
        drop(loan);
        drop(cache.take_for_global(|| {}).unwrap().loan);
        assert_eq!(loads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_panic_during_a_loan_still_gives_the_model_back() {
        let (cache, loads) = cache();
        let inner = cache.clone();
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _loan = inner.take_for_app().unwrap();
            panic!("job panicked");
        }));
        assert!(result.is_err());
        drop(cache.take_for_preview().unwrap().expect("nobody holds it"));
        assert_eq!(loads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn the_preview_skips_while_a_job_holds_the_model() {
        let (cache, _) = cache();
        let _job = cache.take_for_app().unwrap();
        assert!(cache.take_for_preview().unwrap().is_none());
    }

    #[test]
    fn warming_loads_once_and_only_when_nobody_holds_the_model() {
        let (cache, loads) = cache();
        let job = cache.take_for_app().unwrap();
        cache.warm();
        assert_eq!(loads.load(Ordering::SeqCst), 1);
        drop(job);
        cache.warm();
        assert_eq!(loads.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn an_idle_model_leaves_memory_and_the_next_use_loads_again() {
        let (cache, loads) = cache();
        cache.warm();
        assert!(!cache.drop_if_idle(Instant::now()));
        assert!(cache.drop_if_idle(Instant::now() + IDLE_LIMIT));
        drop(cache.take_for_app().unwrap());
        assert_eq!(loads.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_failed_load_releases_the_claim() {
        let cache: Arc<ModelCache<()>> = Arc::new(ModelCache::new(|| Err(ModelError::Missing)));
        assert_eq!(cache.take_for_app().err(), Some(ModelError::Missing));
        cache.warm();
        assert_eq!(
            cache.take_for_global(|| {}).err(),
            Some(ModelError::Missing)
        );
    }

    #[test]
    fn poll_until_returns_value_once_available() {
        let mut calls = 0;
        let sleeps = std::cell::Cell::new(0);
        let value = poll_until(
            5,
            || {
                calls += 1;
                Ok((calls == 3).then_some("transcriber"))
            },
            || sleeps.set(sleeps.get() + 1),
        );
        assert_eq!(value, Ok("transcriber"));
        assert_eq!(sleeps.get(), 2);
    }

    #[test]
    fn poll_until_gives_up_after_max_attempts() {
        let mut calls = 0;
        let value: Result<(), String> = poll_until(
            4,
            || {
                calls += 1;
                Ok(None)
            },
            || {},
        );
        assert!(value.is_err());
        assert_eq!(calls, 4);
    }

    #[test]
    fn poll_until_stops_on_error() {
        let mut calls = 0;
        let value: Result<(), String> = poll_until(
            4,
            || {
                calls += 1;
                Err("model missing".to_string())
            },
            || {},
        );
        assert_eq!(value, Err("model missing".to_string()));
        assert_eq!(calls, 1);
    }
}

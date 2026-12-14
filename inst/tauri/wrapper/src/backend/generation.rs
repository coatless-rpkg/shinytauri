//! The start generation that the native and container backends share:
//! a newer start or a stop supersedes a start, each start has its cancel, and a stop waits for the newest start to settle. `H` is what a
//! running start holds: a process for the native backends, a container for
//! the container backend.

use std::sync::atomic::{AtomicU64, Ordering::SeqCst};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::timeout;

use super::StartError;
use crate::process::{Cancel, CancelHandle, cancel_pair};
use crate::status::{Status, StatusLog};

/// What a start shares with its tasks, with stops and with later starts.
pub(crate) struct Shared<H> {
    /// Bumped by every start and stop while `current` is locked. A start
    /// whose generation is no longer this one is superseded.
    generation: AtomicU64,
    /// What the latest start to hold something holds.
    current: Mutex<Option<Current<H>>>,
    /// The newest start and the handle that cancels it, replaced and
    /// cancelled only while `current` is locked.
    newest: Mutex<Newest>,
    /// The newest generation whose start has settled: it has ended, or, once
    /// superseded, has let go of what it held. It never goes down. A stop
    /// waits on it.
    settled: watch::Sender<u64>,
}

/// The newest start's generation and the handle that cancels it.
struct Newest {
    generation: u64,
    cancel: CancelHandle,
}

/// What a start holds and the generation of that start.
pub(crate) struct Current<H> {
    pub(crate) generation: u64,
    pub(crate) held: H,
    /// Whether the start has pushed `server_ready` ([`Shared::push_ready`]).
    serving: bool,
}

impl<H> Current<H> {
    /// What the start `generation` holds, whose server is not ready yet.
    pub(crate) fn new(generation: u64, held: H) -> Current<H> {
        Current {
            generation,
            held,
            serving: false,
        }
    }
}

/// One start: its generation and its cancel. Dropping it, however the
/// start ends, settles the generation, which is what a stop waits for.
pub(crate) struct Attempt<H> {
    pub(crate) generation: u64,
    pub(crate) cancel: Cancel,
    shared: Arc<Shared<H>>,
}

impl<H> Drop for Attempt<H> {
    fn drop(&mut self) {
        self.shared.settle(self.generation);
    }
}

impl<H> Shared<H> {
    pub(crate) fn new() -> Shared<H> {
        Shared {
            generation: AtomicU64::new(0),
            current: Mutex::new(None),
            newest: Mutex::new(Newest {
                generation: 0,
                cancel: cancel_pair().0,
            }),
            settled: watch::Sender::new(0),
        }
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Option<Current<H>>> {
        lock(&self.current)
    }

    /// Supersedes and cancels every earlier start, and gives the new start's
    /// generation and its cancel.
    pub(crate) fn begin(&self) -> (u64, Cancel) {
        let _current = self.lock();
        let generation = self.generation.fetch_add(1, SeqCst) + 1;
        let (handle, cancel) = cancel_pair();
        let last = std::mem::replace(
            &mut *lock(&self.newest),
            Newest {
                generation,
                cancel: handle,
            },
        );
        last.cancel.cancel();
        (generation, cancel)
    }

    /// [`Shared::begin`] as an [`Attempt`], which settles the new start when
    /// it is dropped.
    pub(crate) fn attempt(self: &Arc<Self>) -> Attempt<H> {
        let (generation, cancel) = self.begin();
        Attempt {
            generation,
            cancel,
            shared: Arc::clone(self),
        }
    }

    /// Supersedes and cancels every start, and takes what the current start
    /// holds. Also gives the newest start's generation, which a stop waits
    /// for.
    pub(crate) fn end(&self) -> (Option<Current<H>>, u64) {
        let mut current = self.lock();
        let newest = lock(&self.newest);
        newest.cancel.cancel();
        self.generation.fetch_add(1, SeqCst);
        (current.take(), newest.generation)
    }

    /// Supersedes and cancels every start as [`Shared::end`] does, and hands
    /// what the current start holds to `take` while `current` is still
    /// locked, so that a stop records what it took in the same critical
    /// section. Gives `take`'s result, the newest start's generation,
    /// which the stop waits for, and the stop's own generation, under which
    /// it pushes its statuses.
    pub(crate) fn end_for_stop<R>(
        &self,
        take: impl FnOnce(Option<Current<H>>) -> R,
    ) -> (R, u64, u64) {
        let mut current = self.lock();
        let (newest, own) = {
            let newest = lock(&self.newest);
            newest.cancel.cancel();
            let own = self.generation.fetch_add(1, SeqCst) + 1;
            (newest.generation, own)
        };
        (take(current.take()), newest, own)
    }

    pub(crate) fn is_current(&self, generation: u64) -> bool {
        self.generation.load(SeqCst) == generation
    }

    /// `Superseded` once a later start or a stop has begun.
    pub(crate) fn check(&self, generation: u64) -> Result<(), StartError> {
        if self.is_current(generation) {
            Ok(())
        } else {
            Err(StartError::Superseded)
        }
    }

    /// Pushes `status` unless the start is superseded. The check and the
    /// push hold the lock that starts and stops bump the generation under,
    /// so a superseded start's status never follows the first status of a
    /// later start or stop.
    pub(crate) fn push(
        &self,
        generation: u64,
        log: &StatusLog,
        status: Status,
    ) -> Result<(), StartError> {
        let _current = self.lock();
        self.check(generation)?;
        log.push(status);
        Ok(())
    }

    /// [`Shared::push`] of `ready`, a start's `server_ready`, which also
    /// marks what the start holds as serving, in the same critical section.
    pub(crate) fn push_ready(
        &self,
        generation: u64,
        log: &StatusLog,
        ready: Status,
    ) -> Result<(), StartError> {
        let mut current = self.lock();
        self.check(generation)?;
        if let Some(current) = current.as_mut().filter(|c| c.generation == generation) {
            current.serving = true;
        }
        log.push(ready);
        Ok(())
    }

    /// What the current start holds, once it has pushed `server_ready`. A stop
    /// and the next start end it, the latter before it holds anything itself.
    pub(crate) fn serving(&self) -> Option<H>
    where
        H: Clone,
    {
        self.lock()
            .as_ref()
            .filter(|c| c.serving && self.is_current(c.generation))
            .map(|c| c.held.clone())
    }

    /// Forgets what the start holds if it is still the current value, and
    /// settles the start: a superseded start has let go of what it held.
    pub(crate) fn release(&self, generation: u64) {
        let mut current = self.lock();
        if current.as_ref().is_some_and(|c| c.generation == generation) {
            *current = None;
        }
        self.settle(generation);
    }

    /// Ends a start whose process or container has ended: settles the
    /// start, then forgets what it held and pushes `status`, unless the
    /// start is superseded.
    pub(crate) fn finish(
        &self,
        generation: u64,
        log: &StatusLog,
        status: Status,
    ) -> Result<(), StartError> {
        let mut current = self.lock();
        self.settle(generation);
        self.check(generation)?;
        // No later start or stop has begun, so what `current` holds is this
        // start's.
        *current = None;
        log.push(status);
        Ok(())
    }

    /// Records that the start `generation` has settled. The value kept never
    /// goes down.
    pub(crate) fn settle(&self, generation: u64) {
        self.settled.send_if_modified(|settled| {
            let newer = generation > *settled;
            if newer {
                *settled = generation;
            }
            newer
        });
    }

    /// Waits up to `limit` for the start `generation` to settle, and says
    /// whether it did.
    pub(crate) async fn wait_settled(&self, generation: u64, limit: Duration) -> bool {
        let mut settled = self.settled.subscribe();
        matches!(
            timeout(limit, settled.wait_for(|g| *g >= generation)).await,
            Ok(Ok(_))
        )
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status::Phase;

    /// Every status `log` holds, oldest first.
    async fn statuses(log: &StatusLog) -> Vec<Status> {
        log.next(Some(0), Duration::ZERO).await.items
    }

    /// `held` as the current value of the start `generation`.
    fn hold(shared: &Shared<u32>, generation: u64, held: u32) {
        *shared.lock() = Some(Current::new(generation, held));
    }

    #[tokio::test]
    async fn a_stop_learns_its_own_generation() {
        let shared = Arc::new(Shared::<u32>::new());
        let attempt = shared.attempt();
        assert_eq!(attempt.generation, 1);
        assert_eq!(shared.end_for_stop(|c| c.is_some()), (false, 1, 2));

        let log = StatusLog::new();
        let s = Status::new(Phase::StoppingServer, "Stopping...");
        assert_eq!(shared.push(2, &log, s.clone()), Ok(()));
        assert_eq!(statuses(&log).await, vec![s.clone()]);

        let _newer = shared.attempt();
        assert_eq!(shared.push(2, &log, s.clone()), Err(StartError::Superseded));
        assert_eq!(statuses(&log).await, vec![s]);
    }

    /// `take` runs inside the stop's critical section, with the
    /// `current` lock held and the `newest` lock released.
    #[test]
    fn end_for_stop_hands_the_held_value_to_take() {
        let shared = Arc::new(Shared::<u32>::new());
        let _attempt = shared.attempt();
        hold(&shared, 1, 7);
        let ended = shared.end_for_stop(|c| {
            assert!(shared.current.try_lock().is_err(), "`current` is unlocked");
            assert!(shared.newest.try_lock().is_ok(), "`newest` is locked");
            c.map(|c| c.held)
        });
        assert_eq!(ended, (Some(7), 1, 2));
        assert!(shared.lock().is_none());
    }

    /// `StatusObserver`'s rules: the observer of a log a backend pushes to
    /// runs under that backend's `current` lock, for a push and for a
    /// finish, through which a native `server_crashed` arrives.
    #[test]
    fn a_backend_push_calls_the_observer_under_its_lock() {
        crate::debug::set_quiet_stderr(true);
        let shared = Arc::new(Shared::<u32>::new());
        let log = StatusLog::new();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let (watched, seen_by) = (Arc::clone(&shared), Arc::clone(&seen));
        log.set_observer(Arc::new(move |s: &Status| {
            let held = watched.current.try_lock().is_err();
            lock(&seen_by).push((s.phase, held));
        }));
        let attempt = shared.attempt();
        hold(&shared, attempt.generation, 7);
        let ready = Status::new(Phase::ServerReady, "observer-lock-ready");
        assert_eq!(shared.push(attempt.generation, &log, ready), Ok(()));
        let crashed = Status::new(Phase::ServerCrashed, "observer-lock-crashed");
        assert_eq!(shared.finish(attempt.generation, &log, crashed), Ok(()));
        assert_eq!(
            *lock(&seen),
            [(Phase::ServerReady, true), (Phase::ServerCrashed, true)]
        );
    }

    /// What a start holds serves from its `server_ready` until a
    /// stop or the next start, also while the old value is still held.
    #[test]
    fn a_start_serves_from_ready_until_a_stop_or_the_next_start() {
        crate::debug::set_quiet_stderr(true);
        let shared = Arc::new(Shared::<u32>::new());
        let log = StatusLog::new();
        let ready = || Status::new(Phase::ServerReady, "serving-ready");
        let first = shared.attempt();
        hold(&shared, first.generation, 7);
        assert_eq!(shared.serving(), None);
        assert_eq!(shared.push_ready(first.generation, &log, ready()), Ok(()));
        assert_eq!(shared.serving(), Some(7));

        let second = shared.attempt();
        assert!(shared.lock().is_some(), "the old value is still held");
        assert_eq!(shared.serving(), None);
        assert_eq!(
            shared.push_ready(first.generation, &log, ready()),
            Err(StartError::Superseded)
        );
        hold(&shared, second.generation, 8);
        assert_eq!(shared.serving(), None);
        assert_eq!(shared.push_ready(second.generation, &log, ready()), Ok(()));
        assert_eq!(shared.serving(), Some(8));
        shared.end();
        assert_eq!(shared.serving(), None);
    }

    #[test]
    fn end_takes_the_held_value() {
        let shared = Arc::new(Shared::<u32>::new());
        let _attempt = shared.attempt();
        hold(&shared, 1, 7);
        let (current, newest) = shared.end();
        let current = current.expect("the held value");
        assert_eq!((current.generation, current.held, newest), (1, 7, 1));
        assert!(shared.lock().is_none());
    }

    #[tokio::test]
    async fn release_forgets_its_own_value() {
        let shared = Arc::new(Shared::<u32>::new());
        let _attempt = shared.attempt();
        hold(&shared, 1, 7);
        assert!(!shared.wait_settled(1, Duration::ZERO).await);
        shared.release(1);
        assert!(shared.lock().is_none());
        assert!(shared.wait_settled(1, Duration::ZERO).await);
    }

    #[tokio::test(start_paused = true)]
    async fn dropping_an_attempt_settles_it() {
        let shared = Arc::new(Shared::<u32>::new());
        let attempt = shared.attempt();
        assert!(!shared.wait_settled(1, Duration::ZERO).await);
        drop(attempt);
        assert!(shared.wait_settled(1, Duration::from_millis(10)).await);
    }

    #[tokio::test(start_paused = true)]
    async fn stop_waits_for_the_settled_generation() {
        let shared = Arc::new(Shared::<u32>::new());
        let (generation, _cancel) = shared.begin();
        assert_eq!(generation, 1);
        tokio::spawn({
            let shared = Arc::clone(&shared);
            async move {
                tokio::time::sleep(Duration::from_millis(100)).await;
                shared.release(1);
            }
        });
        let began = tokio::time::Instant::now();
        assert!(shared.wait_settled(1, Duration::from_secs(2)).await);
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "{:?}",
            began.elapsed()
        );

        let began = tokio::time::Instant::now();
        assert!(!shared.wait_settled(2, Duration::from_millis(200)).await);
        assert_eq!(began.elapsed(), Duration::from_millis(200));
    }

    #[tokio::test(start_paused = true)]
    async fn a_settled_generation_never_goes_down() {
        let shared = Shared::<u32>::new();
        shared.settle(3);
        shared.settle(2);
        assert!(shared.wait_settled(3, Duration::ZERO).await);
        let log = StatusLog::new();
        assert_eq!(
            shared.finish(4, &log, Status::bare(Phase::AppExit)),
            Err(StartError::Superseded)
        );
        assert!(shared.wait_settled(4, Duration::ZERO).await);
    }

    #[test]
    fn a_new_start_cancels_the_last() {
        let shared = Shared::<u32>::new();
        let (first, first_cancel) = shared.begin();
        let (second, second_cancel) = shared.begin();
        assert_eq!((first, second), (1, 2));
        assert!(first_cancel.is_cancelled());
        assert!(!second_cancel.is_cancelled());
        let (current, newest) = shared.end();
        assert!(current.is_none());
        assert_eq!(newest, 2);
        assert!(second_cancel.is_cancelled());
        assert!(!shared.is_current(2));
    }
}

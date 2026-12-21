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
    /// canceled only while `current` is locked.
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
#[path = "../unit_tests/backend/generation.rs"]
mod tests;

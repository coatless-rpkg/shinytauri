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
    assert!(first_cancel.is_canceled());
    assert!(!second_cancel.is_canceled());
    let (current, newest) = shared.end();
    assert!(current.is_none());
    assert_eq!(newest, 2);
    assert!(second_cancel.is_canceled());
    assert!(!shared.is_current(2));
}

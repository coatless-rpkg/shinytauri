use super::*;

#[test]
fn canceled_loads_are_not_failures() {
    assert!(is_cancellation(&glib::Error::new(
        NetworkError::Cancelled,
        "Load request cancelled"
    )));
    assert!(is_cancellation(&glib::Error::new(
        PolicyError::FrameLoadInterruptedByPolicyChange,
        "Frame load was interrupted"
    )));
    assert!(!is_cancellation(&glib::Error::new(
        NetworkError::Transport,
        "Could not resolve host"
    )));
    assert!(!is_cancellation(&glib::Error::new(
        PolicyError::CannotShowUri,
        "Cannot show URI"
    )));
}

#[test]
fn stopped_addresses_wait_for_their_own_failed_load() {
    let mut stopped = Stopped::default();
    stopped.add("https://a.invalid/".to_string());
    assert!(!stopped.take("https://b.invalid/"));
    assert!(stopped.take("https://a.invalid/"));
    assert!(!stopped.take("https://a.invalid/"));
    for n in 0..=STOPPED_CAP {
        stopped.add(format!("https://{n}.invalid/"));
    }
    assert!(!stopped.take("https://0.invalid/"));
    assert!(stopped.take(&format!("https://{STOPPED_CAP}.invalid/")));
}

#[test]
fn only_a_stopped_address_hides_the_error_page() {
    let stopped = RefCell::new(Stopped::default());
    stopped.borrow_mut().add("https://a.invalid/".to_string());
    let interrupted = glib::Error::new(
        PolicyError::FrameLoadInterruptedByPolicyChange,
        "Frame load was interrupted",
    );
    assert!(!load_failed("https://b.invalid/", &interrupted, &stopped));
    assert!(load_failed("https://a.invalid/", &interrupted, &stopped));
    assert!(!load_failed("https://a.invalid/", &interrupted, &stopped));
}

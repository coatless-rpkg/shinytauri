use super::*;

#[test]
fn failure_status_turns_only_failed_into_an_error() {
    assert_eq!(
        failure_status(&StartError::Failed("x".into())),
        Some(Status::new(Phase::Error, "x"))
    );
    assert_eq!(failure_status(&StartError::Reported), None);
    assert_eq!(failure_status(&StartError::Superseded), None);
}

#[test]
fn backends_and_their_futures_can_move_between_tasks() {
    fn shared<T: Send + Sync + 'static>() {}
    fn send<T: Send>(_: &T) {}
    fn futures_are_send(backend: &Backend, log: Arc<StatusLog>) {
        send(&backend.stop(&log));
        send(&retry(backend, log.clone(), || {}));
        send(&backend.start(log));
    }
    fn container_futures_are_send(container: &Container, log: Arc<StatusLog>) {
        send(&container.stop(&log));
        send(&container.start(log));
    }
    shared::<Backend>();
    shared::<Container>();
    let _ = futures_are_send;
    let _ = container_futures_are_send;
}

#[test]
fn the_container_backend_has_no_prompt() {
    let dir = tempfile::tempdir().expect("a temporary folder");
    let backend = Backend::Container(Container::new(
        dir.path().to_path_buf(),
        dir.path().to_path_buf(),
        ContainerSettings::default(),
        EngineDiscovery::from_env(crate::r_launch::Os::current(), |_| None),
    ));
    assert_eq!(
        backend.answer(LifecycleAction::SkipInstall, Source::Page),
        Delivery::NoPrompt
    );
    assert_eq!(backend.pending(), None);
    assert_eq!(backend.usage_target(), UsageTarget::NotServing("Container"));
}

#[test]
fn shinylive_has_no_prompt() {
    let site = tempfile::tempdir().expect("a temporary folder");
    let backend = Backend::Shinylive(Shinylive::new(site.path().to_path_buf()));
    assert_eq!(
        backend.answer(LifecycleAction::SkipInstall, Source::Page),
        Delivery::NoPrompt
    );
    assert_eq!(backend.pending(), None);
    assert_eq!(backend.usage_target(), UsageTarget::None);
}

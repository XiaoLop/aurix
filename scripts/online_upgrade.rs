// Appended to the old release's updater tests only on a disposable Windows runner.
#[test]
fn online_upgrade() {
    assert_eq!(
        std::env::var("RUNNER_ENVIRONMENT").as_deref(),
        Ok("github-hosted")
    );
    let dir = PathBuf::from(std::env::var_os("AURIX_DATA_DIR").unwrap());
    let db = Settings::open(dir.join("aurix.db")).unwrap();
    let updater = Updater::start(&db, || {}).unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(90);
    let mut confirmed = false;
    while !updater.pending() {
        let state = updater.snapshot();
        assert!(!state.error, "{}", state.message);
        assert!(std::time::Instant::now() < deadline, "{}", state.message);
        if state.ready && !confirmed {
            assert_eq!(state.version.as_deref(), Some(env!("TARGET_VERSION")));
            updater.request(Request::Install);
            confirmed = true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    assert!(confirmed);
    assert_eq!(
        db.get(ATTEMPT).unwrap().as_deref(),
        Some(env!("TARGET_VERSION"))
    );
    launch_pending();
}

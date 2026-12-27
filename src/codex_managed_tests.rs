use super::*;
use crate::{accounts::AccountId, managed::Signal, provider::window_kind};
use std::{
    ops::Deref,
    path::PathBuf,
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
};
use windows_sys::Win32::{
    Foundation::CloseHandle,
    System::Threading::{OpenProcess, WaitForSingleObject},
};

struct Temp(PathBuf);
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn managed_stdio_fixture_exercises_recovery_timeout_cancel_and_exit() {
    let temp = Temp(std::env::temp_dir().join(AccountId::generate().unwrap().hex()));
    fs::create_dir(&temp.0).unwrap();
    let exe = temp.0.join("fixture.exe");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/managed-codex-fixture.rs");
    let rustc = Path::new(env!("CARGO")).with_file_name("rustc.exe");
    assert!(
        Command::new(rustc)
            .arg(source)
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap()
            .success()
    );
    let profile = |mode: &str| {
        let p = temp.0.join(mode);
        fs::create_dir(&p).unwrap();
        fs::write(p.join("mode.fixture"), mode).unwrap();
        p
    };
    let signal = Signal::new().unwrap();
    let ctx = FetchCtx {
        wake: Some(signal.raw()),
        stop: Arc::new(AtomicBool::new(false)),
    };
    let start = |home: &Path| {
        Server::start_executable(
            ctx.wake,
            Some(ctx.stop.clone()),
            Some(home),
            Some(exe.clone()),
        )
    };
    let quota = |home: &Path| sample_using(home, || start(home));
    let mut owners = Vec::new();
    for (mode, remaining) in [("a", 73.0), ("b", 65.0)] {
        let home = profile(mode);
        assert_eq!(quota(&home).err().unwrap().kind, ErrorKind::Auth);
        login_using(
            &home,
            Duration::from_secs(2),
            |url| url.ends_with("state=synthetic"),
            || start(&home),
        )
        .unwrap();
        let sample = quota(&home).unwrap();
        assert_eq!(
            sample
                .snapshot
                .window(window_kind::FIVE_HOUR)
                .unwrap()
                .remaining,
            remaining
        );
        assert_eq!(
            sample
                .snapshot
                .window(window_kind::WEEKLY)
                .unwrap()
                .remaining,
            61.0
        );
        owners.push(sample.owner);
    }
    assert_ne!(owners[0], owners[1]);
    let plain = profile("plain");
    fs::write(plain.join("auth.json"), b"synthetic sentinel").unwrap();
    assert_eq!(quota(&plain).err().unwrap().kind, ErrorKind::Auth);
    assert!(!plain.join("pid.fixture").exists());
    let missing = profile("missing");
    let result = login_using(
        &missing,
        Duration::from_millis(120),
        |_| true,
        || start(&missing),
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::Timeout);
    let crash = profile("crash");
    let result = login_using(
        &crash,
        Duration::from_secs(1),
        |_| panic!("must not open"),
        || start(&crash),
    );
    assert_eq!(result.unwrap_err().kind, ErrorKind::Internal);
    let cancel = profile("cancel");
    let mut handles = Vec::new();
    let result = login_using(
        &cancel,
        Duration::from_secs(1),
        |_| {
            for name in ["pid.fixture", "child.fixture"] {
                let pid = fs::read_to_string(cancel.join(name))
                    .unwrap()
                    .parse()
                    .unwrap();
                let handle = unsafe { OpenProcess(0x00100000, 0, pid) };
                assert!(!handle.is_null());
                handles.push(handle);
            }
            ctx.stop.store(true, Ordering::Release);
            signal.set();
            true
        },
        || start(&cancel),
    );
    assert!(result.is_err());
    assert_eq!(handles.len(), 2);
    for handle in handles {
        let status = unsafe { WaitForSingleObject(handle, 1000) };
        unsafe {
            CloseHandle(handle);
        }
        assert_eq!(status, 0);
    }
}

fn fixture(temp: &Temp) -> PathBuf {
    let exe = temp.0.join("fixture.exe");
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tools/managed-codex-fixture.rs");
    let rustc = Path::new(env!("CARGO")).with_file_name("rustc.exe");
    assert!(
        Command::new(rustc)
            .arg(source)
            .arg("-o")
            .arg(&exe)
            .status()
            .unwrap()
            .success()
    );
    exe
}
fn warm_profile(temp: &Temp, mode: &str) -> PathBuf {
    let dir = temp.0.join(format!("warm-{mode}"));
    fs::create_dir(&dir).unwrap();
    fs::write(dir.join("mode.fixture"), mode).unwrap();
    fs::write(dir.join("authenticated.fixture"), b"").unwrap();
    fs::create_dir(dir.join("secrets")).unwrap();
    fs::write(dir.join("secrets").join("codex_auth.age"), b"synthetic marker").unwrap();
    dir
}
struct TestCtx {
    signal: Signal,
    ctx: FetchCtx,
}
impl Deref for TestCtx {
    type Target = FetchCtx;
    fn deref(&self) -> &FetchCtx {
        &self.ctx
    }
}
impl TestCtx {
    fn stop_now(&self) {
        self.ctx.stop.store(true, Ordering::Release);
        self.signal.set();
    }
}
fn context() -> TestCtx {
    let signal = Signal::new().unwrap();
    let ctx = FetchCtx {
        wake: Some(signal.raw()),
        stop: Arc::new(AtomicBool::new(false)),
    };
    TestCtx { signal, ctx }
}
fn event_counts(temp: &Temp) -> (usize, usize, usize, usize) {
    let text = fs::read_to_string(temp.0.join("events.fixture")).unwrap_or_default();
    let count = |name: &str| text.lines().filter(|line| *line == name).count();
    (
        count("spawn"),
        count("initialize"),
        count("owner"),
        count("limits"),
    )
}
fn process_handle(home: &Path) -> windows_sys::Win32::Foundation::HANDLE {
    let pid: u32 = fs::read_to_string(home.join("pid.fixture"))
        .unwrap()
        .parse()
        .unwrap();
    let handle = unsafe { OpenProcess(0x0010_0000, 0, pid) };
    assert!(!handle.is_null());
    handle
}
fn assert_dead(handle: windows_sys::Win32::Foundation::HANDLE) {
    let status = unsafe { WaitForSingleObject(handle, 2000) };
    unsafe {
        CloseHandle(handle);
    }
    assert_eq!(status, 0, "fixture process must be reaped");
}
fn wait_file(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(3);
    while !path.exists() {
        assert!(Instant::now() < deadline, "fixture did not reach blocked state");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn warm_session_reuses_one_cli_and_process_for_repeated_queries() {
    let temp = Temp(std::env::temp_dir().join(AccountId::generate().unwrap().hex()));
    fs::create_dir(&temp.0).unwrap();
    let exe = fixture(&temp);
    let home = warm_profile(&temp, "a");
    let lifetime = context();
    let cancel = context();
    let mut session = WarmSession::open_with(&home, &lifetime, &cancel, &exe).unwrap();
    let pid = fs::read_to_string(home.join("pid.fixture")).unwrap();
    let process = process_handle(&home);
    for _ in 0..3 {
        let sample = session.query(&cancel).unwrap();
        assert_eq!(
            sample
                .snapshot
                .window(window_kind::FIVE_HOUR)
                .unwrap()
                .remaining,
            73.0
        );
    }
    assert_eq!(
        fs::read_to_string(home.join("pid.fixture")).unwrap(),
        pid,
        "warm queries must not spawn another CLI"
    );
    assert_eq!(event_counts(&temp), (1, 1, 6, 3));
    drop(session);
    assert_dead(process);
}

#[test]
fn warm_session_rejects_owner_change_between_queries() {
    let temp = Temp(std::env::temp_dir().join(AccountId::generate().unwrap().hex()));
    fs::create_dir(&temp.0).unwrap();
    let exe = fixture(&temp);
    let home = warm_profile(&temp, "a");
    let lifetime = context();
    let cancel = context();
    let mut session = WarmSession::open_with(&home, &lifetime, &cancel, &exe).unwrap();
    let process = process_handle(&home);
    session.query(&cancel).unwrap();
    fs::write(home.join("owner.fixture"), "changed@example.invalid").unwrap();
    let error = session.query(&cancel).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Auth);
    assert_eq!(event_counts(&temp).3, 1, "owner change must stop before limits");
    assert_eq!(
        event_counts(&temp).2,
        3,
        "owner change check reads owner before returning"
    );
    drop(session);
    assert_dead(process);
}

#[test]
fn warm_session_query_rejects_changed_or_missing_auth_marker() {
    let temp = Temp(std::env::temp_dir().join(AccountId::generate().unwrap().hex()));
    fs::create_dir(&temp.0).unwrap();
    let exe = fixture(&temp);
    let home = warm_profile(&temp, "a");
    let lifetime = context();
    let cancel = context();
    let mut session = WarmSession::open_with(&home, &lifetime, &cancel, &exe).unwrap();
    let process = process_handle(&home);
    session.query(&cancel).unwrap();
    let marker = home.join("secrets").join("codex_auth.age");
    fs::write(&marker, b"changed synthetic marker with a different length").unwrap();
    let error = session.query(&cancel).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Auth);
    fs::remove_file(&marker).unwrap();
    let error = session.query(&cancel).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Auth);
    assert_eq!(
        event_counts(&temp).3,
        1,
        "auth marker change must stop before limits"
    );
    drop(session);
    assert_dead(process);
}

#[test]
fn warm_session_query_cancel_returns_promptly_and_reaps_process() {
    let temp = Temp(std::env::temp_dir().join(AccountId::generate().unwrap().hex()));
    fs::create_dir(&temp.0).unwrap();
    let exe = fixture(&temp);
    let home = warm_profile(&temp, "a");
    let lifetime = context();
    let cancel = context();
    let mut session = WarmSession::open_with(&home, &lifetime, &cancel, &exe).unwrap();
    let process = process_handle(&home);
    session.query(&cancel).unwrap();
    fs::write(home.join("hang.fixture"), b"").unwrap();
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        let handle = scope.spawn(|| session.query(&cancel));
        wait_file(&home.join("blocked.fixture"));
        cancel.stop_now();
        handle.join().unwrap()
    });
    assert!(result.is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
    drop(session);
    assert_dead(process);
}

#[test]
fn warm_session_crash_is_reported_and_process_reaped() {
    let temp = Temp(std::env::temp_dir().join(AccountId::generate().unwrap().hex()));
    fs::create_dir(&temp.0).unwrap();
    let exe = fixture(&temp);
    let home = warm_profile(&temp, "a");
    let lifetime = context();
    let cancel = context();
    let mut session = WarmSession::open_with(&home, &lifetime, &cancel, &exe).unwrap();
    let process = process_handle(&home);
    session.query(&cancel).unwrap();
    fs::write(home.join("crash.fixture"), b"").unwrap();
    let error = session.query(&cancel).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Internal);
    drop(session);
    assert_dead(process);
}

#[test]
fn warm_session_open_can_be_cancelled_during_initialize() {
    let temp = Temp(std::env::temp_dir().join(AccountId::generate().unwrap().hex()));
    fs::create_dir(&temp.0).unwrap();
    let exe = fixture(&temp);
    let home = warm_profile(&temp, "a");
    fs::write(home.join("hang-init.fixture"), b"").unwrap();
    let lifetime = context();
    let init_cancel = context();
    let started = Instant::now();
    let result = std::thread::scope(|scope| {
        let handle = scope.spawn(|| WarmSession::open_with(&home, &lifetime, &init_cancel, &exe));
        wait_file(&home.join("blocked.fixture"));
        let process = process_handle(&home);
        init_cancel.stop_now();
        let result = handle.join().unwrap();
        assert_dead(process);
        result
    });
    assert!(result.is_err());
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
#[ignore = "真实 RPC 30 秒超时，定向运行"]
fn warm_query_times_out_and_process_is_reaped() {
    let temp = Temp(std::env::temp_dir().join(AccountId::generate().unwrap().hex()));
    fs::create_dir(&temp.0).unwrap();
    let exe = fixture(&temp);
    let home = warm_profile(&temp, "a");
    let lifetime = context();
    let cancel = context();
    let mut session = WarmSession::open_with(&home, &lifetime, &cancel, &exe).unwrap();
    let process = process_handle(&home);
    fs::write(home.join("hang.fixture"), b"").unwrap();
    let started = Instant::now();
    let error = session.query(&cancel).unwrap_err();
    assert_eq!(error.kind, ErrorKind::Timeout);
    assert!(started.elapsed() >= Duration::from_secs(30));
    drop(session);
    assert_dead(process);
}

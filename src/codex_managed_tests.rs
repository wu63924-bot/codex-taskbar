use super::*;
use crate::{accounts::AccountId, managed::Signal, provider::window_kind};
use std::{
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

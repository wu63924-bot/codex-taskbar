use crate::{
    codex::{self, Server},
    diagnostics,
    storage::{self, Cache},
    tray::{UPDATE, View},
};
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::Threading::{CreateEventW, SetEvent, WaitForSingleObject},
    UI::WindowsAndMessaging::PostMessageW,
};

pub struct Control {
    event: usize,
    stop: Arc<AtomicBool>,
    refresh: AtomicBool,
    pub view: Mutex<View>,
}
impl Control {
    pub fn refresh(&self) {
        self.refresh.store(true, Ordering::Release);
        unsafe {
            SetEvent(self.event as HANDLE);
        }
    }
    fn publish(&self, hwnd: usize, view: View) {
        *self.view.lock().unwrap() = view;
        unsafe {
            PostMessageW(hwnd as _, UPDATE, 0, 0);
        }
    }
}
pub struct Worker {
    pub control: Arc<Control>,
    thread: Option<thread::JoinHandle<()>>,
}
impl Worker {
    pub fn start(hwnd: usize) -> Result<Self, String> {
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            return Err("后台事件创建失败".into());
        }
        let control = Arc::new(Control {
            event: event as usize,
            stop: Arc::new(AtomicBool::new(false)),
            refresh: AtomicBool::new(false),
            view: Mutex::new(View::default()),
        });
        let c = control.clone();
        let thread = thread::spawn(move || run(c, hwnd));
        Ok(Self {
            control,
            thread: Some(thread),
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.control.stop.store(true, Ordering::Release);
        unsafe {
            SetEvent(self.control.event as HANDLE);
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        unsafe {
            CloseHandle(self.control.event as HANDLE);
        }
    }
}
fn run(c: Arc<Control>, hwnd: usize) {
    let cache = storage::load::<Cache>("cache.json").filter(|x| x.valid(codex::now()));
    let mut account = cache.as_ref().map(|x| x.account_key.clone());
    let mut view = View {
        snapshot: cache.map(|x| x.snapshot),
        error: None,
        unverified_cache: true,
    };
    view.unverified_cache = view.snapshot.is_some();
    c.publish(hwnd, view.clone());
    let mut server: Option<Server> = None;
    let mut failures = 0;
    let mut deadline = Instant::now();
    let mut last_query = Instant::now() - Duration::from_secs(60);
    let mut last_saved = Instant::now() - Duration::from_secs(60);
    let mut previous_error = None;
    storage::log("monitor_started");
    storage::log(&diagnostics::proxy_summary());
    while !c.stop.load(Ordering::Acquire) {
        if c.refresh.swap(false, Ordering::AcqRel) {
            deadline = Instant::now();
        }
        if Instant::now() >= deadline {
            last_query = Instant::now();
            let result = (|| {
                if server.is_none() {
                    server = Some(Server::start_with_wake(
                        Some(c.event),
                        Some(c.stop.clone()),
                    )?);
                }
                server.as_mut().unwrap().read()
            })();
            match result {
                Ok((snapshot, key)) => {
                    if std::env::args().any(|a| a == "--monitor-smoke") {
                        storage::log(&format!("test_sample fetched_at={}", snapshot.fetched_at));
                    }
                    view = View {
                        snapshot: Some(snapshot.clone()),
                        error: None,
                        unverified_cache: false,
                    };
                    account = Some(key.clone());
                    if last_saved.elapsed() >= Duration::from_secs(60) {
                        if storage::save(
                            "cache.json",
                            &Cache {
                                snapshot,
                                account_key: key,
                            },
                        )
                        .is_err()
                        {
                            storage::log("cache_write_failed");
                        }
                        last_saved = Instant::now();
                    }
                    if previous_error.take().is_some() {
                        storage::log("quota_recovered");
                    }
                    failures = 0;
                    deadline = Instant::now() + Duration::from_secs(60);
                    if let Some(s) = server.as_mut() {
                        s.notified = false;
                    }
                }
                Err(error) => {
                    let switched = server
                        .as_ref()
                        .and_then(|s| s.current_account.as_ref())
                        .zip(account.as_ref())
                        .is_some_and(|(a, b)| a != b);
                    if switched || diagnostics::auth(&error) {
                        view.snapshot = None;
                        view.unverified_cache = false;
                        account = None;
                    }
                    if previous_error.as_ref() != Some(&error) {
                        storage::log(&error);
                        previous_error = Some(error.clone());
                    }
                    view.error = Some(error);
                    let delay = diagnostics::retry(
                        view.error.as_deref().unwrap(),
                        failures,
                        server.as_ref().and_then(|s| s.retry_after),
                    );
                    server = None;
                    deadline = Instant::now() + Duration::from_secs(delay);
                    failures = failures.saturating_add(1);
                    storage::log(&format!(
                        "retry_scheduled failures={failures} delay_seconds={delay} next_at={}",
                        codex::now().saturating_add(delay)
                    ));
                }
            }
            c.publish(hwnd, view.clone());
        }
        if c.stop.load(Ordering::Acquire) {
            break;
        }
        let millis = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(u32::MAX as u128 - 1) as u32;
        unsafe {
            WaitForSingleObject(c.event as HANDLE, millis);
        }
        if let Some(s) = server.as_mut() {
            match s.drain_notifications() {
                Ok(true) => {
                    deadline = deadline.min(
                        (last_query + Duration::from_secs(15))
                            .max(Instant::now() + Duration::from_secs(1)),
                    );
                }
                Ok(false) => {}
                Err(e) => {
                    let delay = diagnostics::retry(&e, failures, None);
                    view.error = Some(e);
                    c.publish(hwnd, view.clone());
                    server = None;
                    deadline = Instant::now() + Duration::from_secs(delay);
                    failures = failures.saturating_add(1);
                    storage::log(&format!(
                        "retry_scheduled failures={failures} delay_seconds={delay} next_at={}",
                        codex::now().saturating_add(delay)
                    ));
                }
            }
        }
    }
    drop(server);
    storage::log("monitor_stopped");
}

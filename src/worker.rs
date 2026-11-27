use crate::{
    codex::{self, CodexProvider},
    diagnostics,
    provider::{ErrorKind, FetchCtx, Provider, ProviderError, QuotaSnapshot},
    storage::{self, Cache},
    tray::{UPDATE, View},
    usage::Snapshot,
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

/// 每个平台独立的调度状态：失败、退避与视图互不影响。
struct Slot {
    provider: Box<dyn Provider>,
    view: View,
    account: Option<String>,
    failures: usize,
    deadline: Instant,
    last_query: Instant,
    last_saved: Instant,
    previous_error: Option<ProviderError>,
}

/// 成功后的调度：60 秒后再查，失败计数清零。
fn schedule_success(slot: &mut Slot, now: Instant) {
    slot.failures = 0;
    slot.deadline = now + Duration::from_secs(60);
}

/// 失败后的调度：结构化分类决定退避，返回本次等待秒数。
fn schedule_failure(slot: &mut Slot, error: &ProviderError, now: Instant) -> u64 {
    let delay = diagnostics::retry(error.kind, slot.failures, error.retry_after);
    slot.failures = slot.failures.saturating_add(1);
    slot.deadline = now + Duration::from_secs(delay);
    delay
}

/// 下一轮唤醒时刻取所有平台中最早的截止时间；某平台退避不会拖住其他平台。
fn next_deadline(slots: &[Slot]) -> Instant {
    slots
        .iter()
        .map(|slot| slot.deadline)
        .min()
        .unwrap_or_else(Instant::now)
}

fn run(c: Arc<Control>, hwnd: usize) {
    let cache = storage::load::<Cache>("cache.json").filter(|x| x.valid(codex::now()));
    let cached = cache.as_ref().map(|x| QuotaSnapshot::from(x.snapshot.clone()));
    let mut slots: Vec<Slot> = vec![Slot {
        provider: Box::new(CodexProvider::new()),
        view: View {
            snapshot: cached.clone(),
            error: None,
            unverified_cache: cached.is_some(),
        },
        account: cache.as_ref().map(|x| x.account_key.clone()),
        failures: 0,
        deadline: Instant::now(),
        last_query: Instant::now() - Duration::from_secs(60),
        last_saved: Instant::now() - Duration::from_secs(60),
        previous_error: None,
    }];
    let ctx = FetchCtx {
        wake: Some(c.event),
        stop: c.stop.clone(),
    };
    let smoke = std::env::args().any(|a| a == "--monitor-smoke");
    storage::log("monitor_started");
    storage::log(&diagnostics::proxy_summary());
    while !c.stop.load(Ordering::Acquire) {
        if c.refresh.swap(false, Ordering::AcqRel) {
            let now = Instant::now();
            for slot in slots.iter_mut() {
                slot.deadline = now;
            }
        }
        let now = Instant::now();
        for slot in slots.iter_mut() {
            if now < slot.deadline {
                continue;
            }
            slot.last_query = Instant::now();
            match slot.provider.fetch(&ctx) {
                Ok(output) => {
                    if smoke {
                        storage::log(&format!("test_sample fetched_at={}", output.snapshot.fetched_at));
                    }
                    slot.view = View {
                        snapshot: Some(output.snapshot.clone()),
                        error: None,
                        unverified_cache: false,
                    };
                    if let Some(key) = output.account_key.clone() {
                        slot.account = Some(key);
                    }
                    if slot.last_saved.elapsed() >= Duration::from_secs(60)
                        && let Some(key) = slot.account.clone()
                    {
                        if storage::save(
                            "cache.json",
                            &Cache {
                                snapshot: Snapshot::from(&output.snapshot),
                                account_key: key,
                            },
                        )
                        .is_err()
                        {
                            storage::log("cache_write_failed");
                        }
                        slot.last_saved = Instant::now();
                    }
                    if slot.previous_error.take().is_some() {
                        storage::log("quota_recovered");
                    }
                    schedule_success(slot, Instant::now());
                    slot.provider.on_success();
                }
                Err(error) => {
                    let current = slot.provider.on_failure(&error);
                    let switched = current
                        .as_ref()
                        .zip(slot.account.as_ref())
                        .is_some_and(|(a, b)| a != b);
                    if switched || error.kind == ErrorKind::Auth {
                        slot.view.snapshot = None;
                        slot.view.unverified_cache = false;
                        slot.account = None;
                    }
                    if slot.previous_error.as_ref() != Some(&error) {
                        storage::log(&error.message);
                        slot.previous_error = Some(error.clone());
                    }
                    slot.view.error = Some(error.message.clone());
                    let delay = schedule_failure(slot, &error, Instant::now());
                    storage::log(&format!(
                        "retry_scheduled failures={} delay_seconds={delay} next_at={}",
                        slot.failures,
                        codex::now().saturating_add(delay)
                    ));
                }
            }
            c.publish(hwnd, slot.view.clone());
        }
        if c.stop.load(Ordering::Acquire) {
            break;
        }
        let millis = next_deadline(&slots)
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(u32::MAX as u128 - 1) as u32;
        unsafe {
            WaitForSingleObject(c.event as HANDLE, millis);
        }
        for slot in slots.iter_mut() {
            match slot.provider.on_wake() {
                Ok(true) => {
                    slot.deadline = slot.deadline.min(
                        (slot.last_query + Duration::from_secs(15))
                            .max(Instant::now() + Duration::from_secs(1)),
                    );
                }
                Ok(false) => {}
                Err(error) => {
                    let _ = slot.provider.on_failure(&error);
                    slot.view.error = Some(error.message.clone());
                    c.publish(hwnd, slot.view.clone());
                    let delay = schedule_failure(slot, &error, Instant::now());
                    storage::log(&format!(
                        "retry_scheduled failures={} delay_seconds={delay} next_at={}",
                        slot.failures,
                        codex::now().saturating_add(delay)
                    ));
                }
            }
        }
    }
    drop(slots);
    storage::log("monitor_stopped");
}

#[cfg(test)]
mod tests {
    use super::*;

    struct MockProvider;
    impl Provider for MockProvider {
        fn id(&self) -> &'static str {
            "mock"
        }
        fn fetch(&mut self, _ctx: &FetchCtx) -> Result<crate::provider::FetchOutput, ProviderError> {
            Err(ProviderError::from_message(ErrorKind::Internal, "未实现"))
        }
    }

    fn slot(deadline: Instant) -> Slot {
        Slot {
            provider: Box::new(MockProvider),
            view: View::default(),
            account: None,
            failures: 0,
            deadline,
            last_query: Instant::now(),
            last_saved: Instant::now(),
            previous_error: None,
        }
    }

    #[test]
    fn failure_backoff_is_per_provider() {
        let start = Instant::now();
        let mut failing = slot(start);
        let healthy_deadline = start + Duration::from_secs(60);
        let healthy = slot(healthy_deadline);
        let error = ProviderError::from_message(ErrorKind::Timeout, "网络超时");
        assert_eq!(schedule_failure(&mut failing, &error, start), 60);
        assert_eq!(schedule_failure(&mut failing, &error, start), 120);
        assert_eq!(schedule_failure(&mut failing, &error, start), 300);
        assert_eq!(failing.failures, 3);
        // 另一个平台的截止时间与失败计数完全不受影响。
        assert_eq!(healthy.deadline, healthy_deadline);
        assert_eq!(healthy.failures, 0);
        assert_eq!(healthy.view.snapshot, None);
    }

    #[test]
    fn auth_and_denied_failures_use_long_backoff() {
        let start = Instant::now();
        let mut slot_state = slot(start);
        for kind in [ErrorKind::Auth, ErrorKind::Denied] {
            let error = ProviderError::from_message(kind, "认证失效");
            assert_eq!(schedule_failure(&mut slot_state, &error, start), 300);
        }
    }

    #[test]
    fn next_deadline_is_the_earliest() {
        let start = Instant::now();
        let later = start + Duration::from_secs(30);
        let earlier = start + Duration::from_secs(5);
        assert_eq!(next_deadline(&[slot(later), slot(earlier)]), earlier);
    }

    #[test]
    fn success_resets_backoff() {
        let start = Instant::now();
        let mut slot_state = slot(start);
        let error = ProviderError::from_message(ErrorKind::Network, "网络连接失败");
        schedule_failure(&mut slot_state, &error, start);
        schedule_success(&mut slot_state, start);
        assert_eq!(slot_state.failures, 0);
        assert_eq!(slot_state.deadline, start + Duration::from_secs(60));
    }
}

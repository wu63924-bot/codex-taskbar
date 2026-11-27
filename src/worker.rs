use crate::{
    codex::{self, CodexProvider},
    diagnostics,
    http,
    opencode::OpencodeProvider,
    provider::{ErrorKind, FetchCtx, Provider, ProviderError},
    storage::{self, Settings},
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

/// 一个平台在界面上的投影；`id` 用于主平台选择与菜单分组，文案由 tray 决定。
#[derive(Clone)]
pub struct PlatformView {
    pub id: &'static str,
    pub view: View,
}

#[derive(Clone, Default)]
pub struct Views {
    pub platforms: Vec<PlatformView>,
}

impl Views {
    pub fn view(&self, id: &str) -> Option<&View> {
        self.platforms
            .iter()
            .find(|platform| platform.id == id)
            .map(|platform| &platform.view)
    }
    pub fn primary(&self, id: &str) -> Option<&View> {
        self.view(id)
            .or_else(|| self.platforms.first().map(|platform| &platform.view))
    }
}

pub struct Control {
    event: usize,
    stop: Arc<AtomicBool>,
    refresh: AtomicBool,
    settings: Arc<Mutex<Settings>>,
    pub views: Mutex<Views>,
}
impl Control {
    pub fn refresh(&self) {
        self.refresh.store(true, Ordering::Release);
        unsafe {
            SetEvent(self.event as HANDLE);
        }
    }
    fn publish(&self, hwnd: usize, views: Views) {
        *self.views.lock().unwrap() = views;
        unsafe {
            PostMessageW(hwnd as _, UPDATE, 0, 0);
        }
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        // 事件句柄随最后一个 Arc<Control> 释放而关闭：detach 的 worker 线程仍持有 Arc，
        // 因此不会出现线程使用已关闭句柄的情况，也不会在 detach 路径泄漏句柄。
        unsafe {
            CloseHandle(self.event as HANDLE);
        }
    }
}
pub struct Worker {
    pub control: Arc<Control>,
    thread: Option<thread::JoinHandle<()>>,
    done: std::sync::mpsc::Receiver<()>,
}
impl Worker {
    pub fn start(hwnd: usize, settings: Arc<Mutex<Settings>>) -> Result<Self, String> {
        let event = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if event.is_null() {
            return Err("后台事件创建失败".into());
        }
        let control = Arc::new(Control {
            event: event as usize,
            stop: Arc::new(AtomicBool::new(false)),
            refresh: AtomicBool::new(false),
            settings,
            views: Mutex::new(Views::default()),
        });
        let c = control.clone();
        let (done, finished) = std::sync::mpsc::channel();
        let thread = thread::spawn(move || {
            run(c, hwnd);
            let _ = done.send(());
        });
        Ok(Self {
            control,
            thread: Some(thread),
            done: finished,
        })
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        self.control.stop.store(true, Ordering::Release);
        unsafe {
            SetEvent(self.control.event as HANDLE);
        }
        // 有限等待：Provider 可能正处于同步 HTTPS 调用中，不能让退出被网络超时拖延。
        if self.done.recv_timeout(Duration::from_millis(200)).is_err() {
            // 线程仍在运行：detach。事件句柄由 Control 的最后一个 Arc 关闭，此处不得提前关闭。
            self.thread = None;
            return;
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// 平台是否参与调度的判定来源，避免 worker 出现平台专属分支。
#[derive(Clone, Copy)]
enum Activation {
    Always,
    Setting(fn(&Settings) -> bool),
}

fn opencode_enabled(settings: &Settings) -> bool {
    settings.opencode_enabled
}

/// 每个平台独立的调度状态：失败、退避与视图互不影响。
struct Slot {
    id: &'static str,
    provider: Box<dyn Provider>,
    activation: Activation,
    active: bool,
    view: View,
    account: Option<String>,
    failures: usize,
    deadline: Instant,
    last_query: Instant,
    last_saved: Instant,
    previous_error: Option<ProviderError>,
}

impl Slot {
    fn is_active(&self, settings: &Settings) -> bool {
        match self.activation {
            Activation::Always => true,
            Activation::Setting(check) => check(settings),
        }
    }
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

/// 是否到点查询；禁用平台永不到点。
fn should_fetch(slot: &Slot, now: Instant) -> bool {
    slot.active && now >= slot.deadline
}

/// 同步启用状态：刚启用时立即查询并清零失败计数，禁用时停止调度。
fn apply_activation(slot: &mut Slot, settings: &Settings, now: Instant) {
    let active = slot.is_active(settings);
    if active && !slot.active {
        slot.deadline = now;
        slot.failures = 0;
    }
    slot.active = active;
}

/// 下一轮唤醒时刻取所有启用平台中最早的截止时间；无启用平台时返回 None。
fn next_deadline(slots: &[Slot]) -> Option<Instant> {
    slots
        .iter()
        .filter(|slot| slot.active)
        .map(|slot| slot.deadline)
        .min()
}

fn views_of(slots: &[Slot]) -> Views {
    Views {
        platforms: slots
            .iter()
            .filter(|slot| slot.active)
            .map(|slot| PlatformView {
                id: slot.id,
                view: slot.view.clone(),
            })
            .collect(),
    }
}

/// 构造平台槽：先读该平台自己的缓存，供首个查询完成前展示。
fn new_slot(
    id: &'static str,
    mut provider: Box<dyn Provider>,
    activation: Activation,
    now: u64,
) -> Slot {
    let cached = provider.load_cache(now);
    let snapshot = cached.as_ref().map(|(snapshot, _)| snapshot.clone());
    Slot {
        id,
        provider,
        activation,
        active: true,
        view: View {
            snapshot: snapshot.clone(),
            error: None,
            unverified_cache: snapshot.is_some(),
        },
        account: cached.map(|(_, account)| account),
        failures: 0,
        deadline: Instant::now(),
        last_query: Instant::now() - Duration::from_secs(60),
        last_saved: Instant::now() - Duration::from_secs(60),
        previous_error: None,
    }
}

fn run(c: Arc<Control>, hwnd: usize) {
    let now = codex::now();
    let mut slots: Vec<Slot> = vec![
        new_slot(
            "codex",
            Box::new(CodexProvider::new()),
            Activation::Always,
            now,
        ),
        new_slot(
            "opencode",
            Box::new(OpencodeProvider::new()),
            Activation::Setting(opencode_enabled),
            now,
        ),
    ];
    let ctx = FetchCtx {
        wake: Some(c.event),
        stop: c.stop.clone(),
    };
    let smoke = std::env::args().any(|a| a == "--monitor-smoke");
    storage::log("monitor_started");
    storage::log(&diagnostics::proxy_summary());
    storage::log(&format!("proxy_source={}", http::proxy_source()));
    while !c.stop.load(Ordering::Acquire) {
        if c.refresh.swap(false, Ordering::AcqRel) {
            let now = Instant::now();
            for slot in slots.iter_mut() {
                if slot.active {
                    slot.deadline = now;
                }
            }
        }
        let settings = c.settings.lock().unwrap().clone();
        let now = Instant::now();
        for slot in slots.iter_mut() {
            apply_activation(slot, &settings, now);
            if !should_fetch(slot, now) {
                continue;
            }
            slot.last_query = Instant::now();
            match slot.provider.fetch(&ctx) {
                Ok(output) => {
                    if smoke {
                        storage::log(&format!(
                            "test_sample id={} fetched_at={}",
                            slot.id, output.snapshot.fetched_at
                        ));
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
                        && !slot.provider.save_cache(&output.snapshot, &key)
                    {
                        storage::log("cache_write_failed");
                    }
                    if slot.last_saved.elapsed() >= Duration::from_secs(60) {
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
        }
        c.publish(hwnd, views_of(&slots));
        if c.stop.load(Ordering::Acquire) {
            break;
        }
        let millis = next_deadline(&slots)
            .map(|deadline| deadline.saturating_duration_since(Instant::now()))
            .unwrap_or(Duration::from_secs(60))
            .as_millis()
            .min(u32::MAX as u128 - 1) as u32;
        unsafe {
            WaitForSingleObject(c.event as HANDLE, millis);
        }
        for slot in slots.iter_mut() {
            if !slot.active {
                continue;
            }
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
    c.publish(hwnd, views_of(&slots));
    drop(slots);
    storage::log("monitor_stopped");
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::{FetchOutput, QuotaSnapshot};
    use std::cell::RefCell;
    use std::rc::Rc;

    struct Mock {
        calls: Rc<RefCell<usize>>,
        result: Result<(), ProviderError>,
    }
    impl Provider for Mock {
        fn id(&self) -> &'static str {
            "mock"
        }
        fn fetch(&mut self, _ctx: &FetchCtx) -> Result<FetchOutput, ProviderError> {
            *self.calls.borrow_mut() += 1;
            self.result.as_ref().map_err(|error| error.clone())?;
            Ok(FetchOutput {
                snapshot: QuotaSnapshot {
                    windows: vec![],
                    reset_count: None,
                    reset_details: vec![],
                    fetched_at: 1,
                },
                account_key: Some("0123456789abcdef".into()),
            })
        }
        fn load_cache(&mut self, _now: u64) -> Option<(QuotaSnapshot, String)> {
            None
        }
        fn save_cache(&mut self, _snapshot: &QuotaSnapshot, _account_key: &str) -> bool {
            true
        }
    }

    fn slot(id: &'static str, calls: Rc<RefCell<usize>>, deadline: Instant) -> Slot {
        Slot {
            id,
            provider: Box::new(Mock {
                calls,
                result: Ok(()),
            }),
            activation: Activation::Always,
            active: true,
            view: View::default(),
            account: None,
            failures: 0,
            deadline,
            last_query: Instant::now(),
            last_saved: Instant::now(),
            previous_error: None,
        }
    }

    fn failing_slot(deadline: Instant) -> Slot {
        let mut state = slot("failing", Rc::new(RefCell::new(0)), deadline);
        state.provider = Box::new(Mock {
            calls: Rc::new(RefCell::new(0)),
            result: Err(ProviderError::from_message(ErrorKind::Timeout, "网络超时")),
        });
        state
    }

    #[test]
    fn failure_backoff_is_per_provider() {
        let start = Instant::now();
        let mut failing = failing_slot(start);
        let healthy_deadline = start + Duration::from_secs(60);
        let healthy = slot("healthy", Rc::new(RefCell::new(0)), healthy_deadline);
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
        let mut state = slot("mock", Rc::new(RefCell::new(0)), start);
        for kind in [ErrorKind::Auth, ErrorKind::Denied] {
            let error = ProviderError::from_message(kind, "认证失效");
            assert_eq!(schedule_failure(&mut state, &error, start), 300);
        }
    }

    #[test]
    fn next_deadline_is_the_earliest_active() {
        let start = Instant::now();
        let later = start + Duration::from_secs(30);
        let earlier = start + Duration::from_secs(5);
        let mut disabled = slot("disabled", Rc::new(RefCell::new(0)), start);
        disabled.active = false;
        assert_eq!(
            next_deadline(&[slot("a", Rc::new(RefCell::new(0)), later), slot("b", Rc::new(RefCell::new(0)), earlier), disabled]),
            Some(earlier)
        );
    }

    #[test]
    fn success_resets_backoff() {
        let start = Instant::now();
        let mut state = slot("mock", Rc::new(RefCell::new(0)), start);
        let error = ProviderError::from_message(ErrorKind::Network, "网络连接失败");
        schedule_failure(&mut state, &error, start);
        schedule_success(&mut state, start);
        assert_eq!(state.failures, 0);
        assert_eq!(state.deadline, start + Duration::from_secs(60));
    }

    #[test]
    fn disabled_platform_never_fetches() {
        let start = Instant::now();
        let mut state = slot("mock", Rc::new(RefCell::new(0)), start);
        state.active = false;
        assert!(!should_fetch(&state, start));
        assert_eq!(next_deadline(&[state]), None);
    }

    #[test]
    fn two_platform_failure_isolation() {
        let start = Instant::now();
        let calls_b = Rc::new(RefCell::new(0));
        let mut a = failing_slot(start);
        a.id = "a";
        let mut b = slot("b", calls_b.clone(), start);
        b.deadline = start + Duration::from_secs(60);
        // A 连续失败 5 次：每次都在自己的退避到点后重试。
        let error = ProviderError::from_message(ErrorKind::Network, "网络连接失败");
        let mut now = start;
        for _ in 0..5 {
            assert!(should_fetch(&a, now));
            schedule_failure(&mut a, &error, now);
            now = a.deadline;
        }
        assert_eq!(a.failures, 5);
        // B 的截止时间、失败计数与查询次数都不受 A 影响。
        assert!(!should_fetch(&b, start));
        assert_eq!(*calls_b.borrow(), 0);
        assert_eq!(b.deadline, start + Duration::from_secs(60));
        assert_eq!(b.failures, 0);
        assert_eq!(b.view.snapshot, None);
        // 到点后才轮到 B，期间 A 的退避已经拉长。
        assert!(should_fetch(&b, start + Duration::from_secs(60)));
        assert_eq!(a.deadline, now);
        // 另一个平台的启用态判定与自身计数无关。
        // A 的退避已拉长到 300 秒，B 仍按自己的 60 秒节奏，两者互不影响。
        assert!(a.deadline > b.deadline);
        assert!(b.is_active(&Settings::default()));
    }

    #[test]
    fn activation_flag_follows_settings() {
        let start = Instant::now();
        let mut state = slot("mock", Rc::new(RefCell::new(0)), start);
        state.activation = Activation::Setting(opencode_enabled);
        let mut settings = Settings::default();
        assert!(!state.is_active(&settings));
        settings.opencode_enabled = true;
        assert!(state.is_active(&settings));
    }

    #[test]
    fn enabling_a_platform_schedules_immediate_query() {
        let start = Instant::now();
        let mut state = slot("mock", Rc::new(RefCell::new(0)), start + Duration::from_secs(300));
        state.activation = Activation::Setting(opencode_enabled);
        state.active = false;
        state.failures = 3;
        let mut settings = Settings::default();
        apply_activation(&mut state, &settings, start);
        assert!(!state.active);
        assert!(!should_fetch(&state, start));
        // 启用瞬间：立即到点、失败计数清零。
        settings.opencode_enabled = true;
        apply_activation(&mut state, &settings, start);
        assert!(state.active);
        assert_eq!(state.failures, 0);
        assert!(should_fetch(&state, start));
    }

    #[test]
    fn views_only_include_active_platforms() {
        let start = Instant::now();
        let mut a = slot("a", Rc::new(RefCell::new(0)), start);
        let mut b = slot("b", Rc::new(RefCell::new(0)), start);
        b.active = false;
        a.view.error = Some("x".into());
        let views = views_of(&[a, b]);
        assert_eq!(views.platforms.len(), 1);
        assert_eq!(views.platforms[0].id, "a");
        assert_eq!(views.primary("missing").unwrap().error.as_deref(), Some("x"));
    }
}

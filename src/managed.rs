//! 托管账户生命周期；浏览器等待线程不执行额度 RPC。
use crate::{
    accounts::{
        AccountBook, AccountConfig, AccountId, AccountRuntime, AccountStore, Icon, Presentation,
        QueryTicket, Stamp,
    },
    codex::{
        self,
        managed::{self, Sample, WarmSession},
    },
    diagnostics,
    provider::{ErrorKind, FetchCtx, ProviderError, QuotaSnapshot},
    storage,
};
use std::{
    collections::BTreeMap,
    fs,
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::Threading::{CreateEventW, SetEvent},
};

const PERIOD: Duration = Duration::from_secs(60);
const PERIOD_ACTIVE: Duration = Duration::from_secs(30);
const ACTIVITY_WINDOW: Duration = Duration::from_secs(60);
const WARM_IDLE: Duration = Duration::from_secs(120);
const WARM_MAX_AGE: Duration = Duration::from_secs(30 * 60);
const LOGIN_WINDOW: Duration = Duration::from_secs(300);
const STORAGE_ERROR: &str = "无法保存托管账户设置";

pub struct Signal(usize);
impl Signal {
    pub fn new() -> Result<Self, &'static str> {
        let handle = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if handle.is_null() {
            return Err("后台事件创建失败");
        }
        Ok(Self(handle as usize))
    }
    pub fn raw(&self) -> usize {
        self.0
    }
    pub fn set(&self) {
        unsafe {
            SetEvent(self.0 as HANDLE);
        }
    }
}
impl Drop for Signal {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.0 as HANDLE);
        }
    }
}

struct Cancel {
    stop: Arc<AtomicBool>,
    signal: Signal,
}
impl Cancel {
    fn new() -> Result<Arc<Self>, &'static str> {
        Ok(Arc::new(Self {
            stop: Arc::new(AtomicBool::new(false)),
            signal: Signal::new()?,
        }))
    }
    fn ctx(&self) -> FetchCtx {
        FetchCtx {
            wake: Some(self.signal.raw()),
            stop: self.stop.clone(),
        }
    }
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }
    fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.signal.set();
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Phase {
    Browser,
    Ready,
    Checking,
}
struct Attempt {
    home: AccountId,
    previous: Option<AccountConfig>,
    cancel: Arc<Cancel>,
    phase: Phase,
}
struct Schedule {
    due: Instant,
    failures: usize,
    error: Option<&'static str>,
    owner: Option<u64>,
    auth_lost: bool,
}
impl Schedule {
    fn new(due: Instant) -> Self {
        Self {
            due,
            failures: 0,
            error: None,
            owner: None,
            auth_lost: false,
        }
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct WarmTarget {
    account: AccountId,
    home: AccountId,
    stamp: Stamp,
    epoch: u64,
}
impl WarmTarget {
    fn retire_reason(
        self,
        current: Option<Self>,
        age: Duration,
        idle: Duration,
    ) -> Option<&'static str> {
        let Some(current) = current else {
            return Some("stamp");
        };
        if current != self {
            return Some("stamp");
        }
        if age >= WARM_MAX_AGE {
            return Some("max_age");
        }
        if idle >= WARM_IDLE {
            return Some("idle");
        }
        None
    }
}
/// 仅由托管 worker 持有；同一时刻最多一个已初始化 CLI 会话。
#[derive(Default)]
pub struct WarmSlot {
    current: Option<(WarmTarget, WarmSession)>,
}
impl WarmSlot {
    pub fn deadline(&self) -> Option<Instant> {
        let (_, session) = self.current.as_ref()?;
        Some((session.last_used() + WARM_IDLE).min(session.opened_at() + WARM_MAX_AGE))
    }
}
struct State {
    book: AccountBook,
    runtime: AccountRuntime,
    schedules: BTreeMap<AccountId, Schedule>,
    cursor: Option<AccountId>,
    attempt: Option<Attempt>,
    query: Option<(AccountId, Arc<Cancel>)>,
    notice: Option<&'static str>,
    closed: bool,
    warm_enabled: bool,
    warm_account: Option<AccountId>,
    auth_epoch: u64,
    last_activity: Option<Instant>,
}
impl State {
    fn new(book: AccountBook, now: Instant) -> Self {
        let schedules = book
            .accounts()
            .iter()
            .filter(|a| a.managed_home().is_some())
            .map(|a| (a.id(), Schedule::new(now)))
            .collect();
        Self {
            book,
            runtime: AccountRuntime::default(),
            schedules,
            cursor: None,
            attempt: None,
            query: None,
            notice: None,
            closed: false,
            warm_enabled: false,
            warm_account: None,
            auth_epoch: 0,
            last_activity: None,
        }
    }
    fn warm_target(&self) -> Option<WarmTarget> {
        if !self.warm_enabled || self.closed || self.attempt.is_some() {
            return None;
        }
        let account = self.warm_account?;
        let config = self.book.get(account)?;
        let home = config.managed_home()?;
        if !config.monitoring() {
            return None;
        }
        let row = self.schedules.get(&account)?;
        if row.auth_lost {
            return None;
        }
        Some(WarmTarget {
            account,
            home,
            stamp: config.stamp(),
            epoch: self.auth_epoch,
        })
    }
    fn warm_selected(&self, id: AccountId) -> bool {
        self.warm_enabled
            && self.attempt.is_none()
            && self.warm_account == Some(id)
            && self.book.get(id).is_some_and(|a| a.monitoring())
            && self
                .schedules
                .get(&id)
                .is_some_and(|row| !row.auth_lost)
    }
    fn is_active(&self, now: Instant) -> bool {
        self.last_activity
            .is_some_and(|last| now.saturating_duration_since(last) < ACTIVITY_WINDOW)
    }
    fn next_account(&self, now: Instant) -> Option<(AccountId, AccountId)> {
        let accounts = self.book.accounts();
        let start = self
            .cursor
            .and_then(|id| accounts.iter().position(|a| a.id() == id))
            .map_or(0, |i| i + 1);
        accounts
            .iter()
            .cycle()
            .skip(start)
            .take(accounts.len())
            .find_map(|a| {
                let home = a.managed_home()?;
                let s = self.schedules.get(&a.id())?;
                (a.monitoring() && !s.auth_lost && s.due <= now).then_some((a.id(), home))
            })
    }
    fn cancel_attempt(&mut self) {
        if let Some(attempt) = &self.attempt {
            attempt.cancel.stop();
            if attempt.phase == Phase::Ready {
                self.attempt = None;
            }
            self.notice = Some("已取消连接");
        }
    }
    fn accept(
        &mut self,
        store: &AccountStore,
        id: AccountId,
        home: AccountId,
        ticket: QueryTicket,
        sample: Sample,
        period: Duration,
    ) {
        let now = codex::now();
        if self
            .runtime
            .accept(&self.book, ticket, home.local_owner(), sample.snapshot, now)
        {
            if self.runtime.persist(&self.book, store, id, now).is_err() {
                storage::log("managed_cache_write_failed");
            }
            if let Some(s) = self.schedules.get_mut(&id) {
                *s = Schedule {
                    owner: Some(sample.owner),
                    ..Schedule::new(Instant::now() + period)
                };
            }
        } else if let Some(s) = self.schedules.get_mut(&id) {
            s.due = Instant::now() + PERIOD;
            s.error = Some("额度结果不可用");
        }
    }
}

pub struct AccountView {
    pub id: AccountId,
    pub name: String,
    pub icon: Icon,
    pub color: Option<u32>,
    pub visible: bool,
    pub windows: Vec<String>,
    pub managed: bool,
    pub monitoring: bool,
    pub status: &'static str,
    pub updated_at: Option<i64>,
    pub snapshot: Option<QuotaSnapshot>,
}
#[derive(Default)]
pub struct Menu {
    pub pending: bool,
    pub notice: Option<&'static str>,
    pub accounts: Vec<AccountView>,
}

/// 显式“不显示任何额度窗口”的持久化标记：空列表在旧配置里表示“未设置过”，
/// 运行时按 5h 兼容；用户主动取消全部勾选必须与它区分开。
const NO_WINDOW: &str = "none";

/// 语义：磁盘空列表表示“旧配置未设置过”，运行态兼容为 5h；`none` 是用户显式全不选的标记。
/// 两者必须区分，否则用户取消全部勾选后会被误判成 5h。
fn presentation_windows(presentation: &Presentation) -> Vec<String> {
    if presentation.windows.is_empty() {
        return vec![crate::provider::window_kind::FIVE_HOUR.into()];
    }
    presentation
        .windows
        .iter()
        .filter(|kind| kind.as_str() != NO_WINDOW)
        .cloned()
        .collect()
}

pub struct Monitor {
    store: AccountStore,
    homes: PathBuf,
    wake: Arc<Signal>,
    state: Mutex<State>,
    lifecycle_stop: Arc<AtomicBool>,
    interrupt: AtomicBool,
    #[cfg(test)]
    test_cli: Mutex<Option<PathBuf>>,
}
#[derive(Clone, Copy)]
pub enum Change {
    Pause,
    Resume,
    Disconnect,
}
enum Work {
    Verify(AccountId, Arc<Cancel>),
    Query(AccountId, AccountId, QueryTicket, Arc<Cancel>),
}
impl Monitor {
    pub fn new(dir: &Path, wake: Arc<Signal>) -> Option<Arc<Self>> {
        let store = AccountStore::new(dir);
        let book = store.load_or_migrate().ok()?;
        let homes = std::path::absolute(dir).ok()?.join("codex-accounts");
        Some(Arc::new(Self {
            store,
            homes,
            wake,
            state: Mutex::new(State::new(book, Instant::now())),
            lifecycle_stop: Arc::new(AtomicBool::new(false)),
            interrupt: AtomicBool::new(false),
            #[cfg(test)]
            test_cli: Mutex::new(None),
        }))
    }
    pub fn configure(&self, enabled: bool, account: Option<AccountId>) {
        let mut s = self.state.lock().unwrap();
        s.warm_enabled = enabled;
        s.warm_account = account;
    }
    fn invalidate_auth_binding(&self, state: &mut State) {
        state.auth_epoch = state.auth_epoch.wrapping_add(1);
        if let Some((_, active)) = &state.query {
            active.stop();
        }
        self.wake.set();
    }
    pub fn warm_target(&self) -> Option<WarmTarget> {
        self.state.lock().unwrap().warm_target()
    }
    /// 指定账户是否仍是当前账户簿中的受管账户；暂停/认证失效不等于指定失效。
    pub fn warm_designation_known(&self, account: Option<AccountId>) -> bool {
        account.is_some_and(|id| {
            self.state
                .lock()
                .unwrap()
                .book
                .get(id)
                .is_some_and(|a| a.managed_home().is_some())
        })
    }
    #[cfg(test)]
    pub fn active(&self, now: Instant) -> bool {
        self.state.lock().unwrap().is_active(now)
    }
    pub fn note_activity(&self, now: Instant) {
        let mut s = self.state.lock().unwrap();
        let was_active = s
            .last_activity
            .is_some_and(|last| now.saturating_duration_since(last) < ACTIVITY_WINDOW);
        s.last_activity = Some(now);
        let mut pulled = false;
        if !was_active
            && !s.closed
            && let Some(target) = s.warm_target()
            && let Some(row) = s.schedules.get_mut(&target.account)
            && row.failures == 0
            && !row.auth_lost
        {
            let candidate = now + PERIOD_ACTIVE;
            if row.due > candidate {
                row.due = candidate;
                pulled = true;
            }
        }
        drop(s);
        if pulled {
            self.wake.set();
        }
    }
    pub fn interrupt(&self) {
        self.interrupt.store(true, Ordering::Release);
        self.wake.set();
    }
    #[cfg(test)]
    fn set_test_cli(&self, path: PathBuf) {
        *self.test_cli.lock().unwrap() = Some(path);
    }
    pub fn menu(&self) -> Menu {
        let s = self.state.lock().unwrap();
        Menu {
            pending: s.attempt.is_some(),
            notice: s.notice,
            accounts: s
                .book
                .accounts()
                .iter()
                .filter_map(|a| {
                    let schedule = s.schedules.get(&a.id())?;
                    let snapshot = s.runtime.snapshot(&s.book, a.id(), codex::now()).cloned();
                    let status = if !a.monitoring() {
                        "已暂停"
                    } else if let Some(error) = schedule.error {
                        error
                    } else if snapshot.is_some() {
                        "监控中"
                    } else {
                        "等待验证额度"
                    };
                    Some(AccountView {
                        id: a.id(),
                        name: a.presentation().name.clone(),
                        icon: a.presentation().icon,
                        color: a.presentation().color,
                        visible: a.presentation().visible,
                        windows: presentation_windows(a.presentation()),
                        managed: true,
                        monitoring: a.monitoring(),
                        status,
                        updated_at: snapshot.as_ref().map(|s| s.fetched_at as i64),
                        snapshot,
                    })
                })
                .collect(),
        }
    }
    pub fn connect(self: &Arc<Self>, id: Option<AccountId>) -> Result<(), &'static str> {
        self.connect_with(id, open_browser, LOGIN_WINDOW)
    }
    fn connect_with(
        self: &Arc<Self>,
        id: Option<AccountId>,
        browser: impl FnOnce(&str) -> bool + Send + 'static,
        window: Duration,
    ) -> Result<(), &'static str> {
        let mut state = self.state.lock().unwrap();
        if state.closed || state.attempt.is_some() {
            return Err("已有连接操作正在进行");
        }
        let previous = id
            .map(|id| {
                state
                    .book
                    .get(id)
                    .filter(|a| a.managed_home().is_some())
                    .cloned()
                    .ok_or("账户不存在")
            })
            .transpose()?;
        let home = AccountId::generate()?;
        let cancel = Cancel::new()?;
        let path = self.homes.join(home.hex());
        // 每次尝试使用未曾存在的目录；成功后沿用此路径，不重命名/复用。
        fs::create_dir_all(&self.homes).map_err(|_| STORAGE_ERROR)?;
        if !fs::symlink_metadata(&self.homes)
            .is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
        {
            return Err(STORAGE_ERROR);
        }
        fs::create_dir(&path).map_err(|_| STORAGE_ERROR)?;
        state.attempt = Some(Attempt {
            home,
            previous,
            cancel: cancel.clone(),
            phase: Phase::Browser,
        });
        state.notice = Some("等待浏览器认证");
        self.invalidate_auth_binding(&mut state);
        let monitor = self.clone();
        if thread::Builder::new()
            .name("codex-login".into())
            .spawn(move || {
                let result = managed::login(&path, &cancel.ctx(), window, browser);
                monitor.login_done(home, result);
            })
            .is_err()
        {
            state.attempt = None;
            state.notice = None;
            return Err("无法启动登录线程");
        }
        Ok(())
    }
    fn login_done(&self, home: AccountId, result: Result<(), ProviderError>) {
        let mut s = self.state.lock().unwrap();
        let Some(attempt) = s
            .attempt
            .as_mut()
            .filter(|a| a.home == home && a.phase == Phase::Browser)
        else {
            return;
        };
        if attempt.cancel.stopped() {
            s.attempt = None;
        } else if result.is_ok() {
            attempt.phase = Phase::Ready;
            s.notice = Some("正在验证账户额度");
        } else {
            s.attempt = None;
            s.notice = Some(if result.is_err_and(|e| e.kind == ErrorKind::Timeout) {
                "认证已超时，请重试"
            } else {
                "认证失败，账户绑定未变更"
            });
        }
        self.wake.set();
    }
    pub fn cancel(&self) {
        self.state.lock().unwrap().cancel_attempt();
        self.wake.set();
    }
    pub fn shutdown(&self) {
        self.lifecycle_stop.store(true, Ordering::Release);
        let mut s = self.state.lock().unwrap();
        s.closed = true;
        s.cancel_attempt();
        if let Some((_, cancel)) = &s.query {
            cancel.stop();
        }
        self.wake.set();
    }
    /// 手动刷新：把未处于退避的托管账户提前到本轮，语义同“恢复监控”的立即到点。
    /// 失败中的账户保留原退避，避免刷新按钮绕过认证/限流等待。
    pub fn refresh(&self) {
        let mut s = self.state.lock().unwrap();
        if s.closed {
            return;
        }
        let now = Instant::now();
        for schedule in s.schedules.values_mut() {
            if schedule.failures == 0 {
                schedule.due = now;
            }
        }
        self.wake.set();
    }
    pub fn change(&self, id: AccountId, action: Change) -> Result<(), &'static str> {
        let mut s = self.state.lock().unwrap();
        s.book = self.store.update(|b| {
            b.get(id)
                .filter(|a| a.managed_home().is_some())
                .ok_or("账户不存在")?;
            match action {
                Change::Disconnect => b.remove(id)?,
                Change::Pause => b.set_monitoring(id, false)?,
                Change::Resume => b.set_monitoring(id, true)?,
            }
            Ok(b.clone())
        })?;
        if let Some((active, cancel)) = &s.query
            && *active == id
        {
            cancel.stop();
        }
        if s.attempt
            .as_ref()
            .and_then(|a| a.previous.as_ref())
            .is_some_and(|a| a.id() == id)
        {
            s.cancel_attempt();
        }
        s.runtime.forget(id);
        if matches!(action, Change::Disconnect) {
            s.schedules.remove(&id);
        }
        if let Some(schedule) = s.schedules.get_mut(&id)
            && matches!(action, Change::Resume)
            && schedule.failures == 0
        {
            schedule.due = Instant::now();
        }
        self.wake.set();
        Ok(())
    }
    /// 仅托管账户供管理界面展示；旧默认槽记录留在磁盘但不作为管理入口。
    pub fn accounts(&self) -> Vec<AccountView> {
        let s = self.state.lock().unwrap();
        let now = codex::now();
        s.book
            .accounts()
            .iter()
            .filter(|a| a.managed_home().is_some())
            .map(|a| {
                let snapshot = s.runtime.snapshot(&s.book, a.id(), now).cloned();
                let status = if !a.monitoring() {
                    "已暂停"
                } else if let Some(error) = s.schedules.get(&a.id()).and_then(|r| r.error) {
                    error
                } else if snapshot.is_some() {
                    "监控中"
                } else {
                    "等待验证额度"
                };
                AccountView {
                    id: a.id(),
                    name: a.presentation().name.clone(),
                    icon: a.presentation().icon,
                    color: a.presentation().color,
                    visible: a.presentation().visible,
                    windows: presentation_windows(a.presentation()),
                    managed: true,
                    monitoring: a.monitoring(),
                    status,
                    updated_at: snapshot.as_ref().map(|s| s.fetched_at as i64),
                    snapshot,
                }
            })
            .collect()
    }
    fn edit_display(
        &self,
        id: AccountId,
        edit: impl FnOnce(&mut Presentation),
    ) -> Result<(), &'static str> {
        let mut s = self.state.lock().unwrap();
        s.book = self.store.update(|b| {
            b.get(id)
                .filter(|a| a.managed_home().is_some())
                .ok_or("账户不存在")?;
            b.edit(id, edit)?;
            Ok(b.clone())
        })?;
        self.wake.set();
        Ok(())
    }
    /// 显示属性变更不改变认证绑定、代次与已核验快照。
    pub fn rename(&self, id: AccountId, name: &str) -> Result<(), &'static str> {
        self.edit_display(id, |p| p.name = name.to_string())
    }
    pub fn set_icon(&self, id: AccountId, icon: Icon) -> Result<(), &'static str> {
        self.edit_display(id, |p| p.icon = icon)
    }
    pub fn set_color(&self, id: AccountId, color: Option<u32>) -> Result<(), &'static str> {
        self.edit_display(id, |p| p.color = color)
    }
    pub fn set_visible(&self, id: AccountId, visible: bool) -> Result<(), &'static str> {
        self.edit_display(id, |p| p.visible = visible)
    }
    pub fn set_windows(&self, id: AccountId, windows: Vec<String>) -> Result<(), &'static str> {
        let mut unique = std::collections::BTreeSet::new();
        if windows.len() > 2
            || windows.iter().any(|kind| {
                !matches!(
                    kind.as_str(),
                    crate::provider::window_kind::FIVE_HOUR
                        | crate::provider::window_kind::WEEKLY
                ) || !unique.insert(kind.as_str())
            })
        {
            return Err("额度窗口选择无效");
        }
        // 全部取消勾选要留下显式标记，否则会与“旧配置未设置过”混成同一种空列表。
        let stored = if windows.is_empty() {
            vec![NO_WINDOW.to_string()]
        } else {
            windows
        };
        self.edit_display(id, |presentation| presentation.windows = stored)
    }
    pub fn move_account(&self, id: AccountId, delta: i32) -> Result<(), &'static str> {
        let mut s = self.state.lock().unwrap();
        s.book = self.store.update(|b| {
            b.get(id)
                .filter(|a| a.managed_home().is_some())
                .ok_or("账户不存在")?;
            let index = b
                .accounts()
                .iter()
                .position(|a| a.id() == id)
                .ok_or("账户不存在")?;
            let last = b.accounts().len() as i64 - 1;
            let target = (index as i64 + i64::from(delta)).clamp(0, last) as usize;
            b.move_to(id, target)?;
            Ok(b.clone())
        })?;
        self.wake.set();
        Ok(())
    }
    pub fn deadline(&self) -> Option<Instant> {
        let s = self.state.lock().unwrap();
        if s.attempt.as_ref().is_some_and(|a| a.phase == Phase::Ready) {
            return Some(Instant::now());
        }
        s.book
            .accounts()
            .iter()
            .filter(|a| a.monitoring())
            .filter_map(|a| s.schedules.get(&a.id()))
            .filter(|row| !row.auth_lost)
            .map(|row| row.due)
            .min()
    }
    fn take_work(&self) -> Option<Work> {
        let mut s = self.state.lock().unwrap();
        if s.closed || s.query.is_some() {
            return None;
        }
        if let Some(attempt) = s.attempt.as_mut() {
            if attempt.phase == Phase::Checking {
                return None;
            }
            if attempt.phase == Phase::Ready {
                attempt.phase = Phase::Checking;
                return Some(Work::Verify(attempt.home, attempt.cancel.clone()));
            }
        }
        let (id, home) = s.next_account(Instant::now())?;
        s.cursor = Some(id);
        let cancel = Cancel::new().ok();
        let State { runtime, book, .. } = &mut *s;
        let current = book.get(id).is_some_and(|a| self.store.current(a));
        let ticket = if cancel.is_some() && current {
            runtime.begin(book, id)
        } else {
            None
        };
        if let (Some(cancel), Some(ticket)) = (cancel, ticket) {
            s.query = Some((id, cancel.clone()));
            Some(Work::Query(id, home, ticket, cancel))
        } else {
            s.schedules.get_mut(&id)?.due = Instant::now() + PERIOD;
            None
        }
    }
    /// 仅采集 worker 调用：每轮一个工作，登录等待不进入此路径。
    /// 暖槽由 worker 独占；UI 线程只修改共享状态并取消当前请求。
    pub fn step(&self, warm: &mut WarmSlot) {
        if self.interrupt.swap(false, Ordering::AcqRel) && warm.current.take().is_some() {
            log_warm("warm_session_retired reason=resume");
        }
        self.reconcile(warm, Instant::now());
        match self.take_work() {
            Some(Work::Verify(home, cancel)) => {
                let result = self.sample_home(home, &cancel);
                self.finish_attempt(home, result);
            }
            Some(Work::Query(id, home, ticket, cancel)) => {
                let result = if let Some(target) = self
                    .warm_target()
                    .filter(|target| target.account == id)
                {
                    self.warm_query(warm, target, home, &cancel)
                } else {
                    if warm
                        .current
                        .as_ref()
                        .is_some_and(|(target, _)| target.account == id)
                    {
                        warm.current.take();
                        log_warm("warm_session_retired reason=stamp");
                    }
                    self.sample_home(home, &cancel)
                };
                self.finish_query_after(id, home, ticket, &cancel, result);
            }
            None => {}
        }
    }
    fn reconcile(&self, warm: &mut WarmSlot, now: Instant) {
        let enabled = self.state.lock().unwrap().warm_enabled;
        let target = self.warm_target();
        let reason = {
            let Some((current, session)) = warm.current.as_ref() else {
                return;
            };
            if !enabled {
                Some("disabled")
            } else {
                current.retire_reason(
                    target,
                    now.saturating_duration_since(session.opened_at()),
                    now.saturating_duration_since(session.last_used()),
                )
            }
        };
        if let Some(reason) = reason {
            warm.current.take();
            log_warm(&format!("warm_session_retired reason={reason}"));
        }
    }
    fn sample_home(&self, home: AccountId, cancel: &Cancel) -> Result<Sample, ProviderError> {
        let path = self.homes.join(home.hex());
        #[cfg(test)]
        {
            let executable = self.test_cli.lock().unwrap().clone();
            if let Some(executable) = executable {
                return managed::sample_at(&path, &cancel.ctx(), &executable);
            }
        }
        managed::sample(&path, &cancel.ctx())
    }
    fn open_warm(&self, path: &Path, init_cancel: &Cancel) -> Result<WarmSession, ProviderError> {
        let lifetime = FetchCtx {
            wake: Some(self.wake.raw()),
            stop: self.lifecycle_stop.clone(),
        };
        let init = init_cancel.ctx();
        #[cfg(test)]
        {
            let executable = self.test_cli.lock().unwrap().clone();
            if let Some(executable) = executable {
                return WarmSession::open_with(path, &lifetime, &init, &executable);
            }
        }
        WarmSession::open(path, &lifetime, &init)
    }
    fn warm_query(
        &self,
        warm: &mut WarmSlot,
        target: WarmTarget,
        home: AccountId,
        cancel: &Cancel,
    ) -> Result<Sample, ProviderError> {
        if let Some((current, _)) = warm.current.as_ref()
            && *current != target
        {
            warm.current.take();
            log_warm("warm_session_retired reason=stamp");
        }
        let path = self.homes.join(home.hex());
        if !managed::auth_marker_observable(&path) {
            if warm.current.take().is_some() {
                log_warm("warm_session_retired reason=auth_marker");
            }
            return self.sample_home(home, cancel);
        }
        if warm.current.is_none() {
            let session = self.open_warm(&path, cancel)?;
            warm.current = Some((target, session));
            log_warm("warm_session_opened");
        }
        let context = cancel.ctx();
        let result = match warm.current.as_mut() {
            Some((_, session)) => session.query(&context),
            None => {
                return Err(ProviderError::from_message(
                    ErrorKind::Internal,
                    "暖会话不可用",
                ));
            }
        };
        match result {
            Ok(sample) => Ok(sample),
            Err(error) if cancel.stopped() => {
                warm.current.take();
                log_warm("warm_session_retired reason=error");
                Err(error)
            }
            Err(error) if error.kind == ErrorKind::Auth => {
                warm.current.take();
                log_warm("warm_session_retired reason=auth_retry");
                log_warm("warm_auth_cold_retry");
                let cold = self.sample_home(home, cancel);
                if cold.is_err() {
                    log_warm("warm_auth_cold_retry_failed");
                }
                cold
            }
            Err(error) => {
                warm.current.take();
                log_warm("warm_session_retired reason=error");
                Err(error)
            }
        }
    }
    fn finish_attempt(&self, home: AccountId, result: Result<Sample, ProviderError>) {
        let mut s = self.state.lock().unwrap();
        if !s
            .attempt
            .as_ref()
            .is_some_and(|a| a.home == home && a.phase == Phase::Checking)
        {
            return;
        }
        let attempt = s.attempt.take().unwrap();
        if s.closed || attempt.cancel.stopped() {
            return;
        }
        let Ok(sample) = result else {
            s.notice = Some("额度验证失败，账户绑定未变更");
            return;
        };
        let Ok((id, book)) = self.store.update(|b| {
            let id = b.bind_codex(attempt.previous.as_ref(), home)?;
            Ok((id, b.clone()))
        }) else {
            s.notice = Some(STORAGE_ERROR);
            return;
        };
        s.book = book;
        s.runtime.forget(id);
        s.schedules.insert(
            id,
            Schedule {
                owner: Some(sample.owner),
                ..Schedule::new(Instant::now() + PERIOD)
            },
        );
        let State { runtime, book, .. } = &mut *s;
        if let Some(ticket) = runtime.begin(book, id) {
            s.accept(&self.store, id, home, ticket, sample, PERIOD);
        }
        s.notice = Some("账户已连接");
    }
    #[cfg(test)]
    fn finish_query(
        &self,
        id: AccountId,
        home: AccountId,
        ticket: QueryTicket,
        cancel: &Cancel,
        result: Result<Sample, ProviderError>,
    ) {
        self.finish_query_after(id, home, ticket, cancel, result);
    }
    fn finish_query_after(
        &self,
        id: AccountId,
        home: AccountId,
        ticket: QueryTicket,
        cancel: &Cancel,
        result: Result<Sample, ProviderError>,
    ) {
        let mut s = self.state.lock().unwrap();
        s.query = None;
        if s.closed || cancel.stopped() {
            return;
        }
        if !s.book.get(id).is_some_and(|a| self.store.current(a)) {
            s.runtime.forget(id);
            if let Some(row) = s.schedules.get_mut(&id) {
                row.due = Instant::now() + PERIOD;
            }
            return;
        }
        let period = if s.is_active(Instant::now()) && State::warm_selected(&s, id) {
            PERIOD_ACTIVE
        } else {
            PERIOD
        };
        let State {
            runtime,
            book,
            schedules,
            ..
        } = &mut *s;
        let Some(row) = schedules.get_mut(&id) else {
            return;
        };
        match result {
            Ok(sample) if row.owner.is_none_or(|owner| owner == sample.owner) => {
                s.accept(&self.store, id, home, ticket, sample, period)
            }
            result => {
                let error = result.err();
                let auth = error.as_ref().is_none_or(|e| e.kind == ErrorKind::Auth);
                if auth {
                    self.store.clear_cache(id);
                    runtime.invalidate(book, ticket);
                    row.auth_lost = true;
                    row.error = Some("认证失效，请重新连接");
                } else if let Some(error) = error {
                    row.error = Some("额度刷新失败，将重试");
                    row.due = Instant::now()
                        + Duration::from_secs(diagnostics::retry(
                            error.kind,
                            row.failures,
                            error.retry_after,
                        ));
                    row.failures = row.failures.saturating_add(1);
                }
            }
        }
    }
}

fn log_warm(event: &str) {
    #[cfg(not(test))]
    storage::log(event);
    #[cfg(test)]
    let _ = event;
}

fn open_browser(url: &str) -> bool {
    // 隔离测试可显式跳过真实浏览器：离线夹具会自行完成登录，不允许弹出浏览器或访问网络。
    if std::env::var_os("CODEX_TASKBAR_SKIP_BROWSER").is_some() {
        return true;
    }
    use windows_sys::Win32::{
        System::Com::{
            COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize,
        },
        UI::{
            Shell::{SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    };
    let url: Vec<_> = url.encode_utf16().chain([0]).collect();
    let open = [b'o' as u16, b'p' as u16, b'e' as u16, b'n' as u16, 0];
    unsafe {
        if CoInitializeEx(
            std::ptr::null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        ) < 0
        {
            return false;
        }
        let mut request: SHELLEXECUTEINFOW = std::mem::zeroed();
        request.cbSize = std::mem::size_of_val(&request) as u32;
        request.fMask = SEE_MASK_FLAG_NO_UI | SEE_MASK_NOASYNC;
        request.lpVerb = open.as_ptr();
        request.lpFile = url.as_ptr();
        request.nShow = SW_SHOWNORMAL;
        let opened = ShellExecuteExW(&mut request) != 0;
        CoUninitialize();
        opened
    }
}

#[cfg(test)]
#[path = "managed_tests.rs"]
mod tests;

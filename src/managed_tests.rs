use super::*;
use crate::provider::{QuotaWindow, window_kind};
use std::process::Command;
use windows_sys::Win32::System::Threading::{OpenProcess, WaitForSingleObject};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let p = std::env::temp_dir().join(AccountId::generate().unwrap().hex());
        fs::create_dir(&p).unwrap();
        Self(p)
    }
    fn monitor(&self) -> Arc<Monitor> {
        Monitor::new(&self.0, Arc::new(Signal::new().unwrap())).unwrap()
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stage(m: &Monitor, id: Option<AccountId>) -> AccountId {
    let mut s = m.state.lock().unwrap();
    let home = AccountId::generate().unwrap();
    let previous = id.map(|id| s.book.get(id).unwrap().clone());
    s.attempt = Some(Attempt {
        home,
        previous,
        cancel: Cancel::new().unwrap(),
        phase: Phase::Browser,
    });
    home
}
fn sample(value: f64, owner: u64) -> Sample {
    let snapshot = QuotaSnapshot {
        windows: [window_kind::FIVE_HOUR, window_kind::WEEKLY]
            .map(|kind| QuotaWindow {
                kind: kind.into(),
                remaining: value,
                resets_at: Some(100),
            })
            .to_vec(),
        reset_count: None,
        reset_details: vec![],
        fetched_at: codex::now(),
    };
    Sample { snapshot, owner }
}
fn ready(m: &Monitor, home: AccountId) {
    m.login_done(home, Ok(()));
    assert!(matches!(m.take_work(), Some(Work::Verify(id, _)) if id == home));
    assert!(m.take_work().is_none());
}
fn complete(m: &Monitor, home: AccountId, value: f64, owner: u64) -> AccountId {
    ready(m, home);
    m.finish_attempt(home, Ok(sample(value, owner)));
    let menu = m.menu();
    menu.accounts.last().unwrap().id
}
fn due(m: &Monitor, id: AccountId) {
    m.state.lock().unwrap().schedules.get_mut(&id).unwrap().due = Instant::now();
}
fn query(m: &Monitor, expected: AccountId) -> (AccountId, QueryTicket, Arc<Cancel>) {
    let Some(Work::Query(id, home, ticket, cancel)) = m.take_work() else {
        panic!("expected account query")
    };
    assert_eq!(id, expected);
    assert!(m.take_work().is_none());
    (home, ticket, cancel)
}

#[test]
fn managed_cancellation_rejects_late_browser_and_verification_results() {
    let temp = Temp::new();
    let m = temp.monitor();
    let first = stage(&m, None);
    assert!(m.connect(None).is_err()); // nothing launched
    m.cancel();
    m.login_done(first, Ok(()));
    assert!(m.take_work().is_none());
    let second = stage(&m, None);
    m.login_done(first, Ok(()));
    assert!(m.take_work().is_none());
    ready(&m, second);
    m.cancel();
    m.finish_attempt(second, Ok(sample(71.0, 2)));
    assert!(!m.menu().pending);
    assert!(m.menu().accounts.is_empty());
    assert!(temp.monitor().menu().accounts.is_empty());
    let third = stage(&m, None);
    ready(&m, third);
    m.shutdown();
    m.finish_attempt(third, Ok(sample(10.0, 3)));
    assert!(temp.monitor().menu().accounts.is_empty());
}

#[test]
fn managed_queries_rotate_and_isolate_auth_loss_pause_and_disconnect() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 0.0, 1);
    let b = complete(&m, stage(&m, None), 53.0, 2);
    assert!(
        temp.monitor()
            .menu()
            .accounts
            .iter()
            .all(|a| a.snapshot.is_none())
    );
    assert_eq!(
        m.menu().accounts[0].snapshot.as_ref().unwrap().windows[0].remaining,
        0.0
    );
    due(&m, a);
    due(&m, b);
    let (h, t, c) = query(&m, a);
    m.finish_query(
        a,
        h,
        t,
        &c,
        Err(ProviderError::new(
            ErrorKind::RateLimited,
            "test",
            Some(100),
        )),
    );
    assert!(m.state.lock().unwrap().schedules[&a].due > Instant::now() + PERIOD);
    let (h, t, c) = query(&m, b);
    m.finish_query(b, h, t, &c, Ok(sample(51.0, 2)));
    due(&m, a);
    due(&m, b);
    let (h, t, c) = query(&m, a);
    m.finish_query(a, h, t, &c, Ok(sample(99.0, 97)));
    assert!(m.menu().accounts[0].snapshot.is_none());
    assert!(
        !temp
            .0
            .join("account-cache")
            .join(format!("{}.json", a.hex()))
            .exists()
    );
    let (h, t, c) = query(&m, b);
    m.change(b, Change::Pause).unwrap();
    assert!(c.stopped());
    m.finish_query(b, h, t, &c, Ok(sample(42.0, 2)));
    assert!(!m.menu().accounts[1].monitoring);
    assert!(m.menu().accounts[1].snapshot.is_none());
    m.change(b, Change::Resume).unwrap();
    let (h, t, c) = query(&m, b);
    m.change(b, Change::Disconnect).unwrap();
    m.finish_query(b, h, t, &c, Ok(sample(14.0, 2)));
    assert_eq!(temp.monitor().menu().accounts.len(), 1);
    assert!(m.take_work().is_none());
}

#[test]
fn managed_reauth_is_staged_and_keeps_other_bindings() {
    let temp = Temp::new();
    let m = temp.monitor();
    let first = stage(&m, None);
    let a = complete(&m, first, 70.0, 1);
    let b = complete(&m, stage(&m, None), 60.0, 2);
    let failed = stage(&m, Some(a));
    ready(&m, failed);
    m.finish_attempt(
        failed,
        Err(ProviderError::from_message(ErrorKind::Auth, "test")),
    );
    assert_eq!(
        m.state.lock().unwrap().book.get(a).unwrap().managed_home(),
        Some(first)
    );
    assert_eq!(
        m.menu().accounts[0].snapshot.as_ref().unwrap().windows[0].remaining,
        70.0
    );
    let staged = stage(&m, Some(a));
    ready(&m, staged);
    let lock = fs::File::options()
        .write(true)
        .open(temp.0.join("accounts.lock"))
        .unwrap();
    m.finish_attempt(staged, Ok(sample(5.0, 8)));
    drop(lock);
    assert_eq!(
        m.state.lock().unwrap().book.get(a).unwrap().managed_home(),
        Some(first)
    );
    let success = stage(&m, Some(a));
    ready(&m, success);
    m.finish_attempt(success, Ok(sample(25.0, 3)));
    let menu = m.menu();
    assert_eq!(menu.accounts[0].id, a);
    assert_eq!(
        menu.accounts[0].snapshot.as_ref().unwrap().windows[0].remaining,
        25.0
    );
    assert_eq!(menu.accounts[1].id, b);
    assert_eq!(
        menu.accounts[1].snapshot.as_ref().unwrap().windows[0].remaining,
        60.0
    );
}

#[test]
fn display_edits_persist_without_touching_binding_or_snapshot() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 71.0, 1);
    let b = complete(&m, stage(&m, None), 62.0, 2);
    let before = m
        .menu()
        .accounts
        .iter()
        .find(|v| v.id == a)
        .unwrap()
        .snapshot
        .clone()
        .unwrap();
    m.rename(a, "工作号").unwrap();
    m.set_icon(a, Icon::Diamond).unwrap();
    m.set_color(a, Some(0x12_3456)).unwrap();
    m.set_visible(a, false).unwrap();
    let menu = m.menu();
    let view = menu.accounts.iter().find(|v| v.id == a).unwrap();
    assert_eq!(view.name, "工作号");
    assert_eq!(view.icon, Icon::Diamond);
    assert_eq!(view.color, Some(0x12_3456));
    assert!(!view.visible);
    let after = view.snapshot.clone().unwrap();
    assert_eq!(after, before);
    // 磁盘上的绑定与代次不变：重启后仍是同一账户、同一快照语义。
    let reloaded = temp.monitor();
    let disk = reloaded.accounts().into_iter().find(|v| v.id == a).unwrap();
    assert_eq!(disk.name, "工作号");
    assert!(disk.managed);
    m.move_account(b, -1).unwrap();
    let order: Vec<_> = m
        .accounts()
        .into_iter()
        .filter(|v| v.managed)
        .map(|v| v.id)
        .collect();
    assert_eq!(order, vec![b, a]);
    // 非法名称被拒绝且不落盘。
    assert!(m.rename(a, "   ").is_err());
    assert!(m.rename(a, "bad\nname").is_err());
    assert!(m.rename(b, &"x".repeat(129)).is_err());
    assert_eq!(
        m.accounts().into_iter().find(|v| v.id == a).unwrap().name,
        "工作号"
    );
}

#[test]
fn legacy_account_is_hidden_from_management_and_read_only() {
    let temp = Temp::new();
    let m = temp.monitor();
    let legacy = {
        let s = m.state.lock().unwrap();
        s.book.accounts()[0].id()
    };
    // 旧默认槽记录仍留在磁盘上，但不再作为管理界面与任务栏入口。
    assert!(m.accounts().is_empty());
    assert!(m.menu().accounts.is_empty());
    // 旧槽仍不可编辑：显示属性写入要求托管绑定。
    assert!(m.rename(legacy, "改名").is_err());
    assert!(m.set_visible(legacy, false).is_err());
    assert!(m.set_windows(legacy, vec![window_kind::FIVE_HOUR.into()]).is_err());
    assert!(m.move_account(legacy, 1).is_err());
    assert!(temp.monitor().accounts().is_empty());
}

#[test]
fn empty_window_selection_runtime_defaults_to_five_hour() {
    let temp = Temp::new();
    let m = temp.monitor();
    let mut presentation = {
        let s = m.state.lock().unwrap();
        s.book.accounts()[0].presentation().clone()
    };
    presentation.windows.clear();
    assert_eq!(
        presentation_windows(&presentation),
        vec![window_kind::FIVE_HOUR.to_string()]
    );
    presentation.windows = vec![window_kind::WEEKLY.into()];
    assert_eq!(
        presentation_windows(&presentation),
        vec![window_kind::WEEKLY.to_string()]
    );
    presentation.windows = vec![NO_WINDOW.to_string()];
    assert!(presentation_windows(&presentation).is_empty());
    // 手改磁盘出现混合标记时按剩余真实窗口处理，不整体当成“全不选”。
    presentation.windows = vec![NO_WINDOW.to_string(), window_kind::WEEKLY.into()];
    assert_eq!(
        presentation_windows(&presentation),
        vec![window_kind::WEEKLY.to_string()]
    );
    presentation.windows = vec![
        window_kind::FIVE_HOUR.into(),
        window_kind::WEEKLY.into(),
    ];
    assert_eq!(presentation_windows(&presentation).len(), 2);
}

#[test]
fn manual_refresh_pulls_only_healthy_accounts_forward() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 55.0, 1);
    let b = complete(&m, stage(&m, None), 44.0, 2);
    {
        let mut s = m.state.lock().unwrap();
        s.schedules.get_mut(&a).unwrap().due = Instant::now() + Duration::from_secs(55);
        let failing = s.schedules.get_mut(&b).unwrap();
        failing.failures = 1;
        failing.due = Instant::now() + Duration::from_secs(300);
    }
    m.refresh();
    let s = m.state.lock().unwrap();
    // 健康账户被提前，失败中的账户保留原退避，刷新按钮不能绕过等待。
    assert!(s.schedules[&a].due <= Instant::now());
    assert!(s.schedules[&b].due > Instant::now() + Duration::from_secs(200));
    drop(s);
    // 关闭后刷新是安全空操作。
    m.shutdown();
    m.refresh();
}

fn warm_finish(
    m: &Monitor,
    id: AccountId,
    owner: u64,
    value: f64,
    active: bool,
) {
    due(m, id);
    let (home, ticket, cancel) = query(m, id);
    m.state.lock().unwrap().last_activity = if active { Some(Instant::now()) } else { None };
    m.finish_query_after(id, home, ticket, &cancel, Ok(sample(value, owner)));
}

#[test]
fn warm_target_requires_enabled_designated_healthy_account() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 71.0, 1);
    let b = complete(&m, stage(&m, None), 61.0, 2);
    let legacy = m.state.lock().unwrap().book.accounts()[0].id();
    assert!(m.warm_target().is_none());
    m.configure(true, Some(a));
    let target = m.warm_target().unwrap();
    assert_eq!(target.account, a);
    assert_eq!(
        target.home,
        m.state
            .lock()
            .unwrap()
            .book
            .get(a)
            .unwrap()
            .managed_home()
            .unwrap()
    );
    m.configure(false, Some(a));
    assert!(m.warm_target().is_none());
    m.configure(true, None);
    assert!(m.warm_target().is_none());
    m.configure(true, Some(legacy));
    assert!(m.warm_target().is_none());
    m.configure(true, Some(b));
    assert_eq!(m.warm_target().unwrap().account, b);
    m.configure(true, Some(a));
    m.change(a, Change::Pause).unwrap();
    assert!(m.warm_target().is_none());
    m.change(a, Change::Resume).unwrap();
    assert_eq!(m.warm_target().unwrap().account, a);
    m.state
        .lock()
        .unwrap()
        .schedules
        .get_mut(&a)
        .unwrap()
        .auth_lost = true;
    assert!(m.warm_target().is_none());
    m.state
        .lock()
        .unwrap()
        .schedules
        .get_mut(&a)
        .unwrap()
        .auth_lost = false;
    m.shutdown();
    assert!(m.warm_target().is_none());
}

#[test]
fn warm_designation_known_requires_existing_managed_account() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 71.0, 1);
    let legacy = m.state.lock().unwrap().book.accounts()[0].id();
    let missing = AccountId::try_from("ffffffffffffffffffffffffffffffff".to_owned()).unwrap();
    assert!(m.warm_designation_known(Some(a)));
    assert!(!m.warm_designation_known(None));
    assert!(!m.warm_designation_known(Some(legacy)));
    assert!(!m.warm_designation_known(Some(missing)));
    m.change(a, Change::Pause).unwrap();
    assert!(m.warm_designation_known(Some(a)));
    m.change(a, Change::Resume).unwrap();
    m.state.lock().unwrap().schedules.get_mut(&a).unwrap().auth_lost = true;
    assert!(m.warm_designation_known(Some(a)));
    m.change(a, Change::Disconnect).unwrap();
    assert!(!m.warm_designation_known(Some(a)));
}

#[test]
fn warm_retirement_decision_covers_stamp_idle_and_max_age_boundaries() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 71.0, 1);
    let b = complete(&m, stage(&m, None), 61.0, 2);
    m.configure(true, Some(a));
    let target = m.warm_target().unwrap();
    assert_eq!(target.retire_reason(Some(target), Duration::ZERO, Duration::ZERO), None);
    assert_eq!(
        target.retire_reason(None, Duration::ZERO, Duration::ZERO),
        Some("stamp")
    );
    assert_eq!(
        target.retire_reason(
            Some(target),
            WARM_MAX_AGE - Duration::from_millis(1),
            WARM_IDLE - Duration::from_millis(1)
        ),
        None
    );
    assert_eq!(
        target.retire_reason(Some(target), WARM_MAX_AGE, Duration::from_secs(1)),
        Some("max_age")
    );
    assert_eq!(
        target.retire_reason(Some(target), Duration::ZERO, WARM_IDLE),
        Some("idle")
    );
    m.configure(true, Some(b));
    let other = m.warm_target().unwrap();
    assert_ne!(target, other);
    assert_eq!(
        target.retire_reason(Some(other), Duration::ZERO, Duration::ZERO),
        Some("stamp")
    );
}

#[test]
fn active_warm_account_uses_thirty_seconds_and_others_stay_sixty() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 71.0, 1);
    let b = complete(&m, stage(&m, None), 61.0, 2);
    let check = |id, owner, value, active, expected: Duration| {
        let before = Instant::now();
        warm_finish(&m, id, owner, value, active);
        let due = m.state.lock().unwrap().schedules[&id].due;
        assert!(due >= before + expected - Duration::from_millis(50));
        assert!(due <= Instant::now() + expected + Duration::from_millis(50));
    };
    m.configure(true, Some(a));
    check(a, 1, 70.0, true, PERIOD_ACTIVE);
    check(a, 1, 69.0, false, PERIOD);
    check(b, 2, 60.0, true, PERIOD);
    m.configure(true, Some(b));
    check(b, 2, 59.0, true, PERIOD_ACTIVE);
    check(a, 1, 68.0, false, PERIOD);
    m.configure(false, Some(b));
    check(b, 2, 58.0, true, PERIOD);
    // 失败退避不受近期交互影响。
    m.configure(true, Some(a));
    due(&m, a);
    let (home, ticket, cancel) = query(&m, a);
    let before = Instant::now();
    m.finish_query_after(
        a,
        home,
        ticket,
        &cancel,
        Err(ProviderError::new(ErrorKind::RateLimited, "test", Some(100))),
    );
    assert!(m.state.lock().unwrap().schedules[&a].due >= before + Duration::from_secs(100));
}

#[test]
fn activity_edge_pulls_only_healthy_designated_warm_account_once_per_window() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 71.0, 1);
    let b = complete(&m, stage(&m, None), 61.0, 2);
    m.configure(true, Some(a));
    let now = Instant::now();
    {
        let mut s = m.state.lock().unwrap();
        s.schedules.get_mut(&a).unwrap().due = now + PERIOD;
        s.schedules.get_mut(&b).unwrap().due = now + PERIOD;
    }
    m.note_activity(now);
    assert!(m.active(now + ACTIVITY_WINDOW - Duration::from_millis(1)));
    assert!(!m.active(now + ACTIVITY_WINDOW));
    {
        let s = m.state.lock().unwrap();
        assert!(s.schedules[&a].due <= now + PERIOD_ACTIVE + Duration::from_millis(1));
        assert!(s.schedules[&a].due > now + PERIOD_ACTIVE - Duration::from_millis(1));
        assert_eq!(s.schedules[&b].due, now + PERIOD);
    }
    // 活动窗口内不再次提前到点，但会滑动延长“近期交互”窗口。
    let fixed = now + Duration::from_secs(55);
    let second = now + Duration::from_secs(10);
    m.state.lock().unwrap().schedules.get_mut(&a).unwrap().due = fixed;
    m.note_activity(second);
    assert_eq!(m.state.lock().unwrap().schedules[&a].due, fixed);
    assert!(m.active(second + ACTIVITY_WINDOW - Duration::from_millis(1)));
    assert!(!m.active(second + ACTIVITY_WINDOW));
    // 滑动窗口过期后形成新边沿。
    let after = second + ACTIVITY_WINDOW + Duration::from_secs(1);
    m.state.lock().unwrap().schedules.get_mut(&a).unwrap().due = after + PERIOD;
    m.note_activity(after);
    let due = m.state.lock().unwrap().schedules[&a].due;
    assert!(due <= after + PERIOD_ACTIVE + Duration::from_millis(1));
    assert!(due > after + PERIOD_ACTIVE - Duration::from_millis(1));
    // 失败退避、认证失效、非指定账户与关闭开关都不提前。
    let reset = Instant::now() + Duration::from_secs(300);
    let t_fail = after + ACTIVITY_WINDOW + Duration::from_secs(1);
    {
        let mut s = m.state.lock().unwrap();
        let row = s.schedules.get_mut(&a).unwrap();
        row.due = reset;
        row.failures = 1;
    }
    m.note_activity(t_fail);
    assert_eq!(m.state.lock().unwrap().schedules[&a].due, reset);
    let t_auth = t_fail + ACTIVITY_WINDOW + Duration::from_secs(1);
    {
        let mut s = m.state.lock().unwrap();
        let row = s.schedules.get_mut(&a).unwrap();
        row.failures = 0;
        row.auth_lost = true;
    }
    m.note_activity(t_auth);
    assert_eq!(m.state.lock().unwrap().schedules[&a].due, reset);
    m.state
        .lock()
        .unwrap()
        .schedules
        .get_mut(&a)
        .unwrap()
        .auth_lost = false;
    let t_disabled = t_auth + ACTIVITY_WINDOW + Duration::from_secs(1);
    m.configure(false, Some(a));
    m.note_activity(t_disabled);
    assert_eq!(m.state.lock().unwrap().schedules[&a].due, reset);
    // 非指定账户不受影响。
    let t_other = t_disabled + ACTIVITY_WINDOW + Duration::from_secs(1);
    m.configure(true, Some(a));
    m.state.lock().unwrap().schedules.get_mut(&b).unwrap().due = reset;
    m.note_activity(t_other);
    assert_eq!(m.state.lock().unwrap().schedules[&b].due, reset);
}

#[test]
fn activity_during_inflight_query_uses_completion_time() {
    let temp = Temp::new();
    let m = temp.monitor();
    let a = complete(&m, stage(&m, None), 71.0, 1);
    m.configure(true, Some(a));
    {
        due(&m, a);
        let (home, ticket, cancel) = query(&m, a);
        let activity = Instant::now();
        m.note_activity(activity);
        let before = Instant::now();
        m.finish_query_after(a, home, ticket, &cancel, Ok(sample(72.0, 1)));
        let due = m.state.lock().unwrap().schedules[&a].due;
        assert!(due >= before + PERIOD_ACTIVE - Duration::from_millis(50));
        assert!(due <= Instant::now() + PERIOD_ACTIVE + Duration::from_millis(50));
    }
    {
        due(&m, a);
        let (home, ticket, cancel) = query(&m, a);
        m.state.lock().unwrap().last_activity =
            Some(Instant::now() - ACTIVITY_WINDOW - Duration::from_secs(1));
        let before = Instant::now();
        m.finish_query_after(a, home, ticket, &cancel, Ok(sample(73.0, 1)));
        let due = m.state.lock().unwrap().schedules[&a].due;
        assert!(due >= before + PERIOD - Duration::from_millis(50));
        assert!(due <= Instant::now() + PERIOD + Duration::from_millis(50));
    }
}

#[test]
fn resume_interrupt_is_a_consumable_flag() {
    let temp = Temp::new();
    let m = temp.monitor();
    assert!(!m.interrupt.swap(true, Ordering::AcqRel));
    assert!(m.interrupt.swap(false, Ordering::AcqRel));
    m.interrupt();
    assert!(m.interrupt.load(Ordering::Acquire));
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

fn warm_home(
    temp: &Temp,
    m: &Monitor,
    id: AccountId,
    mode: &str,
    child: bool,
) -> PathBuf {
    let home_id = m
        .state
        .lock()
        .unwrap()
        .book
        .get(id)
        .unwrap()
        .managed_home()
        .unwrap();
    let root = temp.0.join("codex-accounts");
    fs::create_dir_all(&root).unwrap();
    let home = root.join(home_id.hex());
    fs::create_dir_all(&home).unwrap();
    fs::write(home.join("mode.fixture"), mode).unwrap();
    fs::write(home.join("authenticated.fixture"), b"").unwrap();
    fs::create_dir_all(home.join("secrets")).unwrap();
    fs::write(home.join("secrets").join("codex_auth.age"), b"synthetic marker").unwrap();
    if child {
        fs::write(home.join("spawn-child.fixture"), b"").unwrap();
    }
    home
}

fn warm_events(temp: &Temp) -> (usize, usize, usize, usize) {
    let text =
        fs::read_to_string(temp.0.join("codex-accounts/events.fixture")).unwrap_or_default();
    let count = |name: &str| text.lines().filter(|line| *line == name).count();
    (
        count("spawn"),
        count("initialize"),
        count("owner"),
        count("limits"),
    )
}

fn handle_for(file: &Path) -> HANDLE {
    let pid: u32 = fs::read_to_string(file).unwrap().parse().unwrap();
    let handle = unsafe { OpenProcess(0x0010_0000, 0, pid) };
    assert!(!handle.is_null());
    handle
}

fn assert_dead(handle: HANDLE) {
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

fn account_view(m: &Monitor, id: AccountId) -> AccountView {
    m.menu()
        .accounts
        .into_iter()
        .find(|view| view.id == id)
        .unwrap()
}

fn adopt_fixture_owner(m: &Monitor, id: AccountId) {
    m.state.lock().unwrap().schedules.get_mut(&id).unwrap().owner = None;
}

#[test]
fn monitor_warm_slot_reuses_session_and_never_crosses_accounts() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    let b = complete(&m, stage(&m, None), 61.0, 2);
    adopt_fixture_owner(&m, a);
    adopt_fixture_owner(&m, b);
    let ha = warm_home(&temp, &m, a, "a", true);
    let hb = warm_home(&temp, &m, b, "b", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.as_ref().is_some_and(|(target, _)| target.account == a));
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    assert_eq!(
        account_view(&m, a).snapshot.unwrap().windows[0].remaining,
        73.0
    );
    let pa = handle_for(&ha.join("pid.fixture"));
    let ca = handle_for(&ha.join("child.fixture"));
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (1, 1, 4, 2));
    // 其他账户冷查询不得复用或驱逐指定账户的暖会话。
    due(&m, b);
    m.step(&mut warm);
    assert!(warm.current.as_ref().is_some_and(|(target, _)| target.account == a));
    assert_eq!(warm_events(&temp), (2, 2, 6, 3));
    assert_eq!(
        account_view(&m, b).snapshot.unwrap().windows[0].remaining,
        65.0
    );
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (2, 2, 8, 4));
    assert!(
        account_view(&m, a).snapshot.unwrap().windows[0].remaining == 73.0
            && account_view(&m, b).snapshot.unwrap().windows[0].remaining == 65.0
    );
    // 切换暖会话目标：销毁旧账户会话，下一账户新建。
    m.configure(true, Some(b));
    due(&m, b);
    m.step(&mut warm);
    assert!(warm.current.as_ref().is_some_and(|(target, _)| target.account == b));
    assert_eq!(warm_events(&temp), (3, 3, 10, 5));
    assert_dead(pa);
    assert_dead(ca);
    let pb = handle_for(&hb.join("pid.fixture"));
    due(&m, b);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (3, 3, 12, 6));
    drop(warm);
    assert_dead(pb);
}

#[test]
fn monitor_warm_retires_on_auth_marker_change_and_cold_retries() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    let first = handle_for(&home.join("pid.fixture"));
    let marker = home.join("secrets").join("codex_auth.age");
    fs::write(&marker, b"changed synthetic marker with a different length").unwrap();
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(first);
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
    let view = account_view(&m, a);
    assert_eq!(view.status, "监控中");
    assert!(view.snapshot.is_some());
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_some());
    assert_eq!(warm_events(&temp), (3, 3, 6, 3));
    drop(warm);
}

#[test]
fn monitor_warm_auth_marker_change_to_different_owner_clears_cache() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    let first = handle_for(&home.join("pid.fixture"));
    let marker = home.join("secrets").join("codex_auth.age");
    fs::write(&marker, b"changed synthetic marker with a different length").unwrap();
    fs::write(home.join("owner.fixture"), "switched@example.invalid").unwrap();
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(first);
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
    let view = account_view(&m, a);
    assert_eq!(view.status, "认证失效，请重新连接");
    assert!(view.snapshot.is_none());
    assert!(
        !temp
            .0
            .join("account-cache")
            .join(format!("{}.json", a.hex()))
            .exists()
    );
    assert!(m.warm_target().is_none());
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
}

#[test]
fn monitor_warm_falls_back_to_cold_when_auth_marker_missing() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    fs::remove_file(home.join("secrets").join("codex_auth.age")).unwrap();
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    assert_eq!(account_view(&m, a).status, "监控中");
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
}

#[test]
fn monitor_warm_slot_pause_disable_reaps_and_resume_opens_new() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    let first = handle_for(&home.join("pid.fixture"));
    m.change(a, Change::Pause).unwrap();
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(first);
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    m.change(a, Change::Resume).unwrap();
    m.step(&mut warm);
    assert!(warm.current.is_some());
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
    let second = handle_for(&home.join("pid.fixture"));
    m.configure(false, Some(a));
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(second);
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
}

#[test]
fn monitor_warm_slot_login_and_binding_change_invalidate_old_session() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    let first = handle_for(&home.join("pid.fixture"));
    {
        let mut s = m.state.lock().unwrap();
        m.invalidate_auth_binding(&mut s);
    }
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(first);
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
    let second = handle_for(&home.join("pid.fixture"));
    let next = stage(&m, Some(a));
    ready(&m, next);
    m.finish_attempt(next, Ok(sample(64.0, 1)));
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(second);
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
}

#[test]
fn login_attempt_prevents_old_warm_session_reopening() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    let first = handle_for(&home.join("pid.fixture"));
    let staged = stage(&m, None);
    {
        let mut s = m.state.lock().unwrap();
        m.invalidate_auth_binding(&mut s);
    }
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(first);
    assert!(m.warm_target().is_none());
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert!(m.warm_target().is_none());
    assert!(m.menu().pending);
    m.cancel();
    m.login_done(
        staged,
        Err(ProviderError::new(ErrorKind::Auth, "cancel", None)),
    );
    assert!(!m.menu().pending);
    assert!(m.warm_target().is_some());
    due(&m, a);
    m.step(&mut warm);
    assert!(
        warm.current
            .as_ref()
            .is_some_and(|(target, _)| target.account == a)
    );
    let second = handle_for(&home.join("pid.fixture"));
    drop(warm);
    assert_dead(second);
}

#[test]
fn monitor_warm_slot_reclaims_idle_and_max_age_sessions() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    let deadline = warm.deadline().unwrap();
    let now = Instant::now();
    assert!(deadline <= now + WARM_IDLE);
    assert!(deadline > now + WARM_IDLE - Duration::from_secs(5));
    let first = handle_for(&home.join("pid.fixture"));
    warm
        .current
        .as_mut()
        .unwrap()
        .1
        .rewind_for_test(Duration::from_secs(10), WARM_IDLE);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(first);
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
    let second = handle_for(&home.join("pid.fixture"));
    warm
        .current
        .as_mut()
        .unwrap()
        .1
        .rewind_for_test(WARM_MAX_AGE, Duration::from_secs(10));
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(second);
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
}

#[test]
fn monitor_warm_auth_failure_drops_session_and_cold_retry_detects_account_change() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    let first = handle_for(&home.join("pid.fixture"));
    fs::write(home.join("owner.fixture"), "changed@example.invalid").unwrap();
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_dead(first);
    assert_eq!(warm_events(&temp), (2, 2, 5, 2));
    let view = account_view(&m, a);
    assert!(view.monitoring);
    assert_eq!(view.status, "认证失效，请重新连接");
    assert!(view.snapshot.is_none());
    assert!(
        !temp
            .0
            .join("account-cache")
            .join(format!("{}.json", a.hex()))
            .exists()
    );
    assert!(m.warm_target().is_none());
    due(&m, a);
    m.step(&mut warm);
    assert_eq!(warm_events(&temp), (2, 2, 5, 2));
}

#[test]
fn monitor_warm_inflight_pause_cancels_and_reaps_process() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    let process = handle_for(&home.join("pid.fixture"));
    fs::write(home.join("hang.fixture"), b"").unwrap();
    due(&m, a);
    let started = Instant::now();
    std::thread::scope(|scope| {
        let handle = scope.spawn(|| m.step(&mut warm));
        wait_file(&home.join("blocked.fixture"));
        m.change(a, Change::Pause).unwrap();
        handle.join().unwrap();
    });
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(warm.current.is_none());
    assert_dead(process);
    assert_eq!(warm_events(&temp), (1, 1, 3, 1));
}

#[test]
fn monitor_warm_inflight_shutdown_cancels_and_reaps_process() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let home = warm_home(&temp, &m, a, "a", false);
    m.configure(true, Some(a));
    let mut warm = WarmSlot::default();
    due(&m, a);
    m.step(&mut warm);
    let process = handle_for(&home.join("pid.fixture"));
    fs::write(home.join("hang.fixture"), b"").unwrap();
    due(&m, a);
    let started = Instant::now();
    std::thread::scope(|scope| {
        let handle = scope.spawn(|| m.step(&mut warm));
        wait_file(&home.join("blocked.fixture"));
        m.shutdown();
        handle.join().unwrap();
    });
    assert!(started.elapsed() < Duration::from_secs(2));
    assert!(warm.current.is_none());
    assert_dead(process);
    assert_eq!(warm_events(&temp), (1, 1, 3, 1));
}

#[test]
fn monitor_default_mode_preserves_cold_sixty_second_queries() {
    let temp = Temp::new();
    let m = temp.monitor();
    m.set_test_cli(fixture(&temp));
    let a = complete(&m, stage(&m, None), 71.0, 1);
    adopt_fixture_owner(&m, a);
    let _home = warm_home(&temp, &m, a, "a", false);
    let mut warm = WarmSlot::default();
    let before = Instant::now();
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_eq!(warm_events(&temp), (1, 1, 2, 1));
    let due_at = m.state.lock().unwrap().schedules[&a].due;
    assert!(due_at >= before + PERIOD - Duration::from_millis(100));
    assert!(due_at <= Instant::now() + PERIOD + Duration::from_millis(100));
    let before = Instant::now();
    due(&m, a);
    m.step(&mut warm);
    assert!(warm.current.is_none());
    assert_eq!(warm_events(&temp), (2, 2, 4, 2));
    let due_at = m.state.lock().unwrap().schedules[&a].due;
    assert!(due_at >= before + PERIOD - Duration::from_millis(100));
    assert!(due_at <= Instant::now() + PERIOD + Duration::from_millis(100));
    assert_eq!(
        account_view(&m, a).snapshot.unwrap().windows[0].remaining,
        73.0
    );
}

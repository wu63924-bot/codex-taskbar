use super::*;
use crate::provider::{QuotaWindow, window_kind};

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

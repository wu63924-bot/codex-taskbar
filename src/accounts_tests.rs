use crate::{
    accounts::*,
    provider::{QuotaSnapshot, QuotaWindow},
};
use serde_json::json;
use std::{fs, path::PathBuf};

struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "taskbar-account-test-{}",
            AccountId::generate().unwrap().hex()
        ));
        fs::create_dir(&path).unwrap();
        Self(path)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn quota(remaining: f64) -> QuotaSnapshot {
    QuotaSnapshot {
        windows: vec![QuotaWindow {
            kind: "five_hour".into(),
            remaining,
            resets_at: None,
        }],
        reset_count: None,
        reset_details: vec![],
        fetched_at: 100,
    }
}
fn owner(label: u8) -> OwnerProof {
    OwnerProof::verified_local_marker([label; 16])
}

#[test]
fn legacy_migration_reopens_same_ids_without_rewriting_legacy() {
    let dir = Temp::new();
    let legacy = br#"{"notifications":true,"opencode_enabled":true,"icon_windows":{"codex":"weekly"},"taskbar":{"hidden":["codex"],"order":["opencode","codex"]},"managed":{"x":1}}"#;
    fs::write(dir.0.join("settings.json"), legacy).unwrap();
    fs::write(dir.0.join("cache.json"), b"legacy only").unwrap();
    let store = AccountStore::new(&dir.0);
    let book = store.load_or_migrate().unwrap();
    let ids: Vec<_> = book.accounts().iter().map(AccountConfig::id).collect();
    let repeated: Vec<_> = store
        .load_or_migrate()
        .unwrap()
        .accounts()
        .iter()
        .map(AccountConfig::id)
        .collect();
    assert_eq!(ids, repeated);
    assert_ne!(ids[0], ids[1]);
    assert_eq!(book.accounts()[0].platform(), Platform::OpenCodeGo);
    let codex = book.get(ids[1]).unwrap();
    assert_eq!(codex.credential(), CredentialRef::LegacyCodex);
    assert!(!codex.presentation().visible);
    assert_eq!(codex.presentation().windows, ["weekly"]);
    assert_eq!(fs::read(dir.0.join("settings.json")).unwrap(), legacy);
    assert_eq!(fs::read(dir.0.join("cache.json")).unwrap(), b"legacy only");
    let mut runtime = AccountRuntime::default();
    let ticket = runtime.begin(&book, codex.id()).unwrap();
    assert!(
        !runtime
            .restore(&book, ticket, owner(1), &store, 100)
            .unwrap()
    );
}

#[test]
fn damaged_or_future_file_never_replaced_and_failed_edit_preserves_disk() {
    let dir = Temp::new();
    let path = dir.0.join("accounts.json");
    let store = AccountStore::new(&dir.0);
    for invalid in [b"broken".as_slice(), b"[]"] {
        fs::write(dir.0.join("settings.json"), invalid).unwrap();
        assert!(store.load_or_migrate().is_err());
        assert!(!path.exists());
    }
    for invalid in [
        "{",
        "{\"version\":2,\"accounts\":[]}",
        "{\"version\":1,\"accounts\":[{}]}",
    ] {
        fs::write(&path, invalid).unwrap();
        assert!(store.load_or_migrate().is_err());
        assert!(store.update(|_| Ok(())).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), invalid);
    }
    fs::remove_file(&path).unwrap();
    fs::write(dir.0.join("settings.json"), b"{}").unwrap();
    store.load_or_migrate().unwrap();
    let before = fs::read(&path).unwrap();
    assert!(
        store
            .update(|book| {
                book.add(Platform::Codex, "未提交")?;
                Err::<(), _>("模拟中断")
            })
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    use std::os::windows::fs::OpenOptionsExt;
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(1)
        .open(&path)
        .unwrap();
    assert!(
        store
            .update(|book| book.add(Platform::Codex, "写入失败"))
            .is_err()
    );
    assert_eq!(fs::read(&path).unwrap(), before);
    drop(held);
    let pending = dir.0.join(".accounts-write.tmp");
    fs::write(&pending, b"interrupted write").unwrap();
    store
        .update(|book| book.add(Platform::Codex, "下次成功"))
        .unwrap();
    assert!(!pending.exists());
    assert_eq!(store.startup_warning(), None);
    assert!(
        !fs::read_dir(&dir.0).unwrap().any(|e| e
            .unwrap()
            .path()
            .extension()
            .is_some_and(|e| e == "tmp"))
    );
}

#[test]
fn unicode_duplicate_names_round_trip_and_keep_unknown_metadata() {
    let dir = Temp::new();
    let path = dir.0.join("accounts.json");
    let store = AccountStore::new(&dir.0);
    store.load_or_migrate().unwrap();
    let a = store.update(|b| b.add(Platform::Codex, "同名 1")).unwrap();
    let b = store.update(|b| b.add(Platform::Codex, "同名 1")).unwrap();
    assert_ne!(a, b);
    let mut raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    raw["management"] = json!({"revision":17});
    raw["accounts"][1]["policy"] = json!({"locked":true});
    raw["accounts"][1]["presentation"]["future_icon"] = json!("special");
    fs::write(&path, serde_json::to_vec(&raw).unwrap()).unwrap();
    store
        .update(|book| {
            book.edit(a, |p| {
                p.name = "新名字 2".into();
                p.color = Some(0x123456);
                p.icon = Icon::Square;
                p.visible = false;
            })?;
            book.move_to(a, 0)?;
            book.remove(b)?;
            Ok(())
        })
        .unwrap();
    let book = store.load_or_migrate().unwrap();
    assert_eq!(book.accounts()[0].id(), a);
    assert_eq!(book.accounts()[0].presentation().name, "新名字 2");
    assert_eq!(book.accounts()[0].presentation().color, Some(0x123456));
    assert!(!book.accounts()[0].presentation().visible);
    assert!(book.get(b).is_none());
    let raw: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(raw["management"]["revision"], 17);
    assert_eq!(raw["accounts"][0]["policy"]["locked"], true);
    assert_eq!(raw["accounts"][0]["presentation"]["future_icon"], "special");
}

#[test]
fn two_mock_accounts_survive_display_changes_but_reject_stale_auth_and_requests() {
    let dir = Temp::new();
    let store = AccountStore::new(&dir.0);
    store.load_or_migrate().unwrap();
    let (a, b) = active_pair(&store);
    let mut book = store.load_or_migrate().unwrap();
    let mut runtime = AccountRuntime::default();
    let old = runtime.begin(&book, a).unwrap();
    let ta = runtime.begin(&book, a).unwrap();
    let tb = runtime.begin(&book, b).unwrap();
    assert!(!runtime.accept(&book, old, owner(1), quota(98.0), 100));
    assert!(runtime.accept(&book, ta, owner(1), quota(12.0), 100));
    assert!(runtime.accept(&book, tb, owner(2), quota(94.0), 100));
    assert!(!runtime.accept(&book, ta, owner(1), quota(99.0), 100));
    runtime.persist(&book, &store, a, 100).unwrap();
    runtime.persist(&book, &store, b, 100).unwrap();
    book.edit(a, |p| {
        p.name = "不同".into();
        p.visible = false;
    })
    .unwrap();
    book.move_to(a, 0).unwrap();
    assert_eq!(runtime.snapshot(&book, a, 100).unwrap(), &quota(12.0));
    let mut fresh = AccountRuntime::default();
    let restored = fresh.begin(&book, a).unwrap();
    assert!(fresh.snapshot(&book, a, 100).is_none());
    assert!(
        !fresh
            .restore(&book, restored, owner(2), &store, 100)
            .unwrap()
    );
    assert!(
        fresh
            .restore(&book, restored, owner(1), &store, 100)
            .unwrap()
    );
    assert_eq!(fresh.snapshot(&book, a, 100).unwrap(), &quota(12.0));
    assert!(fresh.snapshot(&book, a, 1900).is_none());
    assert!(fresh.snapshot(&book, b, 100).is_none());
    let late = runtime.begin(&book, a).unwrap();
    book.rebind(a, CredentialRef::Managed).unwrap();
    assert!(runtime.snapshot(&book, a, 100).is_none());
    assert!(!runtime.accept(&book, late, owner(1), quota(50.0), 100));
    let next = runtime.begin(&book, a).unwrap();
    assert!(!runtime.restore(&book, next, owner(1), &store, 100).unwrap());
    book.remove(a).unwrap();
    assert!(!runtime.accept(&book, next, owner(1), quota(51.0), 100));
    assert_eq!(runtime.snapshot(&book, b, 100).unwrap(), &quota(94.0));
}

#[test]
fn misplaced_cache_and_auth_failure_are_isolated() {
    let dir = Temp::new();
    let store = AccountStore::new(&dir.0);
    store.load_or_migrate().unwrap();
    let (a, b) = active_pair(&store);
    let book = store.load_or_migrate().unwrap();
    let mut runtime = AccountRuntime::default();
    for (id, value) in [(a, 10.0), (b, 90.0)] {
        let t = runtime.begin(&book, id).unwrap();
        assert!(runtime.accept(&book, t, owner(1), quota(value), 100));
        runtime.persist(&book, &store, id, 100).unwrap();
    }
    let cache_dir = dir.0.join("account-cache");
    let file = |id: AccountId| cache_dir.join(format!("{}.json", id.hex()));
    fs::copy(file(a), file(b)).unwrap();
    let mut fresh = AccountRuntime::default();
    let t = fresh.begin(&book, b).unwrap();
    assert!(!fresh.restore(&book, t, owner(1), &store, 100).unwrap());
    assert!(fresh.snapshot(&book, b, 100).is_none());
    let t = runtime.begin(&book, a).unwrap();
    assert!(runtime.invalidate(&book, t));
    assert!(!runtime.accept(&book, t, owner(1), quota(11.0), 100));
    assert!(runtime.snapshot(&book, a, 100).is_none());
    assert_eq!(runtime.snapshot(&book, b, 100).unwrap(), &quota(90.0));
}

#[test]
fn cache_damage_is_a_miss_and_disk_cleanup_follows_account_lifecycle() {
    let dir = Temp::new();
    let store = AccountStore::new(&dir.0);
    store.load_or_migrate().unwrap();
    let a = store
        .update(|b| {
            let id = b.add(Platform::Codex, "A")?;
            b.set_monitoring(id, true)?;
            Ok(id)
        })
        .unwrap();
    let mut book = store.load_or_migrate().unwrap();
    let mut live = AccountRuntime::default();
    for value in [31.0, 32.0] {
        store
            .update(|b| b.rebind(a, CredentialRef::Managed))
            .unwrap();
        book = store.load_or_migrate().unwrap();
        let t = live.begin(&book, a).unwrap();
        assert!(live.accept(&book, t, owner(1), quota(value), 100));
        live.persist(&book, &store, a, 100).unwrap();
    }
    let cache_dir = dir.0.join("account-cache");
    let files: Vec<_> = fs::read_dir(&cache_dir)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    assert_eq!(files.len(), 1);
    fs::write(&files[0], b"truncated").unwrap();
    let mut fresh = AccountRuntime::default();
    let t = fresh.begin(&book, a).unwrap();
    assert!(!fresh.restore(&book, t, owner(1), &store, 100).unwrap());
    assert!(fresh.snapshot(&book, a, 100).is_none());
    store.update(|b| b.remove(a)).unwrap();
    assert!(!files[0].exists());
    assert!(live.persist(&book, &store, a, 100).is_err());
    assert!(!files[0].exists());
}

fn active_pair(store: &AccountStore) -> (AccountId, AccountId) {
    store
        .update(|book| {
            let a = book.add(Platform::Codex, "相同").unwrap();
            let b = book.add(Platform::Codex, "相同").unwrap();
            assert!(!book.get(a).unwrap().monitoring());
            book.set_monitoring(a, true)?;
            book.set_monitoring(b, true)?;
            Ok((a, b))
        })
        .unwrap()
}

#[test]
fn managed_binding_is_exclusive_and_reauth_preserves_pause() {
    let dir = Temp::new();
    let store = AccountStore::new(&dir.0);
    store.load_or_migrate().unwrap();
    let old_home = AccountId::generate().unwrap();
    let new_home = AccountId::generate().unwrap();
    let a = store.update(|b| b.bind_codex(None, old_home)).unwrap();
    assert!(store.update(|b| b.bind_codex(None, old_home)).is_err());
    store.update(|b| b.set_monitoring(a, false)).unwrap();
    let old = store.load_or_migrate().unwrap().get(a).unwrap().clone();
    assert_eq!(old.managed_home(), Some(old_home));
    assert_eq!(
        store
            .update(|b| b.bind_codex(Some(&old), new_home))
            .unwrap(),
        a
    );
    let b = store.load_or_migrate().unwrap();
    let new = b.get(a).unwrap();
    assert_eq!(new.managed_home(), Some(new_home));
    assert!(!new.monitoring());
    assert!(
        store
            .update(|b| b.bind_codex(Some(&old), old_home))
            .is_err()
    );
}

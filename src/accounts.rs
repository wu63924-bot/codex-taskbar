//! 账户配置、绑定代次、查询票据与隔离缓存。
#![allow(dead_code, reason = "批次 C/D 将消费账户编辑、运行态和缓存接口")]

use crate::{provider::QuotaSnapshot, storage::Settings};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{ffi::OsStrExt, fs::OpenOptionsExt},
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
};

const VERSION: u32 = 1;
const LIMIT: u64 = 256 * 1024;
const TTL: u64 = 30 * 60;
const MAX_ACCOUNTS: usize = 128;
const INVALID: &str = "账户配置损坏或版本不受支持";
const IO: &str = "账户存储无法读取或写入";
const MISSING: &str = "账户不存在";
type Result<T> = std::result::Result<T, &'static str>;
type Metadata = BTreeMap<String, Value>;

#[link(name = "bcrypt")]
unsafe extern "system" {
    fn BCryptGenRandom(
        algorithm: *mut core::ffi::c_void,
        buffer: *mut u8,
        len: u32,
        flags: u32,
    ) -> i32;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct AccountId([u8; 16]);
impl AccountId {
    pub fn generate() -> Result<Self> {
        let mut bytes = [0; 16];
        // BCRYPT_USE_SYSTEM_PREFERRED_RNG；没有伪随机回退。
        let status = unsafe { BCryptGenRandom(std::ptr::null_mut(), bytes.as_mut_ptr(), 16, 2) };
        if status < 0 || bytes == [0; 16] {
            return Err("无法生成本地账户标识");
        }
        Ok(Self(bytes))
    }
    pub fn hex(self) -> String {
        self.0.iter().map(|b| format!("{b:02x}")).collect()
    }
    pub fn local_owner(self) -> OwnerProof {
        OwnerProof::verified_local_marker(self.0)
    }
}
impl From<AccountId> for String {
    fn from(value: AccountId) -> Self {
        value.hex()
    }
}
impl TryFrom<String> for AccountId {
    type Error = &'static str;
    fn try_from(value: String) -> Result<Self> {
        if value.len() != 32
            || !value
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return Err(INVALID);
        }
        let mut bytes = [0; 16];
        for (i, b) in bytes.iter_mut().enumerate() {
            *b = u8::from_str_radix(&value[2 * i..2 * i + 2], 16).map_err(|_| INVALID)?;
        }
        if bytes == [0; 16] {
            return Err(INVALID);
        }
        Ok(Self(bytes))
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Codex,
    OpenCodeGo,
}
impl Platform {
    fn legacy_key(self) -> &'static str {
        match self {
            Self::Codex => "codex",
            Self::OpenCodeGo => "opencode",
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::OpenCodeGo => "OpenCode Go",
        }
    }
}

/// `Managed` 指向由本地 AccountId 命名的绑定；实际凭据由 C 管理。
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialRef {
    LegacyCodex,
    LegacyOpenCode,
    Managed,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Icon {
    #[default]
    Platform,
    Circle,
    Square,
    Diamond,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Presentation {
    pub name: String,
    pub icon: Icon,
    pub color: Option<u32>,
    pub visible: bool,
    pub windows: Vec<String>,
    #[serde(flatten)]
    metadata: Metadata,
}
impl Presentation {
    fn valid(&self) -> bool {
        !self.name.trim().is_empty()
            && self.name.chars().count() <= 128
            && !self.name.chars().any(char::is_control)
            && self.color.is_none_or(|n| n <= 0xff_ffff)
            && self.windows.len() <= 8
            && self.windows.iter().all(|w| valid_kind(w))
            && self.windows.iter().collect::<BTreeSet<_>>().len() == self.windows.len()
    }
}
fn valid_kind(w: &str) -> bool {
    !w.is_empty()
        && w.len() <= 32
        && w.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AccountConfig {
    id: AccountId,
    platform: Platform,
    credential: CredentialRef,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    managed_home: Option<AccountId>,
    generation: u64,
    monitoring: bool,
    presentation: Presentation,
    #[serde(flatten)]
    metadata: Metadata,
}
impl AccountConfig {
    pub fn id(&self) -> AccountId {
        self.id
    }
    pub fn platform(&self) -> Platform {
        self.platform
    }
    pub fn credential(&self) -> CredentialRef {
        self.credential
    }
    pub fn managed_home(&self) -> Option<AccountId> {
        self.managed_home
    }
    pub fn monitoring(&self) -> bool {
        self.monitoring
    }
    pub fn presentation(&self) -> &Presentation {
        &self.presentation
    }
    pub(crate) fn stamp(&self) -> Stamp {
        Stamp {
            id: self.id,
            platform: self.platform,
            credential: self.credential,
            managed_home: self.managed_home,
            generation: self.generation,
        }
    }
    fn advance(&mut self) -> Result<()> {
        self.generation = self.generation.checked_add(1).ok_or(INVALID)?;
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct AccountBook {
    version: u32,
    // 数组位置是唯一排序来源，无需重复维护 rank 字段。
    accounts: Vec<AccountConfig>,
    #[serde(flatten)]
    metadata: Metadata,
}
impl AccountBook {
    pub fn accounts(&self) -> &[AccountConfig] {
        &self.accounts
    }
    pub fn get(&self, id: AccountId) -> Option<&AccountConfig> {
        self.accounts.iter().find(|a| a.id == id)
    }
    fn position(&self, id: AccountId) -> Result<usize> {
        self.accounts.iter().position(|a| a.id == id).ok_or(MISSING)
    }
    fn valid(&self) -> bool {
        let mut ids = BTreeSet::new();
        let mut legacy = BTreeSet::new();
        let mut homes = BTreeSet::new();
        self.version == VERSION
            && self.accounts.len() <= MAX_ACCOUNTS
            && self.accounts.iter().all(|a| {
                ids.insert(a.id)
                    && a.generation > 0
                    && a.presentation.valid()
                    && a.managed_home.is_none_or(|home| {
                        a.platform == Platform::Codex
                            && a.credential == CredentialRef::Managed
                            && homes.insert(home)
                    })
                    && match a.credential {
                        CredentialRef::Managed => true,
                        CredentialRef::LegacyCodex => {
                            a.platform == Platform::Codex && legacy.insert(a.credential)
                        }
                        CredentialRef::LegacyOpenCode => {
                            a.platform == Platform::OpenCodeGo && legacy.insert(a.credential)
                        }
                    }
            })
    }
    fn add_with(
        &mut self,
        platform: Platform,
        name: &str,
        credential: CredentialRef,
    ) -> Result<AccountId> {
        let id = AccountId::generate()?;
        if self.accounts.len() == MAX_ACCOUNTS || self.get(id).is_some() {
            return Err(INVALID);
        }
        let presentation = Presentation {
            name: name.into(),
            icon: Icon::Platform,
            color: None,
            visible: true,
            windows: if credential == CredentialRef::Managed {
                vec![crate::provider::window_kind::FIVE_HOUR.into()]
            } else {
                vec![]
            },
            metadata: Metadata::new(),
        };
        if !presentation.valid() {
            return Err("账户显示设置无效");
        }
        self.accounts.push(AccountConfig {
            id,
            platform,
            credential,
            managed_home: None,
            generation: 1,
            monitoring: credential != CredentialRef::Managed,
            presentation,
            metadata: Metadata::new(),
        });
        Ok(id)
    }
    pub fn add(&mut self, platform: Platform, name: &str) -> Result<AccountId> {
        self.add_with(platform, name, CredentialRef::Managed)
    }
    /// 只有同一暂存目录在新进程中成功恢复认证、读取额度后才提交引用。
    pub fn bind_codex(
        &mut self,
        previous: Option<&AccountConfig>,
        home: AccountId,
    ) -> Result<AccountId> {
        if self.accounts.iter().any(|a| a.managed_home == Some(home)) {
            return Err(INVALID);
        }
        if let Some(previous) = previous {
            let i = self.position(previous.id)?;
            let current = &mut self.accounts[i];
            if current.stamp() != previous.stamp() || current.managed_home.is_none() {
                return Err("账户绑定已经变化");
            }
            current.advance()?;
            current.managed_home = Some(home);
            return Ok(current.id);
        }
        let name = (1..=MAX_ACCOUNTS)
            .map(|n| format!("Codex {n}"))
            .find(|name| !self.accounts.iter().any(|a| a.presentation.name == *name))
            .ok_or(INVALID)?;
        let id = self.add(Platform::Codex, &name)?;
        let a = self.accounts.last_mut().unwrap();
        a.managed_home = Some(home);
        a.monitoring = true;
        Ok(id)
    }
    pub fn edit(&mut self, id: AccountId, edit: impl FnOnce(&mut Presentation)) -> Result<()> {
        let i = self.position(id)?;
        let mut presentation = self.accounts[i].presentation.clone();
        edit(&mut presentation);
        if !presentation.valid() {
            return Err("账户显示设置无效");
        }
        self.accounts[i].presentation = presentation;
        Ok(())
    }
    pub fn move_to(&mut self, id: AccountId, index: usize) -> Result<()> {
        let i = self.position(id)?;
        if index >= self.accounts.len() {
            return Err("账户排列位置无效");
        }
        let a = self.accounts.remove(i);
        self.accounts.insert(index, a);
        Ok(())
    }
    pub fn remove(&mut self, id: AccountId) -> Result<()> {
        let i = self.position(id)?;
        self.accounts.remove(i);
        Ok(())
    }
    pub fn set_monitoring(&mut self, id: AccountId, enabled: bool) -> Result<()> {
        let i = self.position(id)?;
        let a = &mut self.accounts[i];
        if a.monitoring != enabled {
            a.advance()?;
            a.monitoring = enabled;
        }
        Ok(())
    }
    /// 即使引用没有变，重新认证也必须产生新代次。
    pub fn rebind(&mut self, id: AccountId, credential: CredentialRef) -> Result<()> {
        let i = self.position(id)?;
        let platform = self.accounts[i].platform;
        let compatible = match credential {
            CredentialRef::Managed => true,
            CredentialRef::LegacyCodex => platform == Platform::Codex,
            CredentialRef::LegacyOpenCode => platform == Platform::OpenCodeGo,
        };
        if !compatible
            || (credential != CredentialRef::Managed
                && self
                    .accounts
                    .iter()
                    .any(|a| a.id != id && a.credential == credential))
        {
            return Err(INVALID);
        }
        self.accounts[i].advance()?;
        self.accounts[i].credential = credential;
        self.accounts[i].managed_home = None;
        Ok(())
    }
    fn migrate(legacy: &Settings) -> Result<Self> {
        let mut book = Self {
            version: VERSION,
            accounts: vec![],
            metadata: Metadata::new(),
        };
        let mut providers = vec![Platform::Codex];
        if legacy.opencode_enabled {
            providers.push(Platform::OpenCodeGo);
        }
        providers.sort_by_key(|p| {
            legacy
                .taskbar
                .order
                .iter()
                .position(|s| s == p.legacy_key())
                .unwrap_or(usize::MAX)
        });
        for p in providers {
            book.add_with(
                p,
                p.label(),
                match p {
                    Platform::Codex => CredentialRef::LegacyCodex,
                    Platform::OpenCodeGo => CredentialRef::LegacyOpenCode,
                },
            )?;
            let a = book.accounts.last_mut().unwrap();
            a.presentation.visible = legacy.taskbar.shows(p.legacy_key());
            if let Some(kind) = legacy
                .icon_windows
                .get(p.legacy_key())
                .filter(|w| valid_kind(w))
            {
                a.presentation.windows.push(kind.clone());
            }
        }
        Ok(book)
    }
}

pub struct AccountStore {
    dir: PathBuf,
}
impl AccountStore {
    pub fn new(dir: &Path) -> Self {
        Self { dir: dir.into() }
    }
    fn path(&self) -> PathBuf {
        self.dir.join("accounts.json")
    }
    fn lock(&self) -> Result<File> {
        fs::create_dir_all(&self.dir).map_err(|_| IO)?;
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .open(self.dir.join("accounts.lock"))
            .map_err(|_| IO)
    }
    fn read_book(&self) -> Result<Option<AccountBook>> {
        let book: Option<AccountBook> = read(&self.path())?;
        if book.as_ref().is_some_and(|b| !b.valid()) {
            return Err(INVALID);
        }
        Ok(book)
    }
    pub fn load_or_migrate(&self) -> Result<AccountBook> {
        if let Some(book) = self.read_book()? {
            return Ok(book);
        }
        // 检查和首次写入放在同一锁内；首次安装前不覆盖现有文件。
        let _lock = self.lock()?;
        if let Some(book) = self.read_book()? {
            return Ok(book);
        }
        let legacy: Settings = read(&self.dir.join("settings.json"))?.unwrap_or_default();
        let book = AccountBook::migrate(&legacy)?;
        atomic_write(&self.path(), &book, false)?;
        Ok(book)
    }
    pub fn startup_warning(&self) -> Option<&'static str> {
        self.load_or_migrate().err().map(|error| match error {
            INVALID => "accounts_storage_invalid",
            IO => "accounts_storage_io",
            _ => "accounts_storage_unavailable",
        })
    }
    pub fn update<T>(&self, edit: impl FnOnce(&mut AccountBook) -> Result<T>) -> Result<T> {
        let _lock = self.lock()?;
        let mut book = self.read_book()?.ok_or(INVALID)?;
        let previous: Vec<_> = book.accounts().iter().map(AccountConfig::stamp).collect();
        let result = edit(&mut book)?;
        if !book.valid() {
            return Err(INVALID);
        }
        atomic_write(&self.path(), &book, true)?;
        for stamp in previous {
            if book.get(stamp.id).is_none_or(|a| a.stamp() != stamp) {
                // 配置已经提交；即使清理失败，读入仍以新配置和代次为准。
                let _ = fs::remove_file(self.cache_path(stamp.id));
            }
        }
        Ok(result)
    }
    pub fn current(&self, config: &AccountConfig) -> bool {
        self.is_current(config.stamp()).unwrap_or(false)
    }
    pub fn clear_cache(&self, id: AccountId) {
        if let Ok(_lock) = self.lock() {
            let _ = fs::remove_file(self.cache_path(id));
        }
    }
    fn cache_path(&self, id: AccountId) -> PathBuf {
        self.dir
            .join("account-cache")
            .join(format!("{}.json", id.hex()))
    }
    fn is_current(&self, stamp: Stamp) -> Result<bool> {
        Ok(self.read_book()?.and_then(|book| {
            book.get(stamp.id)
                .filter(|a| a.monitoring)
                .map(AccountConfig::stamp)
        }) == Some(stamp))
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(IO),
    };
    let mut bytes = Vec::new();
    f.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|_| IO)?;
    if bytes.len() as u64 > LIMIT
        || bytes.iter().copied().find(|b| !b.is_ascii_whitespace()) != Some(b'{')
    {
        return Err(INVALID);
    }
    serde_json::from_slice(&bytes)
        .map(Some)
        .map_err(|_| INVALID)
}
fn atomic_write(path: &Path, value: &impl Serialize, replace: bool) -> Result<()> {
    let bytes = serde_json::to_vec(value).map_err(|_| INVALID)?;
    if bytes.len() as u64 > LIMIT {
        return Err(INVALID);
    }
    let parent = path.parent().ok_or(IO)?;
    fs::create_dir_all(parent).map_err(|_| IO)?;
    // 所有写入共用 accounts.lock；同目录固定暂存名可在下次写入时回收中断残留。
    let temp = parent.join(".accounts-write.tmp");
    match fs::symlink_metadata(&temp) {
        Ok(info) if info.file_type().is_file() => fs::remove_file(&temp).map_err(|_| IO)?,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        _ => return Err(IO),
    }
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&temp)
        .map_err(|_| IO)?;
    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
    let flags = MOVEFILE_WRITE_THROUGH
        | if replace {
            MOVEFILE_REPLACE_EXISTING
        } else {
            0
        };
    if written.is_err()
        || unsafe { MoveFileExW(wide(&temp).as_ptr(), wide(path).as_ptr(), flags) } == 0
    {
        let _ = fs::remove_file(temp);
        return Err(IO);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Stamp {
    id: AccountId,
    platform: Platform,
    credential: CredentialRef,
    generation: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    managed_home: Option<AccountId>,
}

/// 由后续采集层确认的本地不透明归属标记；不得传入真实账户 ID 或凭据。
#[derive(Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
pub struct OwnerProof([u8; 16]);
impl OwnerProof {
    pub fn verified_local_marker(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }
}

#[derive(Clone, Copy)]
pub struct QueryTicket {
    stamp: Stamp,
    request: AccountId,
}
#[derive(Serialize, Deserialize)]
pub struct AccountCache {
    version: u32,
    stamp: Stamp,
    owner: OwnerProof,
    snapshot: QuotaSnapshot,
}
impl AccountCache {
    fn fresh(snapshot: &QuotaSnapshot, now: u64) -> bool {
        now.checked_sub(snapshot.fetched_at)
            .is_some_and(|age| age < TTL)
            && !snapshot.windows.is_empty()
            && snapshot.windows.len() <= 16
            && snapshot.reset_details.len() <= 128
            && snapshot
                .windows
                .iter()
                .all(|w| valid_kind(&w.kind) && (0.0..=100.0).contains(&w.remaining))
            && snapshot
                .windows
                .iter()
                .map(|w| w.kind.as_str())
                .collect::<BTreeSet<_>>()
                .len()
                == snapshot.windows.len()
    }
}

#[derive(Default)]
pub struct AccountRuntime {
    requests: BTreeMap<AccountId, QueryTicket>,
    snapshots: BTreeMap<AccountId, AccountCache>,
}
impl AccountRuntime {
    pub fn forget(&mut self, id: AccountId) {
        self.requests.remove(&id);
        self.snapshots.remove(&id);
    }
    pub fn begin(&mut self, book: &AccountBook, id: AccountId) -> Option<QueryTicket> {
        let stamp = book.get(id).filter(|a| a.monitoring)?.stamp();
        let ticket = QueryTicket {
            stamp,
            request: AccountId::generate().ok()?,
        };
        self.requests.insert(id, ticket);
        Some(ticket)
    }
    fn matches(&self, book: &AccountBook, t: QueryTicket) -> bool {
        book.get(t.stamp.id)
            .is_some_and(|a| a.monitoring && a.stamp() == t.stamp)
            && self
                .requests
                .get(&t.stamp.id)
                .is_some_and(|saved| saved.request == t.request)
    }
    pub fn accept(
        &mut self,
        book: &AccountBook,
        t: QueryTicket,
        owner: OwnerProof,
        snapshot: QuotaSnapshot,
        now: u64,
    ) -> bool {
        if !self.matches(book, t) || !AccountCache::fresh(&snapshot, now) {
            return false;
        }
        self.requests.remove(&t.stamp.id);
        self.snapshots.insert(
            t.stamp.id,
            AccountCache {
                version: VERSION,
                stamp: t.stamp,
                owner,
                snapshot,
            },
        );
        true
    }
    pub fn invalidate(&mut self, book: &AccountBook, t: QueryTicket) -> bool {
        if !self.matches(book, t) {
            return false;
        }
        self.requests.remove(&t.stamp.id);
        self.snapshots.remove(&t.stamp.id);
        true
    }
    fn cache(&self, book: &AccountBook, id: AccountId, now: u64) -> Option<&AccountCache> {
        let a = book.get(id).filter(|a| a.monitoring)?;
        self.snapshots
            .get(&id)
            .filter(|c| c.stamp == a.stamp() && AccountCache::fresh(&c.snapshot, now))
    }
    pub fn snapshot(&self, book: &AccountBook, id: AccountId, now: u64) -> Option<&QuotaSnapshot> {
        self.cache(book, id, now).map(|c| &c.snapshot)
    }
    pub fn persist(
        &self,
        book: &AccountBook,
        store: &AccountStore,
        id: AccountId,
        now: u64,
    ) -> Result<()> {
        let cache = self.cache(book, id, now).ok_or("没有可保存的账户缓存")?;
        let _lock = store.lock()?;
        if !store.is_current(cache.stamp)? {
            return Err("账户绑定已经变化");
        }
        atomic_write(&store.cache_path(id), cache, true)
    }
    /// 调用方须先确认当前凭据实际所属账户；仅通过类型或已登录状态不算确认。
    pub fn restore(
        &mut self,
        book: &AccountBook,
        t: QueryTicket,
        owner: OwnerProof,
        store: &AccountStore,
        now: u64,
    ) -> Result<bool> {
        if !self.matches(book, t) || self.cache(book, t.stamp.id, now).is_some() {
            return Ok(false);
        }
        if !store.is_current(t.stamp).unwrap_or(false) {
            return Ok(false);
        }
        let Ok(Some(cache)): Result<Option<AccountCache>> = read(&store.cache_path(t.stamp.id))
        else {
            // 缓存是可重建数据；损坏或不可读时走重新采集，不视为账户配置错误。
            return Ok(false);
        };
        if cache.version != VERSION
            || cache.stamp != t.stamp
            || cache.owner != owner
            || !AccountCache::fresh(&cache.snapshot, now)
        {
            return Ok(false);
        }
        self.snapshots.insert(t.stamp.id, cache);
        Ok(true)
    }
}

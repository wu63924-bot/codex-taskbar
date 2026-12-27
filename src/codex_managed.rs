use super::{Server, monitor_stopped, now};
use crate::{
    provider::{ErrorKind, FetchCtx, ProviderError, QuotaSnapshot},
    usage,
};
use serde_json::{Value, json};
use std::{
    fs,
    hash::{BuildHasher, RandomState},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{OnceLock, atomic::Ordering},
    time::{Duration, Instant, SystemTime},
};
pub(super) fn official_login_url(url: &str) -> bool {
    url.strip_prefix("https://auth.openai.com/oauth/authorize?")
        .is_some_and(|q| {
            !q.is_empty()
                && q.len() <= 8192
                && q.bytes()
                    .all(|b| b.is_ascii_graphic() && !matches!(b, b'"' | b'\\' | b'#'))
        })
}

pub(super) fn login_completion(value: &Value, expected: &str) -> Option<bool> {
    if expected.is_empty()
        || value.get("method")?.as_str()? != "account/login/completed"
        || value.get("id").is_some()
    {
        return None;
    }
    let params = value.get("params")?;
    if params.get("loginId")?.as_str()? != expected {
        return None;
    }
    params.get("success")?.as_bool()
}

fn auth_error() -> ProviderError {
    ProviderError::from_message(ErrorKind::Auth, "托管认证不可用，请重新连接")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct AuthMarker {
    len: u64,
    modified: SystemTime,
}

/// 仅查看认证缓存文件的元数据，不读取任何内容；外部 CLI 登录/登出会改写它。
fn auth_marker(home: &Path) -> Option<AuthMarker> {
    let dir = fs::symlink_metadata(home.join("secrets")).ok()?;
    if !dir.is_dir() || dir.file_attributes() & 0x400 != 0 {
        return None;
    }
    let meta = fs::symlink_metadata(home.join("secrets").join("codex_auth.age")).ok()?;
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
        return None;
    }
    Some(AuthMarker {
        len: meta.len(),
        modified: meta.modified().ok()?,
    })
}

/// 无法观测认证缓存变化时必须回退到冷查询，不能复用旧暖会话。
pub(crate) fn auth_marker_observable(home: &Path) -> bool {
    auth_marker(home).is_some()
}

pub(super) fn verify_home(home: &Path) -> Result<(), ProviderError> {
    let physical_dir = |p: &Path| {
        fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.file_attributes() & 0x400 == 0)
    };
    // 仅检查文件是否存在；不读取内容，不接受明文认证。
    if !home.is_absolute()
        || !physical_dir(home)
        || !home.parent().is_some_and(physical_dir)
        || !matches!(fs::symlink_metadata(home.join("auth.json")), Err(e) if e.kind() == std::io::ErrorKind::NotFound)
    {
        return Err(auth_error());
    }
    Ok(())
}
pub fn login(
    home: &Path,
    ctx: &FetchCtx,
    window: Duration,
    open_browser: impl FnOnce(&str) -> bool,
) -> Result<(), ProviderError> {
    login_using(home, window, open_browser, || {
        Server::start_configured(ctx.wake, Some(ctx.stop.clone()), Some(home))
    })
}

fn login_using(
    home: &Path,
    window: Duration,
    open_browser: impl FnOnce(&str) -> bool,
    start_server: impl FnOnce() -> Result<Server, ProviderError>,
) -> Result<(), ProviderError> {
    let mut server = start_server()?;
    let start = server.request(
        "account/login/start",
        json!({"type":"chatgpt"}),
        Duration::from_secs(15),
    )?;
    let login_id = start
        .get("loginId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty() && s.len() <= 128)
        .ok_or_else(auth_error)?;
    let result = (|| {
        if server.stopped() {
            return Err(monitor_stopped());
        }
        let url = start
            .get("authUrl")
            .and_then(Value::as_str)
            .filter(|url| start["type"].as_str() == Some("chatgpt") && official_login_url(url))
            .ok_or_else(auth_error)?;
        if !open_browser(url) {
            return Err(ProviderError::from_message(
                ErrorKind::Internal,
                "无法打开默认浏览器",
            ));
        }
        let deadline = Instant::now() + window;
        loop {
            let line = server.receive(deadline)?;
            let Ok(event) = serde_json::from_str(&line) else {
                continue;
            };
            if let Some(success) = login_completion(&event, login_id) {
                if !success {
                    return Err(auth_error());
                }
                if server.stopped() {
                    return Err(monitor_stopped());
                }
                return verify_home(home);
            }
        }
    })();
    if result.is_err() {
        // 尽力通知 CLI；Job 回收监听器，不等待取消回执。
        let _ = server.send(&json!({"id":server.next_id + 1,"method":"account/login/cancel","params":{"loginId":login_id}}));
    }
    result
}

#[derive(Debug)]
pub struct Sample {
    pub snapshot: QuotaSnapshot,
    /// 仅会话内比较；不保存原始标识或跨进程指纹。
    pub owner: u64,
}

fn request(
    server: &mut Server,
    method: &str,
    params: Value,
    cancel: Option<&FetchCtx>,
) -> Result<Value, ProviderError> {
    server
        .request_cancellable(method, params, Duration::from_secs(30), cancel)
        .map_err(|mut error| {
            error.retry_after = server.retry_after;
            error
        })
}

fn read_owner(server: &mut Server, cancel: Option<&FetchCtx>) -> Result<u64, ProviderError> {
    static HASHER: OnceLock<RandomState> = OnceLock::new();
    let response = request(
        server,
        "account/read",
        json!({"refreshToken":false}),
        cancel,
    )?;
    let account = &response["account"];
    let email = account["email"].as_str().filter(|s| !s.trim().is_empty());
    match (account["type"].as_str(), email) {
        (Some("chatgpt"), Some(email)) => {
            Ok(HASHER.get_or_init(RandomState::new).hash_one(email))
        }
        _ => Err(auth_error()),
    }
}

fn read_snapshot(server: &mut Server, cancel: Option<&FetchCtx>) -> Result<QuotaSnapshot, ProviderError> {
    let value = request(server, "account/rateLimits/read", json!({}), cancel)?;
    usage::parse(&value, now())
        .map(|mut snapshot| {
            snapshot.reset_count = None;
            snapshot.reset_details.clear();
            QuotaSnapshot::from(snapshot)
        })
        .ok()
        .filter(|s| !s.windows.is_empty())
        .ok_or_else(|| {
            ProviderError::from_message(
                ErrorKind::Parse,
                "接口响应格式异常（额度字段缺失或不支持）",
            )
        })
}

pub fn sample(home: &Path, ctx: &FetchCtx) -> Result<Sample, ProviderError> {
    sample_using(home, || {
        Server::start_configured(ctx.wake, Some(ctx.stop.clone()), Some(home))
    })
}

#[cfg(test)]
pub(crate) fn sample_at(
    home: &Path,
    ctx: &FetchCtx,
    executable: &Path,
) -> Result<Sample, ProviderError> {
    sample_using(home, || {
        Server::start_executable(
            ctx.wake,
            Some(ctx.stop.clone()),
            Some(home),
            Some(executable.to_path_buf()),
        )
    })
}

fn sample_using(
    home: &Path,
    start_server: impl FnOnce() -> Result<Server, ProviderError>,
) -> Result<Sample, ProviderError> {
    let mut server = start_server()?;
    let owner = read_owner(&mut server, None)?;
    let snapshot = read_snapshot(&mut server, None)?;
    if read_owner(&mut server, None)? != owner || server.stopped() {
        return Err(auth_error());
    }
    verify_home(home)?;
    Ok(Sample { snapshot, owner })
}

/// 单账户暖会话：仅由托管 worker 在单线程内持有和查询。
/// 每次查询仍执行前后归属核验和隔离目录检查；不保存或共享认证信息。
pub struct WarmSession {
    server: Server,
    home: PathBuf,
    owner: Option<u64>,
    auth: Option<AuthMarker>,
    opened_at: Instant,
    last_used: Instant,
}

impl WarmSession {
    pub(crate) fn open(
        home: &Path,
        lifetime: &FetchCtx,
        init_cancel: &FetchCtx,
    ) -> Result<Self, ProviderError> {
        Self::open_using(home, || {
            Server::start_warm(
                home,
                lifetime.wake,
                lifetime.stop.clone(),
                Some(init_cancel),
            )
        })
    }

    #[cfg(test)]
    pub(crate) fn open_with(
        home: &Path,
        lifetime: &FetchCtx,
        init_cancel: &FetchCtx,
        executable: &Path,
    ) -> Result<Self, ProviderError> {
        Self::open_using(home, || {
            Server::start_warm_at(
                home,
                lifetime.wake,
                lifetime.stop.clone(),
                Some(init_cancel),
                executable,
            )
        })
    }

    fn open_using(
        home: &Path,
        start_server: impl FnOnce() -> Result<Server, ProviderError>,
    ) -> Result<Self, ProviderError> {
        let server = start_server()?;
        let auth = auth_marker(home);
        let opened_at = Instant::now();
        Ok(Self {
            server,
            home: home.to_path_buf(),
            owner: None,
            auth,
            opened_at,
            last_used: opened_at,
        })
    }

    pub(crate) fn query(&mut self, cancel: &FetchCtx) -> Result<Sample, ProviderError> {
        verify_home(&self.home)?;
        if cancel.stop.load(Ordering::Acquire) || self.server.stopped() {
            return Err(monitor_stopped());
        }
        if self.auth.is_none() || auth_marker(&self.home) != self.auth {
            return Err(auth_error());
        }
        let observed = read_owner(&mut self.server, Some(cancel))?;
        if self.owner.is_some_and(|expected| expected != observed) {
            return Err(auth_error());
        }
        let snapshot = read_snapshot(&mut self.server, Some(cancel))?;
        if read_owner(&mut self.server, Some(cancel))? != observed {
            return Err(auth_error());
        }
        if cancel.stop.load(Ordering::Acquire) || self.server.stopped() {
            return Err(monitor_stopped());
        }
        verify_home(&self.home)?;
        if cancel.stop.load(Ordering::Acquire) || self.server.stopped() {
            return Err(monitor_stopped());
        }
        if self.auth.is_none() || auth_marker(&self.home) != self.auth {
            return Err(auth_error());
        }
        self.owner = Some(observed);
        self.last_used = Instant::now();
        Ok(Sample { snapshot, owner: observed })
    }

    pub(crate) fn opened_at(&self) -> Instant {
        self.opened_at
    }

    pub(crate) fn last_used(&self) -> Instant {
        self.last_used
    }

    #[cfg(test)]
    pub(crate) fn rewind_for_test(&mut self, age: Duration, idle: Duration) {
        let now = Instant::now();
        self.opened_at = now - age;
        self.last_used = now - idle;
    }
}

#[cfg(test)]
#[path = "codex_managed_tests.rs"]
mod tests;

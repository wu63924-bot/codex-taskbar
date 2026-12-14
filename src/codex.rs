use crate::{
    diagnostics,
    provider::{ErrorKind, FetchCtx, FetchOutput, Provider, ProviderError, QuotaSnapshot},
    storage, usage,
};
use serde_json::{Value, json};
use std::os::windows::{io::AsRawHandle, process::CommandExt};
use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, ChildStdin, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
    },
    thread,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    System::JobObjects::*,
};

#[path = "codex_managed.rs"]
pub mod managed;
use managed::verify_home;
pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

pub fn discover() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("CODEX_TASKBAR_CLI")
        .map(PathBuf::from)
        .filter(|p| p.is_file())
    {
        return Some(path);
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let path = dir.join("codex.exe");
            if path.is_file() {
                return Some(path);
            }
        }
    }
    let base = PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("OpenAI/Codex/bin");
    let mut paths: Vec<_> = fs::read_dir(base)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path().join("codex.exe"))
        .filter(|p| p.is_file())
        .collect();
    paths.sort_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok());
    if let Some(path) = paths.pop() {
        return Some(path);
    }
    for root in [
        std::env::var_os("APPDATA")
            .map(|p| PathBuf::from(p).join("npm/node_modules/@openai/codex")),
        std::env::var_os("USERPROFILE").map(|p| PathBuf::from(p).join(".codex")),
    ]
    .into_iter()
    .flatten()
    {
        for suffix in [
            "vendor/x86_64-pc-windows-msvc/codex/codex.exe",
            "node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/codex/codex.exe",
            "bin/codex.exe",
        ] {
            let path = root.join(suffix);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

pub struct Server {
    child: Child,
    job: HANDLE,
    input: ChildStdin,
    lines: Receiver<String>,
    readers: Vec<thread::JoinHandle<()>>,
    next_id: u64,
    pub notified: bool,
    pub current_account: Option<String>,
    pub retry_after: Option<u64>,
    stderr_kind: Arc<Mutex<Option<&'static str>>>,
    wake: Option<usize>,
    stop: Option<Arc<AtomicBool>>,
}

impl Server {
    pub fn start() -> Result<Self, ProviderError> {
        Self::start_with_wake(None, None)
    }
    pub fn start_with_wake(
        wake: Option<usize>,
        stop: Option<Arc<AtomicBool>>,
    ) -> Result<Self, ProviderError> {
        Self::start_configured(wake, stop, None)
    }

    fn start_configured(
        wake: Option<usize>,
        stop: Option<Arc<AtomicBool>>,
        home: Option<&std::path::Path>,
    ) -> Result<Self, ProviderError> {
        Self::start_executable(wake, stop, home, None)
    }

    fn start_executable(
        wake: Option<usize>,
        stop: Option<Arc<AtomicBool>>,
        home: Option<&std::path::Path>,
        executable: Option<PathBuf>,
    ) -> Result<Self, ProviderError> {
        // 只串行化冷启动和握手；OAuth 等用户时不占用这个锁。
        static INITIALIZING: Mutex<()> = Mutex::new(());
        let _initializing = INITIALIZING.lock().unwrap();
        if stop.as_ref().is_some_and(|s| s.load(Ordering::Acquire)) {
            return Err(monitor_stopped());
        }
        let path = executable
            .or_else(discover)
            .and_then(|p| std::path::absolute(p).ok())
            .ok_or_else(|| ProviderError::from_message(ErrorKind::Internal, "未找到 Codex CLI"))?;
        let mut command = Command::new(path);
        if let Some(home) = home {
            verify_home(home)?;
            command
                .env_clear()
                .env("CODEX_HOME", home)
                .current_dir(home);
            for name in [
                "SystemRoot",
                "SystemDrive",
                "TEMP",
                "TMP",
                "LOCALAPPDATA",
                "APPDATA",
                "USERPROFILE",
                "PATH",
                "HTTP_PROXY",
                "HTTPS_PROXY",
                "ALL_PROXY",
                "NO_PROXY",
            ] {
                if let Some(value) = std::env::var_os(name) {
                    command.env(name, value);
                }
            }
        }
        command
            .args([
                "app-server",
                "--stdio",
                "-c",
                "analytics.enabled=false",
                "-c",
                "otel.exporter=\"none\"",
                "-c",
                "otel.metrics_exporter=\"none\"",
                "-c",
                "otel.trace_exporter=\"none\"",
                "-c",
                "mcp_servers={}",
                "-c",
                "features.plugins=false",
                "-c",
                "features.apps=false",
                "-c",
                "features.code_mode_host=false",
                "-c",
                "features.daemon_auto_start=false",
            ])
            .creation_flags(0x08000000)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if home.is_some() {
            command.args(["-c", "cli_auth_credentials_store=\"keyring\""]);
        }
        let mut child = command
            .spawn()
            .map_err(|_| ProviderError::from_message(ErrorKind::Internal, "无法启动 Codex CLI"))?;
        // Fail closed: a monitor must not leave an unmanaged process tree behind.
        let job = unsafe {
            let job = CreateJobObjectW(std::ptr::null(), std::ptr::null());
            let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
            limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            if job.is_null()
                || SetInformationJobObject(
                    job,
                    JobObjectExtendedLimitInformation,
                    &limits as *const _ as _,
                    std::mem::size_of_val(&limits) as u32,
                ) == 0
                || AssignProcessToJobObject(job, child.as_raw_handle() as HANDLE) == 0
            {
                if !job.is_null() {
                    CloseHandle(job);
                }
                let _ = child.kill();
                let _ = child.wait();
                return Err(ProviderError::from_message(
                    ErrorKind::Internal,
                    "无法管理 Codex 子进程",
                ));
            }
            job
        };
        let input = child.stdin.take().unwrap();
        let output = child.stdout.take().unwrap();
        let mut errors = child.stderr.take().unwrap();
        let (tx, lines) = mpsc::channel();
        let stdout = thread::spawn(move || {
            for line in BufReader::new(output).lines() {
                let Ok(line) = line else { break };
                if tx.send(line).is_err() {
                    break;
                }
                if let Some(event) = wake {
                    unsafe {
                        windows_sys::Win32::System::Threading::SetEvent(event as HANDLE);
                    }
                }
            }
            // 接收者醒来时必须已能观察到 EOF，不能将进程退出误报为 RPC 超时。
            drop(tx);
            if let Some(event) = wake {
                unsafe {
                    windows_sys::Win32::System::Threading::SetEvent(event as HANDLE);
                }
            }
        });
        let stderr_kind = Arc::new(Mutex::new(None));
        let stderr_note = stderr_kind.clone();
        let stderr = thread::spawn(move || {
            let mut buffer = [0; 4096];
            while let Ok(n) = errors.read(&mut buffer) {
                if n == 0 {
                    break;
                }
                let (kind, text) =
                    diagnostics::classify_kind(&String::from_utf8_lossy(&buffer[..n]), None);
                if kind != ErrorKind::Unknown {
                    *stderr_note.lock().unwrap() = Some(text);
                }
            }
        });
        let mut server = Self {
            child,
            job,
            input,
            lines,
            readers: vec![stdout, stderr],
            next_id: 0,
            notified: false,
            current_account: None,
            retry_after: None,
            stderr_kind,
            wake,
            stop,
        };
        server.request("initialize", json!({"clientInfo":{"name":"codex_taskbar","title":"Codex Taskbar","version":env!("CARGO_PKG_VERSION")}}), Duration::from_secs(10))?;
        server.send(&json!({"method":"initialized","params":{}}))?;
        Ok(server)
    }

    fn send(&mut self, value: &Value) -> Result<(), ProviderError> {
        writeln!(self.input, "{value}")
            .and_then(|_| self.input.flush())
            .map_err(|_| ProviderError::from_message(ErrorKind::Internal, "额度服务管道已关闭"))
    }

    fn request(
        &mut self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, ProviderError> {
        self.next_id += 1;
        let id = self.next_id;
        self.retry_after = None;
        *self.stderr_kind.lock().unwrap() = None;
        let started = Instant::now();
        let mut rpc_code = None;
        let mut malformed = false;
        let result = (|| {
            self.send(&json!({"id":id,"method":method,"params":params}))?;
            let deadline = Instant::now() + timeout;
            loop {
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    return Err(request_timeout());
                }
                let line = self.receive(deadline)?;
                let Ok(value) = serde_json::from_str::<Value>(&line) else {
                    malformed = true;
                    continue;
                };
                if is_notification(&value) {
                    self.notified = true;
                    continue;
                }
                if let Some(result) = response(&value, id) {
                    if let Some(error) = value.get("error") {
                        rpc_code = error.get("code").and_then(Value::as_i64);
                        self.retry_after = diagnostics::rpc(error).2;
                    }
                    return result;
                }
            }
        })();
        let result = result.map_err(|error: ProviderError| {
            if malformed && error.kind == ErrorKind::Timeout {
                ProviderError::from_message(ErrorKind::Parse, "接口响应格式异常")
            } else {
                error
            }
        });
        // A stop request is not a query failure and must not pollute the log.
        if let Err(error) = &result
            && !self.stopped()
        {
            let stderr = self.stderr_kind.lock().unwrap().unwrap_or("none");
            storage::log(&format!(
                "query_failed method={method} elapsed_ms={} rpc_code={rpc_code:?} category={} stderr_category={stderr}",
                started.elapsed().as_millis(),
                error.message
            ));
        }
        result
    }

    fn receive(&self, deadline: Instant) -> Result<String, ProviderError> {
        loop {
            if self.stopped() {
                return Err(monitor_stopped());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err(request_timeout());
            }
            match self.lines.try_recv() {
                Ok(line) => return Ok(line),
                Err(mpsc::TryRecvError::Disconnected) => return Err(service_exited()),
                Err(mpsc::TryRecvError::Empty) => {}
            }
            if let Some(event) = self.wake {
                let millis = left.as_millis().saturating_add(1).min(u32::MAX as u128 - 1) as u32;
                unsafe {
                    windows_sys::Win32::System::Threading::WaitForSingleObject(
                        event as HANDLE,
                        millis,
                    );
                }
            } else {
                return self.lines.recv_timeout(left).map_err(|e| match e {
                    mpsc::RecvTimeoutError::Timeout => request_timeout(),
                    _ => service_exited(),
                });
            }
        }
    }

    fn stopped(&self) -> bool {
        self.stop
            .as_ref()
            .is_some_and(|s| s.load(Ordering::Acquire))
    }

    pub fn read(&mut self) -> Result<FetchOutput, ProviderError> {
        let account = self.request(
            "account/read",
            json!({"refreshToken":false}),
            Duration::from_secs(30),
        )?;
        let data = account
            .get("account")
            .filter(|a| !a.is_null())
            .ok_or_else(|| ProviderError::from_message(ErrorKind::Auth, "请确认 Codex CLI 已登录"))?;
        if !matches!(
            data.get("type").and_then(Value::as_str),
            Some("chatgpt" | "chatgptAuthTokens")
        ) {
            return Err(ProviderError::from_message(
                ErrorKind::Auth,
                "当前登录方式不支持 ChatGPT 额度",
            ));
        }
        // Only a non-credential fingerprint is retained; never serialize the account response.
        use std::hash::{Hash, Hasher};
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        data.to_string().hash(&mut hash);
        let key = format!("{:016x}", hash.finish());
        self.current_account = Some(key.clone());
        let value = self.request(
            "account/rateLimits/read",
            json!({}),
            Duration::from_secs(30),
        )?;
        let snapshot = usage::parse(&value, now()).map_err(|_| {
            storage::log("query_failed method=account/rateLimits/read category=接口响应格式异常");
            ProviderError::from_message(
                ErrorKind::Parse,
                "接口响应格式异常（额度字段缺失或不支持）",
            )
        })?;
        Ok(FetchOutput {
            snapshot: QuotaSnapshot::from(snapshot),
            account_key: Some(key),
        })
    }

    pub fn drain_notifications(&mut self) -> Result<bool, ProviderError> {
        let mut notified = std::mem::take(&mut self.notified);
        loop {
            match self.lines.try_recv() {
                Ok(line) => {
                    if serde_json::from_str::<Value>(&line).is_ok_and(|v| is_notification(&v)) {
                        notified = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => return Err(service_exited()),
            }
        }
        if self
            .child
            .try_wait()
            .map_err(|_| ProviderError::from_message(ErrorKind::Internal, "无法检查额度服务"))?
            .is_some()
        {
            return Err(service_exited());
        }
        Ok(notified)
    }
}

fn is_notification(value: &Value) -> bool {
    matches!(
        value.get("method").and_then(Value::as_str),
        Some("account/rateLimits/updated" | "account/updated")
    )
}

fn request_timeout() -> ProviderError {
    ProviderError::from_message(ErrorKind::Timeout, "网络超时（额度查询超时）")
}

fn service_exited() -> ProviderError {
    ProviderError::from_message(ErrorKind::Internal, "额度服务已退出")
}

fn monitor_stopped() -> ProviderError {
    ProviderError::from_message(ErrorKind::Internal, "监控已停止")
}

fn response(value: &Value, id: u64) -> Option<Result<Value, ProviderError>> {
    if value.get("id").and_then(Value::as_u64) != Some(id) {
        return None;
    }
    Some(if let Some(error) = value.get("error") {
        let (kind, text, _) = diagnostics::rpc(error);
        Err(ProviderError::from_message(kind, text))
    } else {
        value.get("result").cloned().ok_or_else(|| {
            ProviderError::from_message(ErrorKind::Parse, "接口响应格式异常（额度响应不完整）")
        })
    })
}

impl Drop for Server {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.job);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        for reader in self.readers.drain(..) {
            let _ = reader.join();
        }
    }
}

/// Codex 平台适配器：复用既有 RPC、CLI 发现与 Job Object 进程回收。
pub struct CodexProvider {
    server: Option<Server>,
}

impl CodexProvider {
    pub fn new() -> Self {
        Self { server: None }
    }
}

impl Provider for CodexProvider {
    fn id(&self) -> &'static str {
        "codex"
    }
    fn fetch(&mut self, ctx: &FetchCtx) -> Result<FetchOutput, ProviderError> {
        if self.server.is_none() {
            self.server = Some(Server::start_with_wake(
                ctx.wake,
                Some(ctx.stop.clone()),
            )?);
        }
        self.server.as_mut().unwrap().read()
    }
    fn on_wake(&mut self) -> Result<bool, ProviderError> {
        match self.server.as_mut() {
            Some(server) => server.drain_notifications(),
            None => Ok(false),
        }
    }
    fn on_success(&mut self) {
        if let Some(server) = self.server.as_mut() {
            server.notified = false;
        }
    }
    fn on_failure(&mut self, _error: &ProviderError) -> Option<String> {
        let current = self
            .server
            .as_ref()
            .and_then(|server| server.current_account.clone());
        // 与改造前一致：失败后丢弃子进程，下次查询惰性重建。
        self.server = None;
        current
    }

    fn load_cache(&mut self, now: u64) -> Option<(QuotaSnapshot, String)> {
        let cache = storage::load::<crate::storage::Cache>("cache.json").filter(|c| c.valid(now))?;
        Some((QuotaSnapshot::from(cache.snapshot), cache.account_key))
    }

    fn save_cache(&mut self, snapshot: &QuotaSnapshot, account_key: &str) -> bool {
        storage::save(
            "cache.json",
            &crate::storage::Cache {
                snapshot: usage::Snapshot::from(snapshot),
                account_key: account_key.to_string(),
            },
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::managed::{login_completion, official_login_url};
    use super::*;
    #[test]
    fn response_ids_and_notifications_are_separate() {
        assert!(response(&json!({"id":9,"result":{}}), 8).is_none());
        assert!(is_notification(
            &json!({"method":"account/rateLimits/updated"})
        ));
        assert!(!is_notification(&json!({"method":"thread/started"})));
        assert_eq!(
            response(&json!({"id":8,"result":{"ok":true}}), 8)
                .unwrap()
                .unwrap(),
            json!({"ok":true})
        );
    }
    #[test]
    fn rpc_errors_never_leak_payloads() {
        let error = response(
            &json!({"id":1,"error":{"message":"SECRET_ACCOUNT_TOKEN"}}),
            1,
        )
        .unwrap()
        .unwrap_err();
        assert!(!error.message.contains("SECRET"));
        assert_eq!(error.kind, ErrorKind::Unknown);
        assert!(response(&json!({"id":1}), 1).unwrap().is_err());
    }

    #[test]
    fn managed_oauth_accepts_only_exact_completion_and_official_https() {
        let event = |id, success| json!({"method":"account/login/completed","params":{"loginId":id,"success":success}});
        assert_eq!(
            login_completion(&event(json!("one"), true), "one"),
            Some(true)
        );
        assert_eq!(
            login_completion(&event(json!("one"), false), "one"),
            Some(false)
        );
        assert_eq!(login_completion(&event(json!("other"), true), "one"), None);
        assert_eq!(login_completion(&event(Value::Null, true), "one"), None);
        assert!(official_login_url(
            "https://auth.openai.com/oauth/authorize?state=mock"
        ));
        for url in [
            "https://auth.openai.com.evil.invalid/oauth/authorize?x",
            "http://auth.openai.com/oauth/authorize?x",
            "https://auth.openai.com/oauth/authorize?x\r\n",
            "https://auth.openai.com/logout?x",
        ] {
            assert!(!official_login_url(url));
        }
    }
}

use crate::{
    diagnostics, storage,
    usage::{self, Snapshot},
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
    pub fn start() -> Result<Self, String> {
        Self::start_with_wake(None, None)
    }
    pub fn start_with_wake(
        wake: Option<usize>,
        stop: Option<Arc<AtomicBool>>,
    ) -> Result<Self, String> {
        let path = discover().ok_or("未找到 Codex CLI")?;
        let mut child = Command::new(path)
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
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|_| "无法启动 Codex CLI")?;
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
                return Err("无法管理 Codex 子进程".into());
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
                let kind = diagnostics::classify(&String::from_utf8_lossy(&buffer[..n]), None);
                if !kind.contains("原因未知") {
                    *stderr_note.lock().unwrap() = Some(kind);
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

    fn send(&mut self, value: &Value) -> Result<(), String> {
        writeln!(self.input, "{value}")
            .and_then(|_| self.input.flush())
            .map_err(|_| "额度服务管道已关闭".into())
    }

    fn request(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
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
                    return Err("网络超时（额度查询超时）".into());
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
                        self.retry_after = diagnostics::rpc(error).1;
                    }
                    return result;
                }
            }
        })();
        let result = result.map_err(|e| {
            if malformed && e.contains("超时") {
                "接口响应格式异常".into()
            } else {
                e
            }
        });
        if let Err(error) = &result
            && error != "监控已停止"
        {
            let stderr = self.stderr_kind.lock().unwrap().unwrap_or("none");
            storage::log(&format!(
                "query_failed method={method} elapsed_ms={} rpc_code={rpc_code:?} category={error} stderr_category={stderr}",
                started.elapsed().as_millis()
            ));
        }
        result
    }

    fn receive(&self, deadline: Instant) -> Result<String, String> {
        loop {
            if self
                .stop
                .as_ref()
                .is_some_and(|s| s.load(Ordering::Acquire))
            {
                return Err("监控已停止".into());
            }
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Err("网络超时（额度查询超时）".into());
            }
            match self.lines.try_recv() {
                Ok(line) => return Ok(line),
                Err(mpsc::TryRecvError::Disconnected) => return Err("额度服务已退出".into()),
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
                    mpsc::RecvTimeoutError::Timeout => "网络超时（额度查询超时）".into(),
                    _ => "额度服务已退出".into(),
                });
            }
        }
    }

    pub fn read(&mut self) -> Result<(Snapshot, String), String> {
        let account = self.request(
            "account/read",
            json!({"refreshToken":false}),
            Duration::from_secs(30),
        )?;
        let data = account
            .get("account")
            .filter(|a| !a.is_null())
            .ok_or("请确认 Codex CLI 已登录")?;
        if !matches!(
            data.get("type").and_then(Value::as_str),
            Some("chatgpt" | "chatgptAuthTokens")
        ) {
            return Err("当前登录方式不支持 ChatGPT 额度".into());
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
            "接口响应格式异常（额度字段缺失或不支持）".to_string()
        })?;
        Ok((snapshot, key))
    }

    pub fn drain_notifications(&mut self) -> Result<bool, String> {
        let mut notified = std::mem::take(&mut self.notified);
        loop {
            match self.lines.try_recv() {
                Ok(line) => {
                    if serde_json::from_str::<Value>(&line).is_ok_and(|v| is_notification(&v)) {
                        notified = true;
                    }
                }
                Err(mpsc::TryRecvError::Empty) => break,
                Err(_) => return Err("额度服务已退出".into()),
            }
        }
        if self
            .child
            .try_wait()
            .map_err(|_| "无法检查额度服务")?
            .is_some()
        {
            return Err("额度服务已退出".into());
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

fn response(value: &Value, id: u64) -> Option<Result<Value, String>> {
    if value.get("id").and_then(Value::as_u64) != Some(id) {
        return None;
    }
    Some(if let Some(error) = value.get("error") {
        Err(diagnostics::rpc(error).0.into())
    } else {
        value
            .get("result")
            .cloned()
            .ok_or("接口响应格式异常（额度响应不完整）".into())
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

#[cfg(test)]
mod tests {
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
        assert!(!error.contains("SECRET"));
        assert!(response(&json!({"id":1}), 1).unwrap().is_err());
    }
}

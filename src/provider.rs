//! 平台无关的额度模型、结构化错误与采集接口。
//!
//! 设计约束：
//! - 内存模型使用窗口集合（`QuotaSnapshot::windows`），新增平台只需新增 kind，无需新增固定字段。
//! - 磁盘格式与 `--probe` 输出沿用 `usage::Snapshot` 的旧结构，通过双向 `From` 转换，
//!   因此旧 `cache.json` 可直接读入，未知 kind 不落盘。
//! - 内部错误处理只用 `ErrorKind`，不依赖用户可见文案。
use crate::usage::{self, ResetCredit, Snapshot};
use serde::{Deserialize, Serialize};
use std::sync::{
    Arc,
    atomic::AtomicBool,
};

/// 已知窗口标识。新增平台窗口时在此追加常量，不需要改动 `QuotaSnapshot`。
pub mod window_kind {
    pub const FIVE_HOUR: &str = "five_hour";
    pub const WEEKLY: &str = "weekly";
    pub const MONTHLY: &str = "monthly";
}
/// 结构化错误分类。用户要求区分认证失效、网络异常、超时、限频、解析异常与平台内部异常。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorKind {
    /// 认证失效或未登录。
    Auth,
    /// 服务端明确拒绝访问（HTTP 403）。
    Denied,
    /// 代理、DNS、连接失败。
    Network,
    /// 请求或响应超时。
    Timeout,
    /// 限频（HTTP 429 等）。
    RateLimited,
    /// 响应结构不符合预期。
    Parse,
    /// 平台内部或本地环境错误（CLI 缺失、管道关闭、子进程退出）。
    Internal,
    /// 服务端返回错误但未提供可分类信息。
    Unknown,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ProviderError {
    pub kind: ErrorKind,
    /// 用户可见文案，保持与改造前逐字一致。
    pub message: String,
    pub retry_after: Option<u64>,
}

impl ProviderError {
    pub fn new(kind: ErrorKind, message: impl Into<String>, retry_after: Option<u64>) -> Self {
        Self {
            kind,
            message: message.into(),
            retry_after,
        }
    }
    pub fn from_message(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self::new(kind, message, None)
    }
}

impl std::fmt::Display for ProviderError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

/// 单个额度窗口。条目缺失表示「额度未知」，`remaining == 0.0` 表示真实耗尽。
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuotaWindow {
    pub kind: String,
    pub remaining: f64,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    pub windows: Vec<QuotaWindow>,
    pub reset_count: Option<u64>,
    pub reset_details: Vec<ResetCredit>,
    pub fetched_at: u64,
}

impl QuotaSnapshot {
    pub fn window(&self, kind: &str) -> Option<&QuotaWindow> {
        self.windows.iter().find(|w| w.kind == kind)
    }
}

impl From<Snapshot> for QuotaSnapshot {
    fn from(snapshot: Snapshot) -> Self {
        let mut windows = Vec::with_capacity(2);
        if let Some(window) = snapshot.five_hour {
            windows.push(QuotaWindow {
                kind: window_kind::FIVE_HOUR.into(),
                remaining: window.remaining,
                resets_at: window.resets_at,
            });
        }
        if let Some(window) = snapshot.weekly {
            windows.push(QuotaWindow {
                kind: window_kind::WEEKLY.into(),
                remaining: window.remaining,
                resets_at: window.resets_at,
            });
        }
        Self {
            windows,
            reset_count: snapshot.reset_count,
            reset_details: snapshot.reset_details,
            fetched_at: snapshot.fetched_at,
        }
    }
}

/// 磁盘与 `--probe` 输出因为有这一层转换而保持旧结构；未知 kind 不落盘。
impl From<&QuotaSnapshot> for Snapshot {
    fn from(snapshot: &QuotaSnapshot) -> Self {
        Snapshot {
            five_hour: snapshot
                .window(window_kind::FIVE_HOUR)
                .map(|w| usage::Window {
                    remaining: w.remaining,
                    resets_at: w.resets_at,
                }),
            weekly: snapshot.window(window_kind::WEEKLY).map(|w| usage::Window {
                remaining: w.remaining,
                resets_at: w.resets_at,
            }),
            reset_count: snapshot.reset_count,
            reset_details: snapshot.reset_details.clone(),
            fetched_at: snapshot.fetched_at,
        }
    }
}

/// 一次查询的上下文：复用现有的事件唤醒与停止标志，不引入新线程模型。
pub struct FetchCtx {
    pub wake: Option<usize>,
    pub stop: Arc<AtomicBool>,
}

pub struct FetchOutput {
    pub snapshot: QuotaSnapshot,
    /// 非凭据账户指纹，仅 Codex 提供。
    pub account_key: Option<String>,
}

/// 采集接口。实现方负责自身的超时与 `ctx.stop` 检查。
/// Provider 在 worker 线程内构造与使用，不跨线程转移，因此不强制 `Send`；
/// 平台实现可持有不可跨线程的句柄（如 Codex 子进程句柄），由所在线程独占。
pub trait Provider {
    /// 平台标识；P3 多平台注册与分文件缓存会使用，本轮单平台保留接口契约。
    #[allow(dead_code)]
    fn id(&self) -> &'static str;
    fn fetch(&mut self, ctx: &FetchCtx) -> Result<FetchOutput, ProviderError>;
    /// 处理平台推送的更新通知；默认无。
    fn on_wake(&mut self) -> Result<bool, ProviderError> {
        Ok(false)
    }
    /// 成功后清理推送状态。
    fn on_success(&mut self) {}
    /// 失败后清理平台资源，返回失败前观察到的账户指纹（若有），供上层判断账户切换。
    fn on_failure(&mut self, _error: &ProviderError) -> Option<String> {
        None
    }

    /// 读取该平台缓存，返回（快照，账户指纹）；无缓存或校验失败时返回 None。
    fn load_cache(&mut self, now: u64) -> Option<(QuotaSnapshot, String)>;
    /// 写入该平台缓存，返回是否成功；调用方负责节流。
    fn save_cache(&mut self, snapshot: &QuotaSnapshot, account_key: &str) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parsed(five: f64, weekly: f64) -> Snapshot {
        crate::usage::parse(
            &serde_json::json!({
                "rateLimits":{
                    "primary":{"windowDurationMins":300,"usedPercent":100.0-five,"resetsAt":11},
                    "secondary":{"windowDurationMins":10080,"usedPercent":100.0-weekly,"resetsAt":22}
                },
                "rateLimitResetCredits":{"availableCount":2,"credits":[]}
            }),
            7,
        )
        .unwrap()
    }

    #[test]
    fn window_set_round_trips_known_kinds() {
        let old = parsed(73.0, 61.0);
        let model = QuotaSnapshot::from(old.clone());
        assert_eq!(model.windows.len(), 2);
        assert_eq!(model.window(window_kind::FIVE_HOUR).unwrap().remaining, 73.0);
        assert_eq!(model.window(window_kind::WEEKLY).unwrap().resets_at, Some(22));
        let back = Snapshot::from(&model);
        assert_eq!(back, old);
    }

    #[test]
    fn missing_window_is_not_zero() {
        let snapshot = crate::usage::parse(
            &serde_json::json!({"rateLimits":{"primary":{"windowDurationMins":10080,"usedPercent":31}}}),
            7,
        )
        .unwrap();
        let model = QuotaSnapshot::from(snapshot);
        assert!(model.window(window_kind::FIVE_HOUR).is_none());
        assert_eq!(model.window(window_kind::WEEKLY).unwrap().remaining, 69.0);
    }

    #[test]
    fn unknown_kind_never_reaches_disk() {
        let model = QuotaSnapshot {
            windows: vec![
                QuotaWindow {
                    kind: "future_window".into(),
                    remaining: 12.0,
                    resets_at: None,
                },
                QuotaWindow {
                    kind: window_kind::FIVE_HOUR.into(),
                    remaining: 40.0,
                    resets_at: None,
                },
            ],
            reset_count: None,
            reset_details: vec![],
            fetched_at: 7,
        };
        let legacy = Snapshot::from(&model);
        assert_eq!(legacy.five_hour.unwrap().remaining, 40.0);
        assert!(legacy.weekly.is_none());
    }

    #[test]
    fn legacy_cache_reads_into_model() {
        // 与改造前 cache.json 完全一致的结构（指纹为测试假值）。
        let legacy: crate::storage::Cache = serde_json::from_str(
            r#"{"snapshot":{"five_hour":{"remaining":98.0,"resets_at":1795748415},
                "weekly":{"remaining":78.0,"resets_at":1796214972},
                "reset_count":2,
                "reset_details":[{"expires_at":1797108916}],
                "fetched_at":1795744772},
               "account_key":"0123456789abcdef"}"#,
        )
        .unwrap();
        assert!(legacy.valid(1795744772));
        let model = QuotaSnapshot::from(legacy.snapshot);
        assert_eq!(model.window(window_kind::FIVE_HOUR).unwrap().remaining, 98.0);
        assert_eq!(model.reset_details.len(), 1);
    }
}

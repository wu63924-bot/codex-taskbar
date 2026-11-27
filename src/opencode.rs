//! OpenCode Go 平台：额度查询、响应解析与独立缓存。
//!
//! 事实标注：
//! - `GET https://opencode.ai/zen/go/v1/usage` 无凭据返回 401，端点存在（已验证）。
//! - 响应字段结构来自第三方实现 CodexBar 文档，**待验证**：本模块把「percent 是已用还是剩余」
//!   集中在 `used_percent()` 一处，实测后只需改该函数。
//! - 本机未配置 `OPENCODE_API_KEY`，真实账户验收尚未完成。
use crate::{
    http,
    provider::{
        ErrorKind, FetchCtx, FetchOutput, Provider, ProviderError, QuotaSnapshot, QuotaWindow,
        window_kind,
    },
    storage,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::atomic::Ordering;

const ENDPOINT: &str = "/zen/go/v1/usage";
const HOST: &str = "opencode.ai";
/// 单窗口重置秒数上限（30 天），超出视为异常数据。
const MAX_RESET_SECONDS: u64 = 2_592_000;

/// 独立缓存文件，与 Codex 的 `cache.json` 互不影响。
#[derive(Clone, Serialize, Deserialize)]
pub struct OpencodeCache {
    pub snapshot: QuotaSnapshot,
    pub account_key: String,
}

impl OpencodeCache {
    fn valid(&self, now: u64) -> bool {
        self.account_key.len() == 16
            && self.account_key.bytes().all(|b| b.is_ascii_hexdigit())
            && self.snapshot.fetched_at <= now
            && self.snapshot.reset_details.len() <= 128
            && self.snapshot.windows.len() <= 8
            && self
                .snapshot
                .windows
                .iter()
                .all(|w| w.remaining.is_finite() && (0.0..=100.0).contains(&w.remaining))
    }
}

pub fn api_key() -> Option<String> {
    std::env::var("OPENCODE_API_KEY")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

/// 启用前的前置条件检查；返回用户可见原因，不暴露凭据本身。
pub fn activation_blocker() -> Option<&'static str> {
    api_key()
        .is_none()
        .then_some("未检测到环境变量 OPENCODE_API_KEY，无法启用 OpenCode Go")
}

/// 非凭据指纹：FNV-1a 64 位，仅用于判断缓存是否属于当前账户。
fn fingerprint(key: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in key.as_bytes() {
        hash ^= *byte as u64;
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// 字段语义集中点。
///
/// 假设（`待验证`）：`percent`/`usagePercent` 表示**已用**百分比（0..100），
/// `usedPercent` 同义；剩余 = 100 - 已用。若实测为「剩余」，只需改这一个函数。
fn used_percent(window: &Value) -> Option<f64> {
    ["usedPercent", "percent", "usagePercent"]
        .into_iter()
        .find_map(|field| window.get(field).and_then(Value::as_f64))
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 100.0))
}

fn reset_at(window: &Value, now: u64) -> Option<i64> {
    if let Some(seconds) = window.get("resetInSec").and_then(Value::as_u64) {
        return (seconds > 0 && seconds <= MAX_RESET_SECONDS)
            .then(|| now.saturating_add(seconds) as i64);
    }
    if let Some(at) = window
        .get("resetsAt")
        .or_else(|| window.get("resets_at"))
        .and_then(Value::as_i64)
    {
        return (at > 0 && at < 253_402_300_800).then_some(at);
    }
    None
}

fn push_window(out: &mut Vec<QuotaWindow>, window: &Value, kind: &str, now: u64) {
    let Some(used) = used_percent(window) else {
        return;
    };
    out.push(QuotaWindow {
        kind: kind.into(),
        remaining: (100.0 - used).clamp(0.0, 100.0),
        resets_at: reset_at(window, now),
    });
}

/// 解析额度响应。两种已知形状都接受，缺失窗口直接不入集合（表示未知，不填 0）。
pub fn parse_usage(value: &Value, now: u64) -> Result<QuotaSnapshot, ProviderError> {
    let mut windows = Vec::new();
    let grouped = [
        ("rolling", window_kind::FIVE_HOUR),
        ("weekly", window_kind::WEEKLY),
        ("monthly", window_kind::MONTHLY),
    ];
    let flat = [
        ("rollingUsage", window_kind::FIVE_HOUR),
        ("weeklyUsage", window_kind::WEEKLY),
        ("monthlyUsage", window_kind::MONTHLY),
    ];
    if let Some(usage) = value.get("usage").filter(|v| v.is_object()) {
        for (field, kind) in grouped {
            if let Some(window) = usage.get(field) {
                push_window(&mut windows, window, kind, now);
            }
        }
    } else {
        for (field, kind) in flat {
            if let Some(window) = value.get(field) {
                push_window(&mut windows, window, kind, now);
            }
        }
    }
    if windows.is_empty() {
        return Err(ProviderError::from_message(
            ErrorKind::Parse,
            "接口响应格式异常（额度字段缺失）",
        ));
    }
    Ok(QuotaSnapshot {
        windows,
        reset_count: None,
        reset_details: Vec::new(),
        fetched_at: now,
    })
}

/// 响应体 → 额度快照；非法 JSON 归为解析异常。
pub fn parse_body(body: &str, now: u64) -> Result<QuotaSnapshot, ProviderError> {
    let value: Value = serde_json::from_str(body).map_err(|_| {
        ProviderError::from_message(ErrorKind::Parse, "接口响应格式异常（JSON 无效）")
    })?;
    parse_usage(&value, now)
}

pub struct OpencodeProvider {
    account: Option<String>,
}

impl OpencodeProvider {
    pub fn new() -> Self {
        Self { account: None }
    }
}

impl Default for OpencodeProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Provider for OpencodeProvider {
    fn id(&self) -> &'static str {
        "opencode"
    }

    fn fetch(&mut self, ctx: &FetchCtx) -> Result<FetchOutput, ProviderError> {
        if ctx.stop.load(Ordering::Acquire) {
            return Err(ProviderError::from_message(ErrorKind::Internal, "监控已停止"));
        }
        // 未配置凭据属于需要用户处理的认证问题，按认证类退避，避免高频重试刷日志。
        let key = api_key().ok_or_else(|| {
            ProviderError::from_message(ErrorKind::Auth, "未配置 OPENCODE_API_KEY")
        })?;
        let response = http::get(&http::Request {
            host: HOST,
            path: ENDPOINT,
            bearer: Some(&key),
        })?;
        let snapshot = parse_body(&response.body, crate::codex::now())?;
        let account = fingerprint(&key);
        self.account = Some(account.clone());
        Ok(FetchOutput {
            snapshot,
            account_key: Some(account),
        })
    }

    fn on_failure(&mut self, _error: &ProviderError) -> Option<String> {
        self.account.clone()
    }

    fn load_cache(&mut self, now: u64) -> Option<(QuotaSnapshot, String)> {
        let cache = storage::load::<OpencodeCache>("cache-opencode.json").filter(|c| c.valid(now))?;
        let key = api_key()?;
        if fingerprint(&key) != cache.account_key {
            return None;
        }
        self.account = Some(cache.account_key.clone());
        Some((cache.snapshot, cache.account_key))
    }

    fn save_cache(&mut self, snapshot: &QuotaSnapshot, account_key: &str) -> bool {
        storage::save(
            "cache-opencode.json",
            &OpencodeCache {
                snapshot: snapshot.clone(),
                account_key: account_key.to_string(),
            },
        )
        .is_ok()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn kinds(snapshot: &QuotaSnapshot) -> Vec<&str> {
        snapshot.windows.iter().map(|w| w.kind.as_str()).collect()
    }

    #[test]
    fn parses_grouped_three_windows() {
        let value = json!({
            "usage": {
                "rolling": {"percent": 15.0, "resetInSec": 3600},
                "weekly": {"percent": 38.0, "resetInSec": 86_400},
                "monthly": {"percent": 9.0, "resetsAt": 1_795_000_000}
            }
        });
        let snapshot = parse_usage(&value, 1_000).unwrap();
        assert_eq!(kinds(&snapshot), vec!["five_hour", "weekly", "monthly"]);
        assert_eq!(snapshot.window(window_kind::FIVE_HOUR).unwrap().remaining, 85.0);
        assert_eq!(snapshot.window(window_kind::WEEKLY).unwrap().remaining, 62.0);
        assert_eq!(
            snapshot.window(window_kind::FIVE_HOUR).unwrap().resets_at,
            Some(4_600)
        );
        assert_eq!(
            snapshot.window(window_kind::MONTHLY).unwrap().resets_at,
            Some(1_795_000_000)
        );
    }

    #[test]
    fn parses_flat_legacy_shape() {
        let value = json!({
            "rollingUsage": {"usagePercent": 15.0, "resetInSec": 60},
            "weeklyUsage": {"usagePercent": 62.0}
        });
        let snapshot = parse_usage(&value, 10).unwrap();
        assert_eq!(kinds(&snapshot), vec!["five_hour", "weekly"]);
        assert_eq!(snapshot.window(window_kind::WEEKLY).unwrap().remaining, 38.0);
        assert!(snapshot.window(window_kind::MONTHLY).is_none());
    }

    #[test]
    fn missing_windows_stay_absent_not_zero() {
        let value = json!({"usage": {"weekly": {"percent": 30.0}}});
        let snapshot = parse_usage(&value, 10).unwrap();
        assert!(snapshot.window(window_kind::FIVE_HOUR).is_none());
        assert!(snapshot.window(window_kind::MONTHLY).is_none());
        assert_eq!(snapshot.window(window_kind::WEEKLY).unwrap().remaining, 70.0);
    }

    #[test]
    fn exhausted_quota_is_real_zero() {
        let value = json!({"usage": {"rolling": {"percent": 100.0}}});
        let snapshot = parse_usage(&value, 10).unwrap();
        assert_eq!(snapshot.window(window_kind::FIVE_HOUR).unwrap().remaining, 0.0);
    }

    #[test]
    fn out_of_range_and_invalid_numbers_are_clamped_or_dropped() {
        let value = json!({
            "usage": {
                "rolling": {"percent": 140.0},
                "weekly": {"percent": -20.0},
                "monthly": {"percent": "abc"}
            }
        });
        let snapshot = parse_usage(&value, 10).unwrap();
        assert_eq!(snapshot.window(window_kind::FIVE_HOUR).unwrap().remaining, 0.0);
        assert_eq!(snapshot.window(window_kind::WEEKLY).unwrap().remaining, 100.0);
        assert!(snapshot.window(window_kind::MONTHLY).is_none());
    }

    #[test]
    fn invalid_reset_values_become_unknown() {
        let value = json!({
            "usage": {
                "rolling": {"percent": 10.0, "resetInSec": 0},
                "weekly": {"percent": 10.0, "resetInSec": 99_999_999},
                "monthly": {"percent": 10.0, "resetsAt": -5}
            }
        });
        let snapshot = parse_usage(&value, 10).unwrap();
        for window in &snapshot.windows {
            assert_eq!(window.resets_at, None, "{}", window.kind);
        }
    }

    #[test]
    fn empty_payload_is_parse_error() {
        assert_eq!(parse_usage(&json!({}), 10).unwrap_err().kind, ErrorKind::Parse);
        assert_eq!(
            parse_usage(&json!({"usage": {}}), 10).unwrap_err().kind,
            ErrorKind::Parse
        );
    }

    #[test]
    fn invalid_json_is_parse_error() {
        let error = parse_body("{not json", 10).unwrap_err();
        assert_eq!(error.kind, ErrorKind::Parse);
    }

    #[test]
    fn fingerprint_is_stable_hex_and_not_the_key() {
        let first = fingerprint("oc_sk_test_value");
        assert_eq!(first, fingerprint("oc_sk_test_value"));
        assert_ne!(first, fingerprint("oc_sk_test_other"));
        assert_eq!(first.len(), 16);
        assert!(first.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(!first.contains("oc_sk"));
    }

    #[test]
    fn cache_validation_rejects_bad_payloads() {
        let snapshot = parse_usage(&json!({"usage": {"rolling": {"percent": 1.0}}}), 100).unwrap();
        let mut cache = OpencodeCache {
            snapshot,
            account_key: "0123456789abcdef".into(),
        };
        assert!(cache.valid(100));
        assert!(!cache.valid(99));
        cache.account_key = "short".into();
        assert!(!cache.valid(100));
        cache.account_key = "0123456789abcdef".into();
        cache.snapshot.windows[0].remaining = 101.0;
        assert!(!cache.valid(100));
    }

    #[test]
    fn provider_metadata_is_minimal() {
        let provider = OpencodeProvider::new();
        assert_eq!(provider.id(), "opencode");
        assert!(window_kind::MONTHLY == "monthly");
    }
}

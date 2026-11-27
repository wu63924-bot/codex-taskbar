//! OpenCode Go 平台：额度查询、响应解析与独立缓存。
//!
//! 事实标注（依据官方文档 `https://opencode.ai/docs/console/go.md` 的「### Usage」）：
//! - 端点 `GET https://opencode.ai/inference/go/v1/usage`，认证 `Authorization: Bearer <Go API key>`；
//!   无有效 key 返回 401，key 无 Go 订阅返回 403（`EntitlementError`）。
//! - 响应 `{"usage":{"rolling|weekly|monthly":{"status","percent","resetsAt"}}}`；
//!   `percent` 是**已用**百分比（0..100），剩余 = 100 − 已用；`resetsAt` 为 ISO 8601 字符串。
//! - 2026-11-27 本机真实 key 请求返回 401（key 未被接受），真实额度数值仍未验证。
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

/// 官方端点（`https://opencode.ai/docs/console/go.md` 「### Usage」）。
const ENDPOINT: &str = "/inference/go/v1/usage";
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
/// 字段语义（依据官方文档）：`percent` 为**已用**百分比，0..100 的整数，剩余 = 100 - 已用。
/// 另保留 `usedPercent` / `usagePercent` 两个别名，官方只使用 `percent`。
fn used_percent(window: &Value) -> Option<f64> {
    ["percent", "usedPercent", "usagePercent"]
        .into_iter()
        .find_map(|field| window.get(field).and_then(Value::as_f64))
        .filter(|value| value.is_finite())
        .map(|value| value.clamp(0.0, 100.0))
}

/// 解析官方 `resetsAt`：ISO 8601 UTC，形如 `2026-11-21T15:00:00.000Z`。
fn parse_iso8601(text: &str) -> Option<i64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    if !bytes[19..]
        .iter()
        .all(|b| b.is_ascii_digit() || *b == b'.' || *b == b'Z')
    {
        return None;
    }
    let number = |range: std::ops::Range<usize>| text.get(range)?.parse::<i64>().ok();
    let year = number(0..4)?;
    let month = number(5..7)?;
    let day = number(8..10)?;
    let hour = number(11..13)?;
    let minute = number(14..16)?;
    let second = number(17..19)?;
    if !(1970..=9999).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || minute > 59
        || second > 60
    {
        return None;
    }
    // 公历日期 → 1970-01-01 起的天数（Howard Hinnant 的 days_from_civil）。
    let shifted = if month <= 2 { year - 1 } else { year };
    let era = shifted.div_euclid(400);
    let year_of_era = shifted - era * 400;
    let month_index = (month + 9) % 12;
    let day_of_year = (153 * month_index + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    let days = era * 146_097 + day_of_era - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

fn reset_at(window: &Value, now: u64) -> Option<i64> {
    if let Some(seconds) = window.get("resetInSec").and_then(Value::as_u64) {
        return (seconds > 0 && seconds <= MAX_RESET_SECONDS)
            .then(|| now.saturating_add(seconds) as i64);
    }
    let value = window.get("resetsAt").or_else(|| window.get("resets_at"))?;
    if let Some(text) = value.as_str()
        && let Some(at) = parse_iso8601(text)
    {
        return Some(at);
    }
    let at = value.as_i64()?;
    (at > 0 && at < 253_402_300_800).then_some(at)
}

fn push_window(out: &mut Vec<QuotaWindow>, window: &Value, kind: &str, now: u64) {
    // 官方 `status` 只有 `ok` 与 `rate-limited`；后者表示该周期已用尽。
    let exhausted = window.get("status").and_then(Value::as_str) == Some("rate-limited");
    let remaining = match used_percent(window) {
        Some(used) => (100.0 - used).clamp(0.0, 100.0),
        None if exhausted => 0.0,
        None => return,
    };
    out.push(QuotaWindow {
        kind: kind.into(),
        remaining,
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

    #[test]
    fn parses_official_go_usage_shape() {
        // 结构与数值取自官方文档示例（仅保留额度语义字段）。
        let value = json!({
            "usage": {
                "rolling": {"status": "ok", "percent": 30, "resetsAt": "2026-11-21T15:00:00.000Z"},
                "weekly": {"status": "rate-limited", "percent": 100, "resetsAt": "2026-11-23T00:00:00.000Z"},
                "monthly": {"status": "ok", "percent": 50, "resetsAt": "2026-12-01T00:00:00.000Z"}
            }
        });
        let snapshot = parse_usage(&value, 10).unwrap();
        assert_eq!(kinds(&snapshot), vec!["five_hour", "weekly", "monthly"]);
        assert_eq!(
            snapshot.window(window_kind::FIVE_HOUR).unwrap().remaining,
            70.0
        );
        assert_eq!(snapshot.window(window_kind::WEEKLY).unwrap().remaining, 0.0);
        assert_eq!(
            snapshot.window(window_kind::MONTHLY).unwrap().remaining,
            50.0
        );
        assert_eq!(
            snapshot.window(window_kind::FIVE_HOUR).unwrap().resets_at,
            Some(1_795_273_200)
        );
    }

    #[test]
    fn rate_limited_without_percent_counts_as_exhausted() {
        let value = json!({"usage": {"weekly": {"status": "rate-limited"}}});
        let snapshot = parse_usage(&value, 10).unwrap();
        assert_eq!(snapshot.window(window_kind::WEEKLY).unwrap().remaining, 0.0);
    }

    #[test]
    fn iso8601_parsing_is_bounded() {
        assert_eq!(parse_iso8601("1970-01-01T00:00:00.000Z"), Some(0));
        assert_eq!(parse_iso8601("2026-11-21T15:00:00Z"), Some(1_795_273_200));
        assert_eq!(parse_iso8601("2026-13-01T00:00:00Z"), None);
        assert_eq!(parse_iso8601("2026-11-21 15:00:00Z"), None);
        assert_eq!(parse_iso8601("not-a-date"), None);
        assert_eq!(parse_iso8601(""), None);
    }
}

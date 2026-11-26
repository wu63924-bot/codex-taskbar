use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Window {
    pub remaining: f64,
    pub resets_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct ResetCredit {
    pub expires_at: Option<i64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Snapshot {
    pub five_hour: Option<Window>,
    pub weekly: Option<Window>,
    pub reset_count: Option<u64>,
    pub reset_details: Vec<ResetCredit>,
    pub fetched_at: u64,
}

pub fn parse(value: &Value, now: u64) -> Result<Snapshot, String> {
    // A different metered bucket must never masquerade as the Codex quota.
    let limits = match value.get("rateLimitsByLimitId").and_then(Value::as_object) {
        Some(map) => map.get("codex"),
        None => value.get("rateLimits").filter(|v| {
            v.get("limitId")
                .and_then(Value::as_str)
                .is_none_or(|id| id == "codex")
        }),
    }
    .ok_or("Codex quota bucket unavailable")?;
    let mut snapshot = Snapshot {
        five_hour: None,
        weekly: None,
        reset_count: value
            .pointer("/rateLimitResetCredits/availableCount")
            .and_then(Value::as_u64),
        reset_details: value
            .pointer("/rateLimitResetCredits/credits")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|v| v.get("status").and_then(Value::as_str) == Some("available"))
            .filter_map(|v| {
                let expires_at = v.get("expiresAt").and_then(Value::as_i64);
                if expires_at.is_some_and(|t| t <= now as i64) {
                    return None;
                }
                Some(ResetCredit { expires_at })
            })
            .collect(),
        fetched_at: now,
    };
    for name in ["primary", "secondary"] {
        let Some(window) = limits.get(name) else {
            continue;
        };
        let Some(used) = window
            .get("usedPercent")
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
        else {
            continue;
        };
        let parsed = Window {
            remaining: (100.0 - used).clamp(0.0, 100.0),
            resets_at: window.get("resetsAt").and_then(Value::as_i64),
        };
        match window.get("windowDurationMins").and_then(Value::as_u64) {
            Some(300) => {
                snapshot.five_hour.get_or_insert(parsed);
            }
            Some(10080) => {
                snapshot.weekly.get_or_insert(parsed);
            }
            _ => {}
        }
    }
    if snapshot.five_hour.is_none() && snapshot.weekly.is_none() {
        return Err("Recognized quota windows unavailable".into());
    }
    Ok(snapshot)
}

pub fn retry_seconds(failures: usize) -> u64 {
    [60, 120, 300][failures.min(2)]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn reversed_windows_and_bounds() {
        let s = parse(&json!({"rateLimits":{"primary":{"windowDurationMins":10080,"usedPercent":120},"secondary":{"windowDurationMins":300,"usedPercent":-2}}}), 10).unwrap();
        assert_eq!(s.five_hour.unwrap().remaining, 100.0);
        assert_eq!(s.weekly.unwrap().remaining, 0.0);
    }
    #[test]
    fn refuses_unrelated_bucket() {
        assert!(parse(&json!({"rateLimitsByLimitId":{"other":{"primary":{"windowDurationMins":300,"usedPercent":1}}}}), 0).is_err());
    }
    #[test]
    fn partial_window_and_authoritative_credits() {
        let s = parse(&json!({"rateLimits":{"primary":{"windowDurationMins":10080,"usedPercent":31}},"rateLimitResetCredits":{"availableCount":4,"credits":[]}}), 1).unwrap();
        assert!(s.five_hour.is_none());
        assert_eq!(s.weekly.unwrap().remaining, 69.0);
        assert_eq!(s.reset_count, Some(4));
    }
    #[test]
    fn absent_is_not_zero() {
        assert!(
            parse(
                &json!({"rateLimits":{"primary":{"windowDurationMins":300}}}),
                0
            )
            .is_err()
        );
        assert_eq!(
            (0..5).map(retry_seconds).collect::<Vec<_>>(),
            vec![60, 120, 300, 300, 300]
        );
    }
    #[test]
    fn null_expiry_and_truncated_details_preserve_count() {
        let s = parse(&json!({"rateLimits":{"primary":{"windowDurationMins":300,"usedPercent":99.8}},"rateLimitResetCredits":{"availableCount":5,"credits":[{"status":"available","expiresAt":null},{"status":"available","expiresAt":2},{"status":"redeemed","expiresAt":100}]}}), 10).unwrap();
        assert_eq!(s.reset_count, Some(5));
        assert_eq!(s.reset_details, vec![ResetCredit { expires_at: None }]);
        assert_eq!(s.five_hour.unwrap().remaining.floor(), 0.0);
    }
}

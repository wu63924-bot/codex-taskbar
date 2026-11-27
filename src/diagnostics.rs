use crate::provider::ErrorKind;
use serde_json::Value;

// Raw RPC messages, headers and stderr never leave this classifier.

/// 唯一分类点：一次匹配同时产出结构化分类与用户可见文案。
pub fn classify_kind(message: &str, status: Option<u64>) -> (ErrorKind, &'static str) {
    let text = message.to_ascii_lowercase();
    let status = status.or_else(|| {
        ["http", "status"]
            .into_iter()
            .flat_map(|marker| {
                text.match_indices(marker)
                    .map(move |(i, _)| i + marker.len())
            })
            .filter_map(|i| {
                let digits: String = text[i..]
                    .trim_start_matches(|c: char| !c.is_ascii_digit())
                    .chars()
                    .take_while(char::is_ascii_digit)
                    .collect();
                digits.parse::<u64>().ok()
            })
            .find(|n| matches!(n, 401 | 403 | 429 | 500 | 502 | 503 | 504))
    });
    match status {
        Some(401) => (
            ErrorKind::Auth,
            "认证失效（HTTP 401），请在 Codex 重新登录",
        ),
        Some(403) => (ErrorKind::Denied, "访问被拒绝（HTTP 403）"),
        Some(429) => (ErrorKind::RateLimited, "请求受限（HTTP 429）"),
        Some(500 | 502 | 503 | 504) => (ErrorKind::Internal, "额度服务暂不可用（HTTP 5xx）"),
        _ if text.contains("refresh token")
            || text.contains("token expired")
            || text.contains("authentication required")
            || text.contains("unauthorized") =>
        {
            (ErrorKind::Auth, "认证失效，请在 Codex 重新登录")
        }
        _ if text.contains("proxy")
            && (text.contains("connect")
                || text.contains("failed")
                || text.contains("refused")
                || text.contains("tunnel")) =>
        {
            (ErrorKind::Network, "代理连接失败")
        }
        _ if text.contains("timeout") || text.contains("timed out") => {
            (ErrorKind::Timeout, "网络超时")
        }
        _ if text.contains("decode")
            || text.contains("deserialize")
            || text.contains("json")
            || text.contains("parse") =>
        {
            (ErrorKind::Parse, "接口响应格式异常")
        }
        _ if text.contains("connect")
            || text.contains("dns")
            || text.contains("certificate")
            || text.contains("error sending request") =>
        {
            (ErrorKind::Network, "网络连接失败")
        }
        _ => (ErrorKind::Unknown, "额度服务错误（原因未知）"),
    }
}

pub fn rpc(error: &Value) -> (ErrorKind, &'static str, Option<u64>) {
    let status = error
        .pointer("/data/httpStatus")
        .or_else(|| error.pointer("/data/status"))
        .and_then(Value::as_u64);
    let (kind, text) = classify_kind(
        error.get("message").and_then(Value::as_str).unwrap_or(""),
        status,
    );
    let delay = error
        .pointer("/data/retryAfter")
        .or_else(|| error.pointer("/data/retryAfterSeconds"))
        .or_else(|| error.pointer("/data/headers/retry-after"))
        .and_then(|v| v.as_u64().or_else(|| v.as_str()?.parse().ok()))
        .or_else(|| {
            let message = error.get("message")?.as_str()?.to_ascii_lowercase();
            let start = message.find("retry-after")? + "retry-after".len();
            let digits: String = message[start..]
                .trim_start_matches([' ', ':', '=', '\"'])
                .chars()
                .take_while(char::is_ascii_digit)
                .collect();
            digits.parse().ok()
        })
        // Reject corrupt durations before constructing an Instant deadline.
        .filter(|seconds| *seconds <= 31_536_000);
    (kind, text, delay)
}

/// 退避只依赖结构化分类：认证失效与拒绝访问至少 300 秒，其余走 60/120/300。
pub fn retry(kind: ErrorKind, failures: usize, retry_after: Option<u64>) -> u64 {
    let base = if matches!(kind, ErrorKind::Auth | ErrorKind::Denied) {
        300
    } else {
        crate::usage::retry_seconds(failures)
    };
    base.max(retry_after.unwrap_or(0))
}

pub fn proxy_summary() -> String {
    let names = [
        "HTTP_PROXY",
        "HTTPS_PROXY",
        "ALL_PROXY",
        "NO_PROXY",
        "http_proxy",
        "https_proxy",
        "all_proxy",
        "no_proxy",
    ];
    // Names and presence only: URLs can contain credentials or sensitive query parameters.
    let present: Vec<_> = names
        .into_iter()
        .filter(|n| std::env::var_os(n).is_some_and(|v| !v.is_empty()))
        .collect();
    format!(
        "proxy_variables={}",
        if present.is_empty() {
            "none".into()
        } else {
            present.join(",")
        }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn errors_are_classified_without_secrets() {
        for (message, expected) in [
            ("HTTP 401 Bearer SECRET", "认证失效"),
            ("HTTP 403 body SECRET", "HTTP 403"),
            ("HTTP 429", "HTTP 429"),
            ("operation timed out", "网络超时"),
            (
                "proxy connect failed http://user:SECRET@localhost",
                "代理连接失败",
            ),
            ("error decoding response JSON SECRET", "接口响应格式异常"),
            ("SECRET", "原因未知"),
            ("account_401 SECRET", "原因未知"),
        ] {
            let result = classify_kind(message, None).1;
            assert!(result.contains(expected));
            assert!(!result.contains("SECRET"));
        }
    }
    #[test]
    fn kinds_cover_every_category() {
        for (message, status, expected) in [
            ("HTTP 401", None, ErrorKind::Auth),
            ("HTTP 403", None, ErrorKind::Denied),
            ("HTTP 429", None, ErrorKind::RateLimited),
            ("HTTP 503", None, ErrorKind::Internal),
            ("authentication required", None, ErrorKind::Auth),
            ("proxy connect failed", None, ErrorKind::Network),
            ("operation timed out", None, ErrorKind::Timeout),
            ("decode error", None, ErrorKind::Parse),
            ("dns failure", None, ErrorKind::Network),
            ("SECRET", None, ErrorKind::Unknown),
        ] {
            assert_eq!(classify_kind(message, status).0, expected, "{message}");
        }
    }
    #[test]
    fn rate_limit_delay_and_auth_backoff() {
        let (kind, text, delay) = rpc(
            &json!({"code":-32000,"message":"SECRET", "data":{"httpStatus":429,"headers":{"retry-after":"600"}}}),
        );
        assert!(text.contains("429"));
        assert_eq!(kind, ErrorKind::RateLimited);
        assert_eq!(retry(kind, 0, delay), 600);
        assert_eq!(retry(ErrorKind::Auth, 0, None), 300);
        assert_eq!(retry(ErrorKind::Denied, 0, None), 300);
        assert_eq!(retry(ErrorKind::Timeout, 0, None), 60);
        assert_eq!(retry(ErrorKind::Unknown, 5, None), 300);
        assert_eq!(
            rpc(&json!({"message":"HTTP 429 Retry-After: 180 SECRET"})).2,
            Some(180)
        );
    }
}
